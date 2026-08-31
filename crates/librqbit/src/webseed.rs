//! BEP 19 web seeds ("GetRight" style `url-list`).
//!
//! A web seed is an HTTP mirror of the torrent's content that can be fetched with range requests
//! instead of from the swarm. It matters most for exactly the torrents the swarm has forgotten:
//! decade-old archive dumps with one dying seed, where the data is still sitting on somebody's
//! HTTP server.
//!
//! A web seed takes part in the normal piece bookkeeping through a synthetic peer handle, so a
//! torrent with both peers and a mirror shares the work between them without a second accounting
//! path that could drift out of step. What it does not have is a connection, choking, or a
//! bitfield: it has everything, always, and is asked for one piece at a time.

use std::{net::SocketAddr, sync::Arc, time::Duration};

use anyhow::Context;
use futures::StreamExt;
use librqbit_core::lengths::ValidPieceIndex;
use tracing::{debug, trace, warn};

use crate::{torrent_state::live::TorrentStateLive, type_aliases::FileInfos};

/// Give up on a mirror after this many consecutive failures. A web seed is a bonus, not a
/// dependency: if it is gone, the swarm is still there, and retrying forever just burns requests
/// against someone else's server.
const MAX_CONSECUTIVE_FAILURES: u32 = 8;

/// Backoff after a failure, doubling up to this.
const MAX_BACKOFF: Duration = Duration::from_secs(60);

/// Ceiling on a single range request. reqwest has no default timeout, and a mirror that accepts
/// the connection and then stalls would otherwise wedge this task forever: no bytes, no error,
/// so the backoff never fires and the failure count never trips.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);

/// What happened to a piece handed to [`TorrentStateLive::webseed_store_piece`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StoreOutcome {
    /// Written and checksummed.
    Stored,
    /// The piece stopped being ours while the request was in flight - a peer stole it or
    /// finished it first. Expected on a torrent that has both peers and a mirror, and not the
    /// mirror's fault.
    Dropped,
    /// The bytes arrived but failed the piece checksum. This IS the mirror's fault.
    HashFailed,
}

/// A contiguous byte range of one file that a piece is partly made of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileRange {
    pub file_index: usize,
    /// Offset within that file, not within the torrent.
    pub offset: u64,
    pub len: u64,
}

/// Build the URL a single file is served at, per BEP 19.
///
/// The two cases differ in an easy-to-get-wrong way:
///
/// - Single-file torrent: the URL is the file itself, *unless* it ends in `/`, in which case it
///   is a directory and the torrent's name is appended.
/// - Multi-file torrent: the URL is always a directory. The torrent name is appended as a
///   directory, then the file's path components.
///
/// Every component is percent-encoded. Torrent paths are arbitrary bytes chosen by whoever packed
/// the torrent - spaces, `#`, `?` and Cyrillic are all routine - and pasting them into a URL raw
/// produces a request for something else entirely.
pub fn file_url(base: &str, torrent_name: &str, multi_file: bool, components: &[String]) -> String {
    fn enc(s: &str) -> String {
        urlencoding::encode(s).into_owned()
    }

    if !multi_file {
        // A single-file torrent whose URL names the file directly.
        if !base.ends_with('/') {
            return base.to_string();
        }
        return format!("{base}{}", enc(torrent_name));
    }

    let mut url = String::with_capacity(base.len() + torrent_name.len() + 32);
    url.push_str(base);
    if !url.ends_with('/') {
        url.push('/');
    }
    url.push_str(&enc(torrent_name));
    for c in components {
        url.push('/');
        url.push_str(&enc(c));
    }
    url
}

/// Which byte ranges of which files make up a piece.
///
/// A piece is a window over the concatenation of every file in the torrent, so it routinely spans
/// a file boundary - and web seeds are fetched per file, so the piece has to be reassembled from
/// one request per file it touches. Padding files (BEP 47) are returned like any other range; the
/// caller fills them with zeroes rather than requesting them, since they exist only to align the
/// following file and are not served over HTTP.
pub fn piece_ranges(file_infos: &FileInfos, piece_start: u64, piece_len: u64) -> Vec<FileRange> {
    let piece_end = piece_start + piece_len;
    let mut out = Vec::new();

    for (file_index, fi) in file_infos.iter().enumerate() {
        let file_start = fi.offset_in_torrent;
        let file_end = file_start + fi.len;

        // Files are laid out in order, so once one starts past the piece we are done.
        if file_start >= piece_end {
            break;
        }
        if file_end <= piece_start {
            continue;
        }

        let from = piece_start.max(file_start);
        let to = piece_end.min(file_end);
        if to > from {
            out.push(FileRange {
                file_index,
                offset: from - file_start,
                len: to - from,
            });
        }
    }

    out
}

