//! Authored native unhosted packages for the template host positive controls.
//! These are not V1 corpus members and borrow no source-project context.
use super::{owned_patch_cases, template_runtime_protocol::TemplateRuntimeHost};
use perty_project::{
    assets::CanonicalAssets,
    authoring::AllocationAuthority,
    editor::{
        CanvasPosition, EditorLayoutScope, EditorLayoutVersion, GraphLayout, ModuleGroup,
        NodeLayout,
    },
    format::package::ValidatedPackage,
    graph::{GraphDefinition, GraphEndpoint, GraphNode, NodeDefinition},
    identity::{EditorLayoutId, GroupId, NodeId},
    sampling::SamplingData,
    standalone::{PackageResources, TemplateCandidate, TemplateMetadata, TemplateOrigin},
    values::CanvasCoordinate,
};
use std::sync::Arc;

fn endpoint(node: NodeId, port: &str) -> GraphEndpoint {
    GraphEndpoint {
        node,
        port: port.to_owned().try_into().unwrap(),
    }
}

pub(super) fn filter_definition() -> NodeDefinition {
    serde_json::from_value(serde_json::json!({"filter":{
        "mode":perty_project::choices::FilterMode::Lowpass,"cutoff":2000.0,"resonance":0.3,
        "key_tracking":0.0,"drive":1.0,"envelope_amount":0.25,"cutoff_mod":1.0,
        "model":perty_project::choices::FilterModel::Standard,"morph":0.0
    }}))
    .unwrap()
}

/// Build each native control from actual typed fixture nodes and fresh native
/// allocation, then validate exact package resources and retained asset leases.
/// No standalone V1 data is wrapped in a ProjectFile for this construction.
#[derive(Debug, Clone, Copy)]
enum NativeControlKind {
    Voice,
    Channel,
    Filter,
    Lfo,
    DualEnvelope,
}

