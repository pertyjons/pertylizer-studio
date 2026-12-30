use super::*;
use std::time::{Duration, Instant};

#[test]
fn studio_exports_the_same_native_capture_at_two_rates_and_preserves_existing_outputs()
-> Result<(), Error> {
    let directory = tempfile::tempdir()?;
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/native-projects/subtractive-voice.ptz.zip");
    let song = crate::song::Song::open_native(&source)?;
    let revision = song.core.snapshot().revision();
    for rate in [DeviceSampleRate::CD_QUALITY, DeviceSampleRate::DVD_QUALITY] {
        let path = directory.path().join(format!("{}.wav", rate.as_u32()));
        for attempt in 0..2 {
            let _id = song
                .core
                .render_wav(&path, revision.expected(), rate, SongTick::new(960))?;
            assert!(!song.core.workspace.can_quit()?);
            let deadline = Instant::now() + Duration::from_secs(30);
            let observed = loop {
                let observed = song.core.workspace.render_status()?;
                if observed.joined {
                    break observed;
                }
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(5));
            };
            if attempt == 0 {
                assert_eq!(
                    observed.state,
                    JobState::Succeeded,
                    "{:?}",
                    observed.diagnostics
                );
                let bytes = std::fs::read(&path)?;
                assert_eq!(&bytes[..4], b"RIFF");
                assert_eq!(&bytes[8..12], b"WAVE");
                assert_eq!(u32::from_le_bytes(bytes[24..28].try_into()?), rate.as_u32());
                let start = bytes
                    .windows(4)
                    .position(|w| w == b"data")
                    .ok_or("Missing WAV data")?
                    + 8;
                assert!(
                    bytes[start..]
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .any(|sample| f32::from_le_bytes(*sample).abs() > 0.0001)
                );
                std::fs::write(&path, b"External replacement")?;
            } else {
                assert_eq!(observed.state, JobState::Failed);
                assert_eq!(std::fs::read(&path)?, b"External replacement");
            }
            song.core.workspace.forget_render(revision)?;
        }
    }
    assert_eq!(revision, song.core.snapshot().revision());
    Ok(())
}

/// Exports one quarter note, waits for the end and returns its message.
fn settle(song: &crate::song::Song, path: &Path) -> Result<(Level, String), Error> {
    let revision = song.core.snapshot().revision();
    let _id = song.core.render_wav(
        path,
        revision.expected(),
        DeviceSampleRate::DVD_QUALITY,
        SongTick::new(960),
    )?;
    settled(song, revision)
}

fn settled(song: &crate::song::Song, revision: ProjectRevision) -> Result<(Level, String), Error> {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(outcome) = song.core.workspace.settle_render(revision)? {
            return Ok(outcome);
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_finished_export_makes_way_for_the_next_and_for_quitting() -> Result<(), Error> {
    let directory = tempfile::tempdir()?;
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/native-projects/subtractive-voice.ptz.zip");
    let mut song = crate::song::Song::open_native(&source)?;
    let workspace = song.core.workspace.clone();
    let current = song.core.snapshot().revision();
    assert_eq!(
        workspace.render_summary(current)?,
        "No WAV export is running"
    );
    for name in ["first.wav", "second.wav"] {
        let path = directory.path().join(name);
        let (level, message) = settle(&song, &path)?;
        assert_eq!(level, Level::Info, "{message}");
        assert_eq!(message, format!("Exported {}", path.display()));
        assert!(path.is_file());
    }
    // The file has what the project was, so an edit under way has to be told.
    let exported = song.core.snapshot().revision();
    let path = directory.path().join("stale.wav");
    let _id = song.core.render_wav(
        &path,
        exported.expected(),
        DeviceSampleRate::DVD_QUALITY,
        SongTick::new(960),
    )?;
    let (_, node, _) = (song.parameter_nodes()?.into_iter())
        .find(|(_, _, kind)| kind == "envelope")
        .ok_or("envelope")?;
    song.write_field_json(exported.expected(), node, "/attack", "1.25")?;
    let told = "The project has changed since the export started";
    let told = format!("Exported {} · {told}", path.display());
    let current = song.core.snapshot().revision();
    let deadline = Instant::now() + Duration::from_secs(30);
    while !workspace.render_status()?.joined {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    // Every way to the outcome says it: the menu and the end of the export.
    assert_eq!(workspace.render_summary(current)?, told);
    assert!(workspace.cancel_render(current)?.ends_with(&told));
    // The file can be written although the export then fails.
    let mut failed = workspace.render_status()?;
    failed.state = JobState::Failed;
    assert!(outcome(&failed, current).1.contains("has changed since"));
    failed.publications.clear();
    assert!(!outcome(&failed, current).1.contains("has changed since"));
    let other = crate::song::Song::open_native(&source)?;
    let other = workspace.render_summary(other.core.snapshot().revision())?;
    assert!(other.contains("the project that was open"), "{other}");
    let (level, message) = settled(&song, current)?;
    assert_eq!((level, message), (Level::Info, told));
    let path = directory.path().join("released.wav");
    let exported = current;
    let _id = song.core.render_wav(
        &path,
        exported.expected(),
        DeviceSampleRate::DVD_QUALITY,
        SongTick::new(960),
    )?;
    song.write_field_json(exported.expected(), node, "/attack", "2.25")?;
    let current = song.core.snapshot().revision();
    while !workspace.render_status()?.joined {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    let message = workspace.forget_render(current)?;
    assert!(message.contains("has changed since"), "{message}");
    let taken = directory.path().join("taken.wav");
    std::fs::write(&taken, b"Not an export")?;
    let (level, message) = settle(&song, &taken)?;
    assert_eq!(level, Level::Error);
    assert!(message.starts_with("WAV export failed: "), "{message}");
    assert_eq!(std::fs::read(&taken)?, b"Not an export");
    assert!(!workspace.has_render()?);
    // A close that something else stops leaves the exporter usable.
    assert!(workspace.can_quit()?);
    let (level, message) = settle(&song, &directory.path().join("later.wav"))?;
    assert_eq!(level, Level::Info, "{message}");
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
        note.pitch = perty_core::MidiNote::new(40 + 3 * voice as u8)?;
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
    let _id = song.core.render_wav(
        &directory.path().join("dense.wav"),
        revision.expected(),
        DeviceSampleRate::DVD_QUALITY,
        SongTick::new(1920),
    )?;
    let (level, message) = settled(&song, revision)?;
    assert_eq!(level, Level::Info, "{message}");
    Ok(())
}
