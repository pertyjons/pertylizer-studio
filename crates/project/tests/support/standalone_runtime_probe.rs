//! Explicit actual-native package probe; never a source-project conversion wrapper.
use super::{owned_patch, owned_patch_cases, runtime_protocol::*};
use perty_project::{
    assets::CanonicalAssets,
    authoring::{
        AllocationAuthority,
        copy::{
            CopyByteCount, CopyChoiceCount, CopyEntityCount, CopyLimits, DefaultTuningCopy,
            InheritedGlideCopy,
        },
        revision::{OpenInstanceCount, OpenInstanceRegistry, ProjectSnapshot},
        save::prepare_fresh_project_root,
    },
    document::{InstrumentInstance, Track},
    format::{
        FormatReadLimits,
        package::{DecodedPackage, ValidatedPackage},
    },
    graph::{GraphDefinition, NodeDefinition},
    identity::{
        EntityKind, InstrumentId, NodeId, NoteId, PatternId, PlacementId, ProjectNamespace, TrackId,
    },
    identity_table::EntityIdentity,
    standalone::{
        PackageExportOptions, PresetContent, PresetExportSelection, ProvenanceRedactionCount,
        SelectionReportCount, prepare_preset_export,
    },
    values::LinearGain,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};
pub(super) fn copy_limits() -> CopyLimits {
    CopyLimits {
        selected_entities: CopyEntityCount::new(10_000),
        binding_choices: CopyChoiceCount::new(10_000),
        captured_document_bytes: CopyByteCount::new(20_000_000),
        prepared_document_bytes: CopyByteCount::new(20_000_000),
        referenced_asset_bytes: CopyByteCount::new(20_000_000),
    }
}
fn instrument(package: &ValidatedPackage) -> &InstrumentInstance {
    let ValidatedPackage::Preset(preset) = package else {
        panic!("probe requires an actual native preset");
    };
    let PresetContent::Instrument(instrument) = &preset.body().content else {
        panic!("probe requires a complete instrument");
    };
    instrument
}
pub(super) fn selected_roots(package: &ValidatedPackage) -> Vec<EntityIdentity> {
    let ValidatedPackage::Preset(preset) = package else {
        panic!("preset");
    };
    let body = preset.body();
    std::iter::once(EntityIdentity::of(instrument(package).id))
        .chain(
            body.layouts
                .iter()
                .map(|layout| EntityIdentity::of(layout.id)),
        )
        .chain(
            body.resources
                .sampling
                .samples()
                .iter()
                .map(|sample| EntityIdentity::of(sample.id())),
        )
        .chain(
            body.resources
                .sampling
                .maps()
                .iter()
                .map(|map| EntityIdentity::of(map.id())),
        )
        .chain(
            body.resources
                .tunings
                .iter()
                .map(|tuning| EntityIdentity::of(tuning.id())),
        )
        .collect()
}
pub(super) fn attach_note(
    owner: &mut perty_project::authoring::revision::DocumentRevisionOwner,
    selected: InstrumentId,
) -> ProjectSnapshot {
    let before = owner.snapshot();
    let mut data = before.document().candidate();
    let authority = AllocationAuthority::open(data.allocation.clone());
    let mut batch = authority.begin();
    let pattern = batch.allocate::<PatternId>().unwrap();
    let note = batch.allocate::<NoteId>().unwrap();
    let track = batch.allocate::<TrackId>().unwrap();
    let placement = batch.allocate::<PlacementId>().unwrap();
    data.patterns.push(serde_json::from_value(serde_json::json!({"id":pattern,"name":"Explicit A4 runtime probe","description":"","length":960,"notes":[{"id":note,"start":0,"duration":240,"pitch":69,"velocity":1.0,"legato":false,"glide":null,"expression":null,"ornament":null,"note_graph":null}],"note_order":[note],"node_slots":[],"automation":[],"note_graph":null})).unwrap());
    data.tracks.push(serde_json::from_value(serde_json::json!({"instrument":{"id":track,"metadata":{"name":"Explicit runtime probe","description":"","color":[80,120,180,255]},"instrument":selected,"mix":{"volume":1.0,"pan":0.0,"mute":false},"sends":[],"automation":[]}})).unwrap());
    data.placements.push(serde_json::from_value(serde_json::json!({"pattern":{"id":placement,"pattern":pattern,"track":track,"start":0,"length_override":null,"loop_mode":"clip","transpose":0.0,"gain":1.0,"node_bindings":[]}})).unwrap());
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
    let prepared = owner
        .prepare(before.revision().expected(), data, before.assets().clone())
        .unwrap();
    owner.commit(prepared).unwrap().snapshot().clone()
}
pub(super) fn definition_name(definition: &NodeDefinition) -> String {
    let value = serde_json::to_value(definition).unwrap();
    let object = value.as_object().unwrap();
    assert_eq!(object.len(), 1);
    object.keys().next().unwrap().clone()
}
fn nodes(instance: &InstrumentInstance) -> impl Iterator<Item = &perty_project::graph::GraphNode> {
    instance
        .patch
        .graph
        .nodes
        .iter()
        .chain(&instance.channel.inserts.nodes)
}
/// Semantic whitelist: each accepted check reads the copied definition itself.
/// Import, host, resource, binding, identity and capacity faults never enter it.
fn intrinsic_node_refusal(definition: &NodeDefinition, field: &str) -> bool {
    match definition {
        NodeDefinition::SubOscillator(_) => false,
        NodeDefinition::AdditiveOsc(_) => false,
        NodeDefinition::AmFormant(_) => false,
        NodeDefinition::MechanicalNoise(_) => false,
        NodeDefinition::RingMod(_) => false,
        NodeDefinition::LadderFilter(_) => false,
        NodeDefinition::FormantFilter(_) => false,
        NodeDefinition::BodyResonance(_) => false,
        NodeDefinition::EnvelopeFollower(_) => false,
        NodeDefinition::DriftGenerator(_) => false,
        NodeDefinition::Oscillator(v) => field == "unison_voices" && v.unison_voices.as_u32() > 7,
        NodeDefinition::Filter(_) => false,
        NodeDefinition::Lfo(_) => false,
        NodeDefinition::Envelope(_) => false,
        NodeDefinition::Amplifier(_) => false,
        NodeDefinition::StereoOutput(_) => false,
        NodeDefinition::Delay(_) => matches!(field, "time_left" | "time_right" | "feedback"),
        NodeDefinition::Distortion(_) => field == "bit_depth",
        NodeDefinition::Compressor(_) => {
            matches!(field, "sidechain_filter" | "compressor settings")
        }
        NodeDefinition::Reverb(_)
        | NodeDefinition::Eq(_)
        | NodeDefinition::Limiter(_)
        | NodeDefinition::Chorus(_)
        | NodeDefinition::Waveshaper(_)
        | NodeDefinition::Phaser(_)
        | NodeDefinition::Univibe(_)
        | NodeDefinition::Flanger(_)
        | NodeDefinition::EnsembleChorus(_)
        | NodeDefinition::Sampler(_)
        | NodeDefinition::TransientShaper(_)
        | NodeDefinition::CrossoverSplitter(_)
        | NodeDefinition::FrequencyShifter(_)
        | NodeDefinition::ModalResonator(_)
        | NodeDefinition::BbdDelay(_)
        | NodeDefinition::ReverseGateReverb(_)
        | NodeDefinition::GranularFx(_)
        | NodeDefinition::ShimmerReverb(_)
        | NodeDefinition::Vocoder(_)
        | NodeDefinition::MidSide(_)
        | NodeDefinition::TiltEq(_) => false,
        _ => matches!(field, "node kind" | "effect node kind"),
    }
}
pub(super) fn active_component(graph: &GraphDefinition) -> BTreeSet<NodeId> {
    let mut active = graph
        .output
        .as_ref()
        .map(|output| output.node)
        .into_iter()
        .collect::<BTreeSet<_>>();
    loop {
        let before = active.len();
        for edge in &graph.edges {
            if active.contains(&edge.from.node) || active.contains(&edge.to.node) {
                active.insert(edge.from.node);
                active.insert(edge.to.node);
            }
        }
        if active.len() == before {
            return active;
        }
    }
}
/// A Matrix source-kind refusal also reads its reference's graph definition.
/// Verify that source-side property instead of treating the field as intrinsic
/// to the Matrix node, or admitting binding/host failures under the same owner.
pub(super) fn source_node_refusal(
    instance: &InstrumentInstance,
    node: &perty_project::graph::GraphNode,
    field: &str,
) -> bool {
    if intrinsic_node_refusal(&node.definition, field) {
        return true;
    }
    let NodeDefinition::ModMatrix(matrix) = &node.definition else {
        return false;
    };
    if field != "modulation source kind" {
        return false;
    }
    matrix.slots().iter().any(|slot| {
        if !slot.enabled || slot.destination.is_none() || slot.script.is_some() {
            return false;
        }
        match &slot.source {
            Some(perty_project::mod_matrix::ModulationSource::Signal { node, .. }) => instance
                .patch
                .graph
                .nodes
                .iter()
                .find(|candidate| candidate.id == *node)
                .is_some_and(|source| {
                    !owned_patch::is_control_modulation_source_for_probe(&source.definition)
                }),
            _ => false,
        }
    })
}
fn source_graph_refusal(instance: &InstrumentInstance, owner: EntityIdentity, field: &str) -> bool {
    let graph = &instance.patch.graph;
    if owner != EntityIdentity::of(graph.id) {
        return false;
    }
    let active = active_component(graph);
    let envelopes = graph
        .nodes
        .iter()
        .filter(|node| {
            active.contains(&node.id) && matches!(node.definition, NodeDefinition::Envelope(_))
        })
        .count();
    let samplers = graph
        .nodes
        .iter()
        .filter(|node| {
            active.contains(&node.id) && matches!(node.definition, NodeDefinition::Sampler(_))
        })
        .count();
    match field {
        "missing graph output" => graph.output.is_none(),
        "output port" => graph
            .output
            .as_ref()
            .is_some_and(|output| output.port.as_str() != "out"),
        "missing authored playable target" => envelopes == 0 && samplers == 0,
        _ => false,
    }
}
fn copied_destination_owners(
    plan: &perty_project::authoring::copy::PackageCopyPlan,
) -> BTreeSet<EntityIdentity> {
    plan.mappings()
        .map(|(_, destination)| destination)
        .collect()
}
pub(super) fn normalized_disposition(
    disposition: &owned_patch::Disposition,
    inverse: &BTreeMap<EntityIdentity, EntityIdentity>,
    harness_placement: PlacementId,
) -> RuntimeDisposition {
    let source_node = |id: NodeId| {
        let original = inverse.get(&EntityIdentity::of(id)).unwrap();
        assert_eq!(original.kind(), EntityKind::Node);
        // The inverse comes from the actual validated package's copy mapping.
        serde_json::from_value::<NodeId>(serde_json::json!(original.ordinal().to_string())).unwrap()
    };
    use owned_patch::Disposition as D;
    use perty_project::document::StealingStrategy;
    match disposition {
        D::UnqualifiedWholePerformance => RuntimeDisposition::UnqualifiedWholePerformance,
        D::NativeConfiguredNoteResources => RuntimeDisposition::NativeConfiguredNoteResources,
        D::OldestEligibleStealing {
            instrument,
            authored,
        } => {
            let source = inverse
                .get(&EntityIdentity::of(*instrument))
                .expect("stealing diagnostic must belong to a copied source instrument");
            assert_eq!(
                source.kind(),
                EntityKind::Instrument,
                "copied source must be an instrument"
            );
            let authored = match authored {
                StealingStrategy::Quietest => OldestEligibleChoice::Quietest,
                StealingStrategy::LowestPriority => OldestEligibleChoice::LowestPriority,
                other => panic!("unexpected authored oldest-eligible choice: {other:?}"),
            };
            RuntimeDisposition::OldestEligibleStealing {
                source: serde_json::from_value(serde_json::json!(source.ordinal().to_string()))
                    .unwrap(),
                authored,
            }
        }
        D::V1InertPlacementGain(placement) => {
            assert_eq!(*placement, harness_placement);
            assert!(!inverse.contains_key(&EntityIdentity::of(*placement)));
            RuntimeDisposition::HarnessUnityPlacementGainNotApplied
        }
        D::InertNode(node) => RuntimeDisposition::InertNode {
            source: source_node(*node),
        },
        D::ModulationContainer(node) => RuntimeDisposition::ModulationContainer {
            source: source_node(*node),
        },
        D::DormantEffectField { node, field } => RuntimeDisposition::DormantEffectField {
            source: source_node(*node),
            field: (*field).into(),
        },
        unexpected => panic!("unqualified new runtime disposition: {unexpected:?}"),
    }
}
fn normalized_dispositions(
    program: &owned_patch::NativeProgram,
    inverse: &BTreeMap<EntityIdentity, EntityIdentity>,
    harness_placement: PlacementId,
) -> Vec<RuntimeDisposition> {
    let mut result: Vec<_> = program
        .dispositions()
        .iter()
        .map(|disposition| normalized_disposition(disposition, inverse, harness_placement))
        .collect();
    result.sort();
    result
}
pub(super) fn run_package(package: Arc<ValidatedPackage>) -> ProbeOutcome {
    let original_bytes = package.encode(FormatReadLimits::DEFAULT).unwrap();
    let source_instrument = instrument(&package);
    let mut root = prepare_fresh_project_root(ProjectNamespace::from_bytes([201; 16])).unwrap();
    root.candidate.master.volume = LinearGain::try_from(perty_core::Gain::UNITY).unwrap();
    root.candidate.seed = Some(perty_project::values::ProjectSeed::new(42));
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(1));
    let mut owner = registry
        .open_with(root.candidate, CanonicalAssets::default(), |bytes| {
            bytes.fill(202);
            Ok(())
        })
        .unwrap();
    let before = owner.snapshot();
    let plan = owner
        .plan_package_copy(Arc::clone(&package), selected_roots(&package))
        .unwrap();
    let destination = plan
        .remap_owned(&plan.qualify_owned(source_instrument.id).unwrap())
        .unwrap();
    let mappings: Vec<_> = plan.mappings().collect();
    let destinations = copied_destination_owners(&plan);
    let inverse: BTreeMap<_, _> = mappings.iter().map(|(from, to)| (*to, *from)).collect();
    assert!(mappings.iter().all(|(from, to)| from.kind() == to.kind()
        && to.ordinal().as_u64() > before.document().data().allocation.high_water().as_u64()));
    assert!(!destinations.contains(&EntityIdentity::of(
        before.document().data().master.effects.id
    )));
    let mut bindings = plan.model_bindings().unwrap();
    bindings
        .bind_default_tuning(
            source_instrument.id,
            DefaultTuningCopy::FollowDestinationDefault,
        )
        .unwrap();
    bindings
        .bind_inherited_glide(source_instrument.id, InheritedGlideCopy::FollowDestination)
        .unwrap();
    let prepared = owner
        .prepare_instrument_package_import(&plan, &bindings, copy_limits())
        .unwrap();
    let expected = prepared
        .candidate()
        .data()
        .instruments
        .iter()
        .find(|instance| instance.id == destination)
        .unwrap()
        .clone();
    let (prepared, import_report) = prepared.into_parts();
    assert_eq!(import_report.destination_instrument, destination);
    let committed = owner.commit(prepared).unwrap();
    assert_eq!(
        committed.snapshot().document().data().instruments[0],
        expected
    );
    let snapshot = attach_note(&mut owner, destination);
    let imported = &snapshot.document().data().instruments[0];
    assert_eq!(
        imported, &expected,
        "runtime scaffold changed copied authored fields"
    );
    assert_eq!(registry.registered_count().get(), 1);
    assert_eq!(snapshot.document().data().instruments.len(), 1);
    let Track::Instrument(track) = &snapshot.document().data().tracks[0] else {
        panic!("instrument track");
    };
    assert_eq!(track.instrument, Some(destination));
    let requests = owned_patch_cases::requests(&snapshot);
    assert_eq!(requests.len(), 1);
    let perty_project::timeline::Placement::Pattern(placement) =
        &snapshot.document().data().placements[0]
    else {
        panic!("explicit harness pattern placement");
    };
    assert_eq!(
        placement.gain,
        LinearGain::try_from(perty_core::Gain::UNITY).unwrap()
    );
    let data = snapshot.document().data();
    let harness_identities = [
        EntityIdentity::of(track.id),
        EntityIdentity::of(data.patterns[0].id),
        EntityIdentity::of(data.patterns[0].notes[0].id),
        EntityIdentity::of(placement.id),
    ];
    assert!(
        harness_identities
            .iter()
            .all(|id| !destinations.contains(id))
    );
    let outcome = match owned_patch::compile(
        &snapshot,
        &requests,
        owned_patch_cases::profile(),
        owned_patch_cases::limits(),
        owned_patch::MixPolicy::FloatHeadroom,
    ) {
        Ok(program) => {
            assert_eq!(
                program.snapshot().document().data().instruments[0],
                expected,
                "compiler route changed copied authored fields"
            );
            assert_eq!(program.contexts().len(), 1);
            assert_eq!(program.notes().references().len(), 1);
            assert!(
                program
                    .authored()
                    .keys()
                    .any(|node| destinations.contains(&EntityIdentity::of(*node)))
            );
            let audio = owned_patch_cases::render(&program, 256);
            assert!(!audio.is_empty());
            assert!(audio.iter().all(|sample| sample.is_finite()));
            let peak = audio
                .iter()
                .map(|sample| sample.abs())
                .fold(0.0_f32, f32::max);
            ProbeOutcome::Compiled(Compiled {
                authored_nodes: program.authored().len(),
                rendered_frames: audio.len() / 2,
                maximum_absolute_sample: peak,
                dispositions: normalized_dispositions(&program, &inverse, placement.id),
            })
        }
        Err(owned_patch::Fault::Unsupported {
            owner: refusal_owner,
            field,
        }) => {
            assert!(
                destinations.contains(&refusal_owner),
                "refusal is not owned by copied source: {refusal_owner:?}.{field}"
            );
            let classification = match refusal_owner.kind() {
                EntityKind::Node => {
                    let node = nodes(imported)
                        .find(|node| EntityIdentity::of(node.id) == refusal_owner)
                        .unwrap();
                    assert!(
                        source_node_refusal(imported, node, field),
                        "host/import/binding or unreviewed node refusal: {}.{field}",
                        definition_name(&node.definition)
                    );
                    UnsupportedOwner::Node {
                        definition: definition_name(&node.definition),
                    }
                }
                EntityKind::Edge => {
                    assert!(
                        field == "direct LFO cable",
                        "unreviewed edge refusal: {field} in {}",
                        imported.name
                    );
                    UnsupportedOwner::Edge
                }
                EntityKind::Graph => {
                    assert!(
                        source_graph_refusal(imported, refusal_owner, field),
                        "unreviewed graph refusal: {field}"
                    );
                    UnsupportedOwner::Graph
                }
                _ => panic!(
                    "host/settings refusal is not a source exclusion: {refusal_owner:?}.{field}"
                ),
            };
            ProbeOutcome::Excluded {
                owner: classification,
                field: field.into(),
            }
        }
        Err(error) => panic!("non-semantic or unqualified compiler failure: {error}"),
    };
    assert_eq!(
        original_bytes,
        package.encode(FormatReadLimits::DEFAULT).unwrap()
    );
    outcome
}
pub(super) fn positive_control_package() -> Arc<ValidatedPackage> {
    let (data, assets) = owned_patch_cases::fixture();
    let source = owned_patch_cases::capture(data, assets);
    positive_control_package_from(&source)
}
pub(super) fn positive_control_package_from(source: &ProjectSnapshot) -> Arc<ValidatedPackage> {
    let selected = source.document().data().instruments[0].id;
    let export = prepare_preset_export(
        source,
        PresetExportSelection::Instrument(selected),
        PackageExportOptions {
            provenance: perty_project::sampling::SourceProvenancePolicy::Preserve,
            members: FormatReadLimits::DEFAULT,
            redactions: ProvenanceRedactionCount::new(100),
            selection_report: SelectionReportCount::new(100),
        },
    )
    .unwrap();
    let image = export.image();
    let encoded = image.package().encode(FormatReadLimits::DEFAULT).unwrap();
    let package = DecodedPackage::decode(&encoded, FormatReadLimits::DEFAULT)
        .unwrap()
        .validate(image.package().assets().clone())
        .unwrap();
    Arc::new(package)
}
fn positive_control() -> Compiled {
    let ProbeOutcome::Compiled(control) = run_package(positive_control_package()) else {
        panic!("same-route native positive control was excluded");
    };
    assert!(control.maximum_absolute_sample > 0.0);
    control
}
#[test]
#[ignore = "invoked with the actual native preset corpus by native_builtin_projects"]
fn qualify_actual_native_instrument_packages() {
    let input_path = std::env::var_os("PERTYLIZER_NATIVE_PRESET_PROBE_INPUT")
        .expect("explicit native probe input");
    let output_path = std::env::var_os("PERTYLIZER_NATIVE_PRESET_PROBE_OUTPUT")
        .expect("explicit native probe output");
    assert!(std::fs::metadata(&input_path).unwrap().len() <= 64 * 1024 * 1024);
    let input: ProbeInput = serde_json::from_slice(&std::fs::read(input_path).unwrap()).unwrap();
    assert_eq!(input.format, ProbeFormat::NativeInstrumentsV2);
    assert_eq!(input.host, ProbeHost::Native12TetStereo44100A4);
    assert_eq!(input.cases.len(), 68);
    let mut names = BTreeSet::new();
    let mut results = Vec::new();
    let control = positive_control();
    for case in input.cases {
        assert!(names.insert(case.name.clone()));
        let package = Arc::new(
            DecodedPackage::decode(&case.native_json, FormatReadLimits::DEFAULT)
                .unwrap()
                .validate(CanonicalAssets::default())
                .unwrap(),
        );
        assert_eq!(case.name, instrument(&package).name);
        let digest = package.semantic_digest().unwrap().bytes();
        let outcome = run_package(package);
        results.push(ProbeResult {
            name: case.name,
            package_digest: digest,
            outcome,
        });
    }
    let result = ProbeOutput {
        format: input.format,
        host: input.host,
        positive_control: control,
        cases: results,
    };
    std::fs::write(output_path, serde_json::to_vec_pretty(&result).unwrap()).unwrap();
}

