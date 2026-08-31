use std::{
    fs::OpenOptions,
    io::IoSlice,
    path::{Path, PathBuf},
};

use anyhow::Context;
use tracing::warn;

use crate::{
    storage::{StorageFactoryExt, filesystem::opened_file::OurFileExt},
    torrent_state::{ManagedTorrentShared, TorrentMetadata},
};

use crate::storage::{FileStat, StorageFactory, TorrentStorage};
use librqbit_core::torrent_metainfo::MAX_PATH_COMPONENT_BYTES;

use super::opened_file::OpenedFile;

#[derive(Default, Clone, Copy)]
pub struct FilesystemStorageFactory {}

impl StorageFactory for FilesystemStorageFactory {
    type Storage = FilesystemStorage;

    fn create(
        &self,
        shared: &ManagedTorrentShared,
        _metadata: &TorrentMetadata,
    ) -> anyhow::Result<FilesystemStorage> {
        Ok(FilesystemStorage {
            output_folder: shared.options.output_folder.clone(),
            opened_files: Default::default(),
        })
    }

    fn clone_box(&self) -> crate::storage::BoxStorageFactory {
        self.boxed()
    }
}

pub struct FilesystemStorage {
    pub(super) output_folder: PathBuf,
    pub(super) opened_files: Vec<OpenedFile>,
}

impl FilesystemStorage {
    pub(super) fn take_fs(&self) -> anyhow::Result<Self> {
        Ok(Self {
            opened_files: self
                .opened_files
                .iter()
                .map(|f| f.take_clone())
                .collect::<anyhow::Result<Vec<_>>>()?,
            output_folder: self.output_folder.clone(),
        })
    }
}

/// Longest full path we will attempt. PATH_MAX is 4096 on Linux but 1024 on macOS; staying under
/// the smaller one keeps a torrent that initialises on one machine working on another.
const MAX_FULL_PATH_BYTES: usize = 1024;

/// How many individual problems to name before summarising the rest. A torrent with thousands of
/// files can fail thousands of times for one reason; the list is to identify the cause, not to
/// enumerate every casualty.
const MAX_REPORTED_ERRORS: usize = 10;

fn summarize(errors: &[String], what: &str) -> String {
    let mut out = format!("{what} {} file(s)", errors.len());
    for e in errors.iter().take(MAX_REPORTED_ERRORS) {
        out.push_str("\n  ");
        out.push_str(e);
    }
    if errors.len() > MAX_REPORTED_ERRORS {
        out.push_str(&format!(
            "\n  ... and {} more",
            errors.len() - MAX_REPORTED_ERRORS
        ));
    }
    out
}

/// Validate every path before creating anything, and report all the problems at once.
///
/// The point is that a torrent which cannot be laid out on this filesystem should say so before
/// it has written a single byte, and should say so about all of its files rather than the first
/// one encountered.
fn preflight(output_folder: &Path, metadata: &TorrentMetadata) -> anyhow::Result<()> {
    preflight_paths(
        output_folder,
        metadata
            .file_infos
            .iter()
            .filter(|fi| !fi.attrs.padding)
            .map(|fi| fi.relative_filename.as_path()),
    )
}

fn preflight_paths<'a>(
    output_folder: &Path,
    paths: impl Iterator<Item = &'a Path>,
) -> anyhow::Result<()> {
    let mut errors = Vec::<String>::new();

    for rel in paths {
        if rel.as_os_str().is_empty() {
            errors.push("<empty path>: empty filename".to_string());
            continue;
        }

        for component in rel.components() {
            match component {
                std::path::Component::Normal(c) => {
                    let len = c.as_encoded_bytes().len();
                    if len > MAX_PATH_COMPONENT_BYTES {
                        errors.push(format!(
                            "{}: path component is {len} bytes, filesystem limit is {MAX_PATH_COMPONENT_BYTES}",
                            rel.display()
                        ));
                    }
                }
                // Anything that is not a plain name - "..", a root, a drive prefix - would
                // escape the output folder. relative_filename is built from untrusted torrent
                // metadata, so refuse rather than normalise.
                other => errors.push(format!(
                    "{}: refusing path component {other:?} - it would escape the output folder",
                    rel.display()
                )),
            }
        }

        let full_len = output_folder.as_os_str().as_encoded_bytes().len()
            + 1
            + rel.as_os_str().as_encoded_bytes().len();
        if full_len > MAX_FULL_PATH_BYTES {
            errors.push(format!(
                "{}: full path is {full_len} bytes, limit is {MAX_FULL_PATH_BYTES}",
                rel.display()
            ));
        }
    }

    if !errors.is_empty() {
        anyhow::bail!("{}", summarize(&errors, "cannot lay out"));
    }
    Ok(())
}

