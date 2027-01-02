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
        bars::Bars::parse(first, count, None, rate)?.render(&snapshot, &AtomicBool::new(false))
    };
    let both = render("1", "2")?;
    assert_eq!(both.samples, render("1", "2")?.samples);
    assert!(both.samples.iter().flatten().any(|v| v.abs() > 0.01));
    let second = render("2", "1")?;
    let song = both.song.as_ref().ok_or("song")?;
    assert_eq!((song.first, song.starts.len()), (1, 2));
    assert_eq!(both.samples[song.starts[1]..], second.samples);
    assert!(second.label.contains("bars 2–2"));
    // A bar of 2/4 is half as long.
    let mut short = snapshot.document().candidate();
    short.transport.default_meter =
        crate::app::arrangement::meter::parse("2/4").map_err(crate::document::app_error)?;
    let short = crate::song::Song::of(short).map_err(crate::document::app_error)?;
    let halves = bars::Bars::parse("1", "2", None, rate)?
        .render(&short.core.snapshot(), &AtomicBool::new(false))?;
    let halves = halves.song.as_ref().ok_or("song")?;
    assert_eq!(halves.starts[1] * 2, song.starts[1]);
    assert!(render("9999", "1").is_err());
    for (first, count) in [("0", "1"), ("1", "0"), ("x", "1")] {
        assert!(bars::Bars::parse(first, count, None, rate).is_err());
    }
    let cancelled = AtomicBool::new(true);
    assert!(
        bars::Bars::parse("1", "1", None, rate)?
            .render(&snapshot, &cancelled)
            .is_err()
    );
    Ok(())
}

fn report(clip: &Arc<Clip>, against: &Arc<Clip>) -> Result<serde_json::Value, Error> {
    let whole = |clip: &Arc<Clip>, against| super::detail::Selection {
        clip: clip.clone(),
        channel: Channel::Mid,
        bounds: 0..clip.samples.len(),
        against,
    };
    whole(clip, Some(Arc::new(whole(against, None)))).report(50, true)
}

#[test]
fn an_instrument_that_is_not_placed_is_no_source() -> Result<(), Error> {
    let song = crate::song::Song::mod_grid_lab().map_err(crate::document::app_error)?;
    let snapshot = song.core.snapshot();
    let channels = |snapshot: &ProjectSnapshot| {
        let sources = bars::sources(snapshot).into_iter();
        sources
            .filter(|(target, _)| matches!(target, ObservationTarget::InstrumentChannel { .. }))
            .count()
    };
    assert_eq!(
        channels(&snapshot),
        snapshot.document().data().instruments.len()
    );
    let mut data = snapshot.document().data().clone();
    let id = data.instruments[0].id;
    assert!(bars::placed(&data, id));
    data.placements.clear();
    assert!(!bars::placed(&data, id));
    Ok(())
}

