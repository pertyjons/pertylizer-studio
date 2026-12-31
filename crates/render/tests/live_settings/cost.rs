//! How long a compile takes, which decides how soon a dragged dial is heard.
use super::{fields::service, *};
use perty_core::{midi::MidiNote, units::DeviceSampleRate};
use perty_render::owned_patch::jobs::{
    ArrangementPlayback, PreparedArrangementProgram,
    audition::{Audition, CutoffControls},
};
use std::time::Instant;

const ROUNDS: usize = 9;

/// The median and the slowest of a few rounds, in milliseconds.
fn timed(mut run: impl FnMut() -> bool) -> Option<(f64, f64)> {
    let mut times = Vec::new();
    for _ in 0..ROUNDS {
        let start = Instant::now();
        if !run() {
            return None;
        }
        times.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    times.sort_by(f64::total_cmp);
    Some((times[ROUNDS / 2], times[ROUNDS - 1]))
}

#[test]
#[ignore = "a measurement; run in release with --ignored --nocapture"]
fn compile_times_of_the_bundled_songs() -> Test {
    let rate = DeviceSampleRate::DVD_QUALITY;
    println!("ms: median / slowest of {ROUNDS}");
    for path in bundled("assets/examples/native-projects")? {
        let snapshot = service(&path)?.snapshot();
        let song = timed(|| PreparedArrangementProgram::compile(&snapshot, rate).is_ok());
        let mut slowest: Option<(f64, f64)> = None;
        for instrument in &snapshot.document().data().instruments {
            let key = MidiNote::new(60)?;
            let one = timed(|| {
                Audition::prepare(
                    &snapshot,
                    instrument.id,
                    key,
                    rate,
                    CutoffControls::Available,
                )
                .is_ok()
            });
            if let Some(one) = one
                && slowest.is_none_or(|worst| one.0 > worst.0)
            {
                slowest = Some(one);
            }
        }
        let settings = PreparedArrangementProgram::compile(&snapshot, rate)
            .and_then(ArrangementPlayback::prepare_compiled)
            .ok()
            .and_then(|song| {
                let base = song.settings_base().clone();
                let time = timed(|| base.prepare(&snapshot).is_ok());
                song.stop().ok().and(time)
            });
        let show = |t: Option<(f64, f64)>| {
            t.map_or("refused".into(), |(m, s)| format!("{m:7.1} / {s:7.1}"))
        };
        println!(
            "song {}  its settings alone {}  slowest instrument {}  {}",
            show(song),
            show(settings),
            show(slowest),
            path.file_name().unwrap_or_default().to_string_lossy()
        );
    }
    Ok(())
}
