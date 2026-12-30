use super::*;
use std::time::{Duration, Instant};

/// Exports one quarter note, waits for the end and returns its message.
fn settle(song: &crate::song::Song, path: &Path) -> Result<(Level, String), Error> {
    let revision = song.core.snapshot().revision();
    start(song, path, DeviceSampleRate::DVD_QUALITY)?;
    Ok(settled(song, revision))
}

fn start(song: &crate::song::Song, path: &Path, rate: DeviceSampleRate) -> Result<(), Error> {
    let expected = song.core.snapshot().revision().expected();
    song.core
        .render_wav(path, expected, rate, SongTick::new(960))
}

fn settled(song: &crate::song::Song, revision: ProjectRevision) -> (Level, String) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(outcome) = song.core.workspace.settle_render(revision) {
            return outcome;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn voice() -> Result<crate::song::Song, Error> {
    crate::song::Song::open_native(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/native-projects/subtractive-voice.ptz.zip"),
    )
}

#[test]
fn an_export_has_sound_at_each_rate_and_never_replaces_a_file() -> Result<(), Error> {
    let directory = tempfile::tempdir()?;
    let song = voice()?;
    let revision = song.core.snapshot().revision();
    for rate in [DeviceSampleRate::CD_QUALITY, DeviceSampleRate::DVD_QUALITY] {
        let path = directory.path().join(format!("{}.wav", rate.as_u32()));
        start(&song, &path, rate)?;
        assert!(!song.core.workspace.can_quit()?);
        assert!(start(&song, &path, rate).is_err(), "one export at a time");
        let (level, message) = settled(&song, revision);
        assert_eq!(level, Level::Info, "{message}");
        assert_eq!(message, format!("Exported {}", path.display()));
        let mut file = hound::WavReader::open(&path)?;
        assert_eq!(file.spec().sample_rate, rate.as_u32());
        assert!(
            file.samples::<f32>()
                .any(|sample| sample.is_ok_and(|sample| sample.abs() > 0.0001))
        );
        std::fs::write(&path, b"External replacement")?;
        start(&song, &path, rate)?;
        let (level, message) = settled(&song, revision);
        assert_eq!(level, Level::Error);
        assert!(message.starts_with("WAV export failed: "), "{message}");
        assert_eq!(std::fs::read(&path)?, b"External replacement");
    }
    // Nothing is left behind by the exports that failed.
    assert_eq!(std::fs::read_dir(directory.path())?.count(), 2);
    Ok(())
}

#[test]
fn an_export_can_be_cancelled_and_makes_way_for_the_next_and_for_quitting() -> Result<(), Error> {
    let directory = tempfile::tempdir()?;
    let song = voice()?;
    let workspace = song.core.workspace.clone();
    let none = "No WAV export is running";
    assert_eq!(workspace.render_summary(), none);
    assert_eq!(workspace.cancel_render(), none);
    let revision = song.core.snapshot().revision();
    let path = directory.path().join("long.wav");
    song.core.render_wav(
        &path,
        revision.expected(),
        DeviceSampleRate::DVD_QUALITY,
        SongTick::new(960 * 1000),
    )?;
    assert!(workspace.render_summary().starts_with("Exporting WAV"));
    let _said = workspace.cancel_render();
    let ended = settled(&song, revision);
    assert_eq!(ended, (Level::Info, "WAV export cancelled".into()));
    assert_eq!(std::fs::read_dir(directory.path())?.count(), 0);
    assert!(workspace.can_quit()?);
    let (level, message) = settle(&song, &path)?;
    assert_eq!(level, Level::Info, "{message}");
    Ok(())
}

/// The file has what the project was, so an edit under way has to be told.
#[test]
fn an_export_tells_when_the_project_is_not_the_same_any_more() -> Result<(), Error> {
    let directory = tempfile::tempdir()?;
    let mut song = voice()?;
    let (_, node, _) = (song.parameter_nodes()?.into_iter())
        .find(|(_, _, kind)| kind == "envelope")
        .ok_or("envelope")?;
    let exported = song.core.snapshot().revision();
    start(
        &song,
        &directory.path().join("edited.wav"),
        DeviceSampleRate::DVD_QUALITY,
    )?;
    song.write_field_json(exported.expected(), node, "/attack", "1.25")?;
    let (level, message) = settled(&song, song.core.snapshot().revision());
    assert_eq!(level, Level::Info);
    assert!(message.ends_with(" · The project has changed since the export started"));
    start(
        &song,
        &directory.path().join("other.wav"),
        DeviceSampleRate::DVD_QUALITY,
    )?;
    let (_, message) = settled(&song, voice()?.core.snapshot().revision());
    assert!(message.contains("the project that was open"), "{message}");
    Ok(())
}

/// Eight tracks change a seven-note chord at once: 112 notes start or end in one quantum.
#[test]
fn a_song_with_very_many_notes_at_once_exports() -> Result<(), Error> {
    use perty_project::{
        notes::{ClipTick, TickSpan},
        timeline::Placement,
    };
    let mut data = crate::song::Song::open()?
        .core
        .snapshot()
        .document()
        .candidate();
    let tracks: Vec<_> = data.tracks.iter().map(|track| track.id()).collect();
    assert_eq!(tracks.len(), 8);
    let pattern = &mut data.patterns[0];
    for (index, note) in pattern.notes.iter_mut().enumerate() {
        let (chord, voice) = (index / 7, index % 7);
        note.start = ClipTick::new(chord as u64 * 960);
        note.duration = Some(TickSpan::new(960));
        note.pitch = perty_core::midi::MidiNote::new(40 + 3 * voice as u8)?;
    }
    let pattern = pattern.id;
    data.placements.truncate(tracks.len());
    for (placement, track) in data.placements.iter_mut().zip(tracks) {
        let Placement::Pattern(placed) = placement else {
            return Err("pattern expected".into());
        };
        placed.pattern = pattern;
        placed.track = track;
        placed.start = SongTick::new(0);
        placed.length_override = None;
    }
    let song =
        crate::song::Song::from_document(crate::document::open_core(data, Default::default())?)?;
    let directory = tempfile::tempdir()?;
    let revision = song.core.snapshot().revision();
    song.core.render_wav(
        &directory.path().join("dense.wav"),
        revision.expected(),
        DeviceSampleRate::DVD_QUALITY,
        SongTick::new(1920),
    )?;
    let (level, message) = settled(&song, revision);
    assert_eq!(level, Level::Info, "{message}");
    Ok(())
}
