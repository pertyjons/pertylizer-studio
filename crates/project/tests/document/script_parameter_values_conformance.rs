use perty_project::{
    script_parameters::{ScriptKnobValue, ScriptParameterState, ScriptStoredValue},
    scripts::{ScriptParameterHistory, ScriptParameterId},
    values::ParameterKey,
};
fn key(name: &str) -> ParameterKey {
    ParameterKey::try_from(name.to_owned()).unwrap()
}
pub(super) fn row(id: u16, value: f32) -> ScriptStoredValue {
    ScriptStoredValue {
        id: ScriptParameterId::new(id),
        value: ScriptKnobValue::try_from(value).unwrap(),
    }
}
fn history() -> ScriptParameterHistory {
    ScriptParameterHistory::empty()
        .reserve([key("knob"), key("other"), key("retired")])
        .unwrap()
}
#[derive(Clone, Copy)]
pub(super) enum Mode {
    Control,
    Mono,
    Stereo,
}
impl Mode {
    fn layout(self) -> perty_engine::quantities::ChannelLayout {
        use perty_engine::quantities::ChannelLayout;
        match self {
            Self::Control | Self::Mono => ChannelLayout::Mono,
            Self::Stereo => ChannelLayout::Stereo,
        }
    }
}

// Test-only standalone state probe; saved Project preparation is tested separately.
fn prepare(
    state: &ScriptParameterState,
    declarations: &str,
    expression: &str,
    mode: Mode,
) -> Result<perty_engine::plan::CompiledPlan, String> {
    use perty_engine::{
        ir::{NodeId, ParameterId},
        logical::{LogicalNodeIdentity, ProjectNamespace},
        quantities::{ParameterValue, SampleRate},
        script::{
            CanonicalScriptIdentity, ProjectSeed, ScriptIdentity,
            ScriptParameterHistory as CoreHistory, ScriptParameterName, ScriptStateId,
        },
    };
    let script = NodeId::new(10);
    let canonical = CanonicalScriptIdentity::new(
        LogicalNodeIdentity::new(ProjectNamespace::from_bytes([17; 16]), 7).unwrap(),
        ScriptStateId::new(8),
    )
    .unwrap();
    let history = CoreHistory::new(
        state
            .history()
            .next()
            .map(|id| ParameterId::new(id.as_u16())),
        state
            .history()
            .entries()
            .iter()
            .map(|row| {
                (
                    ScriptParameterName::try_from(row.name.as_str().to_owned()).unwrap(),
                    ParameterId::new(row.id.as_u16()),
                )
            })
            .collect(),
    )
    .unwrap();
    let mut identity = ScriptIdentity::new_canonical_with_history(
        script,
        canonical,
        ProjectSeed::new(42),
        history.clone(),
    );
    let rate = SampleRate::new(48_000.0).unwrap();
    let source = match mode {
        Mode::Stereo => {
            format!("{declarations}\nout.left = {expression}\nout.right = {expression}")
        }
        Mode::Control | Mode::Mono => format!("{declarations}\nout = {expression}"),
    };
    let program = match mode {
        Mode::Control => identity.compile_control(&source, rate, &[]),
        Mode::Mono | Mode::Stereo => identity.compile_audio(&source, rate, mode.layout(), &[]),
    }
    .map_err(|errors| format!("{errors:?}"))?;
    assert_eq!(identity.parameter_history(), history);
    assert_eq!(program.canonical_identity(), Some(canonical));
    let values: Vec<_> = program
        .parameters()
        .iter()
        .filter_map(|parameter| {
            state
                .value(ScriptParameterId::new(parameter.id.as_raw()))
                .map(|value| (parameter.id, ParameterValue::new(value.as_f32()).unwrap()))
        })
        .collect();
    let program = program
        .with_initial_values(&values)
        .map_err(|error| error.to_string())?;
    admit(program, mode)
}

