use super::*;
use perty_core::DeviceSampleRate;

#[test]
fn wav_preview_uses_source_rate_and_selected_pitch() -> Result<(), Error> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("pulse.wav");
    let mut wav=b"RIFF\x2c\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\xc0\x5d\0\0\x80\xbb\0\0\x02\0\x10\0data\x08\0\0\0".to_vec();
    for sample in [0_i16, 16384, -16384, 0] {
        wav.extend(sample.to_le_bytes());
    }
    std::fs::write(&path, wav)?;
    let mut song = crate::song::Song::phrase_lab()?;
    song.apply(library::wav(&path)?)?;
    let snap = song.core.snapshot();
    let data = &snap.document().data().sampling;
    let z = data.maps()[0].zones()[0];
    let preview = Preview::new(z.sample(), z.settings(), MidiNote::new(72)?);
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let raw = AnalysisSource::Raw(z.sample()).capture(&snap, &cancel)?;
    assert!(raw.mono);
    assert_eq!(raw.rate.as_u32(), 24000);
    assert_eq!(raw.frames.len(), 4);
    let zone = AnalysisSource::Zone(data.maps()[0].id(), z.id(), MidiNote::new(72)?)
        .capture(&snap, &cancel)?;
    assert_eq!(zone.frames.len(), 2);
    assert_eq!(zone.frames[1], raw.frames[2]);
    let halfway = Preview::new(z.sample(), z.settings(), MidiNote::new(60)?)
        .unclipped(&snap, DeviceSampleRate::DVD_QUALITY)?
        .nth(1)
        .ok_or("half frame")?;
    assert_eq!(halfway, raw.frames[1].map(|x| x * 0.5));
    let output = preview
        .frames(&snap, DeviceSampleRate::DVD_QUALITY)?
        .collect::<Vec<_>>();
    let peak = 16384. / f32::from(i16::MAX);
    assert_eq!(output, [[0.; 2], [peak; 2], [-peak; 2], [0.; 2]]);
    assert_eq!(
        Preview::new(z.sample(), z.settings(), MidiNote::new(60)?)
            .frames(&snap, DeviceSampleRate::DVD_QUALITY)?
            .count(),
        8
    );
    std::fs::write(&path, b"invalid")?;
    assert!(library::wav(&path).is_err());
    Ok(())
}

#[test]
fn invalid_loop_does_not_change_the_document() -> Result<(), Error> {
    let mut song = crate::song::Song::phrase_lab()?;
    song.apply(library::tone()?)?;
    let before = song.core.snapshot();
    let sample = before.document().data().sampling.samples()[0].id();
    let region = SampleRegion::new(SampleFrame::new(0), SampleFrame::new(48001))?;
    let defaults = SampleDefaults::new(
        None,
        None,
        Some(SampleLoop::new(region, SampleFrameLength::new(0))),
    )?;
    assert!(
        song.apply(ProjectOperation::SetSampleDefaults { sample, defaults })
            .is_err()
    );
    assert_eq!(song.core.snapshot().revision(), before.revision());
    Ok(())
}

#[test]
fn preview_wraps_at_the_exclusive_end() -> Result<(), Error> {
    let mut song = crate::song::Song::phrase_lab()?;
    song.apply(library::tone()?)?;
    let snap = song.core.snapshot();
    let sample = &snap.document().data().sampling.samples()[0];
    let region = SampleRegion::new(SampleFrame::new(1), SampleFrame::new(4))?;
    let defaults = SampleDefaults::new(
        sample.defaults().root_key(),
        None,
        Some(SampleLoop::new(region, SampleFrameLength::new(0))),
    )?;
    let settings = library::settings(defaults, asset(&snap, sample)?.pcm_shape().ok_or("PCM")?)?;
    let output = Preview::new(sample.id(), settings, settings.root_key())
        .frames(&snap, DeviceSampleRate::DVD_QUALITY)?
        .take(7)
        .collect::<Vec<_>>();
    assert_eq!(output.len(), 7);
    assert_ne!(output[0], output[1]);
    assert_eq!(output[1..4], output[4..7]);
    Ok(())
}
