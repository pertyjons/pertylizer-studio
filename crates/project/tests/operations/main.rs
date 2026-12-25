//! Public Application Core exercised without a GUI, engine or frontend adapter.
#[path = "../support/note_rack_fixture.rs"]
mod canonical_fixture;

use perty_core::Gain;
use perty_project::{
    authoring::{
        AllocationAuthority,
        operations::*,
        revision::{OpenInstanceCount, OpenInstanceRegistry, ProjectSnapshot},
    },
    automation::SongTick,
    document::{ProjectCandidate, Track, TrackMetadata, TrackPerformanceMix},
    graph::{AmplifierDefinition, GraphNode, NodeDefinition},
    identity::*,
    identity_table::EntityIdentity,
    patterns::ClipLength,
    sampling::UnitValue,
    timeline::{AutomationClip, LoopMode},
    values::{LinearGain, Pan, ProjectColor, Transpose},
};

mod refusals;

fn limits() -> ApplicationLimits {
    ApplicationLimits {
        operations: OperationCount::new(16),
        document_bytes: DocumentByteCount::new(1_000_000),
        history_units: HistoryUnitCount::new(8),
        history_bytes: HistoryByteCount::new(1 << 30),
        restoration_bytes: HistoryByteCount::new(1 << 30),
        retained_asset_bytes: RetainedAssetByteCount::new(1_000_000),
        preparation_bytes: PreparationByteCount::new(4_000_000),
        copy_entities: perty_project::authoring::copy::CopyEntityCount::new(4096),
        copy_choices: perty_project::authoring::copy::CopyChoiceCount::new(4096),
    }
}

fn fixture() -> (
    ProjectCandidate,
    perty_project::assets::CanonicalAssets,
    NodeId,
    ClipId,
) {
    let (mut candidate, assets) = canonical_fixture::fixture();
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let node = batch.allocate().unwrap();
    let clip = batch.allocate().unwrap();
    candidate.master.effects.nodes.push(GraphNode {
        id: node,
        description: "Amplifier".into(),
        definition: NodeDefinition::Amplifier(AmplifierDefinition {
            level: LinearGain::try_from(Gain::UNITY).unwrap(),
            pan: Pan::try_from(0.0).unwrap(),
            cv_bipolar: false,
        }),
    });
    candidate.master.effect_order.push(node);
    candidate.automation_clips.push(AutomationClip {
        id: clip,
        name: "Relative mix".into(),
        description: String::new(),
        length: ClipLength::try_from(960).unwrap(),
        node_slots: vec![],
        lanes: vec![],
    });
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    (candidate, assets, node, clip)
}
fn core(custom: ApplicationLimits) -> (ApplicationCore, NodeId, ClipId) {
    let (candidate, assets, node, clip) = fixture();
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(4));
    let owner = registry.open(candidate, assets).unwrap();
    (ApplicationCore::new(owner, custom).unwrap(), node, clip)
}
fn metadata() -> TrackMetadata {
    TrackMetadata {
        name: "New track".into(),
        description: "Authored intent".into(),
        color: ProjectColor::new([1, 2, 3, 255]),
    }
}
fn create_track() -> ProjectOperation {
    ProjectOperation::CreateTrack(CreateTrack::Instrument {
        metadata: metadata(),
        instrument: None,
        mix: TrackPerformanceMix {
            volume: UnitValue::try_from(0.75).unwrap(),
            pan: Pan::try_from(-0.25).unwrap(),
            mute: false,
        },
        sends: vec![],
    })
}
fn level(snapshot: &ProjectSnapshot, node: NodeId, gain: f32) -> ProjectOperation {
    ProjectOperation::SetParameterBase {
        graph: snapshot.document().data().master.effects.id,
        node,
        value: ParameterBaseValue::AmplifierLevel(
            LinearGain::try_from(Gain::new(gain).unwrap()).unwrap(),
        ),
    }
}
fn placement(snapshot: &ProjectSnapshot, track: TrackTarget) -> ProjectOperation {
    ProjectOperation::PlaceClip(PlaceClip {
        source: ClipSource::Pattern {
            pattern: snapshot.document().data().patterns[0].id,
            transpose: Transpose::try_from(perty_core::Semitones::ZERO).unwrap(),
            gain: LinearGain::try_from(Gain::UNITY).unwrap(),
        },
        track,
        start: SongTick::new(1920),
        length_override: None,
        loop_mode: LoopMode::Clip,
        node_bindings: vec![],
    })
}
fn assert_unchanged(core: &ApplicationCore, before: &ProjectSnapshot, result: &OperationResult) {
    assert_eq!(core.snapshot().revision(), before.revision());
    assert_eq!(core.snapshot().document(), before.document());
    assert_eq!(result.base_revision(), before.revision());
    assert_eq!(result.result_revision(), before.revision());
    assert_eq!(result.effect(), OperationEffect::None);
    assert!(result.created().is_empty());
    assert!(result.affected().is_empty());
    assert_eq!(result.compile_impact(), CompileImpact::None);
}