#[test]
fn source_identity_collision_does_not_own_a_destination_effect_refusal() {
    use perty_project::graph::GraphNode;
    let package = positive_control_package();
    let collision = instrument(&package).patch.graph.nodes[0].id;
    let mut root = prepare_fresh_project_root(ProjectNamespace::from_bytes([211; 16])).unwrap();
    let authority = AllocationAuthority::open(root.candidate.allocation.clone());
    let mut batch = authority.begin();
    let foreign = loop {
        let node = batch.allocate::<NodeId>().unwrap();
        assert!(node.as_u64() <= collision.as_u64());
        if node == collision {
            break node;
        }
    };
    let definition: NodeDefinition = serde_json::from_value(serde_json::json!({"delay":{
        "mode":perty_project::choices::DelayMode::Stereo,"time_left":3.0,"time_right":0.02,"feedback":0.4,
        "mix":0.5,"high_cut_position":0.6,"tempo_sync":false,"sync_division":2.0
    }}))
    .unwrap();
    assert!(intrinsic_node_refusal(&definition, "time_left"));
    root.candidate.master.effects.nodes.push(GraphNode {
        id: foreign,
        description: "Destination-owned collision control".into(),
        definition,
    });
    root.candidate.master.effect_order.push(foreign);
    root.candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(1));
    let owner = registry
        .open_with(root.candidate, CanonicalAssets::default(), |bytes| {
            bytes.fill(212);
            Ok(())
        })
        .unwrap();
    assert_eq!(
        owner.snapshot().document().data().master.effects.nodes[0].id,
        collision
    );
    let plan = owner
        .plan_package_copy(Arc::clone(&package), selected_roots(&package))
        .unwrap();
    assert!(
        plan.closure().contains(foreign),
        "actual same-kind source collision required"
    );
    assert!(
        !copied_destination_owners(&plan).contains(&EntityIdentity::of(foreign)),
        "source closure membership would incorrectly admit the foreign delay refusal"
    );
}

