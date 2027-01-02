use super::*;
use pert_ui::{KeyAction, KeyCode, Point, PointerButton, PointerKind, Viewport, testing::Driver};

fn test_player(ui: &Runtime) -> timeline::Player {
    timeline::Player {
        controller: std::rc::Weak::new(),
        notice: crate::console::EditorStatus::new(ui, None, crate::console::Source::Audio),
    }
}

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
        let _tab = details.tab(&ui, key, &tabs::SharedTime::default(), &test_player(&ui))?;
    }
    Ok(())
}

fn passage(value: [f32; 2], against: Option<Arc<Selection>>) -> Selection {
    let mut samples = vec![[0.; 2]; 48_000];
    samples[16_000..16_002].fill(value);
    samples[32_000] = [0.2; 2];
    Selection {
        clip: readings::tests::capture(
            samples,
            Some(Song {
                first: 3,
                starts: vec![0],
            }),
        ),
        bounds: 4800..43200,
        channel: Channel::Left,
        against,
    }
}

#[test]
fn preview_subtracts_the_selected_frames_before_resampling_and_loops_only_them() -> Result<(), Error>
{
    use timeline::Listen::*;
    let a = passage([0.75, -0.5], None);
    let b = passage([1.25, -0.25], Some(Arc::new(a)));
    let audio = b.inspect()?.timeline;
    let rate = b.clip.rate;
    let excerpt = |source, repeat| {
        audio
            .excerpt(15_999..16_001, source, repeat)
            .ok_or("no excerpt")
    };
    assert_eq!(excerpt(A, false)?.playback(rate).last(), Some([0.75, -0.5]));
    assert_eq!(excerpt(B, false)?.playback(rate).last(), Some([1., -0.25]));
    let delta = excerpt(Delta, true)?;
    let expected = [[0.; 2], [0.5, 0.25]].repeat(3);
    assert_eq!(delta.playback(rate).take(6).collect::<Vec<_>>(), expected);
    assert!(audio.cursor_label(16_000, true).contains("+0.500000"));
    let silent = passage([0.5; 2], Some(Arc::new(passage([0.5; 2], None))));
    let null = silent
        .inspect()?
        .timeline
        .excerpt(15_999..16_003, Delta, true)
        .ok_or("no difference")?;
    assert!(
        null.playback(DeviceSampleRate::CD_QUALITY)
            .take(100)
            .all(|pair| pair == [0.; 2])
    );
    assert!(audio.excerpt(0..10, B, false).is_none());
    Ok(())
}

#[test]
fn partial_reference_has_no_difference_wave_or_preview() -> Result<(), Error> {
    let mut a = passage([0.; 2], None);
    a.bounds.end -= 1;
    let audio = passage([0.5; 2], Some(Arc::new(a))).inspect()?.timeline;
    assert!(audio.delta.is_none());
    assert!(
        audio
            .excerpt(5000..6000, timeline::Listen::Delta, false)
            .is_none()
    );
    Ok(())
}

#[test]
fn time_tools_select_zoom_pan_and_find_faults_in_capture_coordinates() -> Result<(), Error> {
    use timeline::Fault;
    let b = passage([1., 0.], Some(Arc::new(passage([0.5; 2], None))));
    let details = b.inspect()?;
    let audio = &details.timeline;
    assert!(audio.faults.contains(&(16_000, Fault::Clip)));
    assert_eq!(
        audio
            .faults
            .iter()
            .filter(|(_, kind)| *kind == Fault::Clip)
            .count(),
        1
    );
    assert!(
        audio
            .faults
            .iter()
            .any(|&(at, kind)| at >= 32_000 && kind == Fault::Jump)
    );
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(1100., 640., 1.)?)?;
    let player = test_player(&ui);
    let shared = tabs::SharedTime::default();
    let tab = details.tab(&ui, "time", &shared, &player)?;
    let root = ui.mount_tree(tab)?;
    Driver::new(&mut ui).settle()?;
    let time = shared.borrow().clone().ok_or("missing timeline")?;
    let wave = ui.find_descendant(&root, "interval-wave")?.ok_or("wave")?;
    let r = ui.bounds(&wave)?.ok_or("wave bounds")?;
    let point = |x| Point::new(r.x() + 8. + (r.width() - 16.) * x, r.y() + r.height() / 2.);
    Driver::new(&mut ui).drag(point(0.75)?, point(0.25)?)?;
    Driver::new(&mut ui).settle()?;
    assert_eq!(time.range.get()?, Some(14400..33601));
    ui.key_input(KeyCode::primary(), KeyAction::Press)?;
    Driver::new(&mut ui).pointer(point(0.5)?, PointerKind::Scroll(Point::new(0., -200.)?))?;
    ui.key_input(KeyCode::primary(), KeyAction::Release)?;
    Driver::new(&mut ui).settle()?;
    let (left, right) = time.link.window().get()?.bounds();
    assert!((right - left - 0.4).abs() < 1e-6);
    Driver::new(&mut ui).pointer(point(0.5)?, PointerKind::Scroll(Point::new(80., 0.)?))?;
    assert_ne!(left, time.link.window().get()?.bounds().0);
    let click = |ui: &mut Runtime, key: &str| -> Result<(), Error> {
        let control = ui
            .find_descendant(&root, key)?
            .ok_or_else(|| format!("Missing {key}"))?;
        let mut driver = Driver::new(ui);
        driver.click(&control)?;
        driver.settle()?;
        Ok(())
    };
    click(&mut ui, "time-reset")?;
    assert_eq!(time.range.get()?, None);
    click(&mut ui, "show-residual")?;
    assert!(time.delta.get()?);
    click(&mut ui, "next-fault")?;
    assert!(!time.delta.get()?);
    assert_eq!(time.link.cursor().get()?, Some(audio.seconds(16_000)));
    click(&mut ui, "previous-fault")?;
    assert!(
        time.link
            .cursor()
            .get()?
            .is_some_and(|t| t >= audio.seconds(32_000))
    );
    let _spectrogram = details.tab(&ui, "spectrogram", &shared, &player)?;
    assert_eq!(
        shared
            .borrow()
            .as_ref()
            .ok_or("link")?
            .link
            .cursor()
            .get()?,
        time.link.cursor().get()?
    );
    Ok(())
}

