use super::*;
use perty_project::authoring::jobs::JobState;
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
            song.core.workspace.forget_render()?;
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
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(outcome) = song.core.workspace.settle_render()? {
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
    let song = crate::song::Song::open_native(&source)?;
    let workspace = &song.core.workspace;
    assert_eq!(workspace.render_summary()?, "No WAV export is running");
    for name in ["first.wav", "second.wav"] {
        let path = directory.path().join(name);
        let (level, message) = settle(&song, &path)?;
        assert_eq!(level, Level::Info, "{message}");
        assert_eq!(message, format!("Exported {}", path.display()));
        assert!(path.is_file());
    }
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
