//! Sparse, chunk-granular reads ("peek").
//!
//! WHY THIS EXISTS. A [`FileStream`](super::streaming::FileStream) is built for
//! playback: it fetches whole PIECES, prefetches 32 MB ahead of the read head,
//! and can only hand bytes over once the piece hash verifies. For a *scattered*
//! read that is the wrong shape in three separate ways.
//!
//! Take extracting a subtitle track from a Matroska file. The subtitle blocks
//! are interleaved through every cluster, so they are spread over the whole
//! file — but they total a few hundred KB out of tens of GB, and the Cues
//! element says exactly where each one is. Ask for them through a stream and:
//!
//!   1. every read drags in the 32 MB lookahead behind it,
//!   2. a wanted 300-byte block costs the whole piece it sits in (megabytes),
//!   3. the piece never completes — nobody wants the rest of it — so the hash
//!      never runs and the bytes are never served at all.
//!
//! A peek names the byte ranges it wants and nothing else. They are mapped to
//! BitTorrent CHUNKS (16 KiB blocks — the protocol's actual request unit, and
//! the finest granularity a peer can serve), only those chunks are requested,
//! and the bytes are read straight out of storage the moment their chunks land.
//!
//! THE TRADE, stated plainly: a partial piece can never be checked against its
//! hash, so peeked bytes are UNVERIFIED. A malicious peer can put whatever it
//! likes in them and nothing here will notice. That is acceptable for deciding
//! what a file contains — parsing a container header, reading an index, lifting
//! a subtitle track — and is not acceptable as a substitute for downloading.
//! The HTTP layer marks every such response `X-Rqbit-Verified: false`. Ranges
//! whose piece we have already downloaded and verified ARE verified, and are
//! reported as such.
//!
//! Interaction with normal downloading is deliberately one-way: a peek only
//! ever narrows what is requested for a piece NOBODY ELSE WANTS. If the piece
//! belongs to a selected file, the requester ignores the peek mask entirely and
//! downloads it in full as usual, and the peek just waits for that to land.
//! Once an unselected piece's wanted chunks have all arrived, the piece is
//! released from in-flight and reset, so the ordinary download path is left
//! exactly as it found it.

use std::collections::{HashMap, HashSet};

use librqbit_core::lengths::{ChunkInfo, Lengths, ValidPieceIndex};
use parking_lot::RwLock;
use tokio::sync::Notify;
use tracing::trace;

/// One contiguous span of a piece's chunks that some peek is waiting for.
#[derive(Debug, Default)]
struct PieceWant {
    /// Chunk indices within the piece that are still missing.
    missing: HashSet<u32>,
    /// How many live peeks want this piece. The entry dies when this hits zero,
    /// so a cancelled peek stops pulling chunks that nothing will read.
    refs: usize,
}

#[derive(Default)]
struct PeekInner {
    wanted: HashMap<ValidPieceIndex, PieceWant>,
}

/// Per-torrent set of outstanding sparse reads. Lives on [`ManagedTorrent`] so
/// it survives pause/resume — a peek registered while paused starts being
/// fetched the moment peers come back.
#[derive(Default)]
pub struct PeekRegistry {
    inner: RwLock<PeekInner>,
    /// Woken whenever a wanted chunk lands, so waiters re-check their ranges.
    /// One notify for the whole torrent: peeks are few and short-lived, and a
    /// spurious wake just costs a bitfield read.
    notify: Notify,
}

/// The chunks one peek is waiting for, held for as long as the read is live.
/// Dropping it decrements the refcounts, which is what stops the fetch.
pub struct PeekGuard<'a> {
    registry: &'a PeekRegistry,
    pieces: Vec<ValidPieceIndex>,
}

impl Drop for PeekGuard<'_> {
    fn drop(&mut self) {
        let mut g = self.registry.inner.write();
        for piece in &self.pieces {
            if let Some(w) = g.wanted.get_mut(piece) {
                w.refs = w.refs.saturating_sub(1);
                if w.refs == 0 {
                    g.wanted.remove(piece);
                }
            }
        }
    }
}

/// A byte range of the torrent, resolved to the chunks that cover it.
pub struct ChunkSpan {
    pub piece: ValidPieceIndex,
    pub chunk_index: u32,
}