// Compare the whole restored document, including references and editor intent.
// Allocation metadata deliberately retains the newest high-water mark.
fn assert_compound_history_round_trip(
    core: &mut ApplicationCore,
    before: &ProjectSnapshot,
    after: &ProjectSnapshot,
) {
    let history = core.history().len();
    let position = core.history_position();
    assert!(position.get() > 0);
    let operation = core.history()[position.get() - 1].operation();
    let current_floor = after.document().data().allocation.clone();
    for (direction, expected, target_position) in [
        (HistoryDirection::Undo, before, position.get() - 1),
        (HistoryDirection::Redo, after, position.get()),
    ] {
        let previous_revision = core.snapshot().revision();
        let prepared = core
            .prepare_history(previous_revision.expected(), direction)
            .unwrap();
        let OperationReservation::Ready(reserved) = core.reserve(prepared) else {
            panic!("whole compound restoration admitted")
        };
        let restored = reserved.publish();
        assert_eq!(
            restored.effect(),
            OperationEffect::Complete,
            "{:?}",
            restored.diagnostics()
        );
        assert!(restored.diagnostics().is_empty());
        assert!(
            restored.created().is_empty(),
            "restoration never remints identities"
        );
        let snapshot = core.snapshot();
        assert!(snapshot.revision().ordinal() > previous_revision.ordinal());
        let mut expected_document = expected.document().candidate();
        expected_document.allocation = current_floor.clone();
        assert_eq!(snapshot.document().candidate(), expected_document);
        assert_eq!(core.history_position().get(), target_position);
        assert_eq!(core.history().len(), history);
        assert_eq!(core.history()[position.get() - 1].operation(), operation);
        assert_eq!(
            snapshot
                .assets()
                .iter()
                .map(|asset| asset.id())
                .collect::<Vec<_>>(),
            expected
                .assets()
                .iter()
                .map(|asset| asset.id())
                .collect::<Vec<_>>()
        );
        for asset in snapshot.assets().iter() {
            let original = expected.assets().get(asset.id(), asset.encoding()).unwrap();
            assert_eq!(asset.bytes().as_ptr(), original.bytes().as_ptr());
        }
    }
}

