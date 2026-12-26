//! Images, sounds and projects in a private directory that ends with the session.
use super::{Code, Lease, Refusal, owner::Owner, request::Capture};
use crate::document::Error;
use pert_ui::{CaptureRequest, CaptureTarget, InspectionQuery, Pending, Runtime};
use std::{
    fs::{File, OpenOptions, TryLockError},
    io::{Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, PoisonError,
        mpsc::{SendError, sync_channel},
    },
    time::{Duration, Instant},
};

const PREFIX: &str = "pertylizer-studio-ui-";
/// The most files one process may write.
const IMAGES: u32 = 16;
/// The largest file.
const FILE: usize = 8 * 1024 * 1024;
/// The largest image in pixels, enough for a 4K window at its native scale.
const PIXELS: u64 = 16_000_000;
/// Names the file that marks a directory as this module's own.
const MARK: &str = "session.lock";
/// The folder of the projects a session opens and saves.
const PROJECTS: &str = "projects";
/// How long a capture may take, from the request to its reply.
pub(super) const TIME: Duration = Duration::from_secs(5);

type Drawing = Pending<Result<pert_ui::Capture, pert_ui::CaptureError>>;

/// A requested image and the document it was requested for.
pub(super) struct Shot {
    pub drawing: Drawing,
    pub revision: String,
}

pub(super) fn request(
    owner: &Owner,
    ui: &Runtime,
    request: &Capture,
    end: Instant,
) -> Result<Shot, Refusal> {
    owner.connected()?;
    // The client already has its refusal, so do not draw for nobody.
    if Instant::now() >= end {
        return Err(Refusal::new(Code::CaptureFailed, "The window was busy"));
    }
    let (window, target) = match &request.target {
        Some(handle) => {
            let (component, _) = owner.issued.resolve(ui, handle)?;
            (component.window, CaptureTarget::Component(component.id))
        }
        None => {
            let window = ui.primary_window();
            (window.id(), CaptureTarget::window(&window))
        }
    };
    // The host renders the whole window even for a small target.
    let frame = ui
        .query(&InspectionQuery::new().windows())
        .windows
        .into_iter()
        .flatten()
        .find(|w| w.id == window)
        .map(|w| w.viewport.frame_extent())
        .ok_or_else(|| Refusal::new(Code::StaleTarget, "The window closed"))?;
    check_pixels(frame.width(), frame.height())?;
    Ok(Shot {
        drawing: ui.request_capture(CaptureRequest::new(target).include_overlay(true)),
        revision: owner.app.revision()?,
    })
}

fn check_pixels(width: u32, height: u32) -> Result<(), Refusal> {
    if u64::from(width) * u64::from(height) > PIXELS {
        return Err(Refusal::new(
            Code::CaptureLimit,
            format!("{width}×{height} exceeds {PIXELS} pixels. Make the window smaller"),
        ));
    }
    Ok(())
}

pub(super) fn check_bytes(what: &str, bytes: usize) -> Result<(), Refusal> {
    if bytes > FILE {
        return Err(Refusal::new(
            Code::CaptureLimit,
            format!("The {what} needs {bytes} bytes. The limit is {FILE}"),
        ));
    }
    Ok(())
}

/// The kinds of file this module writes.
const KINDS: [&str; 2] = [IMAGE, SOUND];
const IMAGE: &str = "png";
const SOUND: &str = "wav";

/// A file within the limits.
pub(super) struct Encoded {
    bytes: Vec<u8>,
    kind: &'static str,
}

impl Encoded {
    pub(super) fn new(image: &pert_ui::host::FrameImage) -> Result<Self, Refusal> {
        check_pixels(image.width(), image.height())?;
        let png = image.encode_png();
        check_bytes("image", png.len())?;
        Ok(Self {
            bytes: png,
            kind: IMAGE,
        })
    }

    pub(super) fn sound(wav: Vec<u8>) -> Result<Self, Refusal> {
        check_bytes("sound", wav.len())?;
        Ok(Self {
            bytes: wav,
            kind: SOUND,
        })
    }
}

/// The session's directory of images and sounds. Clones share one count.
#[derive(Clone)]
pub(crate) struct Images(Arc<Directory>);

struct Directory {
    path: PathBuf,
    /// Held while the process lives, which tells a later start to keep it.
    lock: File,
    written: Mutex<u32>,
}

impl Images {
    pub(crate) fn create() -> Result<Self, Error> {
        Self::create_in(&std::env::temp_dir())
    }

