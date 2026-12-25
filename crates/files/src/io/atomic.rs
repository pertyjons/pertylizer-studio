//! Crash-safe file replacement.
//!
//! Every user document (project, bundle, patch, template, settings) is written
//! through here instead of straight to its destination. A plain
//! `fs::write`/`File::create` truncates the target *before* the new bytes
//! exist, so a serialization error, a full disk, or a crash midway leaves the
//! user with a half-written file and no copy of their last good save.
//!
//! The sequence here is the standard write-temp-then-replace dance:
//!
//! 1. Create a uniquely named temporary file **in the destination's own
//!    directory** — `rename` is only atomic within one filesystem, so a temp in
//!    `/tmp` would degrade to a copy and reintroduce the torn-write window.
//! 2. Write the full contents into it.
//! 3. `sync_all` so the bytes reach the disk before anything points at them.
//! 4. Match the destination's existing permissions (`inherit_permissions`; a
//!    plain code span because the function is private and so absent from these
//!    docs — a link would resolve to nothing a reader can follow).
//! 5. Replace the destination with a single `rename`.
//!
//! Until step 5 the destination is untouched, so *any* failure before it leaves
//! the previous file exactly as it was — there is nothing to roll back. The
//! temporary file is explicitly closed and removed on failure. A removal failure
//! reports both the original error and the temporary path requiring cleanup.
//!
//! # Replacing an open file is a platform difference
//!
//! Step 5 is a rename over the destination, and the platforms disagree about
//! whether that is allowed while some other handle still has the destination
//! open. Unix does not care — the rename succeeds and the open handle keeps
//! pointing at the now-unlinked inode. Windows denies it with `Access is
//! denied. (os error 5)`.
//!
//! For the application this is the right behaviour on both: the save fails
//! loudly and the previous file survives, which is the whole contract above.
//!
//! For **tests** it is a trap, because it only fails on one platform. A test
//! that saves onto a [`NamedTempFile`]'s path is holding the destination open,
//! so it passes locally on Linux or macOS and fails only in Windows CI. Save
//! into a path inside a [`tempfile::tempdir`] instead — the directory is
//! cleaned up just the same and nothing holds the file.

use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};

use tempfile::NamedTempFile;
mod durable;
pub use durable::{
    DirectorySyncError, DurableWriteOutcome, write_durable_with, write_new_durable_with,
};
pub(crate) use durable::{write_new_with_directory_sync, write_with_directory_sync};

#[cfg(test)]
pub(crate) mod crash_probe {
    use std::{cell::RefCell, path::Path};
    thread_local! {
        static SELECTED: RefCell<Option<String>> = const { RefCell::new(None) };
    }
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    pub(crate) fn arm(point: String) {
        SELECTED.with_borrow_mut(|selected| *selected = Some(point));
    }
    pub(super) fn observe(path: &Path, step: &str) {
        SELECTED.with_borrow(|selected| {
            let Some(point) = selected else { return };
            let kind = if path.file_name().is_some_and(|name| name == "head.json") {
                "head"
            } else {
                "archive"
            };
            if point
                .strip_prefix(kind)
                .and_then(|suffix| suffix.strip_prefix('/'))
                == Some(step)
            {
                std::process::exit(75);
            }
        });
    }
}
/// Prefix for the temporary file created next to the destination. Visible in a
/// directory listing if the process dies or explicitly reported cleanup fails.
const TEMP_PREFIX: &str = ".pertylizer-save-";

