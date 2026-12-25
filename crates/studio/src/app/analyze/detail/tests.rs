use super::*;
#[test]
fn tone_and_antiphase_inspection() -> Result<(), Error> {
    let clip = Arc::new(Clip {
        mono: false,
        sample: None,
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
        clip,
        channel: Channel::Side,
        bounds: 0..48000,
    };
    let side = selected.inspect()?;
    assert!(side.pitch.contains("1000."), "{}", side.pitch);
    assert!(side.stereo.title.contains("-1.00"));
    assert!(side.meters.contains("3 s —"));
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
    let (_, _, impulse) = metrics::spectral(&[1.], rate)?;
    assert!(!impulse.title.contains("centroid —"));
    let tone: Vec<_> = (0..48000)
        .map(|i| (i as f32 * std::f32::consts::TAU / 48.).sin())
        .collect();
    let (_, bands, _) = metrics::spectral(&tone, rate)?;
    let value = bands
        .split(" / ")
        .nth(5)
        .ok_or("Missing 1 kHz band")?
        .parse::<f32>()?;
    assert_eq!(value, 0., "{bands}");
    Ok(())
}