    /// Whether a later start would remove what is at `path` as its own.
    pub(crate) fn sweeps(path: &Path) -> bool {
        path.ancestors().skip(1).any(|folder| own(folder).is_some())
    }

    fn create_in(parent: &Path) -> Result<Self, Error> {
        // Replies and the project folder need a path that does not depend on where Studio runs.
        let parent = &std::path::absolute(parent)?;
        // A reply is JSON and can only name a path that is text.
        parent
            .to_str()
            .ok_or("The temporary directory's path is not valid UTF-8")?;
        let directory = tempfile::Builder::new()
            .prefix(PREFIX)
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir_in(parent)?;
        // Locked before it gets its name, so another start never sees it free.
        let starting = directory.path().join("starting");
        let mut lock = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&starting)?;
        lock.try_lock()?;
        lock.write_all(signature(directory.path())?.as_bytes())?;
        std::fs::rename(starting, directory.path().join(MARK))?;
        let path = directory.keep();
        let owner = std::fs::symlink_metadata(&path)?.uid();
        if let Err(error) = sweep(parent, owner) {
            eprintln!("Studio UI MCP: could not remove old images. {error}");
        }
        Ok(Self(Arc::new(Directory {
            path,
            lock,
            written: Mutex::new(0),
        })))
    }

    /// Makes the folder for the copy of a project. The copy ends with the session.
    pub(crate) fn projects(&self) -> Result<PathBuf, Error> {
        let folder = self.0.path.join(PROJECTS);
        std::fs::DirBuilder::new().mode(0o700).create(&folder)?;
        Ok(folder)
    }

    /// Refuses before the work when no file may be written.
    pub(super) fn check(&self) -> Result<(), Refusal> {
        self.count(|written| *written).map(drop)
    }

    fn count<T>(&self, next: impl FnOnce(&mut u32) -> T) -> Result<T, Refusal> {
        let mut written = self
            .0
            .written
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if *written >= IMAGES {
            return Err(Refusal::new(
                Code::CaptureLimit,
                format!("The session has written its {IMAGES} files"),
            ));
        }
        Ok(next(&mut written))
    }

    pub(super) fn write(&self, file: &Encoded) -> Result<PathBuf, Refusal> {
        // A failed write uses its number too, and never another file's name.
        let number = self.count(|written| {
            *written += 1;
            *written
        })?;
        let path = self.0.path.join(format!("{number:02}.{}", file.kind));
        let write = || {
            self.owned()?;
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&path)?
                .write_all(&file.bytes)
        };
        write().map_err(|error| Refusal::new(Code::CaptureFailed, error.to_string()))?;
        Ok(path)
    }

    pub(super) fn save(
        &self,
        image: pert_ui::host::FrameImage,
        end: Instant,
        lease: Lease,
    ) -> Result<PathBuf, Refusal> {
        self.store(move || Encoded::new(&image), end, lease)
    }

    /// Encodes and writes on a thread of its own, so that a slow file system
    /// cannot hold the session past `end`.
    pub(super) fn store(
        &self,
        encode: impl FnOnce() -> Result<Encoded, Refusal> + Send + 'static,
        end: Instant,
        lease: Lease,
    ) -> Result<PathBuf, Refusal> {
        let late = || Refusal::new(Code::CaptureFailed, "The file was not ready in time");
        // Without room in the channel a send succeeds only if it is received.
        let (done, saved) = sync_channel(0);
        let images = self.clone();
        std::thread::Builder::new()
            .name("studio-ui-image".into())
            .spawn(move || {
                let written = encode().and_then(|file| {
                    if Instant::now() >= end || !lease.held() {
                        return Err(late());
                    }
                    images.write(&file)
                });
                if let Err(SendError(Ok(path))) = done.send(written) {
                    images.discard(&path);
                }
            })
            .map_err(|error| Refusal::new(Code::CaptureFailed, error.to_string()))?;
        saved
            .recv_timeout(end.saturating_duration_since(Instant::now()))
            .map_err(|_| late())?
    }

    /// Removes a file that no reply names. Its number stays used.
    pub(super) fn discard(&self, file: &Path) {
        if let Err(error) = self.owned().and_then(|()| std::fs::remove_file(file)) {
            eprintln!("Studio UI MCP: could not remove a file. {error}");
        }
    }

    pub(crate) fn remove(&self) -> Result<(), Error> {
        self.owned()?;
        clear(&self.0.path)
    }

    /// Fails if the directory is no longer the one this session made.
    fn owned(&self) -> std::io::Result<()> {
        let replaced = || std::io::Error::other("The session's directory was replaced");
        let found = own(&self.0.path).ok_or_else(replaced)?.metadata()?;
        // The directory of another session has a mark too.
        let held = self.0.lock.metadata()?;
        if (found.dev(), found.ino()) != (held.dev(), held.ino()) {
            return Err(replaced());
        }
        Ok(())
    }
}