#[test]
fn three_real_edits_commit_one_revision_and_history_unit_with_fresh_ids() {
    let (mut core, node, _) = core(limits());
    let before = core.snapshot();
    let floor = before.document().data().allocation.high_water().as_u64();
    let result = core
        .execute(
            before.revision().expected(),
            AtomicEdit::new(vec![
                create_track(),
                level(&before, node, 0.5),
                placement(&before, TrackTarget::CreatedBy(OperationPosition::new(0))),
            ]),
        )
        .unwrap();
    let after = core.snapshot();
    assert_eq!(result.effect(), OperationEffect::Complete);
    assert!(result.diagnostics().is_empty());
    assert_eq!(result.base_revision(), before.revision());
    assert_eq!(result.result_revision(), after.revision());
    assert_eq!(after.revision().ordinal().as_u64(), 1);
    assert_eq!(result.id().ordinal().as_u64(), 1);
    assert_eq!(result.id().instance(), before.revision().instance());
    let track = after.document().data().tracks.last().unwrap();
    assert_eq!(track.id().ordinal().as_u64(), floor + 1);
    let placement = after.document().data().placements.last().unwrap();
    assert_eq!(placement.id().ordinal().as_u64(), floor + 2);
    assert_eq!(placement.track(), track.id());
    assert_eq!(
        result.created(),
        &[
            EntityIdentity::of(track.id()),
            EntityIdentity::of(placement.id())
        ]
    );
    let mut affected = [
        EntityIdentity::of(node),
        EntityIdentity::of(track.id()),
        EntityIdentity::of(placement.id()),
    ];
    affected.sort();
    assert_eq!(
        result.affected(),
        affected
            .iter()
            .copied()
            .map(AffectedReference::Entity)
            .collect::<Vec<_>>()
    );
    assert_eq!(result.compile_impact(), CompileImpact::Plan);
    assert_eq!(core.history().len(), 1);
    let history = &core.history()[0];
    assert_eq!(history.operation(), result.id());
    assert_eq!(history.before().revision(), before.revision());
    assert_eq!(history.after().revision(), after.revision());
    assert_eq!(history.before().document(), before.document());
    assert_eq!(history.after().document(), after.document());
    assert_eq!(history.affected(), result.affected());
    assert_eq!(history.compile_impact(), result.compile_impact());
    assert_eq!(before.document().data().tracks.len(), 1);
    let NodeDefinition::Amplifier(config) =
        &before.document().data().master.effects.nodes[0].definition
    else {
        panic!()
    };
    assert_eq!(config.level.as_gain(), Gain::UNITY);
    let NodeDefinition::Amplifier(config) =
        &after.document().data().master.effects.nodes[0].definition
    else {
        panic!()
    };
    assert_eq!(config.level.as_gain(), Gain::new(0.5).unwrap());
    assert_compound_history_round_trip(&mut core, &before, &after);
}

#[test]
fn parameter_only_and_existing_track_placement_have_distinct_compile_impacts() {
    let (mut core, node, _) = core(limits());
    let before = core.snapshot();
    let changed = core
        .execute(
            before.revision().expected(),
            AtomicEdit::single(level(&before, node, 0.25)),
        )
        .unwrap();
    assert_eq!(changed.compile_impact(), CompileImpact::Controls);
    assert_eq!(
        changed.affected(),
        &[AffectedReference::Entity(EntityIdentity::of(node))]
    );
    assert!(changed.created().is_empty());
    let next = core.snapshot();
    let placed = core
        .execute(
            next.revision().expected(),
            AtomicEdit::single(placement(
                &next,
                TrackTarget::Existing(next.document().data().tracks[0].id()),
            )),
        )
        .unwrap();
    assert_eq!(placed.effect(), OperationEffect::Complete);
    assert_eq!(placed.compile_impact(), CompileImpact::Plan);
    assert_eq!(placed.created().len(), 1);
    assert_eq!(core.history().len(), 2);
}

#[test]
fn empty_equal_and_net_zero_edits_need_no_history_capacity_or_compile_work() {
    let (mut core, node, _) = core(ApplicationLimits {
        history_units: HistoryUnitCount::new(0),
        history_bytes: HistoryByteCount::new(1 << 30),
        restoration_bytes: HistoryByteCount::new(1 << 30),
        retained_asset_bytes: RetainedAssetByteCount::new(1_000_000),
        preparation_bytes: PreparationByteCount::new(4_000_000),
        copy_entities: perty_project::authoring::copy::CopyEntityCount::new(4096),
        copy_choices: perty_project::authoring::copy::CopyChoiceCount::new(4096),
        ..limits()
    });
    let before = core.snapshot();
    for edit in [
        AtomicEdit::new(vec![]),
        AtomicEdit::single(level(&before, node, 1.0)),
        AtomicEdit::new(vec![level(&before, node, 0.5), level(&before, node, 1.0)]),
    ] {
        let result = core.execute(before.revision().expected(), edit).unwrap();
        assert_unchanged(&core, &before, &result);
        assert!(result.diagnostics().is_empty());
    }
    let refused = core
        .execute(
            before.revision().expected(),
            AtomicEdit::single(create_track()),
        )
        .unwrap();
    assert_unchanged(&core, &before, &refused);
    assert_eq!(refused.diagnostics()[0].path, DiagnosticPath::History);
    assert_eq!(refused.diagnostics()[0].code, DiagnosticCode::ResourceLimit);
    assert!(core.history().is_empty());
}

