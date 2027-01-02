use super::*;
use crate::{
    app::{
        commands, mount_with_commands,
        preview::Workspace,
        workspace::{Editor, Visit},
    },
    song::Song,
};
use pert_ui::{
    InspectValue, KeyAction, KeyCode, Point, PointerButton, PointerKind, ThemeMode, testing::*,
};
type TestResult = Result<(), Box<dyn std::error::Error>>;

fn fixture() -> Result<Song, Error> {
    let mut song = Song::phrase_lab()?;
    let shape = perty_project::assets::PcmShape::new(
        DeviceSampleRate::DVD_QUALITY.try_into()?,
        1.try_into()?,
        48000.try_into()?,
    );
    let values: Vec<_> = (0..48000_u16)
        .map(|i| {
            let t = f32::from(i) / 48000.;
            let envelope = if t < 0.33 {
                (1. - t * 3.).powi(2)
            } else if t > 0.67 {
                (1. - (t - 0.67) * 3.) * 0.75
            } else {
                0.
            };
            envelope * (t * std::f32::consts::TAU * 180.).sin()
        })
        .collect();
    song.apply(library::create(
        CanonicalAsset::from_pcm(shape, &values)?,
        "Double pulse".into(),
        SampleOrigin::Generated {},
        MidiNote::new(60)?,
    )?)?;
    let id = song.core.snapshot().document().data().sampling.samples()[0].id();
    song.apply(ProjectOperation::SetSampleDefaults {
        sample: id,
        defaults: SampleDefaults::new(
            Some(MidiNote::new(60)?),
            None,
            Some(SampleLoop::new(
                region(4800, 43200)?,
                SampleFrameLength::new(64),
            )),
        )?,
    })?;
    Ok(song)
}

fn mount(
    width: f32,
    height: f32,
    mode: ThemeMode,
) -> Result<(Runtime, WidgetId), Box<dyn std::error::Error>> {
    let (ui, root, _) = mount_session(width, height, mode)?;
    Ok((ui, root))
}

fn mount_session(
    width: f32,
    height: f32,
    mode: ThemeMode,
) -> Result<(Runtime, WidgetId, Rc<crate::app::Session>), Box<dyn std::error::Error>> {
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(width, height, 1.)?)?;
    ui.theme().set_mode(mode)?;
    let commands = commands::Commands::new(&mut ui)?;
    let root = mount_with_commands(
        &mut ui,
        Rc::new(std::cell::RefCell::new(fixture().map_err(app_error)?)),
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
    Ok((ui, root, commands.session()?))
}

fn prop(ui: &Runtime, name: &str) -> Option<String> {
    let wave = ui
        .inspect()
        .components
        .into_iter()
        .find(|c| c.key == "waveform")
        .unwrap();
    match wave.details.properties.get(name) {
        Some(InspectValue::Text(v)) => Some(v.clone()),
        _ => None,
    }
}

fn capture(ui: &mut Runtime, name: &str) -> TestResult {
    if let Some(dir) = std::env::var_os("STUDIO_WAVE_CAPTURES") {
        ui.set_capture_support(true);
        let window = ui.primary_window();
        let pending = ui.request_capture(CaptureRequest::new(CaptureTarget::window(&window)));
        Driver::new(ui).settle()?;
        CpuRenderer::new().serve_captures(ui);
        std::fs::write(
            std::path::Path::new(&dir).join(format!("{name}.png")),
            pending.try_reply()?.value?.image.encode_png(),
        )?;
    }
    Ok(())
}