/// What the mark of a directory says. No other directory has the same.
fn signature(directory: &Path) -> std::io::Result<String> {
    let found = std::fs::symlink_metadata(directory)?;
    if !found.is_dir() {
        return Err(std::io::ErrorKind::NotADirectory.into());
    }
    Ok(format!(
        "pertylizer-studio lab {}:{}\n",
        found.dev(),
        found.ino()
    ))
}

/// The mark of a directory that a lab session made. None for any other directory,
/// whatever its name and files are.
fn own(directory: &Path) -> Option<File> {
    use rustix::fs::OFlags;
    let expected = signature(directory).ok()?;
    // Opening a pipe would otherwise wait for its writer.
    let flags = OFlags::NOFOLLOW | OFlags::NONBLOCK;
    let mark = OpenOptions::new()
        .read(true)
        .custom_flags(flags.bits().cast_signed())
        .open(directory.join(MARK))
        .ok()?;
    let found = mark.metadata().ok()?;
    // A second name could belong to a user's file.
    if !found.is_file() || found.nlink() != 1 {
        return None;
    }
    let mut text = String::new();
    let mut start = (&mark).take(expected.len() as u64 + 1);
    start.read_to_string(&mut text).ok()?;
    (text == expected).then_some(mark)
}

/// Removes directories whose process ended without doing so.
fn sweep(parent: &Path, owner: u32) -> Result<(), Error> {
    for entry in std::fs::read_dir(parent)? {
        let entry = entry?;
        if !entry
            .file_name()
            .as_encoded_bytes()
            .starts_with(PREFIX.as_bytes())
        {
            continue;
        }
        // The entry itself, because a link may lead anywhere.
        let Ok(found) = std::fs::symlink_metadata(entry.path()) else {
            continue; // Another start removed it.
        };
        if !found.is_dir() || found.uid() != owner {
            continue;
        }
        let Some(mark) = own(&entry.path()) else {
            continue;
        };
        match mark.try_lock() {
            // One that cannot be removed does not keep the others.
            Ok(()) => {
                if let Err(error) = clear(&entry.path()) {
                    eprintln!("Studio UI MCP: kept {}. {error}", entry.path().display());
                }
            }
            Err(TryLockError::WouldBlock) => {}
            Err(TryLockError::Error(error)) => return Err(error.into()),
        }
    }
    Ok(())
}

/// Removes only the files this module writes and the copy of a project, then the
/// empty directory. What the user saved beside the copy stays, and is then no longer
/// the directory of a session.
fn clear(directory: &Path) -> Result<(), Error> {
    let folder = directory.join(PROJECTS);
    let kept = !clear_copy(&folder)?;
    for number in 1..=IMAGES {
        for kind in KINDS {
            match std::fs::remove_file(directory.join(format!("{number:02}.{kind}"))) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                    return Err(error.into());
                }
                _ => {}
            }
        }
    }
    // Last, so that a removal cut short is finished by a later start.
    std::fs::remove_file(directory.join(MARK))?;
    if kept {
        eprintln!("Studio UI MCP: kept the files in {}", folder.display());
        return Ok(());
    }
    std::fs::remove_dir(directory)?;
    Ok(())
}

/// Removes the folder if it holds nothing but the copy the session started from.
/// Returns whether it is gone.
fn clear_copy(folder: &Path) -> Result<bool, Error> {
    let found = match std::fs::symlink_metadata(folder) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(true),
        found => found?,
    };
    if !found.is_dir() {
        return Ok(false);
    }
    let mut entries = std::fs::read_dir(folder)?;
    let copy = entries.next().transpose()?;
    if entries.next().is_some() {
        return Ok(false);
    }
    if let Some(copy) = copy {
        if !copy.file_type()?.is_file() {
            return Ok(false);
        }
        std::fs::remove_file(copy.path())?;
    }
    std::fs::remove_dir(folder)?;
    Ok(true)
}

#[cfg(test)]
mod tests;
