//! Instrument settings, patch credit and module group presentation edits.
use super::*;
use perty_core::{Cents, MidiChannel, MidiNote, Seconds, Semitones};
use perty_project::{
    document::{
        AllocationMode, InstrumentCategory, MidiChannelSelection, Oversampling, StealingStrategy,
    },
    editor::{CanvasPosition, EditorLayoutScope, EditorLayoutVersion, GraphLayout, ModuleGroup},
    sampling::KeyRange,
    tuning::TuningSelection,
    values::{AuthoredCents, GlideTime, PreviewOctave, VoiceLimit},
};
use serde_json::{Value, json};

fn set(instrument: InstrumentId, property: InstrumentProperty) -> AtomicEdit {
    AtomicEdit::single(ProjectOperation::Instrument(InstrumentEdit::SetProperty {
        instrument,
        property,
    }))
}
fn unit(value: f32) -> UnitValue {
    UnitValue::try_from(value).unwrap()
}
fn instruments(snapshot: &ProjectSnapshot) -> Value {
    serde_json::to_value(&snapshot.document().data().instruments).unwrap()
}

#[test]
fn each_instrument_property_changes_only_its_own_field_and_can_be_undone() {
    use CompileImpact::{None as Silent, Plan};
    use InstrumentProperty as P;
    let tuning = routed().core.snapshot().document().data().default_tuning;
    let cents = AuthoredCents::try_from(Cents::new(12.5).unwrap()).unwrap();
    let glide = GlideTime::try_from(Seconds::new(0.25).unwrap()).unwrap();
    let cases = [
        (P::Name("Lead".into()), "/name", json!("Lead"), Silent),
        (
            P::Description("Solo".into()),
            "/description",
            json!("Solo"),
            Silent,
        ),
        (
            P::Category(InstrumentCategory::Lead),
            "/category",
            json!("lead"),
            Silent,
        ),
        (
            P::Color(Some(ProjectColor::new([1, 2, 3, 255]))),
            "/color",
            json!([1, 2, 3, 255]),
            Silent,
        ),
        (
            P::MidiChannel(MidiChannelSelection::Channel(MidiChannel::new(3).unwrap())),
            "/performance/midi_channel",
            json!({"channel": 3}),
            Plan,
        ),
        (
            P::KeyRange(
                KeyRange::new(MidiNote::new(36).unwrap(), MidiNote::new(72).unwrap()).unwrap(),
            ),
            "/performance/key_range",
            json!({"low": 36, "high": 72}),
            Plan,
        ),
        (
            P::Transpose(Transpose::try_from(Semitones::new(-12.0).unwrap()).unwrap()),
            "/performance/transpose",
            json!(-12.0),
            Plan,
        ),
        (
            P::MaxVoices(VoiceLimit::try_from(6).unwrap()),
            "/performance/max_voices",
            json!(6),
            Plan,
        ),
        (
            P::AllocationMode(AllocationMode::Unison),
            "/performance/allocation_mode",
            json!("unison"),
            Plan,
        ),
        (
            P::StealingStrategy(StealingStrategy::SameNote),
            "/performance/stealing_strategy",
            json!("same_note"),
            Plan,
        ),
        (
            P::Oversampling(Oversampling::Four),
            "/performance/oversampling",
            json!("four"),
            Plan,
        ),
        (
            P::UnisonDetune(cents),
            "/performance/unison_detune",
            json!(12.5),
            Plan,
        ),
        (
            P::UnisonSpread(unit(0.5)),
            "/performance/unison_spread",
            json!(0.5),
            Plan,
        ),
        (
            P::VelocityAmpSensitivity(unit(0.25)),
            "/performance/velocity_amp_sensitivity",
            json!(0.25),
            Plan,
        ),
        (
            P::VelocityFilterSensitivity(unit(0.75)),
            "/performance/velocity_filter_sensitivity",
            json!(0.75),
            Plan,
        ),
        (
            P::Tuning(TuningSelection::Definition { tuning }),
            "/performance/tuning",
            json!({"kind": "definition", "tuning": tuning}),
            Plan,
        ),
        (
            P::PreviewOctave(PreviewOctave::new(-1)),
            "/performance/preview_octave",
            json!(-1),
            Plan,
        ),
        (
            P::GlideOverride(Some(glide)),
            "/performance/glide_override",
            json!(0.25),
            Plan,
        ),
    ];
    for (property, path, value, impact) in cases {
        let mut f = routed();
        let before = f.core.snapshot();
        let mut expected = instruments(&before);
        let field = expected[0].pointer_mut(path).unwrap();
        assert_ne!(*field, value, "{path} must start at another value");
        *field = value;
        let result = f
            .core
            .execute(
                before.revision().expected(),
                set(f.instrument, property.clone()),
            )
            .unwrap();
        assert_eq!(result.effect(), OperationEffect::Complete, "{path}");
        assert_eq!(result.compile_impact(), impact, "{path}");
        assert_eq!(
            result.affected(),
            &[AffectedReference::Entity(EntityIdentity::of(f.instrument))],
            "{path}"
        );
        let after = f.core.snapshot();
        assert_eq!(instruments(&after), expected, "{path}");
        let unchanged = f
            .core
            .execute(after.revision().expected(), set(f.instrument, property))
            .unwrap();
        assert_unchanged(&f.core, &after, &unchanged);
        assert!(unchanged.diagnostics().is_empty(), "{path}");
        assert_compound_history_round_trip(&mut f.core, &before, &after);
    }
}

