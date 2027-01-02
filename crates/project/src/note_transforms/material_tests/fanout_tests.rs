//! Complete admitted fan-out values plus exact and one-short execution budgets.
use super::*;
fn public_run(
    doc: &ProjectDocument,
    placement: PlacementId,
    cap: NoteTransformLimits,
) -> Result<PreparedScriptedNoteTransforms, ScriptedNoteTransformError> {
    doc.prepare_scripted_note_transforms(
        placement,
        PlacementPass::new(0),
        TransportPass::new(3),
        GeneratorWindow::new(LocalNoteTick::new(-2), LocalNoteTick::new(240)).unwrap(),
        cap,
        NoteClockSegmentCount::new(64),
    )
}
fn check_boundaries(doc: &ProjectDocument, placement: PlacementId) {
    let mut generous = limits();
    generous.material = NoteMaterialCount::new(4096);
    // Every case below has one active node, so the quoted path bound is tight
    // to the actual per-graph node cap rather than the default fixture cap.
    generous.graph.nodes = 1.try_into().unwrap();
    generous.graph.edges = 1.try_into().unwrap();
    let baseline = public_run(doc, placement, generous).unwrap();
    let material = baseline
        .sources()
        .ornamented()
        .len()
        .max(baseline.notes().len());
    let work = baseline.work().get();
    for (m, w) in [
        (material, work),
        (material.saturating_sub(1), work),
        (material, work.saturating_sub(1)),
        (material.saturating_sub(1), work.saturating_sub(1)),
        (material + 1, work + 1),
    ] {
        let mut cap = generous;
        cap.material = NoteMaterialCount::new(m);
        cap.work = NoteTransformWork::new(w);
        let actual = public_run(doc, placement, cap);
        if m >= material && w >= work {
            assert!(actual.is_ok());
        } else {
            assert!(actual.is_err());
        }
    }
}
fn arp_doc(mode: &str, octaves: u8, custom: usize, held: usize) -> (ProjectDocument, PlacementId) {
    let config = serde_json::json!({"arpeggiator": {
        "mode": mode, "rate": {"ticks": 1}, "octaves":octaves, "gate":0.5,"swing":0.2,
        "velocity":"ramp_up", "latch":true,"legato":true,"continuous_phase":true,
        "custom": vec![0;custom],
    }})
    .to_string();
    let (doc, placement) = setup(&[config], false);
    let mut data = doc.candidate();
    let authority = AllocationAuthority::open(data.allocation.clone());
    let mut batch = authority.begin();
    let template = data.patterns[0].notes[0].clone();
    data.patterns[0].notes.clear();
    for index in 0..held {
        let mut note = template.clone();
        if index > 0 {
            note.id = batch.allocate().unwrap();
        }
        note.start = ClipTick::new(0);
        note.ornament = None;
        note.pitch = MidiNote::new(if index % 2 == 0 { 60 } else { 64 }).unwrap();
        data.patterns[0].notes.push(note);
    }
    data.patterns[0].note_order = data.patterns[0]
        .notes
        .iter()
        .rev()
        .map(|note| note.id)
        .collect();
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
    (
        data.validate(&crate::assets::CanonicalAssets::default())
            .unwrap(),
        placement,
    )
}
#[test]
fn every_qualified_chord_delay_and_ratchet_fanout_has_exact_and_short_budget_oracles() {
    for count in 0..=8 {
        let config = serde_json::json!({"chord":{"selection":"all", "intervals": vec![0;count], "strum":1,"direction":"down","mode":"chromatic","root":0,"mask":2741,"inversion":0,"out_of_range":"clamp"}}).to_string();
        let (doc, placement) = setup(&[config], false);
        check_boundaries(&doc, placement);
    }
    for repeats in 0..=16 {
        let config = format!(r#"{{"delay":{{"delay":1,"repeats":{repeats},"feedback":0.5}}}}"#);
        let (doc, placement) = setup(&[config], false);
        check_boundaries(&doc, placement);
    }
    for count in 0..=16 {
        let config = format!(r#"{{"ratchet":{{"step_length":1,"count":{count},"decay":0.5}}}}"#);
        let (doc, placement) = setup(&[config], false);
        check_boundaries(&doc, placement);
    }
}
#[test]
fn every_held_custom_and_octave_fanout_including_mode_maxima_has_boundary_oracles() {
    for held in 0..=16 {
        let (doc, placement) = arp_doc("chord", 4, 0, held);
        check_boundaries(&doc, placement);
    }
    for custom in 0..=16 {
        let (doc, placement) = arp_doc("custom", 4, custom, 16);
        check_boundaries(&doc, placement);
    }
    for mode in [
        "up",
        "down",
        "up_down",
        "down_up",
        "random",
        "as_played",
        "chord",
        "custom",
    ] {
        for octaves in 1..=4 {
            let (doc, placement) = arp_doc(mode, octaves, 16, 16);
            check_boundaries(&doc, placement);
        }
    }
}
#[test]
fn oversized_fanouts_refuse_and_stored_request_saturation_matches_frozen_execution() {
    for config in [
        serde_json::json!({"chord":{"selection":"all","intervals":vec![0;9],"strum":1,"direction":"down","mode":"chromatic","root":0,"mask":2741,"inversion":0,"out_of_range":"clamp"}}).to_string(),
        r#"{"ratchet":{"step_length":1,"count":17,"decay":1.0}}"#.to_owned(),
    ] {
        let (doc, placement) = setup(&[config], false);
        assert!(matches!(public_run(&doc, placement, limits()),
            Err(ScriptedNoteTransformError::Transform(NoteTransformError::FanOut { .. }))));
    }
    for (custom, held) in [(17, 16), (0, 17)] {
        let (doc, placement) = arp_doc(
            if custom == 0 { "chord" } else { "custom" },
            4,
            custom,
            held,
        );
        let mut cap = limits();
        cap.material = NoteMaterialCount::new(4096);
        assert!(matches!(
            public_run(&doc, placement, cap),
            Err(ScriptedNoteTransformError::Transform(
                NoteTransformError::FanOut { .. }
            ))
        ));
    }
    for repeats in [17, u8::MAX] {
        let config = format!(r#"{{"delay":{{"delay":1,"repeats":{repeats},"feedback":0.5}}}}"#);
        assert!(serde_json::from_str::<crate::note_grid::NoteGridConfig>(&config).is_err());
    }
    for octaves in [0, 5, u8::MAX] {
        let config = format!(
            r#"{{"arpeggiator":{{"mode":"up_down","rate":{{"ticks":1}},"octaves":{octaves},"gate":1.0,"swing":0.0,"velocity":"as_played","latch":false,"legato":false,"continuous_phase":false,"custom":[]}}}}"#
        );
        assert!(serde_json::from_str::<crate::note_grid::NoteGridConfig>(&config).is_err());
    }
}
