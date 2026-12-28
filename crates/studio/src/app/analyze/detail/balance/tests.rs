use super::*;
use crate::app::analyze::readings::tests::{capture, tone};

const BLOCK: usize = 960;

fn whole(clip: Arc<Clip>, against: Option<Arc<Selection>>) -> Selection {
    Selection {
        channel: Channel::Mid,
        bounds: 0..clip.samples.len(),
        clip,
        against,
    }
}

/// Two seconds of a tone with a gain for each side that depends on the time.
fn panned(gains: impl Fn(f32) -> [f32; 2]) -> Vec<[f32; 2]> {
    (0..96_000_u32)
        .map(|i| {
            let value = (i as f32 * std::f32::consts::TAU / 48.).sin() * 0.5;
            gains(i as f32 / 48_000.).map(|gain| gain * value)
        })
        .collect()
}

fn at(runs: &Runs, seconds: f64) -> Result<f64, Error> {
    let point = (runs.iter().flatten()).find(|(time, _)| (time - seconds).abs() < 0.01);
    Ok(point.ok_or("No balance here")?.1)
}

#[test]
fn automatic_panning_is_followed_from_side_to_side() -> Result<(), Error> {
    // One turn a second between equal power gains. The whole interval is centred.
    let turning = panned(|t| {
        let angle = (1. + (t * std::f32::consts::TAU).sin() * 0.5) * std::f32::consts::FRAC_PI_4;
        [angle.sin(), angle.cos()]
    });
    let selection = whole(capture(turning, None), None);
    let whole_interval = readings::Readings::new(&selection)?
        .stereo
        .ok_or("stereo")?;
    assert!(whole_interval.balance.ok_or("balance")?.abs() < 0.1);
    let Balance { shown, reference } = Balance::new(&selection, BLOCK)?;
    assert_eq!((shown.len(), shown[0].len()), (1, 100));
    assert!(reference.is_empty());
    // tan(67.5°) is 7.66 dB.
    for (time, expected) in [(0.24, 7.66), (0.74, -7.66), (1.24, 7.66), (1.74, -7.66)] {
        let found = at(&shown, time)?;
        assert!((found - expected).abs() < 0.1, "{found} at {time} s");
    }
    Ok(())
}

#[test]
fn silence_is_a_gap_and_a_silent_side_is_at_the_edge() -> Result<(), Error> {
    let samples = panned(|t| match t {
        t if t < 0.5 => [1., 0.],
        t if t < 1. => [0., 0.],
        t if t < 1.5 => [0., 1.],
        _ => [1., 0.5],
    });
    let mut selection = whole(capture(samples, None), None);
    let shown = Balance::new(&selection, BLOCK)?.shown;
    assert_eq!(shown.len(), 2);
    assert_eq!((shown[0][0], shown[1][0]), ((0., WIDEST), (1., -WIDEST)));
    assert!((at(&shown, 1.8)? - 6.02).abs() < 0.01);
    // Times are those of the capture, not of the chosen part.
    selection.bounds = 72_000..96_000;
    assert_eq!(Balance::new(&selection, BLOCK)?.shown[0][0].0, 1.5);
    Ok(())
}

#[test]
fn mono_and_silent_sources_have_no_plot() -> Result<(), Error> {
    let ui = crate::test_runtime();
    let link = PlotLink::new(&ui, PlotAxis::linear(0., 2.)?);
    let silent = whole(capture(vec![[0.; 2]; 96_000], None), None);
    let mut mono = whole(capture(tone(1.), None), None);
    let stereo = Balance::new(&mono, BLOCK)?;
    assert!(stereo.plot(&link)?.is_some());
    Arc::get_mut(&mut mono.clip).ok_or("shared")?.mono = true;
    for selection in [silent, mono] {
        let balance = Balance::new(&selection, BLOCK)?;
        assert!(balance.plot(&link)?.is_none());
    }
    Ok(())
}

#[test]
fn only_the_same_bars_of_a_are_shown_behind() -> Result<(), Error> {
    let song = |first| {
        Some(Song {
            first,
            starts: vec![0, 48_000],
        })
    };
    let before = |first| Some(Arc::new(whole(capture(tone(1.), song(first)), None)));
    let centred = || capture(panned(|_| [1., 1.]), song(1));
    let same = Balance::new(&whole(centred(), before(1)), BLOCK)?;
    assert_eq!(at(&same.shown, 1.5)?, 0.);
    assert!((at(&same.reference, 1.5)? - 6.02).abs() < 0.01);
    let other = Balance::new(&whole(centred(), before(2)), BLOCK)?;
    assert!(other.reference.is_empty());
    Ok(())
}

#[test]
fn the_axis_fits_the_movement_and_names_the_louder_side() {
    for (value, edge) in [(1.5, 6.), (-6., 6.), (7.66, 12.), (-WIDEST, WIDEST)] {
        let balance = Balance {
            shown: vec![vec![(0., value)]],
            reference: Runs::new(),
        };
        assert_eq!(balance.edge(), edge, "{value}");
    }
    assert_eq!([12., 0., -12.].map(side), ["L 12", "0", "R 12"]);
}