#[test]
fn optional_instrument_settings_can_be_cleared() {
    let mut f = routed();
    let glide = GlideTime::try_from(Seconds::new(0.25).unwrap()).unwrap();
    for (color, glide) in [
        (Some(ProjectColor::new([9, 8, 7, 6])), Some(glide)),
        (None, None),
    ] {
        for property in [
            InstrumentProperty::Color(color),
            InstrumentProperty::GlideOverride(glide),
        ] {
            let revision = f.core.snapshot().revision().expected();
            let result = f
                .core
                .execute(revision, set(f.instrument, property))
                .unwrap();
            assert_eq!(result.effect(), OperationEffect::Complete);
        }
        let snapshot = f.core.snapshot();
        let instrument = &snapshot.document().data().instruments[0];
        assert_eq!(instrument.color, color);
        assert_eq!(instrument.performance.glide_override, glide);
    }
}

#[test]
fn properties_and_sidechain_in_one_edit_keep_each_other() {
    let mut f = routed();
    let before = f.core.snapshot();
    let tap = perty_project::document::AudioTap {
        owner: perty_project::document::AudioTapOwner::Bus(f.bus),
        position: perty_project::document::TapPosition::PreEffects,
    };
    let property = |property| {
        ProjectOperation::Instrument(InstrumentEdit::SetProperty {
            instrument: f.instrument,
            property,
        })
    };
    let edit = AtomicEdit::new(vec![
        property(InstrumentProperty::AllocationMode(AllocationMode::Mono)),
        ProjectOperation::Routing(RoutingEdit::SetSidechain {
            instrument: f.instrument,
            tap: Some(tap),
        }),
        property(InstrumentProperty::Oversampling(Oversampling::Two)),
    ]);
    let result = f.core.execute(before.revision().expected(), edit).unwrap();
    assert_eq!(result.effect(), OperationEffect::Complete);
    let after = f.core.snapshot();
    let performance = &after.document().data().instruments[0].performance;
    assert_eq!(performance.allocation_mode, AllocationMode::Mono);
    assert_eq!(performance.sidechain, Some(tap));
    assert_eq!(performance.oversampling, Oversampling::Two);
    assert_eq!(f.core.history().len(), 1);
}

