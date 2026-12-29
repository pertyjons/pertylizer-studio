//! The projects opened or saved latest. They belong to the user, not to a project.
use crate::{
    app::preferences::write_json,
    console::{Console, Level, Source},
};
use pert_ui::prelude::*;
use perty_project::{authoring::save::SavePath, document::ProjectCandidate};
use serde::{Deserialize, Serialize};
use std::{
    cell::RefCell,
    collections::BTreeSet,
    io::Read,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const LIMIT: usize = 20;
/// The most characters of a description that the list keeps.
const DESCRIPTION: usize = 600;

/// How many tracks, patterns or instruments a project held.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
#[must_use]
pub(in crate::app) struct ItemCount(usize);

impl std::fmt::Display for ItemCount {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

/// What a project held when it was last opened or saved, so that it can be described
/// without reading its archive.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::app) struct Summary {
    pub(in crate::app) name: String,
    pub(in crate::app) author: String,
    pub(in crate::app) description: String,
    pub(in crate::app) tracks: ItemCount,
    pub(in crate::app) patterns: ItemCount,
    pub(in crate::app) instruments: ItemCount,
}

impl Summary {
    pub(in crate::app) fn of(data: &ProjectCandidate) -> Self {
        let metadata = &data.metadata;
        let author = match &metadata.author {
            Some(author) if metadata.song_author.is_empty() => &author.name,
            _ => &metadata.song_author,
        };
        Self {
            name: metadata.name.clone(),
            author: author.clone(),
            description: metadata.description.clone(),
            tracks: ItemCount(data.tracks.len()),
            patterns: ItemCount(data.patterns.len()),
            instruments: ItemCount(data.instruments.len()),
        }
    }

    fn shortened(mut self) -> Self {
        if let Some((end, _)) = self.description.char_indices().nth(DESCRIPTION) {
            self.description.truncate(end);
            self.description.push('…');
        }
        self
    }
}

/// When something happened to a project, in milliseconds since 1970.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
#[must_use]
pub(in crate::app) struct Moment(u64);

impl Moment {
    /// Now, but always later than what the list already shows.
    fn after(projects: &[Project]) -> Self {
        let clock = SystemTime::now().duration_since(UNIX_EPOCH);
        let clock = clock.map_or(0, |time| time.as_millis());
        let latest = projects.iter().map(|project| project.used.0).max();
        let next = latest.map_or(0, |latest| latest.saturating_add(1));
        Self(u64::try_from(clock).unwrap_or(u64::MAX).max(next))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::app) struct Project {
    pub(in crate::app) path: PathBuf,
    /// When it was last opened or saved.
    used: Moment,
    pub(in crate::app) summary: Summary,
}

impl Project {
    /// The file's name without its extension.
    pub(in crate::app) fn title(&self) -> String {
        let name = self.path.file_name().unwrap_or(self.path.as_os_str());
        let name = name.to_string_lossy();
        name.strip_suffix(".ptz.zip").unwrap_or(&name).to_owned()
    }
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "version", deny_unknown_fields)]
enum File {
    #[serde(rename = "1")]
    V1 { projects: Vec<Project> },
}

/// One change to the list. It is kept until it has reached the file, and gives way to
/// what another Studio has done to the project since.
#[derive(Clone)]
enum Edit {
    Record(Project),
    Forget(PathBuf, Moment),
}

impl Edit {
    fn path(&self) -> &Path {
        match self {
            Self::Record(project) => &project.path,
            Self::Forget(path, _) => path,
        }
    }

    fn moment(&self) -> Moment {
        match self {
            Self::Record(project) => project.used,
            Self::Forget(_, moment) => *moment,
        }
    }

    /// The same change, made after everything in the list.
    fn latest(mut self, projects: &[Project]) -> Self {
        match &mut self {
            Self::Record(Project { used, .. }) | Self::Forget(_, used) => {
                *used = Moment::after(projects).max(*used);
            }
        }
        self
    }

    fn apply(&self, projects: &mut Vec<Project>) {
        let held = projects.iter().find(|p| p.path == self.path());
        if held.is_some_and(|project| project.used >= self.moment()) {
            return;
        }
        projects.retain(|project| project.path != self.path());
        if let Self::Record(project) = self {
            let at = projects.partition_point(|other| other.used > project.used);
            projects.insert(at, project.clone());
        }
        projects.truncate(LIMIT);
    }
}

/// Why a change did not reach the file.
enum Fault {
    /// What the file holds is not a list. It must stay as it is.
    Unusable(Box<dyn std::error::Error>),
    /// The file could not be locked or replaced this time.
    Unsaved(Box<dyn std::error::Error>),
}

pub(in crate::app) struct Recent {
    /// Missing in labs, and after a file that could not be read.
    file: RefCell<Option<PathBuf>>,
    projects: Signal<Vec<Project>>,
    unsaved: RefCell<Vec<Edit>>,
    console: Console,
}

impl Recent {
    pub(in crate::app) fn new(ui: &Runtime, console: Console) -> Self {
        Self {
            file: RefCell::default(),
            projects: ui.signal(Vec::new()),
            unsaved: RefCell::default(),
            console,
        }
    }

    /// The projects, the latest first.
    pub(in crate::app) fn projects(&self) -> ReadSignal<Vec<Project>> {
        self.projects.read_only()
    }

    pub(in crate::app) fn load(&self, path: PathBuf) -> Result<(), RuntimeError> {
        self.file.replace(Some(path));
        self.refresh()
    }

    /// Reads what other running Studios have written. It never writes.
    pub(in crate::app) fn refresh(&self) -> Result<(), RuntimeError> {
        let read = self.file.borrow().as_deref().map(read);
        match read {
            Some(Ok(projects)) => self.show(projects),
            Some(Err(error)) => self.abandon(&error),
            None => Ok(()),
        }
    }

    pub(in crate::app) fn record(
        &self,
        path: PathBuf,
        summary: Summary,
    ) -> Result<(), RuntimeError> {
        if path.to_str().is_none() {
            self.warn(format!(
                "{} is left out of the recent projects, because its name is not valid Unicode.",
                path.display()
            ));
            return Ok(());
        }
        let summary = summary.shortened();
        let used = Moment::after(&self.projects.get()?);
        self.change(Edit::Record(Project {
            path,
            used,
            summary,
        }))
    }

    pub(in crate::app) fn forget(&self, path: &Path) -> Result<(), RuntimeError> {
        let moment = Moment::after(&self.projects.get()?);
        self.change(Edit::Forget(path.to_owned(), moment))
    }

    fn change(&self, edit: Edit) -> Result<(), RuntimeError> {
        let mut edits = self.unsaved.borrow().clone();
        edits.retain(|other| other.path() != edit.path());
        edits.push(edit);
        self.unsaved.replace(edits.clone());
        let published = (self.file.borrow().as_deref()).map(|path| publish(path, &edits));
        match published {
            Some(Ok(projects)) => {
                self.unsaved.take();
                self.projects.set(projects)
            }
            Some(Err(Fault::Unusable(error))) => self.abandon(&error),
            Some(Err(Fault::Unsaved(error))) => {
                self.warn(format!(
                    "Cannot save the recent projects. Studio tries again at the next change. {error}"
                ));
                self.show(self.projects.get()?)
            }
            None => self.settle(),
        }
    }

    /// Leaves a file that holds no list alone and keeps the list for the session.
    fn abandon(&self, error: &dyn std::fmt::Display) -> Result<(), RuntimeError> {
        let path = self.file.take().unwrap_or_default();
        self.warn(format!(
            "Cannot load {}. Leaving it unchanged. Recent projects will last for this session. {error}",
            path.display()
        ));
        self.settle()
    }

    /// Without a file, a change is complete once it is shown.
    fn settle(&self) -> Result<(), RuntimeError> {
        self.show(self.projects.get()?)?;
        self.unsaved.take();
        Ok(())
    }

    /// Shows a list with the changes that have not reached the file.
    fn show(&self, mut projects: Vec<Project>) -> Result<(), RuntimeError> {
        for edit in &*self.unsaved.borrow() {
            edit.apply(&mut projects);
        }
        projects.truncate(LIMIT);
        self.projects.set(projects)
    }

    fn warn(&self, message: String) {
        eprintln!("[studio] {message}");
        self.console
            .record(Source::Settings, Level::Warning, &message);
    }
}

/// Changes the list on disk while no other Studio can.
fn publish(path: &Path, edits: &[Edit]) -> Result<Vec<Project>, Fault> {
    let _lock = lock(path).map_err(|error| Fault::Unsaved(error.into()))?;
    let held = read(path).map_err(Fault::Unusable)?;
    let mut projects = held.clone();
    // Only the last change is new. The others wait since an earlier failure.
    if let Some((newest, waiting)) = edits.split_last() {
        for edit in waiting {
            edit.apply(&mut projects);
        }
        // Later also than what a waiting change has just removed.
        let newest = newest.clone().latest(&held).latest(&projects);
        newest.apply(&mut projects);
    }
    projects.truncate(LIMIT);
    if projects != held {
        let contents = File::V1 {
            projects: projects.clone(),
        };
        write_json(path, &contents).map_err(Fault::Unsaved)?;
    }
    Ok(projects)
}

/// Holds a file beside the list, because the list itself is replaced. Another Studio
/// needs it for a moment only.
fn lock(path: &Path) -> std::io::Result<std::fs::File> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let path = path.with_extension("lock");
    let file = open(
        (std::fs::OpenOptions::new().create(true).truncate(false)).write(true),
        &path,
    )?;
    for _ in 0..40 {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(std::fs::TryLockError::WouldBlock) => {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(std::fs::TryLockError::Error(error)) => return Err(error),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::WouldBlock,
        "Another Studio is using the list.",
    ))
}