#[test]
fn one_signal_of_the_arrangement_renders_by_itself() -> Result<(), Error> {
    let song = crate::song::Song::mod_grid_lab().map_err(crate::document::app_error)?;
    let snapshot = song.core.snapshot();
    let rate = DeviceSampleRate::DVD_QUALITY;
    let render = |source: Option<ObservationTarget>| {
        bars::Bars::parse("5", "2", source, rate)?.render(&snapshot, &AtomicBool::new(false))
    };
    let sources = bars::sources(&snapshot);
    let output = render(None)?;
    let mut heard = 0;
    for (target, name) in &sources {
        let clip = render(Some(target.clone()))?;
        assert_eq!(clip.samples.len(), output.samples.len(), "{name}");
        assert!(clip.label.contains(name.as_str()));
        assert_eq!(clip.song, output.song);
        let report = self::report(&clip, &output)?;
        if is_control(target) {
            assert!(report["tone"].is_null() && report["lufs"].is_null());
            assert_eq!(
                report["curve"]["mean"].as_array().map(Vec::len),
                Some(50),
                "{name}"
            );
            // The output is sound and has no values to compare with.
            assert!(report["change_from_reference"]["same_place"].is_null());
            let turned = self::report(&output, &clip)?;
            assert!(turned["reference"]["control"].is_object(), "{name}");
            assert!(turned["reference"]["rms_dbfs"].is_null());
            let change = turned["change_from_reference"].as_object();
            assert_eq!(change.map(serde_json::Map::len), Some(1), "{name}");
            let export: serde_json::Value = serde_json::from_str(&clip.json()?)?;
            assert!(export["peak_dbfs"].is_null());
        } else {
            assert!(report["control"].is_null());
            heard += usize::from(clip.samples.iter().flatten().any(|v| v.abs() > 0.01));
        }
    }
    assert!(heard > 0, "no channel is heard by itself");

    let (lfo, name) = (sources.iter())
        .find(|(target, name)| is_control(target) && name.contains(" · LFO · "))
        .ok_or("LFO")?;
    let clip = render(Some(lfo.clone()))?;
    let values = report(&clip, &render(Some(lfo.clone()))?)?;
    assert_eq!(
        values["change_from_reference"]["same_place"]["identical"],
        true
    );
    let control = &values["control"];
    let of = |key: &str| control[key].as_f64().unwrap_or(f64::NAN);
    assert!(
        of("low") >= -1. && of("high") <= 1. && of("high") - of("low") > 0.5,
        "{name}: {control}"
    );

    let gone = ObservationTarget::ModGridSignal {
        node: perty_project::identity::NodeId::try_from(9999)?,
        output: perty_project::values::PortKey::try_from("out".to_owned())?,
        track: None,
    };
    assert!(render(Some(gone)).is_err());
    Ok(())
}

#[test]
fn a_note_is_rendered_with_the_mod_grids_of_the_arrangement() -> Result<(), Error> {
    let song = crate::song::Song::mod_grid_lab().map_err(crate::document::app_error)?;
    let mut data = song.core.snapshot().document().candidate();
    // The note is played on the instrument's first track.
    let first = (data
        .tracks
        .iter()
        .map(perty_project::document::Track::id)
        .min())
    .ok_or("track")?;
    for grid in &mut data.mod_grids {
        let mut moved = grid.data().clone();
        moved.assigned_tracks = vec![first];
        *grid = moved.try_into()?;
    }
    let snapshot = crate::document::open_core(data, song.core.snapshot().assets().clone())
        .map_err(crate::document::app_error)?
        .snapshot();
    let rate = DeviceSampleRate::DVD_QUALITY;
    let render = |snapshot: &ProjectSnapshot, instrument| {
        Request::parse(instrument, "60", "100", "1500", "500", rate)?
            .render(snapshot, &AtomicBool::new(false))
    };
    let mut data = snapshot.document().data().clone();
    // The same path through the arrangement, with grids that reach nothing.
    for grid in &mut data.mod_grids {
        let mut idle = grid.data().clone();
        idle.edges.clear();
        *grid = idle.try_into()?;
    }
    let idle = crate::document::open_core(data, snapshot.assets().clone())
        .map_err(crate::document::app_error)?
        .snapshot();
    let mut changed = 0;
    for instrument in &snapshot.document().data().instruments {
        let clip = render(&snapshot, instrument.id)?;
        assert_eq!(clip.samples.len(), 96_000, "{}", instrument.name);
        assert_eq!(clip.samples, render(&snapshot, instrument.id)?.samples);
        let meta: serde_json::Value = serde_json::from_str(&clip.json()?)?;
        let path = meta["note"]["signal_path"].as_str().ok_or("path")?;
        assert!(path.contains("Mod Grids"), "{path}");
        let release = meta["note"]["release_frame"].as_u64().ok_or("release")?;
        assert!((72_000..72_100).contains(&release), "{release}");
        changed += usize::from(render(&idle, instrument.id)?.samples != clip.samples);
    }
    assert!(changed > 0, "the grids change no note");
    let request = Request::parse(
        snapshot.document().data().instruments[0].id,
        "60",
        "100",
        "1500",
        "500",
        rate,
    )?;
    assert!(request.render(&snapshot, &AtomicBool::new(true)).is_err());
    Ok(())
}