/// Open one file, reporting whether it had to be created. Split out of `init` so the caller can
/// track what to undo.
fn open_file(full_path: &Path, allow_overwrite: bool) -> anyhow::Result<(std::fs::File, bool)> {
    let parent = full_path.parent().context("bug: no parent")?;
    std::fs::create_dir_all(parent)
        .with_context(|| format!("error creating directory {parent:?}"))?;

    // Checked before opening, so that rollback only ever removes files this call brought into
    // existence and never pre-existing data.
    let existed = full_path.exists();

    let f = if allow_overwrite {
        OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(full_path)
            .with_context(|| format!("error opening {full_path:?} in read/write mode"))?
    } else {
        // create_new does not seem to work with read(true), so calling this twice.
        OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(full_path)
            .with_context(|| {
                format!(
                    "error creating a new file (because allow_overwrite = false) {:?}",
                    &full_path
                )
            })?;
        OpenOptions::new().read(true).write(true).open(full_path)?
    };
    Ok((f, !existed))
}

/// Remove the files this init created, then any directories it left empty. Returns how many
/// files were removed.
///
/// Only touches paths under `output_folder`, only files recorded as created by this call, and
/// only directories that are empty afterwards - so it cannot eat a pre-existing library that the
/// torrent happened to overlap.
fn rollback(output_folder: &Path, created: &[PathBuf]) -> usize {
    let mut removed = 0;
    for path in created.iter().rev() {
        match std::fs::remove_file(path) {
            Ok(()) => removed += 1,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => warn!(?path, "error removing during rollback: {e:#}"),
        }
    }

    // Deepest first, so a directory becomes empty before we try to remove it.
    let mut dirs = created
        .iter()
        .flat_map(|f| f.ancestors().skip(1))
        .filter(|d| d.starts_with(output_folder) && *d != output_folder)
        .map(|d| d.to_owned())
        .collect::<Vec<_>>();
    dirs.sort_unstable_by_key(|d| std::cmp::Reverse(d.components().count()));
    dirs.dedup();
    for dir in dirs {
        // Fails when non-empty, which is exactly the wanted behaviour.
        let _ = std::fs::remove_dir(&dir);
    }

    removed
}

impl TorrentStorage for FilesystemStorage {
    fn pread_exact(&self, file_id: usize, offset: u64, buf: &mut [u8]) -> anyhow::Result<()> {
        self.opened_files
            .get(file_id)
            .context("no such file")?
            .lock_read()?
            .pread_exact(offset, buf)
    }

    fn pwrite_all(&self, file_id: usize, offset: u64, buf: &[u8]) -> anyhow::Result<()> {
        let of = self.opened_files.get(file_id).context("no such file")?;
        #[cfg(windows)]
        return of.try_mark_sparse()?.pwrite_all(offset, buf);
        #[cfg(not(windows))]
        return of.lock_read()?.pwrite_all(offset, buf);
    }