#[test]
fn patch_metadata_requires_its_owner_and_never_needs_a_new_plan() {
    let mut f = routed();
    let before = f.core.snapshot();
    let mut metadata = before.document().data().instruments[0]
        .patch
        .metadata
        .clone();
    metadata.name = "Warm bass".into();
    metadata.notes = Some("Use with the low octave".into());
    metadata.tags = vec!["analog".into()];
    let edit = |instrument| {
        AtomicEdit::single(ProjectOperation::Instrument(
            InstrumentEdit::SetPatchMetadata {
                instrument,
                patch: f.patch,
                metadata: metadata.clone(),
            },
        ))
    };
    let (owned, foreign) = (edit(f.instrument), edit(f.other_instrument));
    let refused = f
        .core
        .execute(before.revision().expected(), foreign)
        .unwrap();
    assert_unchanged(&f.core, &before, &refused);
    assert_eq!(
        refused.diagnostics()[0].path,
        DiagnosticPath::Entity(EntityIdentity::of(f.patch))
    );
    let result = f.core.execute(before.revision().expected(), owned).unwrap();
    assert_eq!(result.effect(), OperationEffect::Complete);
    assert_eq!(result.compile_impact(), CompileImpact::None);
    assert_eq!(
        result.affected(),
        &[AffectedReference::Entity(EntityIdentity::of(f.patch))]
    );
    let after = f.core.snapshot();
    assert_eq!(
        after.document().data().instruments[0].patch.metadata,
        metadata
    );
    assert_compound_history_round_trip(&mut f.core, &before, &after);
}

#[test]
fn missing_instruments_and_tunings_refuse_the_whole_edit() {
    let mut f = routed();
    let before = f.core.snapshot();
    let unused = before.document().data().allocation.high_water().as_u64() + 1;
    let instrument = InstrumentId::try_from(unused).unwrap();
    let tuning = TuningId::try_from(unused).unwrap();
    let rename = || InstrumentProperty::Name("Never published".into());
    for (edit, missing) in [
        (set(instrument, rename()), EntityIdentity::of(instrument)),
        (
            AtomicEdit::new(vec![
                ProjectOperation::Instrument(InstrumentEdit::SetProperty {
                    instrument: f.instrument,
                    property: rename(),
                }),
                ProjectOperation::Instrument(InstrumentEdit::SetProperty {
                    instrument: f.instrument,
                    property: InstrumentProperty::Tuning(TuningSelection::Definition { tuning }),
                }),
            ]),
            EntityIdentity::of(tuning),
        ),
    ] {
        let refused = f.core.execute(before.revision().expected(), edit).unwrap();
        assert_unchanged(&f.core, &before, &refused);
        assert_eq!(
            refused.diagnostics()[0].code,
            DiagnosticCode::ReferenceMissing
        );
        assert_eq!(
            refused.diagnostics()[0].path,
            DiagnosticPath::Entity(missing)
        );
    }
    assert!(f.core.history().is_empty());
}