/// Map an absolute torrent byte range onto the chunks covering it.
pub fn chunks_for_range(lengths: &Lengths, start: u64, end_exclusive: u64) -> Vec<ChunkSpan> {
    let mut out = Vec::new();
    if end_exclusive <= start {
        return out;
    }
    let end_exclusive = end_exclusive.min(lengths.total_length());
    let piece_len = lengths.default_piece_length() as u64;
    let first_piece = (start / piece_len) as u32;
    let last_piece = ((end_exclusive - 1) / piece_len) as u32;
    for pid in first_piece..=last_piece {
        let Some(piece) = lengths.validate_piece_index(pid) else {
            continue;
        };
        let piece_start = lengths.piece_offset(piece);
        // Clamp the range to this piece, then walk its chunks.
        for chunk in lengths.iter_chunk_infos(piece) {
            let chunk_start = piece_start + chunk.offset as u64;
            let chunk_end = chunk_start + chunk.size as u64;
            if chunk_end <= start || chunk_start >= end_exclusive {
                continue;
            }
            out.push(ChunkSpan {
                piece,
                chunk_index: chunk.chunk_index,
            });
        }
    }
    out
}

impl PeekRegistry {
    /// Register interest in a set of chunks. `already_have` is consulted so a
    /// chunk we already hold is never requested again; pass a closure over the
    /// piece "have" bitfield.
    pub fn register(
        &self,
        spans: impl IntoIterator<Item = ChunkSpan>,
        already_have: impl Fn(ValidPieceIndex) -> bool,
    ) -> PeekGuard<'_> {
        let mut g = self.inner.write();
        let mut pieces = Vec::new();
        for span in spans {
            if already_have(span.piece) {
                continue;
            }
            let entry = g.wanted.entry(span.piece).or_default();
            if !pieces.contains(&span.piece) {
                entry.refs += 1;
                pieces.push(span.piece);
            }
            entry.missing.insert(span.chunk_index);
        }
        drop(g);
        // A newly registered peek has nothing to wait for if every piece was
        // already held; waiters check that themselves.
        PeekGuard {
            registry: self,
            pieces,
        }
    }

    /// Pieces that a peek is waiting on, for the requester's priority queue.
    pub fn priority_pieces(&self) -> Vec<ValidPieceIndex> {
        self.inner.read().wanted.keys().copied().collect()
    }

    /// Which chunks of this piece a peek wants, if the piece is peek-only.
    /// `None` means "no opinion" — request the piece in full, as usual.
    pub fn wanted_chunks(&self, piece: ValidPieceIndex) -> Option<HashSet<u32>> {
        self.inner
            .read()
            .wanted
            .get(&piece)
            .map(|w| w.missing.clone())
    }

    pub fn is_empty(&self) -> bool {
        self.inner.read().wanted.is_empty()
    }

    pub fn len(&self) -> usize {
        self.inner.read().wanted.len()
    }

    /// A chunk landed on disk. Returns true if this piece has no outstanding
    /// wanted chunks left, i.e. the caller may release it from in-flight.
    pub fn on_chunk_downloaded(&self, chunk: &ChunkInfo) -> bool {
        let satisfied = {
            let mut g = self.inner.write();
            match g.wanted.get_mut(&chunk.piece_index) {
                Some(w) => {
                    w.missing.remove(&chunk.chunk_index);
                    let done = w.missing.is_empty();
                    if done {
                        trace!(piece = chunk.piece_index.get(), "peek: piece satisfied");
                    }
                    done
                }
                None => return false,
            }
        };
        // Wake even when not satisfied: a waiter may want only this chunk of
        // this piece while another peek wants more of it.
        self.notify.notify_waiters();
        satisfied
    }

    /// Called when a whole piece verifies, so peeks waiting on it stop waiting.
    pub fn on_piece_completed(&self, piece: ValidPieceIndex) {
        self.inner.write().wanted.remove(&piece);
        self.notify.notify_waiters();
    }

    /// Wait for the next chunk arrival. Register BEFORE checking your ranges,
    /// or you will miss the wake that happens in between.
    pub fn notified(&self) -> tokio::sync::futures::Notified<'_> {
        self.notify.notified()
    }
}

// -----------------------------------------------------------------------------
// The read itself
// -----------------------------------------------------------------------------

use std::time::{Duration, Instant};

use anyhow::Context;

use super::ManagedTorrent;

/// One range of a peek, and whether the bytes behind it were hash-verified.
#[derive(Debug, Clone, serde::Serialize)]
pub struct PeekRange {
    /// Offset within the file.
    pub offset: u64,
    pub len: u64,
    /// True when every piece covering this range was fully downloaded and its
    /// hash checked. False when any part came from a partial piece — the bytes
    /// are what a peer sent and nothing has proven them.
    pub verified: bool,
}

