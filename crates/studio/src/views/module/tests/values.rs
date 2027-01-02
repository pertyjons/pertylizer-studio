use super::*;

#[test]
fn reset_restores_the_registered_default_whatever_the_card_opened_with() -> Result<(), Error> {
    let mut configuration = configuration("compressor")?;
    configuration["ratio"] = json!(17.5);
    let (song, node) = document("compressor", &configuration)?;
    let default = parameter_domains::field("compressor", "/ratio")
        .and_then(|d| d.default_at(0))
        .ok_or("default")?;
    let mut mounted = mount(&song, &node)?;
    let knob = mounted.part("content", "ratio", "knob")?;
    mounted.ui.focus(&knob)?;
    Driver::new(&mut mounted.ui).key(KeyCode::Backspace)?;
    assert_eq!(
        read_back(&song, &node, "/ratio")?,
        serde_json::from_str::<Value>(default)?
    );
    // The picker offers what differs from its default and names both values.
    let offered = super::super::ModuleSpec::read(&node)?.resets();
    let ratio = offered.iter().find(|f| f.path == "/ratio").ok_or("ratio")?;
    assert_eq!(ratio.detail, "17.5:1 → 4:1");
    Ok(())
}

#[test]
fn integers_keep_their_travel_and_every_digit() -> Result<(), Error> {
    let (song, node) = document("random_gates", &configuration("random_gates")?)?;
    let mut mounted = mount(&song, &node)?;
    for (side, token) in [
        ("content", "16777216"),
        ("tree", "16777217"),
        ("content", "4294967295"),
    ] {
        mounted.enter(side, "seed", token)?;
        assert_eq!(
            read_back(&song, &node, "/seed")?.as_u64(),
            Some(token.parse()?)
        );
    }
    // Unison's preferred travel is 1–7, a short count on a stepped dial.
    // Arrows stay inside it and typing may leave it.
    let mut configuration = configuration("oscillator")?;
    configuration["unison_voices"] = json!(7);
    let (song, node) = document("oscillator", &configuration)?;
    let mut mounted = mount(&song, &node)?;
    let knob = mounted.part("content", "unison_voices", "knob")?;
    mounted.ui.focus(&knob)?;
    let mut driver = Driver::new(&mut mounted.ui);
    driver.key(KeyCode::ArrowUp)?;
    assert_eq!(read_back(&song, &node, "/unison_voices")?, 7);
    Driver::new(&mut mounted.ui).key(KeyCode::ArrowDown)?;
    assert_eq!(read_back(&song, &node, "/unison_voices")?, 6);
    // A drag visits whole values only, and Backspace restores the default.
    let bounds = mounted.ui.bounds(&knob)?.ok_or("knob bounds")?;
    let centre = bounds.center();
    pointer(
        &mut mounted.ui,
        centre,
        PointerKind::Press(PointerButton::Primary),
    )?;
    let mut seen = BTreeSet::new();
    for step in 1..=12 {
        let at = centre.offset(0., 6.0 * step as f32)?;
        pointer(&mut mounted.ui, at, PointerKind::Move)?;
        let Some(SemanticValue::Text(shown)) = mounted.text("content", "unison_voices")? else {
            return Err("unison readout".into());
        };
        seen.insert(shown.parse::<i64>()?);
    }
    let end = centre.offset(0., 72.0)?;
    pointer(
        &mut mounted.ui,
        end,
        PointerKind::Release(PointerButton::Primary),
    )?;
    assert!(
        seen.len() > 1 && seen.iter().all(|v| (1..=7).contains(v)),
        "{seen:?}"
    );
    let dragged = read_back(&song, &node, "/unison_voices")?;
    assert!(dragged.is_i64() && dragged.as_i64() < Some(6), "{dragged}");
    mounted.ui.focus(&knob)?;
    let mut driver = Driver::new(&mut mounted.ui);
    driver.key(KeyCode::ArrowUp)?;
    driver.key(KeyCode::ArrowUp)?;
    let moved = read_back(&song, &node, "/unison_voices")?;
    Driver::new(&mut mounted.ui).key(KeyCode::Backspace)?;
    let default = super::super::field::read(ParameterOwner::Native(&definition(
        "oscillator",
        &configuration,
    )?))?
    .into_iter()
    .find(|field| field.path == "/unison_voices")
    .ok_or("unison field")?
    .reset;
    assert_ne!(moved, default);
    assert_eq!(read_back(&song, &node, "/unison_voices")?, default);
    mounted.enter("content", "unison_voices", "12")?;
    assert_eq!(read_back(&song, &node, "/unison_voices")?, 12);
    // Reopened with a value beyond the declared travel, it is still a dial.
    let mut configuration = configuration.clone();
    configuration["unison_voices"] = json!(200);
    let (song, node) = document("oscillator", &configuration)?;
    let mounted = mount(&song, &node)?;
    mounted.part("content", "unison_voices", "knob")?;
    Ok(())
}