#[test]
fn silent_selection_and_loop_in_both_themes() -> TestResult {
    for (width, height, mode, name) in [
        (1920., 1080., ThemeMode::Dark, "wave-dark"),
        (1280., 820., ThemeMode::Light, "wave-light"),
    ] {
        let (mut ui, root) = mount(width, height, mode)?;
        let wave = ui.find_descendant(&root, "waveform")?.ok_or("wave")?;
        let rect = ui.bounds(&wave)?.ok_or("waveform bounds")?;
        let at = |x: f32| Point::new(rect.x() + rect.width() * x, rect.center().y());
        Driver::new(&mut ui).drag(at(0.375)?, at(0.625)?)?;
        capture(&mut ui, name)?;
        assert_eq!(prop(&ui, "selection").as_deref(), Some("18000..30000"));
        assert_eq!(prop(&ui, "loop").as_deref(), Some("4800..43200"));
        assert!(ui.find_descendant(&root, "sample-inspector")?.is_none());
        assert!(ui.find_descendant(&root, "pcm-plot")?.is_some());
        {
            let scroll = ui
                .bounds(&ui.find_descendant(&root, "wave-scroll")?.ok_or("scroll")?)?
                .ok_or("viewport")?;
            for key in ["selection-group", "process-group", "loop-group", "defaults"] {
                let b = ui
                    .bounds(&ui.find_descendant(&root, key)?.ok_or(key)?)?
                    .ok_or("group bounds")?;
                assert!(
                    b.x() >= scroll.x()
                        && b.y() >= scroll.y()
                        && b.x() + b.width() <= scroll.x() + scroll.width() + 1.
                        && b.y() + b.height() <= scroll.y() + scroll.height() + 1.,
                    "{key} {b:?} outside {scroll:?}"
                );
                assert!(
                    scroll.height() - b.height() <= 12.,
                    "Unused space below {key}: {b:?} in {scroll:?}"
                );
            }
            let divider = Point::new(
                rect.center().x(),
                (rect.y() + rect.height() + scroll.y()) / 2.,
            )?;
            Driver::new(&mut ui).drag(divider, divider.offset(0., 35.)?)?;
            let resized = ui.bounds(&wave)?.ok_or("resized waveform")?;
            assert!(resized.height() > rect.height() + 20.);
            assert_eq!(prop(&ui, "selection").as_deref(), Some("18000..30000"));
        }
    }
    Ok(())
}

#[test]
fn drag_edges_cross_escape_type_and_zoom() -> TestResult {
    let (mut ui, root) = mount(1280., 820., ThemeMode::Dark)?;
    let find = |ui: &Runtime, key: &str| ui.find_descendant(&root, key).unwrap().unwrap();
    let rect = ui.bounds(&find(&ui, "waveform"))?.ok_or("wave bounds")?;
    let at = |x: f32| Point::new(rect.x() + rect.width() * x, rect.center().y());
    let check =
        |ui: &Runtime, expected: &str| assert_eq!(prop(ui, "selection").as_deref(), Some(expected));
    for (from, to, expected) in [
        (0.25, 0.75, "12000..36000"),
        (0.25, 0.125, "6000..36000"),
        (0.75, 0.625, "6000..30000"),
        (0.125, 0.875, "30000..42000"),
    ] {
        Driver::new(&mut ui).drag(at(from)?, at(to)?)?;
        check(&ui, expected);
    }
    ui.native_modifiers(pert_ui::Modifiers {
        shift: true,
        ..Default::default()
    })?;
    Driver::new(&mut ui).drag(at(0.625)?, at(0.875)?)?;
    check(&ui, "31200..42000");
    Driver::new(&mut ui).drag(at(0.65)?, at(0.4)?)?;
    ui.native_modifiers(pert_ui::Modifiers::default())?;
    check(&ui, "30000..42000");
    let near = at(0.625)?.offset(5., 0.)?;
    Driver::new(&mut ui).click_at(near)?;
    Driver::new(&mut ui).settle()?;
    check(&ui, "30000..42000");
    let primary = PointerButton::Primary;
    Driver::new(&mut ui).pointer(at(0.25)?, PointerKind::Press(primary))?;
    Driver::new(&mut ui).pointer(at(0.5)?, PointerKind::Move)?;
    check(&ui, "12000..24000");
    Driver::new(&mut ui).pointer(at(0.25)?, PointerKind::Release(primary))?;
    check(&ui, "30000..42000");
    Driver::new(&mut ui).pointer(at(0.875)?, PointerKind::Press(primary))?;
    Driver::new(&mut ui).pointer(at(0.75)?, PointerKind::Move)?;
    check(&ui, "30000..36000");
    ui.key_input(KeyCode::Escape, KeyAction::Press)?;
    ui.key_input(KeyCode::Escape, KeyAction::Release)?;
    Driver::new(&mut ui).pointer(at(0.75)?, PointerKind::Release(primary))?;
    check(&ui, "30000..42000");
    for (key, value, expected) in [
        ("crop-start", "43000", None),
        ("crop-end", "49000", None),
        ("crop-start", "100", None),
        ("crop-end", "1100", Some("100..1100")),
    ] {
        let field = find(&ui, key);
        Driver::new(&mut ui).replace_text(&field, value)?;
        Driver::new(&mut ui).settle()?;
        assert_eq!(prop(&ui, "selection").as_deref(), expected);
    }
    for (key, expected) in [
        ("wave-in", "0..24000"),
        ("wave-out", "0..48000"),
        ("wave-in", "0..24000"),
        ("wave-fit", "0..48000"),
        ("select-all", "0..48000"),
    ] {
        let button = find(&ui, key);
        Driver::new(&mut ui).click(&button)?;
        Driver::new(&mut ui).settle()?;
        assert_eq!(prop(&ui, "window").as_deref(), Some(expected));
    }
    check(&ui, "0..48000");
    Ok(())
}

