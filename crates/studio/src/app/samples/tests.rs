use super::*;
use perty_core::units::DeviceSampleRate;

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

fn region(start: u64, end: u64) -> Result<SampleRegion, Error> {
    Ok(SampleRegion::new(
        SampleFrame::new(start),
        SampleFrame::new(end),
    )?)
}

fn stereo() -> Result<CanonicalAsset, Error> {
    let shape = perty_project::assets::PcmShape::new(
        DeviceSampleRate::DVD_QUALITY.try_into()?,
        2.try_into()?,
        5.try_into()?,
    );
    Ok(CanonicalAsset::from_pcm(
        shape,
        &[0., 0., 0., -0.25, 0.5, 0.25, 0.125, 0., 0.0001, 0.],
    )?)
}

/// The File menu imports from outside Samples, which has already drawn its lists.
#[test]
fn a_file_imported_from_the_menu_shows_in_the_list() -> Result<(), Box<dyn std::error::Error>> {
    use crate::app::{
        commands, mount_with_commands,
        preview::Workspace,
        workspace::{Editor, Visit},
    };
    use pert_ui::testing::{Driver, Viewport};
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("pulse.wav");
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 48000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut wav = hound::WavWriter::create(&path, spec)?;
    for value in [0_i16, 9000, -9000, 0] {
        wav.write_sample(value)?;
    }
    wav.finalize()?;
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(1280., 820., 1.)?)?;
    let commands = commands::Commands::new(&mut ui)?;
    let song = crate::song::Song::phrase_lab().map_err(app_error)?;
    let root = mount_with_commands(
        &mut ui,
        Rc::new(std::cell::RefCell::new(song)),
        None,
        None,
        "import".into(),
        commands.clone(),
        None,
    )?;
    Driver::new(&mut ui).settle()?;
    let session = commands.session()?;
    let samples = session.samples.clone();
    let view = Editor::Preview(Workspace::Samples);
    session.nav.show(&mut ui, view, Visit::Open)?;
    Driver::new(&mut ui).settle()?;
    samples.import_file(&mut ui, &path).map_err(app_error)?;
    Driver::new(&mut ui).settle()?;
    let list = ui.find_descendant(&root, "sample-list")?.ok_or("list")?;
    let items = Driver::new(&mut ui).semantics(&list)?.items;
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].name.as_deref(), Some("pulse"));
    assert!(samples.import_file(&mut ui, dir.path()).is_err());
    Ok(())
}

#[test]
fn drag_crop_search_and_set_zone_gain_in_studio() -> Result<(), Box<dyn std::error::Error>> {
    use crate::app::{
        commands, mount_with_commands,
        preview::Workspace,
        workspace::{Editor, Visit},
    };
    use pert_ui::{
        Point,
        testing::{Driver, Viewport},
    };
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(1280., 820., 1.)?)?;
    let commands = commands::Commands::new(&mut ui)?;
    let mut song = crate::song::Song::phrase_lab().map_err(app_error)?;
    song.apply(library::tone().map_err(app_error)?)
        .map_err(app_error)?;
    let owner = Rc::new(std::cell::RefCell::new(song));
    let root = mount_with_commands(
        &mut ui,
        owner.clone(),
        None,
        None,
        "samples".into(),
        commands.clone(),
        None,
    )?;
    Driver::new(&mut ui).settle()?;
    commands
        .session()?
        .nav
        .show(&mut ui, Editor::Preview(Workspace::Samples), Visit::Open)?;
    Driver::new(&mut ui).settle()?;
    let find = |ui: &Runtime, key: &str| {
        ui.find_descendant(&root, key)
            .unwrap()
            .unwrap_or_else(|| panic!("missing {key}"))
    };
    let wave = ui.bounds(&find(&ui, "waveform"))?.ok_or("wave bounds")?;
    let at = |x: f32| Point::new(wave.x() + wave.width() * x, wave.center().y());
    Driver::new(&mut ui).drag(at(0.75)?, at(0.25)?)?;
    Driver::new(&mut ui).settle()?;
    let click = |ui: &mut Runtime, key: &str| -> Result<(), Box<dyn std::error::Error>> {
        let control = find(ui, key);
        let mut driver = Driver::new(ui);
        driver.click(&control)?;
        driver.settle()?;
        Ok(())
    };
    click(&mut ui, "crop")?;
    let snapshot = owner.borrow().core.snapshot();
    let data = &snapshot.document().data().sampling;
    assert_eq!(data.samples().len(), 2);
    assert_eq!(
        data.maps()[1].zones()[0].settings().region(),
        region(0, 24000).map_err(app_error)?
    );
    let search = find(&ui, "sample-search");
    Driver::new(&mut ui).replace_text(&search, "crop 48000")?;
    Driver::new(&mut ui).settle()?;
    let list = find(&ui, "sample-list");
    let items = Driver::new(&mut ui).semantics(&list)?.items;
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].name.as_deref(), Some(data.samples()[1].name()));
    let tabs = find(&ui, "sample-tabs-wave");
    Driver::new(&mut ui).click_item(&tabs, 1)?;
    Driver::new(&mut ui).settle()?;
    click(&mut ui, "find-loop")?;
    let fade = find(&ui, "loop-fade");
    Driver::new(&mut ui).replace_text(&fade, "32")?;
    Driver::new(&mut ui).settle()?;
    assert_eq!(
        owner.borrow().core.snapshot().revision(),
        snapshot.revision()
    );
    click(&mut ui, "auto-gain")?;
    click(&mut ui, "apply-zone")?;
    let after = owner.borrow().core.snapshot();
    let maps = after.document().data().sampling.maps();
    assert_eq!(maps[0], data.maps()[0]);
    let repeat = maps[1].zones()[0]
        .settings()
        .loop_region()
        .ok_or("proposed loop")?;
    assert_eq!(repeat.crossfade().as_u64(), 32);
    assert!(repeat.region().length().as_u64() < 24000);
    click(&mut ui, "append")?;
    click(&mut ui, "map-pads")?;
    let pads = owner.borrow().core.snapshot();
    let zones = pads.document().data().sampling.maps()[1].zones();
    assert_eq!(zones.len(), 2);
    assert_eq!(zones[1].settings().root_key().as_u8(), 70);
    assert!(maps[1].zones()[0].settings().gain().as_gain().as_f32() > 2.);
    Ok(())
}
mod processing;
mod sampling_tools;
mod waveform;