pub struct PeekResult {
    pub ranges: Vec<PeekRange>,
    /// Concatenation of the ranges, in the order they were requested.
    pub data: Vec<u8>,
    /// True only if every range was verified.
    pub all_verified: bool,
    pub waited: Duration,
}

/// Cap on one peek's total size. A peek buffers in memory and is meant for
/// indexes and headers, not for moving files — that is what streaming is for.
pub const MAX_PEEK_BYTES: u64 = 64 * 1024 * 1024;

impl ManagedTorrent {
    /// Fetch exactly the given byte ranges of a file, requesting only the 16 KiB
    /// chunks that cover them, and return the bytes.
    ///
    /// Ranges are (offset, len) within the file, clamped to its length; they may
    /// overlap and need not be sorted. Bytes come back concatenated in request
    /// order. See the module docs for the verification caveat.
    pub async fn peek_ranges(
        self: &std::sync::Arc<Self>,
        file_id: usize,
        ranges: &[(u64, u64)],
        timeout: Duration,
    ) -> anyhow::Result<PeekResult> {
        let started = Instant::now();
        let metadata = self
            .metadata
            .load_full()
            .context("torrent metadata is not resolved")?;
        let fi = metadata
            .file_infos
            .get(file_id)
            .context("invalid file index")?;
        let file_len = fi.len;
        let file_abs = fi.offset_in_torrent;
        let lengths = *metadata.lengths();

        // Clamp to the file, drop empties, and refuse an unbounded request up
        // front rather than after buffering half of it.
        let mut clamped: Vec<(u64, u64)> = Vec::with_capacity(ranges.len());
        let mut total = 0u64;
        for &(off, len) in ranges {
            if off >= file_len || len == 0 {
                clamped.push((off.min(file_len), 0));
                continue;
            }
            let len = len.min(file_len - off);
            total += len;
            clamped.push((off, len));
        }
        if total > MAX_PEEK_BYTES {
            anyhow::bail!(
                "peek of {total} bytes exceeds the {MAX_PEEK_BYTES} byte limit; \
                 use streaming for bulk reads"
            );
        }

        // Register interest BEFORE the first check, so a chunk landing between
        // the check and the wait cannot be missed.
        let spans = clamped.iter().flat_map(|&(off, len)| {
            let start = file_abs + off;
            chunks_for_range(&lengths, start, start + len)
        });
        let have = |p: ValidPieceIndex| {
            self.with_chunk_tracker(|ct| ct.get_have_pieces().as_slice()[p.get() as usize])
                .unwrap_or(false)
        };
        let _guard = self.shared.peek.register(spans, have);

        // Wake the swarm up for this. A torrent with nothing selected is
        // "finished", so its peers were dropped as not-needed and its peer
        // tasks are idling; without this the peek waits out its whole timeout
        // against zero live peers. This is the same nudge FileStream gives on
        // every read of an unfinished file.
        self.with_state(|st| {
            if let super::ManagedTorrentState::Live(l) = st {
                l.reconnect_all_not_needed_peers();
                l.notify_new_pieces();
            }
        });

        // Wait until every wanted chunk of every range is on disk.
        let deadline = started + timeout;
        loop {
            let notified = self.shared.peek.notified();
            if self.peek_ranges_ready(&lengths, file_abs, &clamped)? {
                break;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                anyhow::bail!(
                    "timed out after {:?} waiting for peeked chunks; \
                     the swarm may not have them, or has no peers",
                    started.elapsed()
                );
            }
            let _ = tokio::time::timeout(remaining, notified).await;
        }

        // Read the bytes. Storage reads are blocking, so they go to the pool.
        let mut out = Vec::with_capacity(total as usize);
        let mut out_ranges = Vec::with_capacity(clamped.len());
        for &(off, len) in &clamped {
            let verified = self.peek_range_verified(&lengths, file_abs, off, len)?;
            out_ranges.push(PeekRange {
                offset: off,
                len,
                verified,
            });
            if len == 0 {
                continue;
            }
            let start = out.len();
            out.resize(start + len as usize, 0u8);
            let buf = &mut out[start..];
            self.shared.spawner.block_in_place(|| {
                self.with_storage_and_file(
                    file_id,
                    |files, _fi| files.pread_exact(file_id, off, buf),
                    &metadata,
                )
            })??;
        }

        let all_verified = out_ranges.iter().all(|r| r.verified || r.len == 0);
        Ok(PeekResult {
            ranges: out_ranges,
            data: out,
            all_verified,
            waited: started.elapsed(),
        })
    }