#[test]
fn overview_and_ruler_navigate_without_changing_selection() -> TestResult {
    let (mut ui, root) = mount(1920., 1080., ThemeMode::Dark)?;
    let rect = ui
        .bounds(&ui.find_descendant(&root, "waveform")?.ok_or("wave")?)?
        .ok_or("bounds")?;
    let at = |x: f32, y: f32| Point::new(rect.x() + x * rect.width(), rect.y() + y);
    let ruler = rect.height() - 12.;
    Driver::new(&mut ui).drag(
        at(0.375, rect.height() / 2.)?,
        at(0.625, rect.height() / 2.)?,
    )?;
    Driver::new(&mut ui).drag(at(0.5, ruler)?, at(0.5, ruler - 80.)?)?;
    assert_eq!(prop(&ui, "window").as_deref(), Some("12000..36000"));
    capture(&mut ui, "wave-zoom")?;
    Driver::new(&mut ui).drag(at(0.5, 12.)?, at(0.75, 12.)?)?;
    assert_eq!(prop(&ui, "window").as_deref(), Some("24000..48000"));
    Driver::new(&mut ui).click_at(at(0.125, 12.)?)?;
    Driver::new(&mut ui).settle()?;
    assert_eq!(prop(&ui, "window").as_deref(), Some("0..24000"));
    Driver::new(&mut ui).drag(at(0.75, ruler)?, at(0.5, ruler)?)?;
    assert_eq!(prop(&ui, "window").as_deref(), Some("6000..30000"));
    Driver::new(&mut ui).key(KeyCode::Home)?;
    assert_eq!(prop(&ui, "window").as_deref(), Some("0..48000"));
    assert_eq!(prop(&ui, "selection").as_deref(), Some("18000..30000"));
    Ok(())
}

#[test]
fn small_pinch_events_accumulate_at_single_frame_zoom() -> TestResult {
    let (mut ui, root) = mount(1280., 820., ThemeMode::Light)?;
    let rect = ui
        .bounds(&ui.find_descendant(&root, "waveform")?.ok_or("wave")?)?
        .ok_or("bounds")?;
    let at = rect.center();
    let mut pinch = |factor| -> TestResult {
        Driver::new(&mut ui)
            .pointer(at, PointerKind::Pinch(pert_ui::Magnification::new(factor)?))?;
        Ok(())
    };
    for _ in 0..16 {
        pinch(2.)?;
    }
    for _ in 0..10 {
        pinch(0.95)?;
    }
    Driver::new(&mut ui).settle()?;
    assert_eq!(prop(&ui, "window").as_deref(), Some("23999..24001"));
    Ok(())
}