#[test]
fn automation_track_and_clip_commit_without_instrument_or_audio_state() {
    let (mut core, _, clip) = core(limits());
    let before = core.snapshot();
    let result = core
        .execute(
            before.revision().expected(),
            AtomicEdit::new(vec![
                ProjectOperation::CreateTrack(CreateTrack::Automation {
                    metadata: metadata(),
                    enabled: false,
                    target: None,
                }),
                ProjectOperation::PlaceClip(PlaceClip {
                    source: ClipSource::Automation(clip),
                    track: TrackTarget::CreatedBy(OperationPosition::new(0)),
                    start: SongTick::new(0),
                    length_override: None,
                    loop_mode: LoopMode::Repeat,
                    node_bindings: vec![],
                }),
            ]),
        )
        .unwrap();
    assert_eq!(result.effect(), OperationEffect::Complete);
    assert!(result.diagnostics().is_empty());
    assert!(matches!(
        core.snapshot().document().data().tracks.last(),
        Some(Track::Automation(_))
    ));
    assert!(core.snapshot().document().data().instruments.is_empty());
}

#[test]
fn repeated_parameter_edits_report_only_final_changes_and_unique_affected_ids() {
    let (mut core, node, _) = core(limits());
    let before = core.snapshot();
    let graph = before.document().data().master.effects.id;
    let result = core
        .execute(
            before.revision().expected(),
            AtomicEdit::new(vec![
                level(&before, node, 0.5),
                ProjectOperation::SetParameterBase {
                    graph,
                    node,
                    value: ParameterBaseValue::AmplifierPan(Pan::try_from(0.25).unwrap()),
                },
                level(&before, node, 1.0),
            ]),
        )
        .unwrap();
    assert_eq!(result.effect(), OperationEffect::Complete);
    assert_eq!(
        result.affected(),
        &[AffectedReference::Entity(EntityIdentity::of(node))]
    );
    assert_eq!(result.compile_impact(), CompileImpact::Controls);
    let after = core.snapshot();
    let NodeDefinition::Amplifier(config) =
        &after.document().data().master.effects.nodes[0].definition
    else {
        panic!()
    };
    assert_eq!(config.level.as_gain(), Gain::UNITY);
    assert_eq!(config.pan, Pan::try_from(0.25).unwrap());
}