#[test]
fn group_properties_change_presentation_only_and_require_their_layout() {
    let source = routed().core.snapshot();
    let mut candidate = source.document().candidate();
    let assets = source.assets().clone();
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let group: GroupId = batch.allocate().unwrap();
    let layouts: [EditorLayoutId; 2] = [batch.allocate().unwrap(), batch.allocate().unwrap()];
    let position = serde_json::from_value(json!({"x": 1.0, "y": 2.0})).unwrap();
    let node = candidate.master.effects.nodes[0].id;
    let scopes = [candidate.master.effects.id, candidate.returns[0].effects.id];
    for (index, (id, graph)) in layouts.into_iter().zip(scopes).enumerate() {
        candidate.editor.layouts.push(GraphLayout {
            version: EditorLayoutVersion,
            id,
            scope: EditorLayoutScope::Graph { graph },
            nodes: vec![],
            groups: (index == 0)
                .then(|| ModuleGroup {
                    id: group,
                    name: "Before".into(),
                    color: None,
                    position,
                    collapsed: false,
                    members: vec![node],
                    inputs: vec![],
                    outputs: vec![],
                })
                .into_iter()
                .collect(),
            viewport: None,
        });
    }
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    let owner = OpenInstanceRegistry::new(OpenInstanceCount::new(1))
        .open(candidate, assets)
        .unwrap();
    let mut core = ApplicationCore::new(owner, limits()).unwrap();
    let before = core.snapshot();
    let edit = |layout, property| {
        ProjectOperation::Editor(EditorEdit::SetGroupProperty {
            layout,
            group,
            property,
        })
    };
    let refused = core
        .execute(
            before.revision().expected(),
            AtomicEdit::single(edit(layouts[1], GroupProperty::Collapsed(true))),
        )
        .unwrap();
    assert_unchanged(&core, &before, &refused);
    assert_eq!(
        refused.diagnostics()[0].path,
        DiagnosticPath::Entity(EntityIdentity::of(group))
    );
    let color = Some(ProjectColor::new([10, 20, 30, 255]));
    let result = core
        .execute(
            before.revision().expected(),
            AtomicEdit::new(vec![
                edit(layouts[0], GroupProperty::Name("Voice".into())),
                edit(layouts[0], GroupProperty::Color(color)),
                edit(layouts[0], GroupProperty::Collapsed(true)),
            ]),
        )
        .unwrap();
    assert_eq!(result.effect(), OperationEffect::Complete);
    assert_eq!(result.compile_impact(), CompileImpact::None);
    assert_eq!(
        result.affected(),
        &[AffectedReference::Entity(EntityIdentity::of(group))]
    );
    let after = core.snapshot();
    let find = |snapshot: &ProjectSnapshot| {
        snapshot
            .document()
            .data()
            .editor
            .layouts
            .iter()
            .flat_map(|l| &l.groups)
            .find(|g| g.id == group)
            .unwrap()
            .clone()
    };
    let mut expected = find(&before);
    expected.name = "Voice".into();
    expected.color = color;
    expected.collapsed = true;
    assert_eq!(find(&after), expected);
    assert_compound_history_round_trip(&mut core, &before, &after);
}

fn place(graph: GraphTarget, node: NodeTarget, x: f32) -> ProjectOperation {
    ProjectOperation::Editor(EditorEdit::SetNodePosition {
        graph,
        node,
        position: at(x),
    })
}
fn at(x: f32) -> CanvasPosition {
    serde_json::from_value(json!({"x": x, "y": -40.0})).unwrap()
}
fn amplifier() -> NodeDraft {
    NodeDraft {
        description: String::new(),
        factory: NativeNodeFactory::Amplifier(AmplifierDefinition {
            level: LinearGain::try_from(Gain::UNITY).unwrap(),
            pan: Pan::CENTER,
            cv_bipolar: false,
        }),
    }
}
fn run(core: &mut ApplicationCore, operations: Vec<ProjectOperation>) -> OperationResult {
    let revision = core.snapshot().revision().expected();
    core.execute(revision, AtomicEdit::new(operations)).unwrap()
}

