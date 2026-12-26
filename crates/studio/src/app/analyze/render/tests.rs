use super::*;

#[test]
fn export_is_bound_to_the_note_and_refuses_overwrite() -> Result<(), Error> {
    let mut song = crate::song::Song::connection_lab().map_err(crate::document::app_error)?;
    let cable = song.case.take().ok_or("cable")?.cable;
    song.connect(cable).map_err(crate::document::app_error)?;
    let snapshot = song.core.snapshot();
    let instrument = InstrumentId::try_from(23)?;
    let rate = DeviceSampleRate::DVD_QUALITY;
    let request = Request::parse(instrument, "69", "96", "250", "125", rate)?;
    assert!(Request::parse(instrument, "69", "0", "250", "125", rate).is_err());
    assert!(Request::parse(instrument, "69", "96", "10001", "0", rate).is_err());
    assert!(request.render(&snapshot, &AtomicBool::new(true)).is_err());
    let clip = request.render(&snapshot, &AtomicBool::new(false))?;
    assert_eq!(clip.samples.len(), 18000);
    assert_eq!(clip.excerpt("0", "")?.playback(rate).count(), 18000);
    assert_eq!(clip.excerpt("125", "250")?.playback(rate).count(), 6000);
    assert!(clip.excerpt("250", "376").is_err());
    let meta: serde_json::Value = serde_json::from_str(&clip.json()?)?;
    assert_eq!(meta["note"]["expected_hz"], 440.);
    assert_eq!(meta["note"]["velocity"], 96.);
    assert_eq!(meta["measurements"]["tone"]["pitch"]["note"], "A4");
    assert_eq!(meta["note"]["release_frame"], 12032);
    assert_eq!(
        clip.excerpt("0", "")?
            .playback(DeviceSampleRate::CD_QUALITY)
            .count(),
        16538
    );
    let missing = Request {
        instrument: InstrumentId::try_from(999)?,
        ..request
    };
    assert!(missing.render(&snapshot, &AtomicBool::new(false)).is_err());
    assert_eq!(meta["note"]["revision"], snapshot.revision().to_string());
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("note.wav");
    {
        let _lab = crate::isolation::tests::Forced::enter();
        assert!(clip.save(&path).is_err() && !path.exists());
    }
    clip.save(&path)?;
    assert!(clip.save(&path).is_err());
    let bytes = std::fs::read(path)?;
    assert_eq!(&bytes[..4], b"RIFF");
    let offset = bytes.windows(4).position(|w| w == b"data").ok_or("data")? + 8;
    assert_eq!(bytes.len() - offset, 18000 * 8);
    assert!(
        bytes[offset..]
            .as_chunks::<4>()
            .0
            .iter()
            .zip(clip.samples.as_flattened())
            .all(|(a, b)| *a == b.to_le_bytes())
    );
    Ok(())
}

#[test]
fn replacing_then_switching_source_invalidates_both_completions() {
    let jobs = Cancellation::default();
    let first = Arc::new(AtomicBool::new(false));
    let second = Arc::new(AtomicBool::new(false));
    jobs.replace(first.clone());
    jobs.replace(second.clone());
    assert!(!second.load(Ordering::Acquire));
    assert!(first.load(Ordering::Acquire));
    jobs.cancel();
    assert!(second.load(Ordering::Acquire));
}

#[test]
fn rendered_bars_repeat_exactly_and_continue_each_other() -> Result<(), Error> {
    let song = crate::song::Song::mod_grid_lab().map_err(crate::document::app_error)?;
    let snapshot = song.core.snapshot();
    let rate = DeviceSampleRate::DVD_QUALITY;
    let render = |first: &str, count: &str| {
        bars::Bars::parse(first, count, rate)?.render(&snapshot, &AtomicBool::new(false))
    };
    let both = render("1", "2")?;
    assert_eq!(both.samples, render("1", "2")?.samples);
    assert!(both.samples.iter().flatten().any(|v| v.abs() > 0.01));
    let second = render("2", "1")?;
    let song = both.song.as_ref().ok_or("song")?;
    assert_eq!((song.first, song.starts.len()), (1, 2));
    assert_eq!(both.samples[song.starts[1]..], second.samples);
    assert!(second.label.contains("bars 2–2"));
    assert!(render("9999", "1").is_err());
    for (first, count) in [("0", "1"), ("1", "0"), ("x", "1")] {
        assert!(bars::Bars::parse(first, count, rate).is_err());
    }
    let cancelled = AtomicBool::new(true);
    assert!(
        bars::Bars::parse("1", "1", rate)?
            .render(&snapshot, &cancelled)
            .is_err()
    );
    Ok(())
}