#[test]
fn declared_source_slots_require_explicit_bindings_and_accept_explicit_null() {
    let (mut candidate, assets, _, clip) = fixture();
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let slot = batch.allocate().unwrap();
    let other_slot = batch.allocate().unwrap();
    let other_clip = batch.allocate().unwrap();
    candidate.automation_clips.push(AutomationClip {
        id: other_clip,
        name: "Other source".into(),
        description: String::new(),
        length: ClipLength::try_from(960).unwrap(),
        node_slots: vec![perty_project::timeline::NodeBindingSlot {
            id: other_slot,
            name: "Other owner's slot".into(),
        }],
        lanes: vec![],
    });
    candidate.automation_clips[0]
        .node_slots
        .push(perty_project::timeline::NodeBindingSlot {
            id: slot,
            name: "Unbound native target".into(),
        });
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    let owner = OpenInstanceRegistry::new(OpenInstanceCount::new(1))
        .open(candidate, assets)
        .unwrap();
    let mut core = ApplicationCore::new(owner, limits()).unwrap();
    let before = core.snapshot();
    let mut intent = PlaceClip {
        source: ClipSource::Automation(clip),
        track: TrackTarget::Existing(before.document().data().tracks[0].id()),
        start: SongTick::new(960),
        length_override: None,
        loop_mode: LoopMode::Clip,
        node_bindings: vec![],
    };
    let missing = core
        .execute(
            before.revision().expected(),
            AtomicEdit::single(ProjectOperation::PlaceClip(intent.clone())),
        )
        .unwrap();
    assert_unchanged(&core, &before, &missing);
    assert_eq!(
        missing.diagnostics()[0].code,
        DiagnosticCode::InvalidOperation
    );
    assert!(core.history().is_empty());
    let mut wrong_owner = intent.clone();
    wrong_owner
        .node_bindings
        .push(perty_project::timeline::NodeBinding {
            slot: other_slot,
            node: None,
        });
    let refused = core
        .execute(
            before.revision().expected(),
            AtomicEdit::single(ProjectOperation::PlaceClip(wrong_owner)),
        )
        .unwrap();
    assert_unchanged(&core, &before, &refused);
    assert_eq!(
        refused.diagnostics()[0].code,
        DiagnosticCode::ReferenceMissing
    );
    assert_eq!(
        refused.diagnostics()[0].path,
        DiagnosticPath::Entity(EntityIdentity::of(other_slot))
    );
    intent
        .node_bindings
        .push(perty_project::timeline::NodeBinding { slot, node: None });
    let present = core
        .execute(
            before.revision().expected(),
            AtomicEdit::single(ProjectOperation::PlaceClip(intent.clone())),
        )
        .unwrap();
    assert_eq!(present.effect(), OperationEffect::Complete);
    assert!(present.diagnostics().is_empty());
    let after = core.snapshot();
    assert_eq!(
        after
            .document()
            .data()
            .placements
            .last()
            .unwrap()
            .bindings(),
        intent.node_bindings
    );
    intent
        .node_bindings
        .push(perty_project::timeline::NodeBinding { slot, node: None });
    let duplicate = core
        .execute(
            after.revision().expected(),
            AtomicEdit::single(ProjectOperation::PlaceClip(intent)),
        )
        .unwrap();
    assert_unchanged(&core, &after, &duplicate);
    assert_eq!(
        duplicate.diagnostics()[0].code,
        DiagnosticCode::InvalidOperation
    );
    assert_eq!(core.history().len(), 1);
}

#[test]
fn missing_entities_have_consistent_codes_and_object_paths_across_validation_stages() {
    let (mut core, _, _) = core(limits());
    let before = core.snapshot();
    let track = TrackTarget::Existing(before.document().data().tracks[0].id());
    // Every requested kind differs from Tuning, so this tests both absent
    // ordinals and present ordinals which do not declare the requested kind.
    for id in [
        1_000_000,
        before.document().data().default_tuning.ordinal().as_u64(),
    ] {
        let mut missing_pattern = placement(&before, track);
        if let ProjectOperation::PlaceClip(draft) = &mut missing_pattern {
            let ClipSource::Pattern { pattern, .. } = &mut draft.source else {
                panic!()
            };
            *pattern = PatternId::try_from(id).unwrap();
        }
        let mut missing_clip = placement(&before, track);
        if let ProjectOperation::PlaceClip(draft) = &mut missing_clip {
            draft.source = ClipSource::Automation(ClipId::try_from(id).unwrap());
        }
        let mut missing_instrument = create_track();
        if let ProjectOperation::CreateTrack(CreateTrack::Instrument { instrument, .. }) =
            &mut missing_instrument
        {
            *instrument = Some(InstrumentId::try_from(id).unwrap());
        }
        let mut missing_send = create_track();
        if let ProjectOperation::CreateTrack(CreateTrack::Instrument { sends, .. }) =
            &mut missing_send
        {
            sends.push(perty_project::document::TrackSendBinding {
                target: BusId::try_from(id).unwrap(),
                level: UnitValue::try_from(0.5).unwrap(),
                pre_fader: false,
                enabled: true,
            });
        }
        for (operation, entity) in [
            (
                level(&before, NodeId::try_from(id).unwrap(), 0.5),
                EntityIdentity::of(NodeId::try_from(id).unwrap()),
            ),
            (
                placement(
                    &before,
                    TrackTarget::Existing(TrackId::try_from(id).unwrap()),
                ),
                EntityIdentity::of(TrackId::try_from(id).unwrap()),
            ),
            (
                missing_pattern,
                EntityIdentity::of(PatternId::try_from(id).unwrap()),
            ),
            (
                missing_clip,
                EntityIdentity::of(ClipId::try_from(id).unwrap()),
            ),
            (
                missing_instrument,
                EntityIdentity::of(InstrumentId::try_from(id).unwrap()),
            ),
            (
                missing_send,
                EntityIdentity::of(BusId::try_from(id).unwrap()),
            ),
        ] {
            let result = core
                .execute(before.revision().expected(), AtomicEdit::single(operation))
                .unwrap();
            assert_unchanged(&core, &before, &result);
            assert_eq!(
                result.diagnostics()[0].code,
                DiagnosticCode::ReferenceMissing
            );
            assert_eq!(result.diagnostics()[0].severity, DiagnosticSeverity::Error);
            assert_eq!(result.diagnostics()[0].path, DiagnosticPath::Entity(entity));
            assert!(core.history().is_empty());
        }
    }
}

