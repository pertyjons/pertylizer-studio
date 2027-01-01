use super::*;
use crate::song::Song;
use perty_core::{midi::MidiNote, units::DeviceSampleRate};
use perty_render::owned_patch::jobs::audition::{Audition, LiveControls};

#[test]
fn a_new_project_is_unchanged_and_has_nothing_to_undo() -> Result<(), Error> {
    let song = Song::new_project()?;
    assert!(!song.has_unsaved_changes()?);
    assert_eq!(song.core.history_position()?.get(), 0);
    assert_eq!(song.core.active_path()?, None);
    let snapshot = song.core.snapshot();
    let data = snapshot.document().data();
    let counts = (
        data.instruments.len(),
        data.tracks.len(),
        data.patterns.len(),
        data.placements.len(),
    );
    assert_eq!(counts, (1, 1, 1, 0));
    assert!(data.patterns[0].notes.is_empty());
    Ok(())
}

#[test]
fn only_what_differs_from_the_new_project_or_its_file_is_unsaved() -> Result<(), Error> {
    use perty_project::authoring::operations::HistoryDirection::Undo;
    let mut song = Song::new_project()?;
    let undo = |song: &mut Song| {
        let revision = song.core.snapshot().revision().expected();
        song.core.change_history(revision, Undo)
    };
    let rename = || ProjectOperation::SetSongName("Changed".into());
    song.apply(rename())?;
    assert!(song.has_unsaved_changes()?);
    undo(&mut song)?;
    assert!(!song.has_unsaved_changes()?);
    song.apply(rename())?;
    let dir = tempfile::tempdir()?;
    let _saved = song.save_native(&dir.path().join("New.ptz.zip"))?;
    assert!(!song.has_unsaved_changes()?);
    undo(&mut song)?;
    assert!(song.has_unsaved_changes()?, "the file has the new name");
    Ok(())
}

#[test]
fn a_new_project_sounds_when_a_key_is_played() -> Result<(), Error> {
    let song = Song::new_project()?;
    let snapshot = song.core.snapshot();
    let preview = Audition::prepare(
        &snapshot,
        snapshot.document().data().instruments[0].id,
        MidiNote::A4,
        DeviceSampleRate::DVD_QUALITY,
        LiveControls::Off,
    )?;
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("note.wav");
    crate::new_file::write::<perty_render::owned_patch::jobs::JobError>(&file, |out| {
        preview.write_note(out)
    })?;
    let bytes = std::fs::read(file)?;
    let peak = (bytes[bytes.len() / 4..bytes.len() / 2]
        .as_chunks::<4>()
        .0
        .iter())
    .map(|b| f32::from_le_bytes(*b).abs())
    .filter(|level| *level <= 1.)
    .fold(0., f32::max);
    assert!(peak > 0.05, "{peak}");
    Ok(())
}

#[test]
fn two_new_projects_do_not_share_an_identity_and_one_survives_saving() -> Result<(), Error> {
    let namespace = |song: &Song| {
        let snapshot = song.core.snapshot();
        snapshot.document().data().allocation.namespace()
    };
    let (first, second) = (Song::new_project()?, Song::new_project()?);
    assert_ne!(namespace(&first), namespace(&second));
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("New.ptz.zip");
    let _saved = first.save_native(&path)?;
    let reopened = Song::open_native(&path)?;
    assert_eq!(
        reopened.core.snapshot().document(),
        first.core.snapshot().document()
    );
    Ok(())
}