/// The absolute offset of a piece within the torrent.
pub fn piece_absolute_offset(piece: ValidPieceIndex, default_piece_length: u32) -> u64 {
    piece.get() as u64 * default_piece_length as u64
}

/// Synthesise a peer handle for the Nth web seed of a torrent.
///
/// Piece reservation is keyed by `SocketAddr`, so a web seed needs one even though it never
/// connects to anything. These come from the IPv6 documentation range (RFC 3849), which is
/// guaranteed never to appear as a real peer.
pub fn synthetic_handle(index: usize) -> SocketAddr {
    use std::net::{Ipv6Addr, SocketAddrV6};
    let addr = Ipv6Addr::new(
        0x2001,
        0x0db8,
        0,
        0,
        0,
        0,
        0,
        u16::try_from(index).unwrap_or(u16::MAX),
    );
    SocketAddr::V6(SocketAddrV6::new(addr, 0, 0, 0))
}

/// Fetch one piece from a mirror, assembling it from one range request per file it spans.
async fn fetch_piece(
    state: &Arc<TorrentStateLive>,
    client: &reqwest::Client,
    urls: &[String],
    piece: ValidPieceIndex,
) -> anyhow::Result<Vec<u8>> {
    let lengths = state.webseed_lengths();
    let file_infos = &state.webseed_metadata().file_infos;
    let piece_len = lengths.piece_length(piece) as u64;
    let piece_start = piece_absolute_offset(piece, lengths.default_piece_length());

    let mut buf = vec![0u8; usize::try_from(piece_len).context("piece too large for this arch")?];
    let mut written = 0usize;

    for range in piece_ranges(file_infos, piece_start, piece_len) {
        let len = usize::try_from(range.len).context("range too large for this arch")?;
        let fi = file_infos
            .get(range.file_index)
            .context("bug: file index out of range")?;

        // Padding files (BEP 47) exist only to align what follows. They are not served over
        // HTTP, and their content is defined to be zeroes - which the buffer already holds.
        if fi.attrs.padding {
            written += len;
            continue;
        }

        let url = urls
            .get(range.file_index)
            .context("bug: no url for file index")?;
        let last = range.offset + range.len - 1;
        let resp = client
            .get(url)
            .header(
                reqwest::header::RANGE,
                format!("bytes={}-{last}", range.offset),
            )
            .timeout(REQUEST_TIMEOUT)
            .send()
            .await
            .with_context(|| format!("error requesting {url}"))?;

        let whole_file = range.offset == 0 && range.len == fi.len;
        match resp.status() {
            reqwest::StatusCode::PARTIAL_CONTENT => {}
            // A 200 means the server ignored the Range header and is sending the whole file.
            // That is only usable when the whole file is what we wanted; otherwise accepting it
            // would write the head of the file into the middle of a piece.
            reqwest::StatusCode::OK if whole_file => {}
            other => anyhow::bail!("{url}: expected 206, got {other}"),
        }

        // Read into the piece buffer with a hard cap rather than resp.bytes(), which would
        // buffer whatever the server decides to send before we get to check its length. A
        // mirror that ignores the range and streams a 4 GiB ISO should cost us one error, not
        // the process.
        let mut stream = resp.bytes_stream();
        let mut got = 0usize;
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.with_context(|| format!("error reading body from {url}"))?;
            if got + chunk.len() > len {
                anyhow::bail!(
                    "{url}: sent more than the {len} bytes asked for at {}",
                    range.offset
                );
            }
            buf[written + got..written + got + chunk.len()].copy_from_slice(&chunk);
            got += chunk.len();
        }
        if got != len {
            anyhow::bail!(
                "{url}: asked for {len} bytes at {}, got {got}",
                range.offset
            );
        }
        written += len;
    }

    if written != buf.len() {
        anyhow::bail!("assembled {written} bytes for a {} byte piece", buf.len());
    }
    Ok(buf)
}