pub(super) fn admit(
    program: perty_engine::script::ScriptProgram,
    mode: Mode,
) -> Result<perty_engine::plan::CompiledPlan, String> {
    use perty_engine::{
        compile::{RenderConfig, compile},
        ir::{ExecutionScope, GraphIr, IrNodeKind, NodeId, PortId, SignalDomain},
        node::AMPLIFIER_CONTROL,
        profile::HostProfile,
        quantities::{Amplitude, SampleRate},
        time::FrameCount,
    };
    let script = program.node();
    let one = NodeId::new(20);
    let amp = NodeId::new(30);
    let output = NodeId::new(100);
    let rate = SampleRate::new(48_000.0).unwrap();
    let mut builder = GraphIr::builder()
        .script(program, ExecutionScope::Global)
        .node(output, IrNodeKind::Output, ExecutionScope::Global);
    if matches!(mode, Mode::Control) {
        builder = builder
            .node(
                one,
                IrNodeKind::Constant {
                    level: Amplitude::UNITY,
                },
                ExecutionScope::Global,
            )
            .node(amp, IrNodeKind::Amplifier, ExecutionScope::Global)
            .connect(
                (one, PortId::FIRST),
                (amp, PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (script, PortId::FIRST),
                (amp, AMPLIFIER_CONTROL),
                SignalDomain::Control,
            )
            .connect(
                (amp, PortId::FIRST),
                (output, PortId::FIRST),
                SignalDomain::Audio,
            );
    } else {
        builder = builder.connect(
            (script, PortId::FIRST),
            (output, PortId::FIRST),
            SignalDomain::Audio,
        );
    }
    let ir = builder.build().unwrap();
    let profile = HostProfile::harness(rate, FrameCount::new(512), mode.layout()).unwrap();
    compile(&ir, &RenderConfig::new(profile))
        .into_plan()
        .map_err(|error| format!("{error:?}"))
}

pub(super) fn assert_render(plan: &perty_engine::plan::CompiledPlan, value: f32) {
    use perty_engine::{
        render::{AudioBlockMut, Renderer, TimedEvents},
        stream::StreamControl,
        time::{PlanPosition, SampleTime, StreamAnchor},
    };
    let layout = plan.channel_layout();
    let expected: Vec<_> = (0..512)
        .flat_map(|frame| {
            std::iter::repeat_n(
                if frame < 64 { 0 } else { value.to_bits() },
                layout.channels(),
            )
        })
        .collect();
    for blocks in [vec![512], vec![7, 59, 1, 128, 317], vec![1; 512]] {
        let (_, mut renderer) = StreamControl::open(
            plan.clone(),
            StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
        )
        .unwrap();
        let mut actual = Vec::new();
        for frames in blocks {
            let mut block = vec![0.0; frames * layout.channels()];
            renderer
                .render(
                    AudioBlockMut::new(&mut block, frames, layout).unwrap(),
                    TimedEvents::EMPTY,
                )
                .unwrap();
            actual.extend(block.into_iter().map(f32::to_bits));
        }
        assert_eq!(actual, expected);
    }
}

#[test]
fn reloaded_retained_values_reach_actual_core_by_id_after_reorder_and_retirement() {
    let state =
        ScriptParameterState::new(history(), vec![row(2, -42.5), row(1, 0.375), row(0, 0.75)])
            .unwrap();
    let encoded = serde_json::to_string(&state).unwrap();
    let reloaded: ScriptParameterState = serde_json::from_str(&encoded).unwrap();
    for mode in [Mode::Control, Mode::Mono, Mode::Stereo] {
        for declarations in [
            "param knob = 0.25 [0, 1]\nparam other = 0.5 [0, 1]",
            "param other = 0.5 [0, 1]\nparam knob = 0.25 [0, 1]",
        ] {
            let plan = prepare(&reloaded, declarations, "knob + 0.25 * other", mode).unwrap();
            assert_render(&plan, 0.84375);
        }
        // Both absent declarations retain stored rows but have no active Core slot.
        let plan = prepare(&reloaded, "param knob = 0.25 [0, 1]", "knob", mode).unwrap();
        assert_render(&plan, 0.75);
        let sparse = reloaded.with_values(vec![row(1, 0.375)]).unwrap();
        let plan = prepare(
            &sparse,
            "param other = 0.5 [0, 1]\nparam knob = 0.25 [0, 1]",
            "knob + 0.25 * other",
            mode,
        )
        .unwrap();
        assert_render(&plan, 0.34375);
        // Authored content can outlive source range changes; preparation refuses it.
        let error = prepare(&reloaded, "param knob = 0.25 [0, 0.5]", "knob", mode).unwrap_err();
        assert!(error.contains("outside its declared range"), "{error}");
    }
    assert_eq!(reloaded, state);
    assert_eq!(serde_json::to_string(&reloaded).unwrap(), encoded);
}

#[test]
fn full_saved_project_values_round_trip_into_actual_core_output() {
    use super::{
        compile_saved_script_probe, replace_script, saved_script_fixture, script_definition,
    };
    use perty_project::{
        document::ProjectCandidate,
        scripts::{ScriptDefinition, ScriptDomain},
    };
    for mode in [Mode::Control, Mode::Mono, Mode::Stereo] {
        let (mut candidate, assets, node) = saved_script_fixture();
        let old = script_definition(&candidate, node);
        let state = ScriptParameterState::new(
            old.parameters().reserve([key("retired")]).unwrap(),
            vec![row(2, -42.5), row(0, 0.75), row(1, 0.375)],
        )
        .unwrap();
        let expression = "b * 0.25 + a";
        let source = match mode {
            Mode::Control | Mode::Mono => {
                format!("param b = 0.5 [0, 1]\nparam a = 0.25 [0, 1]\nout = {expression}")
            }
            Mode::Stereo => format!(
                "param b = 0.5 [0, 1]\nparam a = 0.25 [0, 1]\nout.left = {expression}\nout.right = {expression}"
            ),
        };
        let domain = match mode {
            Mode::Control => ScriptDomain::Control,
            Mode::Mono => ScriptDomain::AudioMono,
            Mode::Stereo => ScriptDomain::AudioStereo,
        };
        let definition = ScriptDefinition::new(
            domain,
            source.into(),
            old.state(),
            state,
            perty_project::script_bindings::ScriptBindingTable::empty(),
        );
        replace_script(&mut candidate, node, definition);
        let document = candidate.validate(&assets).unwrap();
        let encoded = serde_json::to_vec(&document).unwrap();
        let reloaded = serde_json::from_slice::<ProjectCandidate>(&encoded)
            .unwrap()
            .validate(&assets)
            .unwrap();
        assert_eq!(serde_json::to_vec(&reloaded).unwrap(), encoded);
        let (identity, program) =
            compile_saved_script_probe(&reloaded, node, perty_engine::ir::NodeId::new(10)).unwrap();
        assert_eq!(
            program.canonical_identity().unwrap().node().ordinal(),
            node.as_u64()
        );
        assert_render(&admit(program, mode).unwrap(), 0.84375);
        let mut edited = reloaded.candidate();
        let changed = script_definition(&edited, node)
            .with_values(vec![row(0, 0.5), row(1, 0.375), row(2, -42.5)])
            .unwrap();
        replace_script(&mut edited, node, changed);
        let edited = edited.validate(&assets).unwrap();
        assert_eq!(edited.data().allocation, reloaded.data().allocation);
        assert_eq!(edited.data().seed, reloaded.data().seed);
        let (edited_identity, edited_program) =
            compile_saved_script_probe(&edited, node, perty_engine::ir::NodeId::new(10)).unwrap();
        assert_eq!(edited_identity, identity);
        assert_eq!(
            script_definition(edited.data(), node).state(),
            script_definition(reloaded.data(), node).state()
        );
        assert_render(&admit(edited_program, mode).unwrap(), 0.59375);
        let mut bad = reloaded.candidate();
        let changed = script_definition(&bad, node)
            .with_values(vec![row(0, 2.0)])
            .unwrap();
        replace_script(&mut bad, node, changed);
        let editable = bad.validate(&assets).unwrap();
        let error = compile_saved_script_probe(&editable, node, perty_engine::ir::NodeId::new(10))
            .unwrap_err();
        assert!(error.contains("outside its declared range"), "{error}");
        assert_eq!(serde_json::to_vec(&reloaded).unwrap(), encoded);
    }
}

#[test]
fn root_value_undo_retains_only_history_floor_after_later_edit_and_deletion() {
    use super::{replace_script, saved_script_fixture, script_definition};
    use perty_project::authoring::revision::{
        OpenInstanceCount, OpenInstanceRegistry, SnapshotEffect,
    };
    let (mut candidate, assets, node) = saved_script_fixture();
    let definition = script_definition(&candidate, node)
        .with_values(vec![row(0, 0.75), row(1, -0.0)])
        .unwrap();
    replace_script(&mut candidate, node, definition);
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(8));
    let mut owner = registry
        .open_with(candidate, assets, |bytes| {
            bytes.fill(17);
            Ok(())
        })
        .unwrap();
    let original = owner.snapshot();
    let mut value_edit = original.document().candidate();
    let changed = script_definition(&value_edit, node)
        .with_values(vec![row(0, 0.5), row(1, -0.0)])
        .unwrap();
    replace_script(&mut value_edit, node, changed);
    let prepared = owner
        .prepare(
            original.revision().expected(),
            value_edit,
            original.assets().clone(),
        )
        .unwrap();
    let edited = owner.commit(prepared).unwrap().snapshot().clone();
    assert_eq!(
        edited.document().data().seed,
        original.document().data().seed
    );
    assert_eq!(
        edited.document().data().allocation,
        original.document().data().allocation
    );
    let compact = perty_engine::ir::NodeId::new(10);
    let (before_identity, _) =
        super::compile_saved_script_probe(original.document(), node, compact).unwrap();
    let (after_identity, _) =
        super::compile_saved_script_probe(edited.document(), node, compact).unwrap();
    assert_eq!(after_identity, before_identity);
    let mut later = original.document().candidate();
    let definition = script_definition(&later, node)
        .stage_source(
            "invalid source, still editable".to_owned().into(),
            [key("future")],
        )
        .unwrap()
        .with_values(vec![row(0, 0.875), row(2, 0.625)])
        .unwrap();
    replace_script(&mut later, node, definition);
    let prepared = owner
        .prepare(
            edited.revision().expected(),
            later,
            original.assets().clone(),
        )
        .unwrap();
    let later = owner.commit(prepared).unwrap().snapshot().clone();
    let mut removed = later.document().candidate();
    removed.instruments[0]
        .patch
        .graph
        .nodes
        .retain(|entry| entry.id != node);
    let prepared = owner
        .prepare(later.revision().expected(), removed, later.assets().clone())
        .unwrap();
    let removed = owner.commit(prepared).unwrap().snapshot().clone();
    let prepared = owner
        .prepare(
            removed.revision().expected(),
            original.document().candidate(),
            original.assets().clone(),
        )
        .unwrap();
    let restored = owner.commit(prepared).unwrap().snapshot().clone();
    let definition = script_definition(restored.document().data(), node);
    let old = script_definition(original.document().data(), node);
    assert_eq!(
        definition.parameter_state().values(),
        old.parameter_state().values()
    );
    assert_eq!(definition.state(), old.state());
    assert_eq!(
        definition.parameters().get(&key("future")),
        Some(ScriptParameterId::new(2))
    );
    assert_eq!(
        definition
            .parameter_state()
            .value(ScriptParameterId::new(2)),
        None
    );
    let prepared = owner
        .prepare(
            restored.revision().expected(),
            restored.document().candidate(),
            restored.assets().clone(),
        )
        .unwrap();
    assert_eq!(
        owner.commit(prepared).unwrap().effect(),
        SnapshotEffect::Unchanged
    );
}
