//! The profile refuses at the file access, whatever route led there.
use super::*;
#[cfg(target_os = "linux")]
use crate::song::Song;
use std::{cell::Cell, path::Path};

thread_local! {
    static FORCED: Cell<bool> = const { Cell::new(false) };
}

pub(super) fn forced() -> bool {
    FORCED.get()
}

/// Turns the profile on for this test's thread alone.
pub(crate) struct Forced;

impl Forced {
    pub(crate) fn enter() -> Self {
        FORCED.set(true);
        Self
    }
}

impl Drop for Forced {
    fn drop(&mut self) {
        FORCED.set(false);
    }
}

#[cfg(target_os = "linux")]
fn refused<T>(result: Result<T, Error>, route: &str) {
    match result {
        Ok(_) => panic!("{route} was allowed"),
        Err(error) => assert_eq!(error.to_string(), REFUSED, "{route}"),
    }
}

#[cfg(target_os = "linux")]
#[test]
fn every_file_route_is_refused() -> Result<(), Error> {
    let directory = tempfile::tempdir()?;
    let project = directory.path().join("bait.ptz.zip");
    let wav = directory.path().join("bait.wav");
    std::fs::write(&project, "bait")?;
    std::fs::write(&wav, "bait")?;
    let new = directory.path().join("new.ptz.zip");
    let _lab = Forced::enter();
    let song = Song::connection_lab()?;
    assert!(!song.core.workspace.has_recovery());
    refused(Song::open_native(&project), "open");
    refused(song.save_native(&new), "save");
    refused(song.core.stage_open(&project), "stage");
    refused(song.core.workspace.open(&project), "workspace open");
    refused(song.core.workspace.find_recovery(), "recovery");
    refused(
        song.core.render_wav(
            &new,
            song.core.snapshot().revision().expected(),
            perty_core::DeviceSampleRate::DVD_QUALITY,
            perty_project::automation::SongTick::new(960),
        ),
        "render",
    );
    refused(crate::app::import_wav_for_test(&wav), "import");
    let left: Vec<_> = std::fs::read_dir(directory.path())?.collect::<Result<_, _>>()?;
    assert_eq!(left.len(), 2, "a refused route wrote a file");
    Ok(())
}

#[test]
fn an_ordinary_session_keeps_its_files() {
    assert!(files().is_ok() && !Path::new("/proc/pertylizer-studio-lab").exists());
}

#[test]
fn the_clipboard_ends_with_the_process() -> Result<(), pert_ui::ClipboardError> {
    use pert_ui::Clipboard;
    let mut clipboard = LabClipboard::default();
    assert!(clipboard.read_text().is_err());
    clipboard.write_text("lab")?;
    assert_eq!(clipboard.read_text()?, "lab");
    Ok(())
}