    /// Every chunk covering every range is either in a piece we have, or has
    /// been marked downloaded by the peek registry.
    fn peek_ranges_ready(
        &self,
        lengths: &Lengths,
        file_abs: u64,
        ranges: &[(u64, u64)],
    ) -> anyhow::Result<bool> {
        let wanted: Vec<ValidPieceIndex> = self.shared.peek.priority_pieces();
        if wanted.is_empty() {
            return Ok(true);
        }
        // Any piece still carrying outstanding wanted chunks that overlaps one
        // of our ranges means we are not ready.
        for &(off, len) in ranges {
            if len == 0 {
                continue;
            }
            let start = file_abs + off;
            let range = lengths.iter_pieces_within_offset(start, len);
            if wanted.iter().any(|p| {
                range.contains(&p.get())
                    && self
                        .shared
                        .peek
                        .wanted_chunks(*p)
                        .is_some_and(|c| !c.is_empty())
            }) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn peek_range_verified(
        &self,
        lengths: &Lengths,
        file_abs: u64,
        off: u64,
        len: u64,
    ) -> anyhow::Result<bool> {
        if len == 0 {
            return Ok(true);
        }
        let range = lengths.iter_pieces_within_offset(file_abs + off, len);
        self.with_chunk_tracker(|ct| {
            let have = ct.get_have_pieces().as_slice();
            range
                .clone()
                .all(|p| have.get(p as usize).map(|b| *b).unwrap_or(false))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 4 pieces of 64 KiB = 4 chunks each, last piece short.
    fn lengths() -> Lengths {
        Lengths::new(64 * 1024 * 3 + 20 * 1024, 64 * 1024).unwrap()
    }

    fn spans(start: u64, end: u64) -> Vec<(u32, u32)> {
        chunks_for_range(&lengths(), start, end)
            .into_iter()
            .map(|s| (s.piece.get(), s.chunk_index))
            .collect()
    }

    #[test]
    fn single_byte_pulls_exactly_one_chunk() {
        assert_eq!(spans(0, 1), vec![(0, 0)]);
        // Last byte of chunk 0 / first of chunk 1.
        assert_eq!(spans(16 * 1024 - 1, 16 * 1024), vec![(0, 0)]);
        assert_eq!(spans(16 * 1024, 16 * 1024 + 1), vec![(0, 1)]);
    }

    #[test]
    fn range_spanning_a_piece_boundary_takes_both_sides_only() {
        // Last chunk of piece 0 and first of piece 1 — not the whole pieces.
        let got = spans(64 * 1024 - 1, 64 * 1024 + 1);
        assert_eq!(got, vec![(0, 3), (1, 0)]);
    }

    #[test]
    fn scattered_reads_do_not_pull_the_pieces_between_them() {
        let mut got = spans(0, 8);
        got.extend(spans(64 * 1024 * 2 + 100, 64 * 1024 * 2 + 200));
        assert_eq!(got, vec![(0, 0), (2, 0)]);
    }

    #[test]
    fn clamps_past_the_end_and_ignores_empty() {
        assert!(spans(10, 10).is_empty());
        assert!(spans(10, 5).is_empty());
        let l = lengths();
        let last = spans(l.total_length() - 1, l.total_length() + 999);
        assert_eq!(last.len(), 1);
        assert_eq!(last[0].0, 3);
    }

    #[test]
    fn registry_tracks_and_releases() {
        let l = lengths();
        let reg = PeekRegistry::default();
        {
            let _g = reg.register(chunks_for_range(&l, 0, 100), |_| false);
            assert_eq!(reg.len(), 1);
            let p = l.validate_piece_index(0).unwrap();
            assert_eq!(reg.wanted_chunks(p).unwrap().len(), 1);

            // The chunk landing satisfies the piece.
            let chunk = l.iter_chunk_infos(p).next().unwrap();
            assert!(reg.on_chunk_downloaded(&chunk));
        }
        // Guard dropped -> nothing outstanding.
        assert!(reg.is_empty());
    }

    #[test]
    fn already_held_pieces_are_never_requested() {
        let l = lengths();
        let reg = PeekRegistry::default();
        let _g = reg.register(chunks_for_range(&l, 0, 100), |_| true);
        assert!(reg.is_empty(), "a piece we already have must not be queued");
    }
}