pub(super) fn packages() -> Vec<(TemplateRuntimeHost, Arc<ValidatedPackage>)> {
    use NativeControlKind as C;
    let mut result = Vec::new();
    for kind in [C::Voice, C::Channel, C::Filter, C::Lfo, C::DualEnvelope] {
        let (data, assets) = owned_patch_cases::fixture();
        let source = &data.instruments[0].patch.graph;
        let authority = AllocationAuthority::open(data.allocation.clone());
        let mut batch = authority.begin();
        let sampler = source
            .nodes
            .iter()
            .find(|node| matches!(node.definition, NodeDefinition::Sampler(_)))
            .unwrap()
            .clone();
        let envelope = source
            .nodes
            .iter()
            .find(|node| matches!(node.definition, NodeDefinition::Envelope(_)))
            .unwrap()
            .clone();
        let extra = match kind {
            C::Channel => Some(
                serde_json::from_value(serde_json::json!({"distortion":{
                    "mode":perty_project::choices::DistortionMode::SoftClip,"drive":0.5,"tone":0.5,
                    "mix":0.5,"bit_depth":16.0
                }}))
                .unwrap(),
            ),
            C::Filter => Some(filter_definition()),
            C::Lfo => Some(
                serde_json::from_value(serde_json::json!({"lfo":{
                    "waveform":perty_project::choices::LfoWaveform::Sine,"rate":5.5,"depth":0.3,
                    "phase":0.0,"tempo_sync":false,"sync_division":1.0,"retrigger":false
                }}))
                .unwrap(),
            ),
            C::Voice | C::DualEnvelope => None,
        }
        .map(|definition| GraphNode {
            id: batch.allocate().unwrap(),
            description: "Authored native host control".into(),
            definition,
        });
        let (nodes, edges, host) = match kind {
            C::Voice => {
                let amp = source
                    .nodes
                    .iter()
                    .find(|node| matches!(node.definition, NodeDefinition::Amplifier(_)))
                    .unwrap();
                (
                    source.nodes.clone(),
                    source.edges.clone(),
                    TemplateRuntimeHost::PatchOutput {
                        output: endpoint(amp.id, "out"),
                    },
                )
            }
            C::Channel => {
                let effect = extra.unwrap();
                let order = vec![effect.id];
                (
                    vec![effect],
                    vec![],
                    TemplateRuntimeHost::ChannelEnd { order },
                )
            }
            C::Filter => {
                let filter = extra.unwrap();
                let amp = source
                    .nodes
                    .iter()
                    .find(|node| matches!(node.definition, NodeDefinition::Amplifier(_)))
                    .unwrap()
                    .clone();
                let host = TemplateRuntimeHost::FilterInput {
                    input: endpoint(filter.id, "in"),
                    output: endpoint(amp.id, "out"),
                };
                let edges = vec![
                    perty_project::graph::GraphEdge {
                        id: batch.allocate().unwrap(),
                        from: endpoint(filter.id, "out"),
                        to: endpoint(amp.id, "in"),
                    },
                    perty_project::graph::GraphEdge {
                        id: batch.allocate().unwrap(),
                        from: endpoint(envelope.id, "out"),
                        to: endpoint(amp.id, "cv"),
                    },
                ];
                (vec![filter, envelope, amp], edges, host)
            }
            C::Lfo => {
                let lfo = extra.unwrap();
                let host = TemplateRuntimeHost::ModulatedFilter {
                    source: endpoint(lfo.id, "out"),
                };
                (vec![lfo], vec![], host)
            }
            C::DualEnvelope => {
                let host = TemplateRuntimeHost::DualEnvelope {
                    first: endpoint(envelope.id, "out"),
                    second: endpoint(envelope.id, "out"),
                };
                (vec![envelope], vec![], host)
            }
        };
        let uses_sampler = nodes.iter().any(|node| node.id == sampler.id);
        let position = CanvasPosition {
            x: CanvasCoordinate::try_from(0.0).unwrap(),
            y: CanvasCoordinate::try_from(0.0).unwrap(),
        };
        let graph = GraphDefinition {
            id: source.id,
            nodes,
            edges,
            output: None,
        };
        let layout = GraphLayout {
            version: EditorLayoutVersion,
            id: batch.allocate::<EditorLayoutId>().unwrap(),
            scope: EditorLayoutScope::Graph { graph: graph.id },
            nodes: graph
                .nodes
                .iter()
                .map(|node| NodeLayout {
                    node: node.id,
                    position,
                })
                .collect(),
            groups: vec![ModuleGroup {
                id: batch.allocate::<GroupId>().unwrap(),
                name: "Native control".into(),
                color: None,
                position,
                collapsed: false,
                members: graph.nodes.iter().map(|node| node.id).collect(),
                inputs: vec![],
                outputs: vec![],
            }],
            viewport: None,
        };
        let candidate = TemplateCandidate {
            resources: PackageResources {
                allocation: batch.candidate_snapshot(&authority).unwrap(),
                sampling: if uses_sampler {
                    data.sampling
                } else {
                    SamplingData::new(vec![], vec![]).unwrap()
                },
                tunings: vec![],
            },
            source_context: None,
            metadata: TemplateMetadata {
                name: format!("Native runtime control {kind:?}"),
                author_text: None,
                description: None,
                category: None,
                tags: vec![],
                color: None,
            },
            origin: TemplateOrigin::Unhosted {},
            graph,
            layout,
        };
        let mut retained = CanonicalAssets::default();
        for (id, encoding) in candidate.resources.sampling.asset_references() {
            assert_eq!(
                retained
                    .insert_lease(assets.lease(id, encoding).unwrap())
                    .unwrap(),
                id
            );
        }
        let validated = candidate.validate(retained).unwrap();
        result.push((
            host,
            Arc::new(ValidatedPackage::Template(Box::new(validated))),
        ));
    }
    result
}