#[test]
fn host_resource_and_binding_faults_are_not_definition_refusals() {
    let package = positive_control_package();
    let instance = instrument(&package);
    for node in nodes(instance) {
        for field in [
            "stereo program layout",
            "effective glide",
            "tuning binding",
            "sample map",
            "empty runtime map",
            "prepared kind",
            "duplicate executable identity",
            "execution address",
            "direct LFO cable",
            "modulation source binding",
        ] {
            assert!(!source_node_refusal(instance, node, field), "{field}");
        }
    }
    assert!(!source_graph_refusal(
        instance,
        EntityIdentity::of(instance.id),
        "missing graph output"
    ));
}

#[test]
fn graph_refusals_require_the_exact_authored_output_property() {
    let package = positive_control_package();
    let mut instance = instrument(&package).clone();
    let owner = EntityIdentity::of(instance.patch.graph.id);
    assert!(!source_graph_refusal(
        &instance,
        owner,
        "missing graph output"
    ));
    assert!(!source_graph_refusal(&instance, owner, "output port"));
    instance.patch.graph.output.as_mut().unwrap().port = "in".to_owned().try_into().unwrap();
    assert!(source_graph_refusal(&instance, owner, "output port"));
    instance.patch.graph.output = None;
    assert!(source_graph_refusal(
        &instance,
        owner,
        "missing graph output"
    ));
    assert!(!source_graph_refusal(&instance, owner, "output port"));
}

