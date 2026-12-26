//! Images, sounds and projects in a private directory that ends with the session.
use super::{Code, Lease, Refusal, owner::Owner, request::Capture};
use crate::document::Error;
use pert_ui::{CaptureRequest, CaptureTarget, InspectionQuery, Pending, Runtime};
use std::{
    fs::{File, Metadata, OpenOptions, TryLockError},
    io::{Read, Seek, Write},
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
/// Names the file that marks a directory as this module's own and lists what the
/// session made in it.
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

    /// Whether a later start could remove `file`, found at `path`, as its own.
    pub(crate) fn sweeps(path: &Path, file: &Metadata) -> std::io::Result<bool> {
        Self::sweeps_in(&std::env::temp_dir(), path, file)
    }

    fn sweeps_in(parent: &Path, path: &Path, file: &Metadata) -> std::io::Result<bool> {
        // Of any temporary directory, not only the one in use now.
        if path.ancestors().skip(1).any(|folder| own(folder).is_some()) {
            return Ok(true);
        }
        for entry in std::fs::read_dir(parent)? {
            let folder = entry?.path();
            if own(&folder).is_some() && holds(&folder, file)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(crate) fn create_in(parent: &Path) -> Result<Self, Error> {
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
            .append(true)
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

    /// Makes an empty file for the copy of a project, in a folder of its own. The
    /// copy ends with the session.
    pub(crate) fn copy(&self, name: &str) -> Result<(PathBuf, File), Error> {
        let folder = self.0.path.join(PROJECTS);
        std::fs::DirBuilder::new().mode(0o700).create(&folder)?;
        let path = folder.join(name);
        let copy = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)?;
        self.list(&Made::Copy { name: name.into() })?;
        Ok((path, copy))
    }

    /// Lists a file that exists, so that it ends with the session.
    fn list(&self, made: &Made) -> std::io::Result<()> {
        // First a line break, which ends a line that was cut short.
        let mut line = vec![b'\n'];
        serde_json::to_writer(&mut line, made)?;
        // One write at the end of the file, so that two threads never mix.
        (&self.0.lock).write_all(&line)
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
        let name = format!("{number:02}.{}", file.kind);
        let path = self.0.path.join(&name);
        let write = || {
            self.owned()?;
            let mut output = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&path)?;
            let written = output.write_all(&file.bytes);
            // Also what was written of a file that failed.
            let identity = Identity::from(&output.metadata()?);
            self.list(&Made::Output { name, identity })?;
            written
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
        if let Err(error) = self.owned().and_then(|_| std::fs::remove_file(file)) {
            eprintln!("Studio UI MCP: could not remove a file. {error}");
        }
    }

    pub(crate) fn remove(&self) -> Result<(), Error> {
        clear(&self.0.path, &self.owned()?)?;
        Ok(())
    }

    /// The mark. Fails if the directory is no longer the one this session made.
    fn owned(&self) -> std::io::Result<File> {
        let replaced = || std::io::Error::other("The session's directory was replaced");
        let mark = own(&self.0.path).ok_or_else(replaced)?;
        let found = mark.metadata()?;
        // The directory of another session has a mark too.
        let held = self.0.lock.metadata()?;
        if (found.dev(), found.ino()) != (held.dev(), held.ino()) {
            return Err(replaced());
        }
        Ok(mark)
    }
}

/// What the mark of a directory starts with. No other directory has the same.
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
        .write(true)
        .custom_flags(flags.bits().cast_signed())
        .open(directory.join(MARK))
        .ok()?;
    let found = mark.metadata().ok()?;
    // A second name could belong to a user's file.
    if !found.is_file() || found.nlink() != 1 {
        return None;
    }
    let mut text = String::new();
    let mut start = (&mark).take(expected.len() as u64);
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
                if let Err(error) = clear(&entry.path(), &mark) {
                    eprintln!("Studio UI MCP: kept {}. {error}", entry.path().display());
                }
            }
            Err(TryLockError::WouldBlock) => {}
            Err(TryLockError::Error(error)) => return Err(error.into()),
        }
    }
    Ok(())
}

/// A file the session made, as a line in its mark. No other file is ever removed.
#[derive(Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
enum Made {
    /// An image or a sound, as it was written.
    Output { name: String, identity: Identity },
    /// The copy of a project. A save puts another file in its place, which is then
    /// the copy.
    Copy { name: String },
}

