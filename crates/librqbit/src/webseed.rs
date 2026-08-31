//! BEP 19 web seeds ("GetRight" style `url-list`).
//!
//! A web seed is an HTTP mirror of the torrent's content that can be fetched with range requests
//! instead of from the swarm. It matters most for exactly the torrents the swarm has forgotten:
//! decade-old archive dumps with one dying seed, where the data is still sitting on somebody's
//! HTTP server.
//!
//! This module holds the parts that are pure functions of the metadata - which URL a given file
//! lives at, and which byte ranges of which files a given piece is made of. The fetcher that
//! drives them is a separate change; these are the pieces worth getting right on their own, since
//! a wrong URL or a wrong range is silent corruption rather than a visible failure.
#![allow(dead_code)] // Until the fetcher lands.

use librqbit_core::lengths::ValidPieceIndex;

use crate::type_aliases::FileInfos;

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
