//! Exports the arrangement to a WAV file on its own thread, one export at a time.
//! The export has the project as it was when it started.
use super::*;
use crate::console::Level;
use perty_core::units::DeviceSampleRate;
use perty_project::{
    authoring::revision::{ProjectRevision, ProjectSnapshot},
    automation::SongTick,
};
use perty_render::owned_patch::jobs::{ArrangementExport, JobError, wav};
use std::{
    io::Write,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU8, Ordering},
    },
    thread::JoinHandle,
};

/// How an export that did not fail has ended.
enum Ended {
    Cancelled,
    /// The file is there, without what the text names.
    Written(Option<String>),
}

#[derive(Default)]
struct Shared {
    percent: AtomicU8,
    cancel: AtomicBool,
}

pub(super) struct Export {
    path: PathBuf,
    input: ProjectRevision,
    shared: Arc<Shared>,
    /// A thread cannot send the boxed error of Studio.
    worker: JoinHandle<Result<Ended, String>>,
}

impl Document {
    pub fn render_wav(
        &self,
        destination: &Path,
        expected: ExpectedRevision,
        rate: DeviceSampleRate,
        end: SongTick,
    ) -> Result<(), Error> {
        let mut running = self.workspace.render.borrow_mut();
        if running.is_some() {
            return Err("A WAV export is already running".into());
        }
        let snapshot = self.snapshot();
        if snapshot.revision().expected() != expected {
            return Err("The project changed before the export started".into());
        }
        let path = std::path::absolute(destination)?;
        let input = snapshot.revision();
        let shared = Arc::new(Shared::default());
        let (output, progress) = (path.clone(), shared.clone());
        let worker = std::thread::Builder::new()
            .name("studio-wav-render".into())
            .spawn(move || {
                write(&snapshot, &output, rate, end, &progress).map_err(|error| error.to_string())
            })?;
        *running = Some(Export {
            path,
            input,
            shared,
            worker,
        });
        Ok(())
    }
}

fn write(
    snapshot: &ProjectSnapshot,
    path: &Path,
    rate: DeviceSampleRate,
    end: SongTick,
    shared: &Shared,
) -> Result<Ended, Error> {
    let keep_going = |percent| {
        shared.percent.store(percent, Ordering::Relaxed);
        !shared.cancel.load(Ordering::Relaxed)
    };
    let Some(audio) = ArrangementExport::render(snapshot, rate, end, keep_going)? else {
        return Ok(Ended::Cancelled);
    };
    let keep_going = || !shared.cancel.load(Ordering::Relaxed);
    let written = crate::new_file::write(path, |file| {
        wav::write(&mut *file, rate, audio.stereo(), keep_going)?;
        // A slow drive takes its time here, so ask once more before the file appears.
        file.flush()?;
        file.get_ref().sync_all()?;
        if keep_going() {
            Ok(())
        } else {
            Err(JobError::Cancelled)
        }
    });
    match written {
        Err(JobError::Cancelled) => Ok(Ended::Cancelled),
        written => {
            written?;
            Ok(Ended::Written(audio.missing().map(str::to_owned)))
        }
    }
}

impl Workspace {
    pub fn set_feedback(&self, feedback: crate::console::Status) {
        self.feedback.replace(Some(feedback));
    }
    pub fn can_quit(&self) -> Result<bool, Error> {
        let reason = if self.open_take.get() {
            "Apply or discard the recorded take before quitting"
        } else if self.has_render() {
            "A WAV export is not finished. See File → WAV export before quitting."
        } else {
            return Ok(true);
        };
        if let Some(signal) = &*self.feedback.borrow() {
            signal.set(reason.into())?;
        }
        Ok(false)
    }
    pub fn has_render(&self) -> bool {
        self.render.borrow().is_some()
    }
    pub fn cancel_render(&self) -> &'static str {
        match &*self.render.borrow() {
            Some(export) => {
                export.shared.cancel.store(true, Ordering::Relaxed);
                "Cancelling the WAV export"
            }
            None => "No WAV export is running",
        }
    }
    /// How far the export is, or that there is none.
    pub fn render_summary(&self) -> String {
        let render = self.render.borrow();
        let Some(export) = &*render else {
            return "No WAV export is running".into();
        };
        match export.shared.percent.load(Ordering::Relaxed) {
            0 => "Exporting WAV…".into(),
            percent => format!("Exporting WAV · {percent}%"),
        }
    }
    /// The outcome of an export that has ended, which makes way for the next. Tells when
    /// the file is of another project or revision than `current`.
    pub fn settle_render(&self, current: ProjectRevision) -> Option<(Level, String)> {
        let export = self
            .render
            .borrow_mut()
            .take_if(|export| export.worker.is_finished())?;
        let ended = export
            .worker
            .join()
            .unwrap_or_else(|_| Err("the export stopped unexpectedly".into()));
        let missing = match ended {
            Err(error) => return Some((Level::Error, format!("WAV export failed: {error}"))),
            Ok(Ended::Cancelled) => return Some((Level::Info, "WAV export cancelled".into())),
            Ok(Ended::Written(missing)) => missing,
        };
        let mut message = format!("Exported {}", export.path.display());
        if export.input.instance() != current.instance() {
            message.push_str(" · It is of the project that was open when the export started");
        } else if export.input != current {
            message.push_str(" · The project has changed since the export started");
        }
        Some(match missing {
            None => (Level::Info, message),
            Some(missing) => (Level::Warning, format!("{message} · {missing}")),
        })
    }
}

#[cfg(test)]
mod tests;
