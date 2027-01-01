//! At 48 kHz both tempo maps take 36,000 frames per beat. Render through
//! three wraps and into the next attack without aligning buffers to the loop.
use super::*;

const STEP: &[Tempo] = &[(480, 60., "step")];
const RAMP: &[Tempo] = &[(0, 120., "linear_period"), (960, 60., "step")];
const FRAMES_PER_PASS: usize = 36_000;
const SOURCE_NOTE: [Written; 1] = [(0, 960, 60, 1.)];

fn render_loop(
    period: u64,
    tempo: &[Tempo],
    notes: &[Written],
    rack: Option<&Rack>,
) -> Checked<Vec<f32>> {
    let song = place(&song(notes, rack, None)?, Clip::once(period), tempo)?;
    let snapshot = song.core.snapshot();
    let data = snapshot.document().data();
    let mut playback = PatternLoopPlayback::prepare_pattern(
        &snapshot,
        data.patterns[0].id,
        data.instruments[0].id,
        DeviceSampleRate::DVD_QUALITY,
    )?;
    let mut audio = vec![0.; 2 * (3 * FRAMES_PER_PASS + 137)];
    let progress = playback.render(&mut audio)?;
    assert_eq!(progress.wraps_completed.as_u64(), 3);
    assert_eq!(progress.producer.frame_in_pass().as_u64(), 137);
    assert!(
        progress.event_diagnostics.is_empty(),
        "{:?}",
        progress.event_diagnostics
    );
    assert!(
        progress.pass_diagnostics.is_empty(),
        "{:?}",
        progress.pass_diagnostics
    );
    Ok(audio)
}

fn plays(
    tempo: &[Tempo],
    rack: &Rack,
    expected: &[Written],
    reference_tempo: &[Tempo],
    period: u64,
) -> Checked {
    let actual = render_loop(960, tempo, &SOURCE_NOTE, Some(rack))?;
    let written = render_loop(period, reference_tempo, expected, None)?;
    let (passes, _) = written.as_chunks::<{ 2 * FRAMES_PER_PASS }>();
    for pass in passes {
        assert!(pass.iter().any(|v| v.abs() > 1e-3));
    }
    if let Some(first) = actual.iter().zip(written).position(|(a, b)| *a != b) {
        return Err(format!("{tempo:?}: differs at stereo frame {}", first / 2).into());
    }
    Ok(())
}

#[test]
fn ratchet_follows_the_tempo_on_each_pass() -> Checked {
    let rack = Rack::of([json!({"ratchet":{"step_length":240,"count":4,"decay":0.5}})]);
    // Write out the four hits at a fixed 120 bpm. After the step each tick
    // lasts twice as long. On the ramp tick t falls at t + t² / 1920.
    let hits = |[a, b, c]: [u64; 3]| {
        [
            (0, a, 60, 1.),
            (a, b - a, 60, 0.5),
            (b, c - b, 60, 0.25),
            (c, 1440 - c, 60, 0.125),
        ]
    };
    plays(STEP, &rack, &hits([240, 480, 960]), &[], 1440)?;
    plays(RAMP, &rack, &hits([270, 600, 990]), &[], 1440)
}

#[test]
fn four_hertz_keeps_time_on_each_pass() -> Checked {
    let rack = Rack::of([arpeggiator(json!({"milli_hertz":4000}), 0.5, &[])]);
    // The pulses are 250 ms apart with 125 ms gates. The arpeggiator
    // rounds each edge to a tick on the ramp before the loop schedules it.
    let pulses = |tempo: &[Tempo], edges: [(u64, u64); 3]| {
        let notes = edges.map(|(at, len)| (at, len, 60, 1.));
        plays(tempo, &rack, &notes, tempo, 960)
    };
    pulses(STEP, [(0, 240), (480, 120), (720, 120)])?;
    pulses(RAMP, [(0, 216), (398, 160), (703, 133)])
}