/// Drive one mirror for the lifetime of the torrent.
pub(crate) async fn task_webseed(
    state: Arc<TorrentStateLive>,
    client: reqwest::Client,
    base: String,
    who: SocketAddr,
) -> crate::Result<()> {
    // The URL of every file, computed once. Note these use the names the torrent DECLARES, not
    // the possibly-shortened names on disk: the mirror serves what the torrent says it has.
    let (urls, name) = {
        let metadata = state.webseed_metadata();
        let info = metadata.info.info();
        let multi_file = info.files.is_some();
        let name = info
            .name
            .as_ref()
            .map(|n| String::from_utf8_lossy(n.as_ref()).into_owned())
            .unwrap_or_default();
        let urls = metadata
            .info
            .iter_file_details()
            .map(|d| file_url(&base, &name, multi_file, &d.filename.to_vec()))
            .collect::<Vec<_>>();
        (urls, name)
    };
    debug!(%base, files = urls.len(), name, "web seed started");

    let mut failures = 0u32;
    let mut backoff = Duration::from_secs(1);

    loop {
        if state.is_finished() {
            debug!(%base, "torrent finished, web seed stopping");
            return Ok(());
        }

        let piece = match state.webseed_acquire_piece(who) {
            Ok(Some(p)) => p,
            Ok(None) => {
                // Nothing to do: either everything needed is in flight elsewhere, or we are
                // done. Wait to be woken rather than spinning.
                tokio::select! {
                    _ = state.webseed_wait_for_work() => {}
                    _ = tokio::time::sleep(Duration::from_secs(5)) => {}
                }
                continue;
            }
            Err(e) => {
                debug!(%base, "web seed cannot acquire pieces, stopping: {e:#}");
                return Ok(());
            }
        };

        let result = fetch_piece(&state, &client, &urls, piece).await;
        let data = match result {
            Ok(d) => d,
            Err(e) => {
                state.webseed_release(who);
                failures += 1;
                warn!(%base, piece = piece.get(), failures, "web seed fetch failed: {e:#}");
                if failures >= MAX_CONSECUTIVE_FAILURES {
                    warn!(%base, "web seed failed {failures} times in a row, giving up on it");
                    return Ok(());
                }
                tokio::time::sleep(backoff).await;
                backoff = (backoff * 2).min(MAX_BACKOFF);
                continue;
            }
        };

        state.webseed_count_fetched(data.len() as u64);

        let stored = {
            let state = state.clone();
            state
                .shared
                .spawner
                .block_in_place_with_semaphore(|| state.webseed_store_piece(who, piece, &data))
                .await
        };

        match stored {
            Ok(StoreOutcome::Stored) => {
                trace!(%base, piece = piece.get(), "web seed piece stored");
                failures = 0;
                backoff = Duration::from_secs(1);
            }
            // A peer got there first. Nothing is wrong and nothing is held; the release is
            // belt and braces for the narrow case where the piece was completed underneath us
            // mid-write and our reservation outlived it.
            Ok(StoreOutcome::Dropped) => {
                state.webseed_release(who);
            }
            // Bytes that do not hash to the piece. Without counting this, a mirror serving
            // corrupt data would be re-fetched forever at full speed: fetch, fail, requeue,
            // fetch again, with no backoff and nothing in the log.
            Ok(StoreOutcome::HashFailed) => {
                failures += 1;
                warn!(%base, piece = piece.get(), failures, "web seed served data that failed the checksum");
                if failures >= MAX_CONSECUTIVE_FAILURES {
                    warn!(%base, "web seed failed {failures} times in a row, giving up on it");
                    return Ok(());
                }
                tokio::time::sleep(backoff).await;
                backoff = (backoff * 2).min(MAX_BACKOFF);
            }
            Err(e) => {
                state.webseed_release(who);
                failures += 1;
                warn!(%base, piece = piece.get(), "error storing web seed piece: {e:#}");
                if failures >= MAX_CONSECUTIVE_FAILURES {
                    return Ok(());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(parts: &[&str]) -> Vec<String> {
        parts.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn single_file_url_is_the_url_itself() {
        assert_eq!(
            file_url("https://m.example/ubuntu.iso", "ubuntu.iso", false, &[]),
            "https://m.example/ubuntu.iso"
        );
    }

    #[test]
    fn single_file_url_ending_in_slash_is_a_directory() {
        assert_eq!(
            file_url("https://m.example/pub/", "ubuntu.iso", false, &[]),
            "https://m.example/pub/ubuntu.iso"
        );
    }

    #[test]
    fn multi_file_url_appends_name_then_components() {
        assert_eq!(
            file_url(
                "https://m.example/pub/",
                "My Torrent",
                true,
                &c(&["dir", "file.txt"])
            ),
            "https://m.example/pub/My%20Torrent/dir/file.txt"
        );
    }

    #[test]
    fn multi_file_url_adds_the_missing_slash() {
        assert_eq!(
            file_url("https://m.example/pub", "t", true, &c(&["a.txt"])),
            "https://m.example/pub/t/a.txt"
        );
    }

    #[test]
    fn components_are_percent_encoded() {
        // Cyrillic, a space, and characters that would otherwise change what is being requested.
        let url = file_url(
            "https://m.example/pub/",
            "Научное наследие",
            true,
            &c(&["31 - Химия", "a?b#c.djvu"]),
        );
        assert!(!url.contains(' '), "{url}");
        assert!(!url.contains('?'), "{url}");
        assert!(!url.contains('#'), "{url}");
        assert!(url.starts_with("https://m.example/pub/%D0%9D"), "{url}");
        assert!(url.ends_with("/a%3Fb%23c.djvu"), "{url}");
    }

    fn fi(offset: u64, len: u64) -> crate::file_info::FileInfo {
        crate::file_info::FileInfo {
            relative_filename: std::path::PathBuf::from("f"),
            offset_in_torrent: offset,
            piece_range: 0..1,
            attrs: Default::default(),
            len,
        }
    }

    #[test]
    fn piece_wholly_inside_one_file() {
        let files = vec![fi(0, 1000)];
        assert_eq!(
            piece_ranges(&files, 100, 50),
            vec![FileRange {
                file_index: 0,
                offset: 100,
                len: 50
            }]
        );
    }

    #[test]
    fn piece_spanning_a_file_boundary() {
        // Two 100-byte files; a 40-byte piece straddling the join at 100.
        let files = vec![fi(0, 100), fi(100, 100)];
        assert_eq!(
            piece_ranges(&files, 80, 40),
            vec![
                FileRange {
                    file_index: 0,
                    offset: 80,
                    len: 20
                },
                FileRange {
                    file_index: 1,
                    offset: 0,
                    len: 20
                }
            ]
        );
    }

    #[test]
    fn piece_spanning_several_small_files() {
        // A piece can swallow whole files - routine in the archive dumps this exists for.
        let files = vec![fi(0, 10), fi(10, 10), fi(20, 10), fi(30, 10)];
        let r = piece_ranges(&files, 5, 30);
        assert_eq!(r.len(), 4);
        assert_eq!(
            r[0],
            FileRange {
                file_index: 0,
                offset: 5,
                len: 5
            }
        );
        assert_eq!(
            r[1],
            FileRange {
                file_index: 1,
                offset: 0,
                len: 10
            }
        );
        assert_eq!(
            r[3],
            FileRange {
                file_index: 3,
                offset: 0,
                len: 5
            }
        );
        assert_eq!(r.iter().map(|x| x.len).sum::<u64>(), 30);
    }

    #[test]
    fn last_piece_is_short() {
        let files = vec![fi(0, 150)];
        // The final piece of a torrent runs past the end of the data; clamp to the file.
        assert_eq!(
            piece_ranges(&files, 100, 100),
            vec![FileRange {
                file_index: 0,
                offset: 100,
                len: 50
            }]
        );
    }

    #[test]
    fn zero_length_files_are_skipped() {
        let files = vec![fi(0, 10), fi(10, 0), fi(10, 10)];
        let r = piece_ranges(&files, 0, 20);
        assert_eq!(r.len(), 2);
        assert!(r.iter().all(|x| x.len > 0));
        assert_eq!(r[1].file_index, 2);
    }

    #[test]
    fn absolute_offset_is_piece_times_length() {
        let lengths = librqbit_core::lengths::Lengths::new(1000, 100).unwrap();
        let p = lengths.validate_piece_index(3).unwrap();
        assert_eq!(piece_absolute_offset(p, 100), 300);
    }
}