#[test]
fn matrix_source_kind_refusal_requires_a_non_lfo_authored_source() {
    let snapshot = owned_patch_cases::modulation_storage_fixture();
    let instance = &snapshot.document().data().instruments[0];
    let matrix = instance
        .patch
        .graph
        .nodes
        .iter()
        .find(|node| matches!(node.definition, NodeDefinition::ModMatrix(_)))
        .unwrap();
    assert!(!source_node_refusal(
        instance,
        matrix,
        "modulation source kind"
    ));
    let non_lfo = instance
        .patch
        .graph
        .nodes
        .iter()
        .find(|node| matches!(node.definition, NodeDefinition::Filter(_)))
        .unwrap()
        .id;
    let mut changed = matrix.clone();
    let mut definition = serde_json::to_value(&changed.definition).unwrap();
    definition["mod_matrix"]["slots"][0]["source"] = serde_json::json!({
        "signal":{"node":non_lfo,"port":"out"}
    });
    changed.definition = serde_json::from_value(definition).unwrap();
    assert!(source_node_refusal(
        instance,
        &changed,
        "modulation source kind"
    ));
    assert!(!source_node_refusal(
        instance,
        &changed,
        "modulation source binding"
    ));
}

#[test]
fn disposition_normalization_rejects_foreign_placement_and_unqualified_note_scope() {
    let (data, _) = owned_patch_cases::fixture();
    let perty_project::timeline::Placement::Pattern(placement) = &data.placements[0] else {
        panic!("pattern placement");
    };
    let inverse = BTreeMap::new();
    assert_eq!(
        normalized_disposition(
            &owned_patch::Disposition::V1InertPlacementGain(placement.id),
            &inverse,
            placement.id
        ),
        RuntimeDisposition::HarnessUnityPlacementGainNotApplied
    );
    let authority = AllocationAuthority::open(data.allocation.clone());
    let foreign = authority.begin().allocate::<PlacementId>().unwrap();
    assert!(
        std::panic::catch_unwind(|| normalized_disposition(
            &owned_patch::Disposition::V1InertPlacementGain(foreign),
            &inverse,
            placement.id
        ))
        .is_err()
    );
    let instance = &data.instruments[0];
    let unsupported = owned_patch::Disposition::NativeNoteScopeTiming {
        note: data.patterns[0].notes[0].id,
        graph: instance.patch.graph.id,
        node: instance.patch.graph.nodes[0].id,
    };
    assert!(
        std::panic::catch_unwind(|| normalized_disposition(&unsupported, &inverse, placement.id))
            .is_err()
    );
}

