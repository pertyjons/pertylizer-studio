use super::*;
#[test]
fn tone_and_antiphase_inspection() -> Result<(), Error> {
    let clip = Arc::new(Clip {
        mono: false,
        sample: None,
        song: None,
        loop_range: None,
        sample_revision: None,
        receipt: None,
        source: None,
        rate: DeviceSampleRate::DVD_QUALITY,
        label: "anti".into(),
        state: Phase::Held,
        truncated: false,
        missed: FrameCount::ZERO,
        samples: (0..48000)
            .map(|i| {
                let v = (i as f32 * std::f32::consts::TAU / 48.).sin() * 0.5;
                [v, -v]
            })
            .collect(),
    });
    let mut selected = Selection {
        against: None,
        clip,
        channel: Channel::Side,
        bounds: 0..48000,
    };
    let side = selected.inspect()?;
    assert!(side.pitch.contains("1000."), "{}", side.pitch);
    assert!(side.readings.stereo_text().contains("-1.00"));
    assert!(side.readings.loudness_text(false).contains("3 s —"));
    assert!(side.waterfall.primitives.iter().any(|p|matches!(p,VizPrimitive::Heatmap2D{width,height,values,..} if *width<=128 && values.len()==width*height && values.iter().any(|v|*v>0.8))));
    selected.channel = Channel::Mid;
    let mid = selected.inspect()?;
    assert!(mid.pitch.contains('—'));
    assert!(mid.spectrum.title.contains("centroid —"));
    Ok(())
}

#[test]
fn first_frame_has_energy_and_octave_power_is_calibrated() -> Result<(), Error> {
    let rate = DeviceSampleRate::DVD_QUALITY;
    let (_, impulse) = metrics::spectral(&[1.], rate)?;
    assert!(!impulse.title.contains("centroid —"));
    let tone: Vec<_> = (0..48000)
        .map(|i| (i as f32 * std::f32::consts::TAU / 48.).sin())
        .collect();
    let (read, _) = metrics::spectral(&tone, rate)?;
    let band = read.bands[5].ok_or("Missing 1 kHz band")?;
    assert!(band.abs() < 0.5, "{band}");
    let (hz, _) = read.peaks[0];
    assert!((hz - 1000.).abs() < 3., "{hz}");
    Ok(())
}

#[test]
fn every_tab_shows_bars_a_note_off_and_a_reference() -> Result<(), Error> {
    use crate::app::analyze::readings::tests::{capture, tone};
    let selection = |gain, against| Selection {
        clip: capture(
            tone(gain),
            Some(Song {
                first: 1,
                starts: vec![0, 48_000],
            }),
        ),
        channel: Channel::Mid,
        bounds: 0..96_000,
        against,
    };
    let mut details = selection(1., Some(Arc::new(selection(0.5, None)))).inspect()?;
    assert_eq!(details.bars, [(1, 0.), (2, 1.)]);
    assert_eq!(details.reference.len(), details.envelope.len());
    details.release = Some(1.5);
    let ui = crate::test_runtime();
    for key in ["time", "spectrum", "spectrogram", "stereo"] {
        let _tab = details.tab(&ui, key, &tabs::SharedTime::default())?;
    }
    Ok(())
}