#[test]
fn typed_numbers_are_kept_exactly_and_invalid_ones_refused() -> Result<(), Error> {
    let (song, node) = document("envelope", &configuration("envelope")?)?;
    let mut mounted = mount(&song, &node)?;
    mounted.enter("tree", "attack", "1.2345678e30")?;
    for side in ["content", "tree"] {
        assert_eq!(
            mounted.text(side, "attack")?,
            Some(SemanticValue::Text("1.2345678e30".into()))
        );
    }
    let kept = read_back(&song, &node, "/attack")?;
    for invalid in ["-1", "1e100", "abc"] {
        mounted.enter("content", "attack", invalid)?;
        let value = mounted.part("content", "attack", "value")?;
        let mut driver = Driver::new(&mut mounted.ui);
        assert!(driver.semantics(&value)?.invalid, "{invalid:?}");
        driver.key(KeyCode::Escape)?;
        assert_eq!(read_back(&song, &node, "/attack")?, kept);
    }
    let (song, node) = document("mixer", &configuration("mixer")?)?;
    let mut mounted = mount(&song, &node)?;
    mounted.enter("tree", "input_levels-0", "-212.5")?;
    mounted.enter("tree", "input_levels-7", "375")?;
    assert_eq!(read_back(&song, &node, "/input_levels/0")?, -2.125);
    assert_eq!(read_back(&song, &node, "/input_levels/7")?, 3.75);
    Ok(())
}

#[test]
fn readouts_are_short_and_typed_text_keeps_its_unit() -> Result<(), Error> {
    for (variant, path, native, shown, typed, token) in [
        ("envelope", "/time_scale", 1.0, "1 ×", "2.5", 2.5),
        ("eq", "/bands/2/q", 2.5, "2.5 Q", "0.7", 0.7),
        ("chaotic_osc", "/rate", 1.0, "1 Hz", "0.25", 0.25),
        ("amplifier", "/level", 0.8, "80%", "50", 0.5),
        ("filter", "/cutoff", 224.07744, "224.1 Hz", "1000", 1000.0),
    ] {
        let fields = fields(variant, &configuration(variant)?)?;
        let field = fields.iter().find(|f| f.path == path).ok_or(path)?;
        let readout = &field.readout;
        assert_eq!(
            readout.with_unit(&readout.compact(native)),
            shown,
            "{variant}{path}"
        );
        let encoded = readout.native_token(typed).ok_or("token")?;
        assert_eq!(
            serde_json::from_str::<f32>(&encoded)?,
            token,
            "{variant}{path}"
        );
    }
    Ok(())
}