#[test]
fn playhead_tracks_only_the_visible_sample_and_keys_play_the_patch() -> TestResult {
    let (mut ui, root, session) = mount_session(1920., 1080., ThemeMode::Dark)?;
    let id = session.samples.selection.get().sample.ok_or("sample")?;
    let wave = ui.find_descendant(&root, "waveform")?.ok_or("wave")?;
    let rect = ui.bounds(&wave)?.ok_or("bounds")?;
    let at = |x: f32| Point::new(rect.x() + rect.width() * x, rect.center().y());
    Driver::new(&mut ui).drag(at(0.25)?, at(0.75)?)?;
    let left = at(0.25)?.offset(-4., 0.)?;
    Driver::new(&mut ui).drag(left, at(0.)?)?;
    assert_eq!(prop(&ui, "selection").as_deref(), Some("0..36000"));
    for frame in [12000, 24000] {
        session
            .audition
            .simulate_sample_head(Some((id, SampleFrame::new(frame))))?;
        Driver::new(&mut ui).settle()?;
        assert_eq!(prop(&ui, "playhead"), Some(frame.to_string()));
    }
    capture(&mut ui, "wave-playhead")?;
    for state in [
        Some((SampleId::try_from(id.as_u64() + 1)?, SampleFrame::new(0))),
        None,
    ] {
        session.audition.simulate_sample_head(state)?;
        Driver::new(&mut ui).settle()?;
        assert_eq!(prop(&ui, "playhead"), None);
    }
    session
        .audition
        .simulate_preview_loop(Some((id, region(0, 48000).map_err(app_error)?)))?;
    Driver::new(&mut ui).settle()?;
    assert_eq!(prop(&ui, "loop").as_deref(), Some("0..48000"));
    capture(&mut ui, "wave-repeat")?;
    session.audition.simulate_preview_loop(None)?;
    Driver::new(&mut ui).settle()?;
    assert_eq!(prop(&ui, "loop").as_deref(), Some("4800..43200"));
    ui.key_input(KeyCode::KeyZ, KeyAction::Press)?;
    assert_eq!(
        session.audition.held(),
        session
            .instruments
            .target()
            .get()?
            .map(|id| (id, MidiNote::C4))
    );
    ui.key_input(KeyCode::KeyX, KeyAction::Press)?;
    ui.key_input(KeyCode::KeyZ, KeyAction::Release)?;
    assert!(session.audition.held().is_some());
    ui.key_input(KeyCode::KeyX, KeyAction::Release)?;
    assert!(session.audition.held().is_none());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !session.audition.status().get()?.contains("Released") {
        assert!(
            std::time::Instant::now() < deadline,
            "{}",
            session.audition.status().get()?
        );
        Driver::new(&mut ui).settle()?;
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    ui.key_input(KeyCode::KeyZ, KeyAction::Press)?;
    let (instrument, note) = session.audition.held().expect("held before panic");
    session.audition.stop()?;
    while !session.audition.press(instrument, note)? {
        assert!(std::time::Instant::now() < deadline);
        Driver::new(&mut ui).settle()?;
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    ui.key_input(KeyCode::KeyZ, KeyAction::Release)?;
    assert_eq!(session.audition.held(), Some((instrument, note)));
    session.audition.pointer_up()?;
    Ok(())
}

#[test]
fn drum_pads_share_the_map_cursor_and_preserve_zone_drafts() -> TestResult {
    let (mut ui, root, session) = mount_session(1280., 820., ThemeMode::Dark)?;
    let find = |ui: &Runtime, key: &str| {
        ui.find_descendant(&root, key)
            .unwrap()
            .unwrap_or_else(|| panic!("missing {key}"))
    };
    let tabs = find(&ui, "sample-tabs-wave");
    Driver::new(&mut ui).click_item(&tabs, 1)?;
    Driver::new(&mut ui).settle()?;
    let editor = &session.samples;
    let id = editor.selection.get().map.ok_or("map")?;
    let cursor = editor.cursors.borrow()[&id].clone();
    assert_eq!(cursor.target.get()?, audition::Target::Source);
    let select = find(&ui, "map-view");
    let mut driver = Driver::new(&mut ui);
    let control = driver.exposed_part(&select, "control")?;
    let options = driver.exposed_part(&select, "options")?;
    driver.click(&control)?;
    driver.click_item(&options, 1)?;
    driver.settle()?;
    assert!(cursor.pads.get()?);
    capture(&mut ui, "drum-pads")?;
    let rect = ui.bounds(&find(&ui, "zone-map"))?.ok_or("plot")?;
    let xy = Point::new(
        rect.x() + rect.width() / 8.,
        rect.y() + rect.height() * 0.875,
    )?;
    Driver::new(&mut ui).click_at(xy)?;
    Driver::new(&mut ui).settle()?;
    assert_eq!(cursor.note.get()?, "48");
    Driver::new(&mut ui).key(KeyCode::ArrowRight)?;
    Driver::new(&mut ui).settle()?;
    assert_eq!(cursor.note.get()?, "49");
    let next = find(&ui, "bank-next");
    Driver::new(&mut ui).click(&next)?;
    Driver::new(&mut ui).settle()?;
    assert_eq!(cursor.note.get()?, "65");
    let low = find(&ui, "low");
    Driver::new(&mut ui).replace_text(&low, "66")?;
    Driver::new(&mut ui).settle()?;
    Driver::new(&mut ui).click(&next)?;
    Driver::new(&mut ui).settle()?;
    assert_eq!(cursor.note.get()?, "65");
    assert!(editor.status.get()?.contains("Apply or revert"));
    let tabs = find(&ui, "sample-tabs-map");
    Driver::new(&mut ui).click_item(&tabs, 0)?;
    Driver::new(&mut ui).settle()?;
    assert!(editor.selection.get().mapping);
    assert!(editor.check_draft().is_err());
    let apply = find(&ui, "apply-zone");
    Driver::new(&mut ui).click(&apply)?;
    Driver::new(&mut ui).settle()?;
    Driver::new(&mut ui).click_at(xy)?;
    Driver::new(&mut ui).settle()?;
    assert_eq!(cursor.note.get()?, "64");
    assert!(editor.selection.get().zone.is_none());
    assert!(ui.find_descendant(&root, "apply-zone")?.is_none());
    ui.set_viewport(Viewport::new(900., 600., 1.25)?)?;
    Driver::new(&mut ui).settle()?;
    capture(&mut ui, "drum-pads-compact")?;
    cursor.pads.set(false)?;
    Driver::new(&mut ui).settle()?;
    assert_eq!(cursor.note.get()?, "64");
    Ok(())
}
