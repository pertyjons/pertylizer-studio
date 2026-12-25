use super::*;
use perty_project::archive::{self, ArchiveLimits, DecodedArchive};

#[test]
fn unavailable_control_budget_preserves_optional_notes_but_refuses_required_cutoff() {
    let source =
        include_bytes!("../../../../../../fixtures/native-projects/subtractive-voice.ptz.zip");
    let DecodedArchive::Native {
        document, assets, ..
    } = archive::decode(&mut std::io::Cursor::new(source), ArchiveLimits::DEFAULT).unwrap()
    else {
        panic!("native project")
    };
    let mut candidate = document.into_candidate();
    candidate.instruments[0].performance.stealing_strategy =
        perty_project::document::StealingStrategy::None;
    let snapshot = crate::tests::owned_patch_cases::capture(candidate, assets);
    let instrument = snapshot.document().data().instruments[0].id;
    let key = MidiNote::new(69).unwrap();
    let rate = DeviceSampleRate::DVD_QUALITY;
    let filter = NodeId::try_from(21).unwrap();
    let required = CutoffControls::Required(filter);
    let plan = Audition::prepare(&snapshot, instrument, key, rate, required).unwrap();
    let slot = plan
        .params
        .entry(&LiveParameterTarget::filter_cutoff(filter))
        .unwrap()
        .slots[0];
    let accepts = |rate,
                   note: Option<perty_engine::plan::ParameterSlot>,
                   magnitude: Option<perty_engine::plan::ParameterSlot>| {
        live_cutoff(slot, rate, note.into_iter(), magnitude.into_iter())
    };
    assert!(accepts(
        perty_engine::plan::ControlRate::Quantum,
        None,
        None
    ));
    assert!(!accepts(
        perty_engine::plan::ControlRate::Sample,
        None,
        None
    ));
    assert!(!accepts(
        perty_engine::plan::ControlRate::Quantum,
        Some(slot),
        None
    ));
    assert!(!accepts(
        perty_engine::plan::ControlRate::Quantum,
        None,
        Some(slot)
    ));
    plan.interrupt().unwrap();

    // Exhaust the parameter memory grant without changing note admission.
    let prepare = |controls| {
        Audition::prepare_with_control_budget(
            &snapshot,
            instrument,
            Some(key),
            rate,
            controls,
            PreparedBytes::measured(0),
        )
    };
    assert!(prepare(required).is_err());
    let mut plan = prepare(CutoffControls::Available).unwrap();
    assert_eq!(plan.cutoff_nodes().count(), 0);
    assert!(
        plan.cutoff_warning()
            .unwrap()
            .starts_with("All live cutoffs unavailable:")
    );
    plan.press().unwrap();
    let mut pcm = [0.; 512];
    plan.render(&mut pcm).unwrap();
    assert!(pcm.iter().any(|sample| *sample != 0.));
    plan.release().unwrap();
    plan.render(&mut pcm).unwrap();
    assert!(plan.released());
}