#[test]
fn stealing_receipts_require_a_source_instrument() {
    use perty_project::document::StealingStrategy;
    let (data, _) = owned_patch_cases::fixture();
    let instrument = data.instruments[0].id;
    let placement = data.placements[0].id();
    let destination = AllocationAuthority::open(data.allocation.clone())
        .begin()
        .allocate::<InstrumentId>()
        .unwrap();
    let inverse = BTreeMap::from([(
        EntityIdentity::of(destination),
        EntityIdentity::of(instrument),
    )]);
    for (choice, authored) in [
        (StealingStrategy::Quietest, OldestEligibleChoice::Quietest),
        (
            StealingStrategy::LowestPriority,
            OldestEligibleChoice::LowestPriority,
        ),
    ] {
        let (mut project, assets) = owned_patch_cases::fixture();
        project.instruments[0].performance.stealing_strategy = choice;
        let snapshot = owned_patch_cases::capture(project, assets);
        let package = positive_control_package_from(&snapshot);
        let source = self::instrument(&package).id;
        let ProbeOutcome::Compiled(compiled) = run_package(package) else {
            panic!("native stealing choice must compile on the preset probe");
        };
        assert!(
            compiled
                .dispositions
                .contains(&RuntimeDisposition::OldestEligibleStealing { source, authored })
        );
        let diagnostic = owned_patch::Disposition::OldestEligibleStealing {
            instrument: destination,
            authored: choice,
        };
        assert_eq!(
            normalized_disposition(&diagnostic, &inverse, placement),
            RuntimeDisposition::OldestEligibleStealing {
                source: instrument,
                authored
            }
        );
        let wrong_kind = BTreeMap::from([(
            EntityIdentity::of(destination),
            EntityIdentity::of(placement),
        )]);
        let invalid_choice = owned_patch::Disposition::OldestEligibleStealing {
            instrument: destination,
            authored: StealingStrategy::Oldest,
        };
        for (offered, mapping, expected) in [
            (
                &diagnostic,
                &BTreeMap::new(),
                "must belong to a copied source instrument",
            ),
            (
                &diagnostic,
                &wrong_kind,
                "copied source must be an instrument",
            ),
            (
                &invalid_choice,
                &inverse,
                "unexpected authored oldest-eligible choice",
            ),
        ] {
            let panic =
                std::panic::catch_unwind(|| normalized_disposition(offered, mapping, placement))
                    .unwrap_err();
            let message = panic
                .downcast_ref::<String>()
                .map(String::as_str)
                .or_else(|| panic.downcast_ref::<&str>().copied())
                .unwrap();
            assert!(message.contains(expected), "{message}");
        }
    }
}