fn read(path: &Path) -> Result<Vec<Project>, Box<dyn std::error::Error>> {
    if is_missing(path)? {
        return Ok(Vec::new());
    }
    let mut bytes = Vec::new();
    let _length = open(std::fs::OpenOptions::new().read(true), path)?.read_to_end(&mut bytes)?;
    let File::V1 { mut projects } = serde_json::from_slice(&bytes)?;
    let mut paths = BTreeSet::new();
    for Project { path, used, .. } in &projects {
        if used.0 == u64::MAX {
            return Err(format!("{} has no possible time", path.display()).into());
        }
        let _checked = SavePath::try_from(path.clone())
            .map_err(|error| format!("{}: {error}", path.display()))?;
        if !paths.insert(path) {
            return Err(format!("{} is listed twice", path.display()).into());
        }
    }
    projects.sort_by_key(|project| std::cmp::Reverse(project.used));
    Ok(projects)
}

/// Whether nothing is there. A link to something missing is not nothing.
fn is_missing(path: &Path) -> std::io::Result<bool> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => Ok(false),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(true),
        Err(error) => Err(error),
    }
}

/// Opens a file and nothing else. Without the flag, a pipe could wait forever.
fn open(options: &mut std::fs::OpenOptions, path: &Path) -> std::io::Result<std::fs::File> {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let flags = i32::try_from(rustix::fs::OFlags::NONBLOCK.bits());
        options.custom_flags(flags.map_err(std::io::Error::other)?);
    }
    let file = options.open(path)?;
    if file.metadata()?.is_file() {
        return Ok(file);
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::InvalidInput,
        format!("{} is not a file", path.display()),
    ))
}

#[cfg(test)]
mod tests;