/// Tells a file from one that later has the same name.
#[derive(Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Identity {
    device: u64,
    inode: u64,
    bytes: u64,
    seconds: i64,
    nanoseconds: i64,
}

impl From<&Metadata> for Identity {
    fn from(file: &Metadata) -> Self {
        Self {
            device: file.dev(),
            inode: file.ino(),
            bytes: file.size(),
            seconds: file.mtime(),
            nanoseconds: file.mtime_nsec(),
        }
    }
}

/// Reads what `mark` lists. A line cut short is left out, which keeps its file.
fn made(mark: &File) -> std::io::Result<Vec<Made>> {
    let mut text = Vec::new();
    let mut mark = mark;
    mark.rewind()?;
    mark.read_to_end(&mut text)?;
    let lines = text.split(|byte| *byte == b'\n').skip(1);
    Ok(lines
        .filter_map(|line| serde_json::from_slice(line).ok())
        .collect())
}

/// Removes the files that `mark` lists, then the directory if it is empty. Anything
/// else stays, and the directory is then no longer that of a session.
fn clear(directory: &Path, mark: &File) -> Result<(), Error> {
    let made = made(mark)?;
    // Forgotten before they are removed. If this is cut short, a file can be left
    // over, but a later start never takes a new file for one of these.
    mark.set_len(signature(directory)?.len() as u64)?;
    mark.sync_data()?;
    let folder = directory.join(PROJECTS);
    for file in made {
        match file {
            Made::Output { name, identity } => {
                let path = directory.join(name);
                let found = std::fs::symlink_metadata(&path);
                if found.is_ok_and(|found| Identity::from(&found) == identity) {
                    std::fs::remove_file(path)?;
                }
            }
            Made::Copy { name } => clear_copy(&folder, &name)?,
        }
    }
    let emptied = remove_empty(&folder)?;
    std::fs::remove_file(directory.join(MARK))?;
    if !(emptied && remove_empty(directory)?) {
        eprintln!("Studio UI MCP: kept the files in {}", directory.display());
    }
    Ok(())
}

/// Removes the copy of a project if nothing else is in its folder.
fn clear_copy(folder: &Path, name: &str) -> std::io::Result<()> {
    // The folder itself, because a link may lead anywhere.
    if !std::fs::symlink_metadata(folder).is_ok_and(|found| found.is_dir()) {
        return Ok(());
    }
    let mut entries = std::fs::read_dir(folder)?;
    let Some(copy) = entries.next().transpose()? else {
        return Ok(());
    };
    if entries.next().is_none() && copy.file_name() == name && copy.file_type()?.is_file() {
        std::fs::remove_file(copy.path())?;
    }
    Ok(())
}

/// Removes a directory that is empty. Returns whether it is gone.
fn remove_empty(directory: &Path) -> std::io::Result<bool> {
    use std::io::ErrorKind;
    match std::fs::remove_dir(directory) {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(true),
        Err(error)
            if matches!(
                error.kind(),
                ErrorKind::DirectoryNotEmpty | ErrorKind::NotADirectory
            ) =>
        {
            Ok(false)
        }
        removed => removed.map(|()| true),
    }
}

/// Whether `file` is anywhere below `folder`, also if it was found by another path,
/// such as through a second mount. Follows no links below `folder`, and passes over
/// what cannot be listed, because Studio cannot clean up there either.
pub(crate) fn holds(folder: &Path, file: &Metadata) -> std::io::Result<bool> {
    use std::io::ErrorKind;
    let missing = |error: &std::io::Error| {
        matches!(
            error.kind(),
            ErrorKind::NotFound | ErrorKind::PermissionDenied
        )
    };
    let entries = match std::fs::read_dir(folder) {
        Err(error) if missing(&error) => return Ok(false),
        entries => entries?,
    };
    for entry in entries {
        let entry = entry?;
        let found = match entry.metadata() {
            Err(error) if missing(&error) => continue,
            found => found?,
        };
        if (found.dev(), found.ino()) == (file.dev(), file.ino())
            || found.is_dir() && holds(&entry.path(), file)?
        {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests;