/// LFO Rate's progressive dial keeps one scale. A typed rate keeps its place
/// on it, touching the dial keeps that rate, and the same drag from 1 Hz moves
/// the rate by the same amount before and after it.
#[test]
fn lfo_rate_keeps_one_scale_through_a_typed_rate() -> Result<(), Error> {
    let mut configuration = configuration("lfo")?;
    configuration["rate"] = json!(1.0);
    let (song, node) = document("lfo", &configuration)?;
    let mut mounted = mount(&song, &node)?;
    let knob = mounted.part("content", "rate", "knob")?;
    let bounds = mounted.ui.bounds(&knob)?.ok_or("knob bounds")?;
    let centre = bounds.center();
    let rate = |song: &Rc<RefCell<Song>>| -> Result<f64, Error> {
        read_back(song, &node, "/rate")?
            .as_f64()
            .ok_or_else(|| "rate".into())
    };
    // Twelve points upward from below the centre, then release. Starting away
    // from the centre keeps a drag right after a click from being its second
    // click, which would restore the default.
    let drag = |mounted: &mut Mounted| -> Result<(), Error> {
        let from = centre.offset(0., 8.0)?;
        let up = centre.offset(0., -4.0)?;
        pointer(
            &mut mounted.ui,
            from,
            PointerKind::Press(PointerButton::Primary),
        )?;
        pointer(&mut mounted.ui, up, PointerKind::Move)?;
        pointer(
            &mut mounted.ui,
            up,
            PointerKind::Release(PointerButton::Primary),
        )?;
        Ok(())
    };
    // The progressive dial is the only one on the card to report its position.
    let position = |mounted: &mut Mounted| -> Result<f64, Error> {
        mounted
            .ui
            .inspect()
            .components
            .into_iter()
            .filter(|component| component.key == "knob")
            .find_map(
                |component| match component.details.properties.get("position") {
                    Some(InspectValue::Number(position)) => Some(*position),
                    _ => None,
                },
            )
            .ok_or_else(|| "knob position".into())
    };

    assert_eq!(rate(&song)?, 1.0);
    let start = position(&mut mounted)?;
    drag(&mut mounted)?;
    let before = rate(&song)? - 1.0;
    assert!(before > 0.0);

    mounted.enter("content", "rate", "128")?;
    assert_eq!(rate(&song)?, 128.0);
    // 128 Hz lies in the top decade of 0.01 Hz to 1 kHz.
    let typed = position(&mut mounted)?;
    assert!(typed > 0.8 && typed < 1.0, "{typed}");
    // A press and release without movement keeps the typed rate.
    pointer(
        &mut mounted.ui,
        centre,
        PointerKind::Press(PointerButton::Primary),
    )?;
    pointer(
        &mut mounted.ui,
        centre,
        PointerKind::Release(PointerButton::Primary),
    )?;
    assert_eq!(rate(&song)?, 128.0);
    // The first deliberate drag from 128 Hz moves on from its place.
    drag(&mut mounted)?;
    assert!(rate(&song)? > 128.0);

    mounted.enter("content", "rate", "1")?;
    assert_eq!(position(&mut mounted)?, start);
    drag(&mut mounted)?;
    let after = rate(&song)? - 1.0;
    assert!((after - before).abs() < 1e-6, "{before} {after}");
    // Backspace restores the exact default.
    mounted.ui.focus(&knob)?;
    Driver::new(&mut mounted.ui).key(KeyCode::Backspace)?;
    assert_eq!(rate(&song)?, 1.0);
    Ok(())
}

#[test]
fn a_dragged_cutoff_is_heard_and_zero_still_commits_on_noise() -> Result<(), Error> {
    for (variant, takes_zero) in [("filter", false), ("mechanical_noise", true)] {
        let (song, node) = document(variant, &configuration(variant)?)?;
        let sent = Rc::new(std::cell::Cell::new(false));
        let flag = sent.clone();
        song.borrow_mut().dial_preview = Some(Rc::new(move |_, _, _| flag.set(true)));
        assert!(song.borrow().patch_preview(node.id, "/cutoff").is_some());
        assert_eq!(
            song.borrow().accepts_module_field(node.id, "/cutoff", "0"),
            takes_zero
        );
        let mut mounted = mount(&song, &node)?;
        let knob = mounted.part("content", "cutoff", "knob")?;
        let start = mounted.ui.bounds(&knob)?.ok_or("knob")?.center();
        let end = start.offset(0., 30.)?;
        pointer(
            &mut mounted.ui,
            start,
            PointerKind::Press(PointerButton::Primary),
        )?;
        pointer(&mut mounted.ui, end, PointerKind::Move)?;
        assert!(sent.get(), "{variant}");
        let expected = song.borrow().core.snapshot().revision().expected();
        song.borrow_mut()
            .write_field_json(expected, node.id, "/cutoff", "735")?;
        let committed = revision(&song);
        pointer(
            &mut mounted.ui,
            end,
            PointerKind::Release(PointerButton::Primary),
        )?;
        assert_eq!(revision(&song), committed);
        assert_eq!(number(&song, &node, "/cutoff")?, 735.);
        if takes_zero {
            mounted.enter("tree", "cutoff", "0")?;
            assert_eq!(read_back(&song, &node, "/cutoff")?.as_f64(), Some(0.0));
        }
    }
    Ok(())
}