#[test]
fn parameter_owner_is_exact_and_oscillator_frequency_commits_on_its_own_graph() {
    let (mut candidate, assets, _, _) = fixture();
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let bus = batch.allocate().unwrap();
    let graph = batch.allocate().unwrap();
    let oscillator = batch.allocate().unwrap();
    let definition = serde_json::from_value(serde_json::json!({"oscillator": {
        "waveform": perty_project::choices::Waveform::Sine, "frequency":440.0, "detune":0.0,
        "octave":0.0, "pulse_width":0.5, "level":1.0, "phase":0.0,
        "fm_mode":perty_project::choices::FmMode::default(), "fm_amount":0.0,
        "unison_voices":1, "unison_detune":0.0, "unison_spread":0.0,
        "unison_phase_random":0.0, "cross_mod_amount":0.0,
        "anti_alias":perty_project::choices::AntiAliasMode::default(), "glide_time":0.0
    }}))
    .unwrap();
    let Track::Instrument(track) = &candidate.tracks[0] else {
        panic!()
    };
    candidate.returns.push(perty_project::document::ReturnBus {
        id: bus,
        metadata: metadata(),
        mix: track.mix.clone(),
        effects: perty_project::graph::GraphDefinition {
            id: graph,
            nodes: vec![GraphNode {
                id: oscillator,
                description: "Owned oscillator".into(),
                definition,
            }],
            edges: vec![],
            output: None,
        },
        effect_order: vec![oscillator],
        sends: vec![],
    });
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    let owner = OpenInstanceRegistry::new(OpenInstanceCount::new(1))
        .open(candidate, assets)
        .unwrap();
    let mut core = ApplicationCore::new(owner, limits()).unwrap();
    let before = core.snapshot();
    let frequency =
        perty_project::values::Frequency::try_from(perty_core::Hertz::new(880.0).unwrap()).unwrap();
    let refused = core
        .execute(
            before.revision().expected(),
            AtomicEdit::single(ProjectOperation::SetParameterBase {
                graph: before.document().data().master.effects.id,
                node: oscillator,
                value: ParameterBaseValue::OscillatorFrequency(frequency),
            }),
        )
        .unwrap();
    assert_unchanged(&core, &before, &refused);
    assert_eq!(
        refused.diagnostics()[0].code,
        DiagnosticCode::ReferenceMissing
    );
    assert_eq!(
        refused.diagnostics()[0].path,
        DiagnosticPath::Entity(EntityIdentity::of(oscillator))
    );
    let committed = core
        .execute(
            before.revision().expected(),
            AtomicEdit::single(ProjectOperation::SetParameterBase {
                graph,
                node: oscillator,
                value: ParameterBaseValue::OscillatorFrequency(frequency),
            }),
        )
        .unwrap();
    assert_eq!(committed.effect(), OperationEffect::Complete);
    assert_eq!(committed.compile_impact(), CompileImpact::Controls);
    assert_eq!(
        committed.affected(),
        &[AffectedReference::Entity(EntityIdentity::of(oscillator))]
    );
    let after = core.snapshot();
    let NodeDefinition::Oscillator(config) =
        &after.document().data().returns[0].effects.nodes[0].definition
    else {
        panic!()
    };
    assert_eq!(config.frequency, frequency);
    assert_eq!(
        after.document().data().master,
        before.document().data().master
    );
    assert_eq!(core.history().len(), 1);
}

mod edit_cases;