/// A failure in the write-temp-then-replace sequence.
///
/// Every variant means **the destination was left untouched** — the replacement
/// is the last step and only [`Self::Replace`] can fail with the destination
/// mid-flight, which `rename` itself performs atomically.
#[derive(Debug, thiserror::Error)]
pub enum AtomicWriteError {
    /// The parent directory could not be opened before a durable replacement.
    #[error("Cannot open save directory {dir}: {source}")]
    OpenDirectory {
        dir: PathBuf,
        source: std::io::Error,
    },
    /// The durable writer could not inspect its regular-file destination.
    #[error("Cannot admit save destination {path}: {source}")]
    Destination {
        path: PathBuf,
        source: std::io::Error,
    },
    /// Required permissions could not be applied before syncing the temporary.
    #[error("Cannot apply save permissions for {path}: {source}")]
    Permissions {
        path: PathBuf,
        source: std::io::Error,
    },
    /// The original operation failed and its owned temporary could not be removed.
    #[error("{prior}; cannot remove temporary file {temporary} for {path}: {source}")]
    Cleanup {
        /// The destination, which was not replaced.
        path: PathBuf,
        /// The temporary path whose removal failed; it may still exist.
        temporary: PathBuf,
        /// The original payload, destination, permission, flush, sync or
        /// replacement diagnostic. Cleanup retains its text, not its error type.
        prior: String,
        /// The removal error.
        source: std::io::Error,
    },
    /// The destination path has no parent directory to place the temp file in.
    #[error("Cannot resolve parent directory of {path}")]
    NoParent {
        /// The destination that was being written.
        path: PathBuf,
    },
    /// Creating the temporary file beside the destination failed.
    #[error("Cannot create temporary file in {dir}: {source}")]
    CreateTemp {
        /// The directory the temp file was to be created in.
        dir: PathBuf,
        /// The underlying I/O error.
        source: std::io::Error,
    },
    /// Flushing the buffered contents to the temporary file failed.
    #[error("Cannot flush temporary file for {path}: {source}")]
    Flush {
        /// The destination that was being written.
        path: PathBuf,
        /// The underlying I/O error.
        source: std::io::Error,
    },
    /// `sync_all` on the temporary file failed — the bytes are not durable.
    #[error("Cannot sync temporary file for {path}: {source}")]
    Sync {
        /// The destination that was being written.
        path: PathBuf,
        /// The underlying I/O error.
        source: std::io::Error,
    },
    /// Replacing the destination with the temporary file failed.
    #[error("Cannot replace {path}: {source}")]
    Replace {
        /// The destination that was being written.
        path: PathBuf,
        /// The underlying I/O error.
        source: std::io::Error,
    },
}

/// Write `contents` to `path`, replacing any existing file atomically.
///
/// The destination keeps its previous contents if anything fails.
///
/// # Errors
///
/// Returns [`AtomicWriteError`] if the temporary file cannot be created,
/// written, synced, or moved into place.
pub fn write(path: &Path, contents: &[u8]) -> Result<(), AtomicWriteError> {
    write_with::<_, AtomicWriteError>(path, |file| {
        file.write_all(contents)
            .map_err(|source| AtomicWriteError::Flush {
                path: path.to_path_buf(),
                source,
            })
    })
}

/// Build the contents of `path` by writing into a temporary file, then replace
/// the destination atomically.
///
/// Use this instead of [`write()`] when the payload is streamed rather than held
/// in one buffer — the project bundle writer hands the handle to a ZIP
/// writer. The destination keeps its previous contents if `write_contents`
/// fails. Its error is returned unchanged when temporary cleanup succeeds;
/// otherwise a combined diagnostic also names the failed cleanup path.
///
/// # Errors
///
/// Returns the error from `write_contents`, or an [`AtomicWriteError`]
/// converted into `E` if the temporary file cannot be created, synced, or moved
/// into place.
pub fn write_with<T, E>(
    path: &Path,
    write_contents: impl FnOnce(&mut File) -> Result<T, E>,
) -> Result<T, E>
where
    E: From<AtomicWriteError> + std::fmt::Display,
{
    write_with_cleanup(path, write_contents, NamedTempFile::close)
}

fn write_with_cleanup<T, E>(
    path: &Path,
    write_contents: impl FnOnce(&mut File) -> Result<T, E>,
    cleanup: impl FnOnce(NamedTempFile) -> std::io::Result<()>,
) -> Result<T, E>
where
    E: From<AtomicWriteError> + std::fmt::Display,
{
    write_with_permissions(path, write_contents, cleanup, PublicationMode::BestEffort)
}

enum PublicationMode {
    BestEffort,
    Required,
    NewPrivateFile,
}

