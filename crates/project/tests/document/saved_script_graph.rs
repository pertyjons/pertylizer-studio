use super::*;
use perty_engine::time::FrameCount;
use perty_engine::{
    compile::{RenderConfig, compile},
    ir::{
        ExecutionScope, GraphIr, IrNodeKind, NodeId as CoreNode, ParameterId, PortId, SignalDomain,
    },
    logical::{
        DerivedNodeIdentity, DerivedNodeRole, LogicalGraphIdentity,
        LogicalNodeIdentity as CoreLogical, LogicalNodeMap, LogicalScriptBinding,
        LogicalScriptSource, ProjectNamespace as CoreNamespace,
    },
    node::InstalledParameterDescription,
    plan::CompiledPlan,
    profile::HostProfile,
    quantities::{ChannelLayout, ParameterValue},
    script::{
        CanonicalScriptIdentity, ParameterRead, ScriptBinding as CoreBinding, ScriptChannel,
        ScriptDomain as CoreDomain, ScriptSource,
    },
    validate::{PortDirection, PortSpec},
};
use perty_project::{
    mod_matrix::ModulationParameterLayer,
    script_bindings::{
        ScriptAudioChannel, ScriptAudioLayout, ScriptBindingError, ScriptBindingTarget,
        ScriptParameterAddress, ScriptParameterRepresentation,
    },
};
use perty_project::{
    script_bindings::{
        ScriptBinding, ScriptBindingConstant, ScriptBindingTable, ScriptModuleInstance,
        ScriptModuleSelector,
    },
    script_parameters::{ScriptKnobValue, ScriptParameterState, ScriptStoredValue},
    scripts::{ScriptDefinition, ScriptDomain, ScriptParameterHistory, ScriptParameterId},
};
use perty_script::{compile::SourceInput, span::Span, symbols::Context};
use std::collections::{BTreeMap, BTreeSet};

mod admission;
use admission::*;
mod fixtures;
use fixtures::*;
mod native_lfo;
mod refusals;

#[test]
fn reloaded_whole_script_graph_uses_actual_bindings_at_two_rates_and_arbitrary_compact_addresses() {
    let (f, (control, audio, sink)) = full_fixture();
    let expected: Vec<_> = (0..256_u16)
        .flat_map(|frame| {
            if frame < 64 {
                [0_u32, 0]
            } else {
                let value = f32::from(frame - 64 + 1) / 1024.0 + 0.875;
                [value.to_bits(), (-value).to_bits()]
            }
        })
        .collect();
    for extra in [false, true] {
        let mut candidate = f.document.candidate();
        graph_mut(&mut candidate, f.graph).nodes.reverse();
        let extra_node = if extra {
            let authority = AllocationAuthority::open(candidate.allocation.clone());
            let mut batch = authority.begin();
            let id = mint(&mut batch);
            let value = definition(
                &mut batch,
                ScriptDomain::Control,
                "out = -0.25",
                &[],
                &[],
                vec![],
            );
            graph_mut(&mut candidate, f.graph)
                .nodes
                .insert(0, node(id, value));
            candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
            Some(id)
        } else {
            None
        };
        let document = reload(&f, candidate);
        let before = serde_json::to_vec(&document).unwrap();
        for rate in [48_000.0, 96_000.0] {
            for [c, a, s] in [[10, 20, 30], [0, 73, u32::MAX]] {
                let mut rows = vec![
                    (sink, CoreNode::new(s)),
                    (control, CoreNode::new(c)),
                    (audio, CoreNode::new(a)),
                ];
                if let Some(id) = extra_node {
                    rows.insert(0, (id, CoreNode::new(45)));
                }
                let plan = prepare(
                    &document,
                    f.graph,
                    &rows,
                    CoreNode::new(44),
                    profile(rate, ChannelLayout::Stereo),
                )
                .unwrap();
                assert_eq!(
                    plan.plan.sample_rate(),
                    profile(rate, ChannelLayout::Stereo)
                        .capabilities()
                        .sample_rate()
                );
                let actual: BTreeSet<_> = plan
                    .plan
                    .prepared_scripts()
                    .iter()
                    .map(|program| program.canonical_identity().unwrap().node())
                    .collect();
                let expected_nodes: BTreeSet<_> =
                    rows.iter().map(|&(id, _)| logical(&document, id)).collect();
                assert_eq!(actual, expected_nodes);
                assert_eq!(plan.plan.prepared_scripts().len(), rows.len());
                let expected_output = DerivedNodeIdentity::new(DerivedNodeRole::GraphOutput {
                    owner: LogicalGraphIdentity::new(
                        CoreNamespace::from_bytes(
                            *document.data().allocation.namespace().as_bytes(),
                        ),
                        f.graph.as_u64(),
                    )
                    .unwrap(),
                })
                .unwrap();
                assert_eq!(plan.derived, vec![(CoreNode::new(44), expected_output)]);
                partitions(&plan.plan, &expected);
                assert_eq!(serde_json::to_vec(&document).unwrap(), before);
            }
        }
    }
}