/// A tool names a number as the readout shows it, and gets that one or none.
#[test]
fn a_number_is_set_in_one_step() -> Result<(), Error> {
    use pert_ui::SetNumberOutcome::{Refused, Set, Unavailable};
    let (song, node) = document("mixer", &configuration("mixer")?)?;
    let mut mounted = mount(&song, &node)?;
    let level = mounted.part("tree", "input_levels-0", "value")?;
    // Beyond the travel too, and in percent as it is shown.
    for (number, native) in [(-212.5, -2.125), (37.5, 0.375), (37.5, 0.375)] {
        assert_eq!(mounted.ui.set_number(&level, number)?, Set);
        Driver::new(&mut mounted.ui).settle()?;
        assert_eq!(read_back(&song, &node, "/input_levels/0")?, native);
    }
    let (song, node) = document("envelope", &configuration("envelope")?)?;
    let mut mounted = mount(&song, &node)?;
    let attack = mounted.part("content", "attack", "value")?;
    assert_eq!(mounted.ui.set_number(&attack, 1.25)?, Set);
    for refused in [-1.0, 1e100] {
        assert_eq!(mounted.ui.set_number(&attack, refused)?, Refused);
    }
    Driver::new(&mut mounted.ui).settle()?;
    // A draft in progress goes on.
    mounted
        .ui
        .text_command(&attack, pert_ui::TextCommand::BeginEdit)?;
    assert_eq!(mounted.ui.set_number(&attack, 2.0)?, Unavailable);
    Driver::new(&mut mounted.ui).settle()?;
    assert_eq!(read_back(&song, &node, "/attack")?, 1.25);
    let (song, node) = document("random_gates", &configuration("random_gates")?)?;
    let mut mounted = mount(&song, &node)?;
    let seed = mounted.part("content", "seed", "value")?;
    assert_eq!(mounted.ui.set_number(&seed, 4_294_967_295.0)?, Set);
    for refused in [0.5, 4_294_967_296.0] {
        assert_eq!(mounted.ui.set_number(&seed, refused)?, Refused);
    }
    Driver::new(&mut mounted.ui).settle()?;
    assert_eq!(read_back(&song, &node, "/seed")?, 4_294_967_295_u32);
    Ok(())
}

/// What menus offer for a list: the entries in use, by their numbers on the card.
#[test]
fn targets_in_a_list_are_named_by_their_entry() -> Result<(), Error> {
    for (variant, offered, first) in [
        ("mseg", 12, "Segment 1 → Time"),
        ("mixer", 8, "Input 1"),
        ("sid_oscillator", 32, "Step 1 → Waveform"),
        ("mod_matrix", 0, ""),
    ] {
        let (_, mut configuration) = (cases().into_iter())
            .find(|(name, _)| *name == variant)
            .ok_or("case")?;
        if variant == "mseg" {
            configuration["active_count"] = json!(4);
        }
        let names: Vec<_> =
            (crate::views::module::addressable(&definition(variant, &configuration)?)?.iter())
                .filter(|target| target.key.chars().any(|c| c.is_ascii_digit()))
                .map(|target| target.name())
                .collect();
        assert_eq!(names.len(), offered, "{names:?}");
        assert!(
            offered == 0 || names.iter().any(|name| name == first),
            "{names:?}"
        );
    }
    Ok(())
}

/// A route marks the dial of an entry as it marks any other.
#[test]
fn a_mark_finds_the_dial_by_the_key_of_its_target() {
    let card = |variant: &str, key: &str| crate::views::module::part_key(variant, key.to_owned());
    assert_eq!(card("mseg", "segment_3_level"), "segments-2-level");
    assert_eq!(card("mixer", "input_1"), "input_levels-0");
    assert_eq!(card("filter", "cutoff"), "cutoff");
    assert_eq!(card("oscillator", "pitch"), "pitch");
    assert_eq!(card("script", "parameters-3"), "parameters-3");
}