fn write_with_permissions<T, E>(
    path: &Path,
    write_contents: impl FnOnce(&mut File) -> Result<T, E>,
    cleanup: impl FnOnce(NamedTempFile) -> std::io::Result<()>,
    mode: PublicationMode,
) -> Result<T, E>
where
    E: From<AtomicWriteError> + std::fmt::Display,
{
    let dir = path.parent().ok_or_else(|| AtomicWriteError::NoParent {
        path: path.to_path_buf(),
    })?;
    // An empty parent means a bare filename like `song.ptz` — that is the
    // current directory, not "no directory".
    let dir = if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    };

    #[cfg(test)]
    crash_probe::observe(path, "before-temp");
    let mut temp = NamedTempFile::with_prefix_in(TEMP_PREFIX, dir).map_err(|source| {
        AtomicWriteError::CreateTemp {
            dir: dir.to_path_buf(),
            source,
        }
    })?;

    #[cfg(test)]
    crash_probe::observe(path, "before-payload");
    let value = match write_contents(temp.as_file_mut()) {
        Ok(value) => value,
        Err(error) => return Err(cleanup_error(path, temp, error, cleanup)),
    };

    #[cfg(test)]
    crash_probe::observe(path, "after-payload");
    if let Err(source) = temp.flush() {
        let error = AtomicWriteError::Flush {
            path: path.to_path_buf(),
            source,
        };
        return Err(cleanup_error(path, temp, E::from(error), cleanup));
    }
    if matches!(mode, PublicationMode::Required)
        && let Err(error) = durable::prepare_permissions(&temp, path)
    {
        return Err(cleanup_error(path, temp, E::from(error), cleanup));
    }
    #[cfg(test)]
    crash_probe::observe(path, "before-file-sync");
    if let Err(source) = temp.as_file().sync_all() {
        let error = AtomicWriteError::Sync {
            path: path.to_path_buf(),
            source,
        };
        return Err(cleanup_error(path, temp, E::from(error), cleanup));
    }

    #[cfg(test)]
    crash_probe::observe(path, "after-file-sync");
    if matches!(mode, PublicationMode::BestEffort) {
        inherit_permissions(&temp, path);
    }

    #[cfg(test)]
    crash_probe::observe(path, "before-replace");
    let published = match mode {
        PublicationMode::NewPrivateFile => temp.persist_noclobber(path),
        PublicationMode::BestEffort | PublicationMode::Required => temp.persist(path),
    };
    if let Err(error) = published {
        let primary = AtomicWriteError::Replace {
            path: path.to_path_buf(),
            source: error.error,
        };
        return Err(cleanup_error(path, error.file, E::from(primary), cleanup));
    }

    Ok(value)
}

fn cleanup_error<E>(
    path: &Path,
    temp: NamedTempFile,
    primary: E,
    cleanup: impl FnOnce(NamedTempFile) -> std::io::Result<()>,
) -> E
where
    E: From<AtomicWriteError> + std::fmt::Display,
{
    let temporary = temp.path().to_path_buf();
    match cleanup(temp) {
        Ok(()) => primary,
        Err(source) => AtomicWriteError::Cleanup {
            path: path.to_path_buf(),
            temporary,
            prior: primary.to_string(),
            source,
        }
        .into(),
    }
}

/// Give the temporary file the permissions the destination already has, so
/// overwriting a project does not silently change who can read it.
///
/// `NamedTempFile` creates at `0600`. Persisting that over a `0644` project
/// would strip group/other read access on every save. When the destination does
/// not exist yet (a first save), `0644` is applied so a new project matches what
/// `fs::write` would have produced under a typical `022` umask.
///
/// Best-effort: a failure here does not abort the save. The bytes are correct
/// and durable, and the file's mode is not worth losing the user's work over.
#[cfg(unix)]
fn inherit_permissions(temp: &NamedTempFile, destination: &Path) {
    use std::os::unix::fs::PermissionsExt;

    let mode =
        std::fs::metadata(destination).map_or(0o644, |meta| meta.permissions().mode() & 0o777);
    if let Err(e) = temp
        .as_file()
        .set_permissions(std::fs::Permissions::from_mode(mode))
    {
        tracing::warn!(
            target: "pertylizer::io",
            path = %destination.display(),
            error = %e,
            "could not apply permissions to save temp file",
        );
    }
}

/// Windows has no mode bits to inherit; `persist` keeps the destination's ACL.
#[cfg(not(unix))]
fn inherit_permissions(_temp: &NamedTempFile, _destination: &Path) {}

#[cfg(test)]
mod tests;
