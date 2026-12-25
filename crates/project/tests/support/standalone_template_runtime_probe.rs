//! Actual unhosted package insertion, explicit host wiring and real Core probes.
use super::{
    native_template_runtime_controls as controls, native_template_runtime_host as host,
    owned_patch, owned_patch_cases, standalone_runtime_probe as preset,
    template_runtime_protocol::*,
};
use perty_project::{
    assets::CanonicalAssets,
    authoring::{
        AllocationAuthority,
        copy::{
            ChainInsertionPoint, TemplateDestination, TemplateInsertionOptions,
            TemplateOutputPolicy,
        },
        revision::ProjectSnapshot,
    },
    editor::{ModuleGroup, NodeLayout},
    format::{
        FormatReadLimits,
        package::{DecodedPackage, ValidatedPackage},
    },
    graph::{GraphEdge, GraphEndpoint, GraphNode, NodeDefinition},
    identity::{EntityKind, GraphId, NodeId},
    identity_table::EntityIdentity,
    mod_matrix::{ModMatrixDefinition, ModMatrixSlot, ModulationParameter, ModulationSource},
    standalone::TemplateCandidate,
    values::{BipolarAmount, ParameterKey},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

fn body(package: &ValidatedPackage) -> &TemplateCandidate {
    let ValidatedPackage::Template(template) = package else {
        panic!("actual native template required")
    };
    template.body()
}
fn resources(package: &ValidatedPackage) -> Vec<EntityIdentity> {
    let source = body(package);
    source
        .resources
        .sampling
        .samples()
        .iter()
        .map(|v| EntityIdentity::of(v.id()))
        .chain(
            source
                .resources
                .sampling
                .maps()
                .iter()
                .map(|v| EntityIdentity::of(v.id())),
        )
        .chain(
            source
                .resources
                .tunings
                .iter()
                .map(|v| EntityIdentity::of(v.id())),
        )
        .collect()
}
struct Imported {
    graph: GraphId,
    nodes: Vec<GraphNode>,
    edges: Vec<GraphEdge>,
    group: ModuleGroup,
    positions: Vec<NodeLayout>,
    destinations: BTreeSet<EntityIdentity>,
    inverse: BTreeMap<EntityIdentity, EntityIdentity>,
}
impl Imported {
    fn assert_unchanged(&self, snapshot: &ProjectSnapshot) {
        let graph = snapshot.document().dsp_graph(self.graph).unwrap();
        let nodes: Vec<_> = graph
            .nodes
            .iter()
            .filter(|v| self.destinations.contains(&EntityIdentity::of(v.id)))
            .cloned()
            .collect();
        let edges: Vec<_> = graph
            .edges
            .iter()
            .filter(|v| self.destinations.contains(&EntityIdentity::of(v.id)))
            .cloned()
            .collect();
        assert_eq!(
            nodes, self.nodes,
            "host changed copied template node definitions"
        );
        assert_eq!(
            edges, self.edges,
            "host changed copied template internal edges"
        );
        let layouts = &snapshot.document().data().editor.layouts;
        let group = layouts
            .iter()
            .flat_map(|v| &v.groups)
            .find(|v| v.id == self.group.id)
            .unwrap();
        assert_eq!(
            group, &self.group,
            "host changed copied template group/interfaces"
        );
        let positions: Vec<_> = layouts
            .iter()
            .flat_map(|v| &v.nodes)
            .filter(|v| self.destinations.contains(&EntityIdentity::of(v.node)))
            .cloned()
            .collect();
        assert_eq!(
            positions, self.positions,
            "host changed copied template geometry"
        );
    }
    fn source_node(&self, destination: NodeId, package: &ValidatedPackage) -> NodeId {
        let source = self.inverse.get(&EntityIdentity::of(destination)).unwrap();
        body(package)
            .graph
            .nodes
            .iter()
            .find(|node| EntityIdentity::of(node.id) == *source)
            .unwrap()
            .id
    }
}
fn matrix(source: GraphEndpoint, filter: NodeId, amount: BipolarAmount) -> ModMatrixDefinition {
    let mut slots: Vec<_> = (0_u8..16)
        .map(|position| ModMatrixSlot {
            position: position.try_into().unwrap(),
            source: None,
            destination: None,
            amount: BipolarAmount::try_from(0.0).unwrap(),
            enabled: false,
            script: None,
        })
        .collect();
    slots[0].source = Some(ModulationSource::Signal {
        node: source.node,
        port: source.port,
    });
    slots[0].destination = Some(ModulationParameter {
        node: filter,
        parameter: ParameterKey::try_from("cutoff".to_owned()).unwrap().into(),
    });
    slots[0].amount = amount;
    slots[0].enabled = true;
    ModMatrixDefinition::new(perty_project::choices::ModMatrixGridSize::Grid1x1, slots).unwrap()
}
fn compile(snapshot: &ProjectSnapshot) -> Result<owned_patch::NativeProgram, owned_patch::Fault> {
    owned_patch::compile(
        snapshot,
        &owned_patch_cases::requests(snapshot),
        owned_patch_cases::profile(),
        owned_patch_cases::limits(),
        owned_patch::MixPolicy::FloatHeadroom,
    )
}
#[derive(Debug, Clone, Copy)]
enum BindingKind {
    Oscillator,
    Amplifier,
    Filter,
    Lfo,
    Envelope,
    Chorus,
    Reverb,
    Delay,
    Distortion,
    Eq,
}

fn require_kind(package: &ValidatedPackage, id: NodeId, expected: BindingKind) {
    use BindingKind as K;
    let node = body(package)
        .graph
        .nodes
        .iter()
        .find(|node| node.id == id)
        .unwrap();
    assert!(
        matches!(
            (&node.definition, expected),
            (NodeDefinition::Oscillator(_), K::Oscillator)
                | (NodeDefinition::Amplifier(_), K::Amplifier)
                | (NodeDefinition::Filter(_), K::Filter)
                | (NodeDefinition::Lfo(_), K::Lfo)
                | (NodeDefinition::Envelope(_), K::Envelope)
                | (NodeDefinition::Chorus(_), K::Chorus)
                | (NodeDefinition::Reverb(_), K::Reverb)
                | (NodeDefinition::Delay(_), K::Delay)
                | (NodeDefinition::Distortion(_), K::Distortion)
                | (NodeDefinition::Eq(_), K::Eq)
        ),
        "declared host binding kind differs: {id:?}, expected {expected:?}"
    );
}

/// Check the declared native port contract for the deliberately closed host
/// subset, before any earlier compiler refusal can hide an invalid endpoint.
fn require_endpoint(
    package: &ValidatedPackage,
    endpoint: &GraphEndpoint,
    expected: BindingKind,
    direction: perty_project::authoring::presentation::PortDirection,
) {
    require_kind(package, endpoint.node, expected);
    let port = match (expected, direction) {
        (BindingKind::Filter, perty_project::authoring::presentation::PortDirection::Input) => "in",
        (
            BindingKind::Oscillator
            | BindingKind::Amplifier
            | BindingKind::Filter
            | BindingKind::Lfo
            | BindingKind::Envelope,
            perty_project::authoring::presentation::PortDirection::Output,
        ) => "out",
        _ => panic!("host endpoint has no reviewed native port contract"),
    };
    assert_eq!(
        endpoint.port.as_str(),
        port,
        "declared host binding port differs"
    );
}

fn assert_host_bindings(package: &ValidatedPackage, context: &TemplateRuntimeHost) {
    use BindingKind as K;
    use perty_project::authoring::presentation::PortDirection::{Input, Output};
    let label = body(package).metadata.name.as_str();
    match context {
        TemplateRuntimeHost::PatchOutput { output } => {
            let kind = match label {
                "Basic Synth Voice"
                | "Dual Oscillator Voice"
                | "AM Synthesis"
                | "Subtractive 101"
                | "Native runtime control Voice"
                | "Captured Sampler runtime" => K::Amplifier,
                "FM Pair" => K::Oscillator,
                _ => panic!("Patch host needs a reviewed output-kind policy: {label}"),
            };
            require_endpoint(package, output, kind, Output);
        }
        TemplateRuntimeHost::ChannelEnd { order } => {
            let expected: &[K] = match label {
                "Chorus + Reverb" => &[K::Chorus, K::Reverb],
                "Delay + Reverb" => &[K::Delay, K::Reverb],
                "Distortion + EQ" => &[K::Distortion, K::Eq],
                "Native runtime control Channel" => &[K::Distortion],
                _ => panic!("Channel host needs a reviewed kind/order policy: {label}"),
            };
            assert_eq!(order.len(), expected.len());
            for (node, kind) in order.iter().zip(expected) {
                require_kind(package, *node, *kind);
            }
        }
        TemplateRuntimeHost::FilterInput { input, output } => {
            require_endpoint(package, input, K::Filter, Input);
            let kind = match label {
                "Filter Sweep" => K::Filter,
                "Native runtime control Filter" => K::Amplifier,
                _ => panic!("Filter host needs a reviewed output-kind policy: {label}"),
            };
            require_endpoint(package, output, kind, Output);
        }
        TemplateRuntimeHost::ModulatedFilter { source } => {
            require_endpoint(package, source, K::Lfo, Output)
        }
        TemplateRuntimeHost::DualEnvelope { first, second } => {
            require_endpoint(package, first, K::Envelope, Output);
            require_endpoint(package, second, K::Envelope, Output);
        }
    }
}

pub(super) fn run_package(
    package: Arc<ValidatedPackage>,
    context: &TemplateRuntimeHost,
) -> TemplateRuntimeOutcome {
    let original_bytes = package.encode(FormatReadLimits::DEFAULT).unwrap();
    assert_host_bindings(&package, context);
    let mut frame = host::prepare(context);
    let before = frame.owner.snapshot();
    let destination = match context {
        TemplateRuntimeHost::ChannelEnd { .. } => TemplateDestination::Channel {
            graph: frame.channel,
            at: ChainInsertionPoint::End,
        },
        _ => TemplateDestination::Patch { graph: frame.patch },
    };
    let plan = frame
        .owner
        .plan_template_insertion(
            Arc::clone(&package),
            TemplateInsertionOptions {
                destination,
                unhosted_order: match context {
                    TemplateRuntimeHost::ChannelEnd { order } => Some(order.clone()),
                    _ => None,
                },
                output: TemplateOutputPolicy::KeepDestination,
            },
            resources(&package),
        )
        .unwrap();
    let copy = plan.copy_plan();
    let mappings: Vec<_> = copy.mappings().collect();
    let destinations: BTreeSet<_> = mappings.iter().map(|(_, to)| *to).collect();
    assert!(mappings.iter().all(|(from, to)| from.kind() == to.kind()
        && to.ordinal().as_u64() > before.document().data().allocation.high_water().as_u64()));
    assert!(!destinations.contains(&EntityIdentity::of(frame.patch)));
    assert!(!destinations.contains(&EntityIdentity::of(frame.channel)));
    let inverse = mappings.iter().map(|(from, to)| (*to, *from)).collect();
    let map_endpoint = |endpoint: &GraphEndpoint| {
        assert!(
            body(&package)
                .graph
                .nodes
                .iter()
                .any(|v| v.id == endpoint.node)
        );
        let node = copy
            .remap_owned(&copy.qualify_owned(endpoint.node).unwrap())
            .unwrap();
        GraphEndpoint {
            node,
            port: endpoint.port.clone(),
        }
    };
    let mapped_group = copy
        .remap_owned(
            &copy
                .qualify_owned(body(&package).layout.groups[0].id)
                .unwrap(),
        )
        .unwrap();
    let bindings = copy.model_bindings().unwrap();
    let prepared = frame
        .owner
        .prepare_template_insertion(&plan, &bindings, preset::copy_limits())
        .unwrap();
    let candidate = prepared.candidate();
    let graph = candidate.dsp_graph(destination.graph()).unwrap();
    let imported = Imported {
        graph: graph.id,
        nodes: graph
            .nodes
            .iter()
            .filter(|v| destinations.contains(&EntityIdentity::of(v.id)))
            .cloned()
            .collect(),
        edges: graph
            .edges
            .iter()
            .filter(|v| destinations.contains(&EntityIdentity::of(v.id)))
            .cloned()
            .collect(),
        group: candidate
            .data()
            .editor
            .layouts
            .iter()
            .flat_map(|v| &v.groups)
            .find(|v| v.id == mapped_group)
            .unwrap()
            .clone(),
        positions: candidate
            .data()
            .editor
            .layouts
            .iter()
            .flat_map(|v| &v.nodes)
            .filter(|v| destinations.contains(&EntityIdentity::of(v.node)))
            .cloned()
            .collect(),
        destinations,
        inverse,
    };
    let (prepared, report) = prepared.into_parts();
    assert_eq!(report.destination.graph(), destination.graph());
    let committed = frame.owner.commit(prepared).unwrap();
    imported.assert_unchanged(committed.snapshot());
    let before = frame.owner.snapshot();
    let mut data = before.document().candidate();
    let authority = AllocationAuthority::open(data.allocation.clone());
    let mut batch = authority.begin();
    let graph = &mut data.instruments[0].patch.graph;
    let mut host_matrix = None;
    match context {
        TemplateRuntimeHost::PatchOutput { output } => graph.output = Some(map_endpoint(output)),
        TemplateRuntimeHost::ChannelEnd { .. } => {}
        TemplateRuntimeHost::FilterInput { input, output } => {
            host::connect(
                &mut batch,
                graph,
                host::endpoint(frame.sampler.unwrap(), "out"),
                map_endpoint(input),
            );
            graph.output = Some(map_endpoint(output));
        }
        TemplateRuntimeHost::ModulatedFilter { source } => {
            let id = batch.allocate::<NodeId>().unwrap();
            graph.nodes.push(GraphNode {
                id,
                description: "Explicit native host cutoff Matrix".into(),
                definition: NodeDefinition::ModMatrix(Box::new(matrix(
                    map_endpoint(source),
                    frame.filter.unwrap(),
                    BipolarAmount::try_from(0.25).unwrap(),
                ))),
            });
            host_matrix = Some(id);
        }
        TemplateRuntimeHost::DualEnvelope { first, second } => {
            host::connect(
                &mut batch,
                graph,
                map_endpoint(first),
                host::endpoint(frame.amplifier.unwrap(), "cv"),
            );
            host::connect(
                &mut batch,
                graph,
                map_endpoint(second),
                host::endpoint(frame.second_amplifier.unwrap(), "cv"),
            );
        }
    }
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
    let prepared = frame
        .owner
        .prepare(before.revision().expected(), data, before.assets().clone())
        .unwrap();
    let committed = frame.owner.commit(prepared).unwrap();
    imported.assert_unchanged(committed.snapshot());
    let snapshot = preset::attach_note(&mut frame.owner, frame.instrument);
    imported.assert_unchanged(&snapshot);
    assert_eq!(frame.registry.registered_count().get(), 1);
    let perty_project::timeline::Placement::Pattern(placement) =
        &snapshot.document().data().placements[0]
    else {
        panic!("one native pattern placement")
    };
    assert_eq!(placement.gain.as_gain(), perty_core::Gain::UNITY);
    assert!(
        !imported
            .destinations
            .contains(&EntityIdentity::of(placement.id))
    );
    let outcome = match compile(&snapshot) {
        Ok(program) => {
            imported.assert_unchanged(program.snapshot());
            assert_eq!(program.contexts().len(), 1);
            assert_eq!(program.notes().references().len(), 1);
            let authored_template_nodes = program
                .authored()
                .keys()
                .filter(|id| imported.destinations.contains(&EntityIdentity::of(**id)))
                .count();
            assert!(
                authored_template_nodes > 0,
                "compiled program contains only host authored nodes"
            );
            let frames = if host_matrix.is_some() { 8192 } else { 256 };
            let audio = owned_patch_cases::render(&program, frames);
            assert!(!audio.is_empty() && audio.iter().all(|v| v.is_finite()));
            let peak = audio.iter().map(|v| v.abs()).fold(0.0_f32, f32::max);
            let mut dispositions: Vec<_> = program
                .dispositions()
                .iter()
                .map(|disposition| {
                    if let owned_patch::Disposition::ModulationContainer(node) = disposition
                        && Some(*node) == host_matrix
                    {
                        assert!(!imported.destinations.contains(&EntityIdentity::of(*node)));
                        TemplateRuntimeDisposition::HostModulationContainer
                    } else {
                        TemplateRuntimeDisposition::Compiler {
                            scope: preset::normalized_disposition(
                                disposition,
                                &imported.inverse,
                                placement.id,
                            ),
                        }
                    }
                })
                .collect();
            dispositions.sort();
            let influence = if let Some(matrix_id) = host_matrix {
                let TemplateRuntimeHost::ModulatedFilter { source } = context else {
                    panic!("Matrix host")
                };
                let mapped = map_endpoint(source).node;
                assert_eq!(program.modulations().len(), 1);
                let route = &program.modulations()[0];
                assert_eq!(
                    route.ir().source_signal(),
                    Some((program.authored()[&mapped], perty_engine::ir::PortId::FIRST))
                );
                assert_eq!(
                    route.ir().target(),
                    (
                        program.authored()[&frame.filter.unwrap()],
                        perty_engine::ir::parameters::FILTER_CUTOFF
                    )
                );
                assert_eq!(
                    route.identity().matrix_owner().unwrap(),
                    perty_engine::logical::LogicalNodeIdentity::new(
                        perty_engine::logical::ProjectNamespace::from_bytes(
                            *snapshot.document().data().allocation.namespace().as_bytes()
                        ),
                        matrix_id.as_u64()
                    )
                    .unwrap()
                );
                assert_eq!(
                    route.identity().matrix_position().unwrap(),
                    0_u8.try_into().unwrap()
                );
                let depth = 0.25 * owned_patch::CUTOFF_MOD_SEMITONES;
                assert_eq!(
                    route.ir().depth(),
                    perty_engine::ir::ModulationDepth::new(
                        perty_engine::ir::ModulationUnit::Semitones,
                        depth
                    )
                    .unwrap()
                );
                assert!(depth > 0.0);
                let actual = frame.owner.snapshot();
                let mut counter = actual.document().candidate();
                let node = counter.instruments[0]
                    .patch
                    .graph
                    .nodes
                    .iter_mut()
                    .find(|node| node.id == matrix_id)
                    .unwrap();
                let NodeDefinition::ModMatrix(definition) = &mut node.definition else {
                    panic!("host Matrix")
                };
                let mut slots = definition.slots().to_vec();
                assert_eq!(slots[0].amount, BipolarAmount::try_from(0.25).unwrap());
                slots[0].amount = BipolarAmount::try_from(0.0).unwrap();
                **definition = ModMatrixDefinition::new(definition.grid_size(), slots).unwrap();
                let expected_counter = counter.clone();
                let prepared = frame
                    .owner
                    .prepare(
                        actual.revision().expected(),
                        counter,
                        actual.assets().clone(),
                    )
                    .unwrap();
                let committed = frame.owner.commit(prepared).unwrap();
                assert_eq!(committed.snapshot().document().data(), &expected_counter);
                imported.assert_unchanged(committed.snapshot());
                let zero = compile(committed.snapshot()).unwrap();
                imported.assert_unchanged(zero.snapshot());
                assert_eq!(zero.snapshot().document().data(), &expected_counter);
                let reference = owned_patch_cases::render(&zero, frames);
                assert_eq!(audio.len(), reference.len());
                assert!(reference.iter().all(|sample| sample.is_finite()));
                let difference = audio
                    .iter()
                    .zip(&reference)
                    .map(|(a, b)| (a - b).abs())
                    .fold(0.0_f32, f32::max);
                assert!(
                    difference > 0.000001,
                    "template LFO has no observed influence: {difference}"
                );
                TemplateInfluence::FilterModulation {
                    source: source.node,
                    slot_amount: BipolarAmount::try_from(0.25).unwrap(),
                    depth_semitones: depth,
                    compared_frames: audio.len() / 2,
                    maximum_absolute_difference: difference,
                }
            } else {
                TemplateInfluence::NotCompared
            };
            TemplateRuntimeOutcome::Compiled(TemplateCompiled {
                authored_template_nodes,
                authored_host_nodes: program.authored().len() - authored_template_nodes,
                rendered_frames: audio.len() / 2,
                maximum_absolute_sample: peak,
                dispositions,
                influence,
            })
        }
        Err(owned_patch::Fault::Unsupported { owner, field }) => {
            let graph = snapshot.document().dsp_graph(imported.graph).unwrap();
            let classification = match owner.kind() {
                EntityKind::Node if imported.destinations.contains(&owner) => {
                    let node = imported
                        .nodes
                        .iter()
                        .find(|v| EntityIdentity::of(v.id) == owner)
                        .unwrap();
                    assert!(
                        preset::source_node_refusal(
                            &snapshot.document().data().instruments[0],
                            node,
                            field
                        ),
                        "unreviewed template node refusal: {field}"
                    );
                    TemplateUnsupportedOwner::Node {
                        source: imported.source_node(node.id, &package),
                        definition: preset::definition_name(&node.definition),
                    }
                }
                EntityKind::Edge if imported.destinations.contains(&owner) => {
                    assert_eq!(field, "target port/domain");
                    let edge = imported
                        .edges
                        .iter()
                        .find(|v| EntityIdentity::of(v.id) == owner)
                        .unwrap();
                    let from = imported
                        .nodes
                        .iter()
                        .find(|v| v.id == edge.from.node)
                        .unwrap();
                    let to = imported
                        .nodes
                        .iter()
                        .find(|v| v.id == edge.to.node)
                        .unwrap();
                    assert!(
                        matches!(from.definition, NodeDefinition::Envelope(_))
                            && matches!(to.definition, NodeDefinition::Filter(_))
                    );
                    assert_eq!(edge.from.port.as_str(), "out");
                    assert_eq!(edge.to.port.as_str(), "cutoff_cv");
                    let original = body(&package)
                        .graph
                        .edges
                        .iter()
                        .find(|v| EntityIdentity::of(v.id) == imported.inverse[&owner])
                        .unwrap();
                    TemplateUnsupportedOwner::Edge {
                        source: original.id,
                        from: original.from.clone(),
                        to: original.to.clone(),
                    }
                }
                EntityKind::Graph
                    if owner == EntityIdentity::of(frame.patch)
                        && field == "multiple playable targets" =>
                {
                    let active = preset::active_component(graph);
                    assert!(
                        !graph.nodes.iter().any(|node| active.contains(&node.id)
                            && matches!(node.definition, NodeDefinition::Envelope(_))
                            && !imported.destinations.contains(&EntityIdentity::of(node.id))),
                        "host Envelope contributed to the two-target refusal"
                    );
                    let mut source_envelopes: Vec<_> = imported
                        .nodes
                        .iter()
                        .filter(|v| {
                            active.contains(&v.id)
                                && matches!(v.definition, NodeDefinition::Envelope(_))
                        })
                        .map(|v| imported.source_node(v.id, &package))
                        .collect();
                    source_envelopes.sort();
                    assert!(source_envelopes.len() >= 2);
                    TemplateUnsupportedOwner::SourceEnvelopeMultiplicityInDestinationPatch {
                        source_envelopes,
                    }
                }
                _ => panic!("host or unreviewed refusal: {owner:?}.{field}"),
            };
            TemplateRuntimeOutcome::Excluded {
                owner: classification,
                field: field.into(),
            }
        }
        Err(error) => panic!("host/import/resource/Core failure: {error}"),
    };
    assert_eq!(
        original_bytes,
        package.encode(FormatReadLimits::DEFAULT).unwrap()
    );
    outcome
}

#[test]
#[ignore = "invoked with the actual native template corpus by native_builtin_projects"]
fn qualify_actual_native_template_packages() {
    let input = std::env::var_os("PERTYLIZER_NATIVE_TEMPLATE_PROBE_INPUT")
        .expect("actual native template input");
    let output = std::env::var_os("PERTYLIZER_NATIVE_TEMPLATE_PROBE_OUTPUT")
        .expect("native template outcome path");
    assert!(std::fs::metadata(&input).unwrap().len() <= 64 * 1024 * 1024);
    let input: TemplateProbeInput = serde_json::from_slice(&std::fs::read(input).unwrap()).unwrap();
    assert_eq!(input.format, TemplateProbeFormat::NativeTemplatesV2);
    assert_eq!(input.host, TemplateBaseHost::Native12TetStereo44100A4);
    assert_eq!(input.cases.len(), 12);
    let mut controls = Vec::new();
    for (host, package) in controls::packages() {
        let TemplateRuntimeOutcome::Compiled(compiled) = run_package(package, &host) else {
            panic!("native control excluded: {host:?}")
        };
        assert!(compiled.maximum_absolute_sample > 0.0);
        controls.push(TemplateControlResult { host, compiled });
    }
    assert_eq!(controls.len(), 5);
    let mut names = BTreeSet::new();
    let mut cases = Vec::new();
    for case in input.cases {
        assert!(names.insert(case.name.clone()));
        let package = Arc::new(
            DecodedPackage::decode(&case.native_json, FormatReadLimits::DEFAULT)
                .unwrap()
                .validate(CanonicalAssets::default())
                .unwrap(),
        );
        assert_eq!(body(&package).metadata.name, case.name);
        if case.name == "Basic Synth Voice" {
            let TemplateRuntimeHost::PatchOutput { output } = &case.host else {
                panic!("declared Basic host")
            };
            let oscillator = body(&package)
                .graph
                .nodes
                .iter()
                .find(|node| matches!(node.definition, NodeDefinition::Oscillator(_)))
                .unwrap()
                .id;
            let wrong_kind = TemplateRuntimeHost::PatchOutput {
                output: GraphEndpoint {
                    node: oscillator,
                    port: output.port.clone(),
                },
            };
            assert!(
                std::panic::catch_unwind(|| assert_host_bindings(&package, &wrong_kind)).is_err(),
                "earlier Oscillator refusal must not hide a wrong output kind"
            );
            let wrong_port = TemplateRuntimeHost::PatchOutput {
                output: GraphEndpoint {
                    node: output.node,
                    port: "not_a_native_output".to_owned().try_into().unwrap(),
                },
            };
            assert!(
                std::panic::catch_unwind(|| assert_host_bindings(&package, &wrong_port)).is_err(),
                "earlier Oscillator refusal must not hide a nonexistent output port"
            );
        }
        let digest = package.semantic_digest().unwrap().bytes();
        let outcome = run_package(package, &case.host);
        cases.push(TemplateProbeResult {
            name: case.name,
            package_digest: digest,
            host: case.host,
            outcome,
        });
    }
    let result = TemplateProbeOutput {
        format: input.format,
        host: input.host,
        controls,
        cases,
    };
    std::fs::write(output, serde_json::to_vec_pretty(&result).unwrap()).unwrap();
}
