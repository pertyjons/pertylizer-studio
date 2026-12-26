use super::*;

pub(in crate::app::analyze) fn capture(samples: Vec<[f32; 2]>, song: Option<Song>) -> Arc<Clip> {
    Arc::new(Clip {
        song,
        sample: None,
        loop_range: None,
        sample_revision: None,
        mono: false,
        receipt: None,
        rate: DeviceSampleRate::DVD_QUALITY,
        label: "Tone".into(),
        samples,
        state: Phase::Render,
        source: None,
        missed: FrameCount::ZERO,
        truncated: false,
    })
}

/// A second of silence, then one of a tone that is 6 dB quieter on the right.
pub(in crate::app::analyze) fn tone(gain: f32) -> Vec<[f32; 2]> {
    (0..96_000_u32)
        .map(|i| {
            let v = (i as f32 * std::f32::consts::TAU / 48.).sin() * 0.5 * gain;
            if i < 48_000 { [0.; 2] } else { [v, v * 0.5] }
        })
        .collect()
}

fn selection(samples: Vec<[f32; 2]>, song: Option<Song>) -> Selection {
    Selection {
        channel: Channel::Mid,
        bounds: 0..samples.len(),
        clip: capture(samples, song),
        against: None,
    }
}

#[test]
fn a_click_is_a_jump_and_a_bright_waveform_is_not() -> Result<(), Error> {
    let saw = |hz: f32| -> Vec<[f32; 2]> {
        (0..48_000_u32)
            .map(|i| [((i as f32 * hz / 48_000.).fract() - 0.5) * 0.8; 2])
            .collect()
    };
    for hz in [20., 55., 440.] {
        assert!(
            Readings::new(&selection(saw(hz), None))?.jumps.is_empty(),
            "{hz}"
        );
    }
    assert!(Readings::new(&selection(tone(1.), None))?.jumps.is_empty());
    let mut clicked = tone(1.);
    clicked[60_000][1] += 0.4;
    let read = Readings::new(&selection(clicked, None))?;
    assert_eq!(read.jumps.len(), 1);
    assert!((read.jumps[0] - 1.25).abs() < 0.001, "{:?}", read.jumps);
    Ok(())
}

#[test]
fn faults_are_counted_and_silence_has_no_stereo_image() -> Result<(), Error> {
    let mut samples = vec![[0.1, 0.]; 480];
    samples[7] = [1.5, f32::NAN];
    let read = Readings::new(&selection(samples, None))?;
    assert_eq!(read.invalid, 1);
    assert_eq!(read.level.clip_count[0], 1);
    assert!((read.offset[0] - 0.103).abs() < 0.001);
    assert!(
        Readings::new(&selection(vec![[0.; 2]; 480], None))?
            .stereo
            .is_none()
    );
    Ok(())
}

#[test]
fn only_the_same_bars_are_compared_by_sample() -> Result<(), Error> {
    let song = |first, second| {
        Some(Song {
            first,
            starts: vec![0, second],
        })
    };
    let mut b = selection(tone(1.), song(1, 48_000));
    let readings = Readings::new(&b)?;
    assert!(b.difference(&readings)?.is_none());
    b.against = Some(Arc::new(selection(tone(1.), song(1, 48_000))));
    let same = b.difference(&readings)?.ok_or("difference")?;
    assert!(same.text().ends_with("identical"));
    // Other bars, another tempo and a live capture are elsewhere in the song.
    for other in [song(2, 48_000), song(1, 40_000), None] {
        b.against = Some(Arc::new(selection(tone(1.), other)));
        assert!(
            b.difference(&readings)?
                .ok_or("difference")?
                .aligned
                .is_none()
        );
    }
    b.against = Some(Arc::new(selection(tone(0.5), song(1, 48_000))));
    let louder = b.difference(&readings)?.ok_or("difference")?;
    assert!((louder.rms[0] - 6.02).abs() < 0.01);
    let aligned = louder.aligned.ok_or("aligned")?;
    assert!(!aligned.identical && (aligned.residual[0] + 18.06).abs() < 0.05);
    Ok(())
}

#[test]
fn a_control_signal_is_read_as_values() -> Result<(), Error> {
    let read = |value: fn(f32) -> f32| {
        let samples = (0..96_000_u32).map(|i| [value(i as f32 / 48_000.); 2]);
        let mut chosen = selection(samples.collect(), None);
        let clip = Arc::get_mut(&mut chosen.clip).ok_or("shared")?;
        clip.source = Some(SourceId {
            capture: None,
            target: ObservationTarget::ModGridSignal {
                node: perty_project::identity::NodeId::try_from(1)?,
                output: perty_project::values::PortKey::try_from("out".to_owned())?,
                track: None,
            },
            key: None,
        });
        Readings::new(&chosen)?
            .control
            .ok_or_else(|| Error::from("no values"))
    };
    let sine = read(|t| (t * 2.5 * std::f32::consts::TAU).sin())?;
    assert!((sine.low + 1.).abs() < 1e-3 && (sine.high - 1.).abs() < 1e-3);
    assert!(sine.mean.abs() < 1e-3 && sine.first == 0.);
    assert!((sine.rate.ok_or("rate")? - 2.5).abs() < 0.01);
    assert!(sine.text().ends_with(" · 2.50 Hz"), "{}", sine.text());
    // Neither a constant nor one rise repeats.
    assert_eq!(read(|_| 0.5)?.rate, None);
    let ramp = read(|t| t / 2.)?;
    assert_eq!((ramp.rate, ramp.first), (None, 0.));
    assert!((ramp.last - 1.).abs() < 1e-3);
    assert!(Readings::new(&selection(tone(1.), None))?.control.is_none());
    Ok(())
}