#[test]
fn module_positions_share_one_instrument_layout_and_survive_undo() {
    let mut f = routed();
    let data = f.core.snapshot();
    let instrument = &data.document().data().instruments[0];
    let patch = GraphTarget::Existing(instrument.patch.graph.id);
    let inserts = GraphTarget::Existing(instrument.channel.inserts.id);
    let added = |index| NodeTarget::AddedBy(OperationPosition::new(index));
    let add = |graph| ProjectOperation::AddNode {
        graph,
        draft: amplifier(),
    };
    let placed = run(
        &mut f.core,
        vec![
            add(patch),
            place(patch, added(0), 10.0),
            add(patch),
            place(patch, added(2), 20.0),
        ],
    );
    assert_eq!(
        placed.effect(),
        OperationEffect::Complete,
        "{:?}",
        placed.diagnostics()
    );
    // Two modules and the single new layout.
    assert_eq!(placed.created().len(), 3);
    let before = f.core.snapshot();
    let layouts = &before.document().data().editor.layouts;
    let layout = layouts
        .iter()
        .find(|l| {
            l.scope
                == EditorLayoutScope::Instrument {
                    instrument: f.instrument,
                }
        })
        .unwrap();
    let positions: Vec<_> = layout.nodes.iter().map(|n| n.position).collect();
    assert_eq!(positions, vec![at(10.0), at(20.0)]);
    let node = NodeTarget::Existing(layout.nodes[0].node);

    let moved = run(&mut f.core, vec![place(patch, node, 99.0)]);
    assert_eq!(moved.effect(), OperationEffect::Complete);
    assert_eq!(moved.compile_impact(), CompileImpact::None);
    assert!(moved.created().is_empty());
    assert_eq!(
        moved.affected(),
        &[AffectedReference::Entity(EntityIdentity::of(layout.id))]
    );
    let after = f.core.snapshot();
    let mut expected = layouts.clone();
    let target = expected.iter_mut().find(|l| l.id == layout.id).unwrap();
    target.nodes[0].position = at(99.0);
    assert_eq!(after.document().data().editor.layouts, expected);
    assert_compound_history_round_trip(&mut f.core, &before, &after);

    // A node is reachable only through the graph that owns it.
    let before = f.core.snapshot();
    let refused = run(&mut f.core, vec![place(inserts, node, 5.0)]);
    assert_unchanged(&f.core, &before, &refused);
    assert_eq!(
        refused.diagnostics()[0].code,
        DiagnosticCode::ReferenceMissing
    );
    // The effect graph uses the same layout, so nothing but the node is created.
    let effect = run(
        &mut f.core,
        vec![add(inserts), place(inserts, added(0), 5.0)],
    );
    assert_eq!(
        effect.effect(),
        OperationEffect::Complete,
        "{:?}",
        effect.diagnostics()
    );
    assert_eq!(effect.created().len(), 1);

    // The layout spans the instrument, so the instrument cannot go before it.
    let before = f.core.snapshot();
    let refused = run(
        &mut f.core,
        vec![ProjectOperation::Delete(DeleteEntity::Instrument(
            f.instrument,
        ))],
    );
    assert_unchanged(&f.core, &before, &refused);
    let problem = &refused.diagnostics()[0];
    assert_eq!(problem.code, DiagnosticCode::ReferenceInUse);
    assert_eq!(
        problem.path,
        DiagnosticPath::Entity(EntityIdentity::of(f.instrument))
    );
}

#[test]
fn positions_respect_an_existing_single_graph_layout() {
    let source = routed().core.snapshot();
    let mut candidate = source.document().candidate();
    let assets = source.assets().clone();
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let patch = candidate.instruments[0].patch.graph.id;
    let inserts = candidate.instruments[0].channel.inserts.id;
    let master = candidate.master.effects.id;
    let effect = candidate.master.effects.nodes[0].id;
    candidate.editor.layouts = vec![GraphLayout {
        version: EditorLayoutVersion,
        id: batch.allocate().unwrap(),
        scope: EditorLayoutScope::Graph { graph: patch },
        nodes: vec![],
        groups: vec![],
        viewport: None,
    }];
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    let owner = OpenInstanceRegistry::new(OpenInstanceCount::new(1))
        .open(candidate, assets)
        .unwrap();
    let mut core = ApplicationCore::new(owner, limits()).unwrap();
    let inserts_target = GraphTarget::Existing(inserts);
    let result = run(
        &mut core,
        vec![
            ProjectOperation::AddNode {
                graph: inserts_target,
                draft: amplifier(),
            },
            place(
                inserts_target,
                NodeTarget::AddedBy(OperationPosition::new(0)),
                1.0,
            ),
            place(
                GraphTarget::Existing(master),
                NodeTarget::Existing(effect),
                2.0,
            ),
        ],
    );
    assert_eq!(
        result.effect(),
        OperationEffect::Complete,
        "{:?}",
        result.diagnostics()
    );
    let snapshot = core.snapshot();
    let scopes: Vec<_> = snapshot
        .document()
        .data()
        .editor
        .layouts
        .iter()
        .map(|l| (l.scope, l.nodes.len()))
        .collect();
    assert_eq!(
        scopes,
        vec![
            (EditorLayoutScope::Graph { graph: patch }, 0),
            (EditorLayoutScope::Graph { graph: inserts }, 1),
            (EditorLayoutScope::Graph { graph: master }, 1),
        ]
    );
}