#[test]
fn actual_profile_intrinsics_first_sample_and_mono_duplication_are_callback_independent() {
    let (f, id) = single(
        ScriptDomain::AudioMono,
        "out = sr / 384000 + cr / 6000 + first_sample / 8",
    );
    for rate in [48_000.0, 96_000.0] {
        for layout in [ChannelLayout::Mono, ChannelLayout::Stereo] {
            let plan = prepare(
                &f.document,
                f.graph,
                &[(id, CoreNode::new(17))],
                CoreNode::new(18),
                profile(rate, layout),
            )
            .unwrap();
            let expected: Vec<_> = (0..256)
                .flat_map(|frame| {
                    std::iter::repeat_n(
                        if frame < 64 {
                            0_u32
                        } else if frame == 64 {
                            (rate / 192000.0 + 0.125_f32).to_bits()
                        } else {
                            (rate / 192000.0).to_bits()
                        },
                        layout.channels(),
                    )
                })
                .collect();
            assert_eq!(
                plan.report.rows().len(),
                perty_engine::report::ResourceField::COUNT
            );
            assert!(plan.warnings.source.is_empty());
            let widens = plan.warnings.core.iter().any(|warning| {
                matches!(
                    warning,
                    perty_engine::diagnostics::CompileWarning::ConversionInserted {
                        conversion: perty_engine::validate::Conversion::MonoToStereo,
                        ..
                    }
                )
            });
            assert_eq!(widens, layout == ChannelLayout::Stereo);
            partitions(&plan.plan, &expected);
        }
    }
}

#[test]
fn self_previous_and_cross_parameter_reads_do_not_need_topological_program_order() {
    for self_read in [false, true] {
        let (f, (a, b)) = fixture_with(|batch| {
            let graph = mint(batch);
            let a = mint(batch);
            let b = mint(batch);
            let a_definition = definition(
                batch,
                ScriptDomain::AudioMono,
                "param knob = 0.125 [0, 1]\nsrc p = alias.out\nout = p",
                &["retired", "knob"],
                &[(1, 0.25)],
                vec![row(
                    "alias",
                    parameter(
                        if self_read { a } else { b },
                        if self_read {
                            ModulationParameterLayer::PreviousResolved
                        } else {
                            ModulationParameterLayer::Base
                        },
                    ),
                )],
            );
            let b_definition = definition(
                batch,
                ScriptDomain::AudioMono,
                "param knob = 0.125 [0, 1]\nsrc p = alias.out\nout = p",
                &["retired", "knob"],
                &[(1, 0.375)],
                vec![row("alias", parameter(a, ModulationParameterLayer::Base))],
            );
            (
                GraphDefinition {
                    id: graph,
                    nodes: vec![node(b, b_definition), node(a, a_definition)],
                    edges: vec![],
                    output: Some(GraphEndpoint {
                        node: a,
                        port: port("out"),
                    }),
                },
                (a, b),
            )
        });
        let document = reload(&f, f.document.candidate());
        let plan = prepare(
            &document,
            f.graph,
            &[(b, CoreNode::new(0)), (a, CoreNode::new(73))],
            CoreNode::new(74),
            profile(48_000.0, ChannelLayout::Mono),
        )
        .unwrap();
        let value = if self_read { 0.25_f32 } else { 0.375_f32 };
        partitions(
            &plan.plan,
            &(0..256)
                .map(|frame| if frame < 64 { 0 } else { value.to_bits() })
                .collect::<Vec<_>>(),
        );
    }
}

#[test]
fn only_actual_program_warnings_and_final_conversion_report_are_returned() {
    let (f, id) = single(ScriptDomain::AudioMono, "arr t = [0.375]\nout = t[2]");
    let result = prepare(
        &f.document,
        f.graph,
        &[(id, CoreNode::new(10))],
        CoreNode::new(44),
        profile(48_000.0, ChannelLayout::Stereo),
    )
    .unwrap();
    assert_eq!(
        result.warnings.source.len(),
        1,
        "interface-pass warnings are not reported twice"
    );
    let warning = &result.warnings.source[0];
    assert_eq!(
        warning.owner,
        LogicalNodeIdentity::new(f.document.data().allocation.namespace(), id)
    );
    assert!(!warning.diagnostic.is_error());
    assert!(warning.diagnostic.message.contains("out of bounds"));
    assert!(warning.diagnostic.span.end > warning.diagnostic.span.start);
    assert!(result.warnings.core.iter().any(|warning| matches!(
        warning,
        perty_engine::diagnostics::CompileWarning::ConversionInserted {
            conversion: perty_engine::validate::Conversion::MonoToStereo,
            ..
        }
    )));
    let row = result
        .report
        .rows()
        .iter()
        .find(|row| row.field() == perty_engine::report::ResourceField::MaxNodes)
        .unwrap();
    assert!(
        matches!(row.requested(), perty_engine::report::ResourceAmount::Nodes(count) if count.get() == 2)
    );
    partitions(
        &result.plan,
        &(0..256)
            .flat_map(|frame| {
                std::iter::repeat_n(
                    if frame < 64 {
                        0_u32
                    } else {
                        0.375_f32.to_bits()
                    },
                    2,
                )
            })
            .collect::<Vec<_>>(),
    );
}
#[test]
fn validated_lookup_uses_the_central_capture_for_every_dsp_graph_role() {
    let (f, _) = full_fixture();
    let data = f.document.data();
    let all: Vec<_> = data
        .instruments
        .iter()
        .flat_map(|instance| [&instance.patch.graph, &instance.channel.inserts])
        .chain([&data.master.effects])
        .chain(data.returns.iter().map(|bus| &bus.effects))
        .collect();
    for graph in all {
        assert!(std::ptr::eq(f.document.dsp_graph(graph.id).unwrap(), graph));
        let capture = f.document.dsp_graph_capture(graph.id).unwrap();
        assert!(std::ptr::eq(capture.graph(), graph));
        assert_eq!(
            capture.processing_order().is_none(),
            capture.role() == DspGraphRole::Patch
        );
    }
    assert!(
        f.document
            .dsp_graph(GraphId::try_from(u64::MAX).unwrap())
            .is_none()
    );
    let node = data.instruments[0].patch.graph.nodes[0].id;
    assert!(
        f.document
            .dsp_graph(GraphId::try_from(node.as_u64()).unwrap())
            .is_none()
    );
}
