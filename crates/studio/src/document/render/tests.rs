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