#[test]
fn echoing_map_plays_the_bound_patch_at_the_requested_velocity() -> Result<(), Error> {
    use perty_render::owned_patch::jobs::audition::{Audition, CutoffControls};
    let song = crate::song::Song::open_native(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../assets/examples/native-projects/echoing.ptz.zip"),
    )?;
    let snap = song.core.snapshot();
    let data = snap.document().data();
    let map = data
        .sampling
        .maps()
        .iter()
        .find(|m| m.name() == "spliffclap2")
        .ok_or("clap")?;
    let options = audition::bindings(&snap, map.id());
    let [(target, _)] = options.as_slice() else {
        return Err("Expected one instrument".into());
    };
    let ui = crate::test_runtime();
    let cursor = audition::Cursor {
        id: map.id(),
        note: ui.signal("60".into()),
        velocity: ui.signal("0.4".into()),
        target: ui.signal(*target),
        pads: ui.signal(true),
    };
    let note = MidiNote::new(60)?;
    let hit = cursor.hit(&snap, note)?;
    let (id, velocity) = hit.patch.ok_or("instrument")?;
    assert_eq!(velocity.as_u8(), 51);
    let mut plan = Audition::prepare(
        &snap,
        id,
        note,
        DeviceSampleRate::DVD_QUALITY,
        CutoffControls::Available,
    )?;
    plan.press_at(perty_core::midi::MidiChannel::CH1, velocity)?;
    let mut pcm = [0.; 512];
    plan.render(&mut pcm)?;
    assert_eq!(
        plan.sample_positions().next().ok_or("sample")?.0,
        map.zones()[0].sample()
    );
    assert!(pcm.iter().any(|v| *v != 0.));
    plan.release()?;
    plan.render(&mut pcm)?;
    cursor.velocity.set("0".into())?;
    assert!(cursor.hit(&snap, note).is_err());
    cursor.target.set(audition::Target::Source)?;
    assert!(cursor.hit(&snap, note)?.patch.is_none());
    Ok(())
}

#[test]
fn pad_banks_reach_every_midi_key_without_wrapping() -> Result<(), Error> {
    use pert_ui::KeyCode::*;
    for n in 0..=127 {
        let key = MidiNote::new(n)?;
        assert_eq!(pads::bank(key), n / 16 * 16);
        assert_eq!(pads::step(key, PageDown).is_some(), n >= 16);
        assert_eq!(pads::step(key, PageUp).is_some(), n < 112);
        assert_eq!(pads::step(key, ArrowLeft).is_some(), n % 4 != 0);
        assert_eq!(pads::step(key, ArrowRight).is_some(), n % 4 != 3);
        assert_eq!(pads::step(key, ArrowUp).is_some(), n % 16 < 12);
        assert_eq!(pads::step(key, ArrowDown).is_some(), n % 16 >= 4);
    }
    Ok(())
}