#[test]
fn overview_ruler_and_handles_share_the_inspected_interval() -> Result<(), Error> {
    let details = passage([1., 0.], None).inspect()?;
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(1024., 640., 1.)?)?;
    let shared = tabs::SharedTime::default();
    let player = test_player(&ui);
    for (tab, key) in [("time", "interval-wave"), ("spectrogram", "waterfall")] {
        let view = details.tab(&ui, tab, &shared, &player)?;
        let root = ui.mount_tree(view)?;
        Driver::new(&mut ui).settle()?;
        let time = shared.borrow().clone().ok_or("time")?;
        let wave = ui.find_descendant(&root, key)?.ok_or("scene")?;
        let r = ui.bounds(&wave)?.ok_or("bounds")?;
        assert!(r.height() >= 110.);
        let at = |x: f32, y: f32| Point::new(r.x() + 8. + (r.width() - 16.) * x, r.y() + y);
        let body = |x| at(x, r.height() / 2.);
        let map = |x| at(x, 15.);
        let ruler = |x| at(x, r.height() - 10.);
        let bounds = || time.link.window().get().map(|axis| axis.bounds());
        let click = |ui: &mut Runtime, key: &str| -> Result<(), Error> {
            let item = ui.find_descendant(&root, key)?.ok_or("tool")?;
            Driver::new(ui).click(&item)?;
            Driver::new(ui).settle()?;
            Ok(())
        };
        if tab == "time" {
            Driver::new(&mut ui).drag(body(0.25)?, body(0.75)?)?;
            Driver::new(&mut ui).settle()?;
            Driver::new(&mut ui).drag(body(0.25)?, body(0.5)?)?;
            Driver::new(&mut ui).settle()?;
            assert_eq!(time.range.get()?, Some(24000..33601));
            ui.key_input(KeyCode::ShiftLeft, KeyAction::Press)?;
            Driver::new(&mut ui).drag(body(0.5)?, body(0.25)?)?;
            assert_eq!(time.range.get()?, Some(23040..33601));
            Driver::new(&mut ui).drag(body(0.475)?, body(0.725)?)?;
            ui.key_input(KeyCode::ShiftLeft, KeyAction::Release)?;
            assert_eq!(time.range.get()?, Some(24000..33601));
            click(&mut ui, "time-zoom")?;
            assert_eq!(bounds()?, (0.5, time.audio.seconds(33601)));
            click(&mut ui, "time-fit")?;
        }
        assert_eq!(bounds()?, (0.1, 0.9));
        assert_eq!(time.range.get()?, Some(24000..33601));
        let base = ruler(0.5)?;
        Driver::new(&mut ui).drag(base, base.offset(0., -80.)?)?;
        Driver::new(&mut ui).settle()?;
        assert!((bounds()?.0 - 0.3).abs() < 1e-6);
        Driver::new(&mut ui).click_at(map(0.94)?)?;
        Driver::new(&mut ui).settle()?;
        assert!((bounds()?.0 - 0.5).abs() < 1e-6);
        Driver::new(&mut ui).drag(map(0.75)?, map(0.5)?)?;
        Driver::new(&mut ui).settle()?;
        assert!((bounds()?.0 - 0.3).abs() < 1e-6);
        let before = bounds()?;
        let mut d = Driver::new(&mut ui);
        d.pointer(map(0.5)?, PointerKind::Press(PointerButton::Primary))?;
        d.pointer(map(0.6)?, PointerKind::Move)?;
        assert_ne!(before, bounds()?);
        d.key(KeyCode::Escape)?;
        d.pointer(map(0.6)?, PointerKind::Release(PointerButton::Primary))?;
        assert_eq!(before, bounds()?);
        d.key(KeyCode::Home)?;
        d.settle()?;
        assert_eq!(bounds()?, (0.1, 0.9));
        d.pointer(body(0.5)?, PointerKind::Press(PointerButton::Primary))?;
        d.pointer(body(0.85)?, PointerKind::Move)?;
        assert_eq!(time.range.get()?, Some(33600..37441));
        d.key(KeyCode::Escape)?;
        d.pointer(body(0.85)?, PointerKind::Release(PointerButton::Primary))?;
        assert_eq!(time.range.get()?, Some(24000..33601));
        ui.key_input(KeyCode::primary(), KeyAction::Press)?;
        ui.key_input(KeyCode::Equal, KeyAction::Press)?;
        ui.key_input(KeyCode::Equal, KeyAction::Release)?;
        ui.key_input(KeyCode::primary(), KeyAction::Release)?;
        assert!((bounds()?.0 - 0.3).abs() < 1e-6);
        Driver::new(&mut ui).key(KeyCode::Home)?;
        ui.unmount(&root)?;
    }
    Ok(())
}