    fn pwrite_all_vectored(
        &self,
        file_id: usize,
        offset: u64,
        bufs: [IoSlice<'_>; 2],
    ) -> anyhow::Result<usize> {
        let of = self.opened_files.get(file_id).context("no such file")?;
        #[cfg(windows)]
        return of.try_mark_sparse()?.pwrite_all_vectored(offset, bufs);
        #[cfg(not(windows))]
        return of.lock_read()?.pwrite_all_vectored(offset, bufs);
    }

    fn remove_file(&self, _file_id: usize, filename: &Path) -> anyhow::Result<()> {
        Ok(std::fs::remove_file(self.output_folder.join(filename))?)
    }

    fn ensure_file_length(&self, file_id: usize, len: u64) -> anyhow::Result<()> {
        let f = &self.opened_files.get(file_id).context("no such file")?;
        #[cfg(windows)]
        f.try_mark_sparse()?;
        let file = f.lock_read()?;
        // Skip set_len when the file is already the right size. It's a no-op for
        // data in that case, but on some filesystems (notably ZFS) it still bumps
        // mtime - which is needless startup I/O for every file, and defeats the
        // fastresume trust check by making data files look newer than the
        // persisted bitfield on every restart.
        if file.metadata()?.len() == len {
            return Ok(());
        }
        Ok(file.set_len(len)?)
    }

    fn take(&self) -> anyhow::Result<Box<dyn TorrentStorage>> {
        Ok(Box::new(Self {
            opened_files: self
                .opened_files
                .iter()
                .map(|f| f.take_clone())
                .collect::<anyhow::Result<Vec<_>>>()?,
            output_folder: self.output_folder.clone(),
        }))
    }

    fn remove_directory_if_empty(&self, path: &Path) -> anyhow::Result<()> {
        let path = self.output_folder.join(path);
        if !path.is_dir() {
            anyhow::bail!("cannot remove dir: {path:?} is not a directory")
        }
        if std::fs::read_dir(&path)?.count() == 0 {
            std::fs::remove_dir(&path).with_context(|| format!("error removing {path:?}"))
        } else {
            warn!("did not remove {path:?} as it was not empty");
            Ok(())
        }
    }

    fn init(
        &mut self,
        shared: &ManagedTorrentShared,
        metadata: &TorrentMetadata,
    ) -> anyhow::Result<()> {
        // Everything that can be known without touching the disk, reported in one go.
        preflight(&self.output_folder, metadata)?;

        // Files this call brought into existence, so a failure can undo itself. Without this a
        // partial init leaves zero-length stubs behind, and the next attempt fails on "File
        // exists" instead of on whatever actually went wrong - the first error gets masked by
        // the wreckage of the attempt that hit it.
        let mut created = Vec::<PathBuf>::new();
        let mut files = Vec::<OpenedFile>::new();
        let mut errors = Vec::<String>::new();

        for file_details in metadata.file_infos.iter() {
            let mut full_path = self.output_folder.clone();
            let relative_path = &file_details.relative_filename;
            full_path.push(relative_path);

            if file_details.attrs.padding {
                files.push(OpenedFile::new_dummy());
                continue;
            };

            match open_file(&full_path, shared.options.allow_overwrite) {
                Ok((f, was_created)) => {
                    if was_created {
                        created.push(full_path.clone());
                    }
                    files.push(OpenedFile::new(full_path.clone(), f));
                }
                Err(e) => {
                    // Keep going rather than bailing on the first one: if a torrent is
                    // unopenable it is usually unopenable in the same way many times over, and
                    // one error per attempt turns diagnosis into a guessing game.
                    errors.push(format!("{}: {e:#}", full_path.display()));
                }
            }
        }

        if !errors.is_empty() {
            let removed = rollback(&self.output_folder, &created);
            warn!(
                files = created.len(),
                removed, "rolled back partially initialised torrent"
            );
            anyhow::bail!("{}", summarize(&errors, "could not open"));
        }

        self.opened_files = files;
        Ok(())
    }

    fn stat(&self, file_id: usize) -> anyhow::Result<FileStat> {
        let of = self.opened_files.get(file_id).context("no such file")?;
        let m = of
            .lock_read()?
            .metadata()
            .context("error reading file metadata")?;
        Ok(FileStat {
            len: m.len(),
            modified: m.modified().ok(),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::{MAX_PATH_COMPONENT_BYTES, preflight_paths, rollback};

    #[test]
    fn preflight_accepts_ordinary_paths() {
        let paths = [
            PathBuf::from("a.txt"),
            PathBuf::from("dir/sub/Язык и сознание.djvu"),
        ];
        preflight_paths(Path::new("/downloads"), paths.iter().map(|p| p.as_path())).unwrap();
    }

    #[test]
    fn preflight_rejects_traversal() {
        let p = PathBuf::from("../../etc/passwd");
        let e = preflight_paths(Path::new("/downloads"), std::iter::once(p.as_path()))
            .unwrap_err()
            .to_string();
        assert!(e.contains("escape the output folder"), "{e}");
    }

    #[test]
    fn preflight_reports_every_offender_then_summarises() {
        // 25 unopenable paths - the error should name a few and count the rest, not print 25.
        let long = "я".repeat(MAX_PATH_COMPONENT_BYTES);
        let paths: Vec<PathBuf> = (0..25)
            .map(|i| PathBuf::from(format!("{long}{i}")))
            .collect();
        let e = preflight_paths(Path::new("/downloads"), paths.iter().map(|p| p.as_path()))
            .unwrap_err()
            .to_string();
        assert!(e.starts_with("cannot lay out 25 file(s)"), "{e}");
        assert!(e.contains("... and 15 more"), "{e}");
        assert_eq!(e.matches("filesystem limit is").count(), 10, "{e}");
    }

    #[test]
    fn rollback_removes_only_what_was_created() {
        let tmp = tempfile::tempdir().unwrap();
        let out = tmp.path();

        // Something that was already there and must survive.
        let preexisting = out.join("keep").join("library.djvu");
        std::fs::create_dir_all(preexisting.parent().unwrap()).unwrap();
        std::fs::write(&preexisting, b"precious").unwrap();

        // Something this "init" created.
        let created = out.join("keep").join("new.djvu");
        let created_deep = out.join("a").join("b").join("c.djvu");
        for f in [&created, &created_deep] {
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, b"").unwrap();
        }

        let removed = rollback(out, &[created.clone(), created_deep.clone()]);

        assert_eq!(removed, 2);
        assert!(!created.exists());
        assert!(!created_deep.exists());
        // Emptied directories are gone...
        assert!(!out.join("a").join("b").exists());
        assert!(!out.join("a").exists());
        // ...but a directory that still holds data, and the data itself, are untouched.
        assert!(preexisting.exists());
        assert_eq!(std::fs::read(&preexisting).unwrap(), b"precious");
        assert!(out.exists());
    }

    #[test]
    fn rollback_never_removes_the_output_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let out = tmp.path();
        let created = out.join("only.djvu");
        std::fs::write(&created, b"").unwrap();

        assert_eq!(rollback(out, &[created]), 1);
        assert!(out.exists(), "output folder must survive an empty rollback");
    }
}
