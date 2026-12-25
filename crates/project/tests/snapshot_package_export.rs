//! Real source snapshot extraction and explicit portable package projection.
#[path = "support/note_rack_fixture.rs"]
mod canonical_fixture;
#[path = "support/standalone_fixture.rs"]
mod fixture;
#[path = "support/sample_map_fixture.rs"]
mod sample_map_fixture;
use perty_project::{
    assets::{AssetEncoding, CanonicalAsset},
    authoring::{
        AllocationAuthority, AllocationBatch,
        revision::{
            DocumentRevisionOwner, OpenInstanceCount, OpenInstanceRegistry, ProjectSnapshot,
        },
    },
    document::ReturnBus,
    editor::{EditorLayoutScope, ExposedPort, GraphLayout, ModuleGroup, NodeLayout},
    format::{
        FormatReadLimits,
        package::{DecodedPackage, ValidatedPackage},
    },
    graph::{
        AmplifierDefinition, DspGraphRole as Role, GraphDefinition, GraphEdge, GraphEndpoint,
        GraphNode, NodeDefinition,
    },
    identity::{GraphId, GroupId, KeyboardMappingId, NodeId, SampleId, SampleMapId, TuningId},
    sampling::{
        SampleAsset, SampleMap, SampleOrigin, SampleSource, SampleZone, SamplingData,
        SourceProvenancePolicy as Policy,
    },
    standalone::{
        PackageExportError as Error, PackageExportOptions as Options,
        PackageExtractionChange as Change, PresetContent, PresetExportSelection as Preset,
        ProvenanceRedactionCount, SelectionReportCount, SourceSeedProvenance,
        TemplateGroupSelection as Group, TemplateMetadata, TemplateOrigin, prepare_preset_export,
        prepare_template_export,
    },
    tuning::TuningSelection,
    values::ProjectSeed,
};
const PATH: &str = "/home/private-source/session/take.wav";
fn options(policy: Policy) -> Options {
    Options {
        provenance: policy,
        members: FormatReadLimits::DEFAULT,
        redactions: ProvenanceRedactionCount::new(100),
        selection_report: SelectionReportCount::new(100),
    }
}
fn amp(batch: &mut AllocationBatch) -> GraphNode {
    GraphNode {
        id: batch.allocate().unwrap(),
        description: "Authored amplifier".into(),
        definition: NodeDefinition::Amplifier(AmplifierDefinition {
            level: serde_json::from_str("0.75").unwrap(),
            pan: serde_json::from_str("0.0").unwrap(),
            cv_bipolar: false,
        }),
    }
}
fn endpoint(node: NodeId, port: &str) -> GraphEndpoint {
    GraphEndpoint {
        node,
        port: port.to_owned().try_into().unwrap(),
    }
}
fn edge(batch: &mut AllocationBatch, from: NodeId, to: NodeId) -> GraphEdge {
    GraphEdge {
        id: batch.allocate().unwrap(),
        from: endpoint(from, "out"),
        to: endpoint(to, "in"),
    }
}
fn group(batch: &mut AllocationBatch, name: &str, members: Vec<NodeId>) -> ModuleGroup {
    ModuleGroup {
        id: batch.allocate().unwrap(),
        name: name.into(),
        color: None,
        position: serde_json::from_str(r#"{"x":12.0,"y":18.0}"#).unwrap(),
        collapsed: true,
        members,
        inputs: vec![],
        outputs: vec![],
    }
}
fn chain(batch: &mut AllocationBatch, id: GraphId) -> (GraphDefinition, Vec<NodeId>) {
    let a = amp(batch);
    let b = amp(batch);
    let c = amp(batch);
    let order = vec![c.id, a.id, b.id];
    let edges = vec![
        edge(batch, c.id, a.id),
        edge(batch, b.id, a.id),
        edge(batch, c.id, b.id),
    ];
    let output = Some(endpoint(b.id, "out"));
    (
        GraphDefinition {
            id,
            nodes: vec![a, b, c],
            edges,
            output,
        },
        order,
    )
}
fn layout(
    batch: &mut AllocationBatch,
    graph: &GraphDefinition,
    name: &str,
) -> (GraphLayout, GroupId) {
    let selected = group(batch, name, vec![graph.nodes[0].id, graph.nodes[2].id]);
    let id = selected.id;
    let other = group(batch, "Unselected", vec![graph.nodes[1].id]);
    (
        GraphLayout {
            version: perty_project::editor::EditorLayoutVersion,
            id: batch.allocate().unwrap(),
            scope: EditorLayoutScope::Graph { graph: graph.id },
            nodes: graph
                .nodes
                .iter()
                .map(|node| NodeLayout {
                    node: node.id,
                    position: selected.position,
                })
                .collect(),
            groups: vec![selected, other],
            viewport: Some(
                serde_json::from_str(r#"{"origin":{"x":100.0,"y":200.0},"zoom":1.5}"#).unwrap(),
            ),
        },
        id,
    )
}
struct Scene {
    registry: OpenInstanceRegistry,
    owner: DocumentRevisionOwner,
    patch: GroupId,
    channel: GroupId,
    master: GroupId,
    returns: GroupId,
}
fn scene(instrument_scope: bool) -> Scene {
    let (document, mut assets) = fixture::source_with_assets();
    let mut data = document.candidate();
    let authority = AllocationAuthority::open(data.allocation.clone());
    let mut batch = authority.begin();
    data.seed = Some(ProjectSeed::new(837));
    data.default_glide = serde_json::from_str("0.25").unwrap();
    let raw = assets
        .insert(
            CanonicalAsset::from_bytes(
                AssetEncoding::SourceBytesV1,
                b"PRIVATE_SOURCE_ORIGINAL".to_vec().into_boxed_slice(),
            )
            .unwrap(),
        )
        .unwrap();
    let old = &data.sampling.samples()[0];
    let sample = SampleAsset::new(
        old.id(),
        old.name().into(),
        old.description().into(),
        old.pcm(),
        old.defaults(),
        SampleSource::new(
            SampleOrigin::Imported {
                path_hint: Some(PATH.into()),
            },
            Some(raw),
        ),
    );
    let pcm = assets
        .iter()
        .find(|asset| asset.encoding() == AssetEncoding::PcmF32LeV1)
        .unwrap();
    let extra = assets
        .insert(CanonicalAsset::from_pcm(pcm.pcm_shape().unwrap(), &[0.5; 8]).unwrap())
        .unwrap();
    let sample_id = batch.allocate::<SampleId>().unwrap();
    let unrelated = SampleAsset::new(
        sample_id,
        "Unrelated".into(),
        String::new(),
        extra,
        sample.defaults(),
        SampleSource::new(SampleOrigin::Generated {}, None),
    );
    let map = &data.sampling.maps()[0];
    let zone = SampleZone::new(
        batch.allocate().unwrap(),
        sample_id,
        map.zones()[0].settings(),
    );
    let unrelated_map = SampleMap::new(
        batch.allocate::<SampleMapId>().unwrap(),
        "Unrelated".into(),
        map.selection(),
        vec![zone],
    )
    .unwrap();
    data.sampling =
        SamplingData::new(vec![sample, unrelated], vec![map.clone(), unrelated_map]).unwrap();
    let mut tuning = serde_json::to_value(&data.tunings[0]).unwrap();
    tuning["id"] = serde_json::json!(batch.allocate::<TuningId>().unwrap());
    tuning["mapping"]["id"] = serde_json::json!(batch.allocate::<KeyboardMappingId>().unwrap());
    tuning["name"] = serde_json::json!("Unrelated tuning");
    data.tunings.push(serde_json::from_value(tuning).unwrap());
    let patch = &mut data.instruments[0].patch.graph;
    let sampler = patch.nodes[0].id;
    let a = amp(&mut batch);
    let b = amp(&mut batch);
    patch.edges = vec![
        edge(&mut batch, sampler, a.id),
        edge(&mut batch, a.id, b.id),
        edge(&mut batch, b.id, sampler),
    ];
    patch.output = Some(endpoint(b.id, "out"));
    let selected = group(&mut batch, "Selected patch", vec![sampler, a.id]);
    let patch_group = selected.id;
    let other = group(&mut batch, "Outside patch group", vec![b.id]);
    let source_layout = &mut data.editor.layouts[0];
    source_layout.nodes.extend([
        NodeLayout {
            node: a.id,
            position: selected.position,
        },
        NodeLayout {
            node: b.id,
            position: other.position,
        },
    ]);
    source_layout.groups = vec![selected, other];
    source_layout.groups[0].inputs.push(ExposedPort {
        label: "Pitch".into(),
        node: sampler,
        port: "pitch".to_owned().try_into().unwrap(),
    });
    source_layout.groups[0].outputs.push(ExposedPort {
        label: "Audio".into(),
        node: a.id,
        port: "out".to_owned().try_into().unwrap(),
    });
    source_layout.viewport =
        Some(serde_json::from_str(r#"{"origin":{"x":100.0,"y":200.0},"zoom":1.5}"#).unwrap());
    patch.nodes.extend([a, b]);
    let (graph, order) = chain(&mut batch, data.instruments[0].channel.inserts.id);
    let (channel_layout, channel_group) = layout(&mut batch, &graph, "Selected channel");
    data.instruments[0].channel.inserts = graph;
    data.instruments[0].channel.insert_order = order;
    if instrument_scope {
        data.editor.layouts[0].scope = EditorLayoutScope::Instrument {
            instrument: data.instruments[0].id,
        };
        data.editor.layouts[0].nodes.extend(channel_layout.nodes);
        data.editor.layouts[0].groups.extend(channel_layout.groups);
    } else {
        data.editor.layouts.push(channel_layout);
    }
    let (graph, order) = chain(&mut batch, data.master.effects.id);
    let (master_layout, master_group) = layout(&mut batch, &graph, "Selected master");
    data.master.effects = graph;
    data.master.effect_order = order;
    data.editor.layouts.push(master_layout);
    let graph_id = batch.allocate().unwrap();
    let (effects, effect_order) = chain(&mut batch, graph_id);
    let (return_layout, return_group) = layout(&mut batch, &effects, "Selected return");
    data.returns.push(ReturnBus {
        id: batch.allocate().unwrap(),
        metadata: serde_json::from_str(r#"{"name":"Return","description":"","color":[1,2,3,255]}"#)
            .unwrap(),
        mix: serde_json::from_str(r#"{"volume":0.9,"pan":0.0,"mute":false}"#).unwrap(),
        effects,
        effect_order,
        sends: vec![],
    });
    data.editor.layouts.push(return_layout);
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(1));
    let owner = registry
        .open_with(data, assets, |bytes| {
            bytes.fill(86);
            Ok(())
        })
        .unwrap();
    Scene {
        registry,
        owner,
        patch: patch_group,
        channel: channel_group,
        master: master_group,
        returns: return_group,
    }
}
fn metadata() -> TemplateMetadata {
    fixture::template().metadata
}
fn select(snapshot: &ProjectSnapshot, group: GroupId) -> Group {
    let layout = snapshot
        .document()
        .data()
        .editor
        .layouts
        .iter()
        .find(|layout| layout.groups.iter().any(|item| item.id == group))
        .unwrap();
    Group {
        layout: layout.id,
        group,
        graph: None,
    }
}
fn template(package: &ValidatedPackage) -> &perty_project::standalone::TemplateCandidate {
    let ValidatedPackage::Template(template) = package else {
        panic!("template");
    };
    template.body()
}

#[test]
fn instrument_exports_exact_owned_content_and_reached_resources_from_one_real_capture() {
    for instrument_scope in [false, true] {
        let scene = scene(instrument_scope);
        let snapshot = scene.owner.snapshot();
        let data = snapshot.document().data();
        let instance = &data.instruments[0];
        let image = prepare_preset_export(
            &snapshot,
            Preset::Instrument(instance.id),
            options(Policy::Preserve),
        )
        .unwrap();
        assert_eq!(image.report().source_revision, snapshot.revision());
        assert!(image.report().changes().is_empty());
        let ValidatedPackage::Preset(preset) = image.image().package() else {
            panic!("preset");
        };
        let PresetContent::Instrument(actual) = &preset.body().content else {
            panic!("instrument");
        };
        assert_eq!(actual.as_ref(), instance);
        assert_eq!(
            preset.body().layouts.len(),
            if instrument_scope { 1 } else { 2 }
        );
        assert_eq!(preset.body().resources.sampling.maps().len(), 1);
        assert_eq!(preset.body().resources.sampling.samples().len(), 1);
        assert_eq!(preset.body().resources.tunings.len(), 1);
        assert_eq!(preset.body().resources.tunings[0].id(), data.default_tuning);
        let context = preset.body().source_context.as_ref().unwrap();
        assert_eq!(context.inherited_tuning, Some(data.default_tuning));
        assert_eq!(context.inherited_glide, Some(data.default_glide));
        assert_eq!(
            context.seed_provenance,
            SourceSeedProvenance::Value(data.seed.unwrap())
        );
        assert_eq!(image.image().package().assets().iter().count(), 2);
        assert_eq!(snapshot.assets().iter().count(), 3);
        assert!(scene.owner.is_current(&snapshot));
        assert_eq!(scene.registry.registered_count().get(), 1);
    }
}

#[test]
fn bare_patch_export_preserves_patch_and_projects_only_its_instrument_layout() {
    let scene = scene(true);
    let snapshot = scene.owner.snapshot();
    let instance = &snapshot.document().data().instruments[0];
    let image = prepare_preset_export(
        &snapshot,
        Preset::BarePatch(instance.patch.id),
        options(Policy::Preserve),
    )
    .unwrap();
    let ValidatedPackage::Preset(preset) = image.image().package() else {
        panic!("preset");
    };
    let PresetContent::Patch(patch) = &preset.body().content else {
        panic!("patch");
    };
    assert_eq!(patch.as_ref(), &instance.patch);
    assert!(preset.identity_table().require(instance.id).is_err());
    assert_eq!(preset.body().layouts.len(), 1);
    let layout = &preset.body().layouts[0];
    assert_eq!(
        layout.scope,
        EditorLayoutScope::Graph {
            graph: instance.patch.graph.id
        }
    );
    assert_eq!(layout.nodes.len(), 3);
    assert_eq!(layout.groups.len(), 2);
    assert_eq!(layout.viewport, None);
    assert_eq!(
        preset
            .body()
            .source_context
            .as_ref()
            .unwrap()
            .inherited_tuning,
        None
    );
    assert_eq!(
        preset
            .body()
            .source_context
            .as_ref()
            .unwrap()
            .inherited_glide,
        None
    );
    assert!(preset.body().resources.tunings.is_empty());
    assert!(image.report().changes().iter().any(|change|matches!(change,Change::InstrumentSettingsNotSelected{instrument} if *instrument==instance.id)));
    assert!(
        image
            .report()
            .changes()
            .iter()
            .any(|change| matches!(change, Change::LayoutScopeProjected { .. }))
    );
    assert!(scene.owner.is_current(&snapshot));
}

#[test]
fn bare_patch_preserves_its_graph_layout_and_reports_the_entire_excluded_channel_layout() {
    let scene = scene(false);
    let source = scene.owner.snapshot();
    let instrument = &source.document().data().instruments[0];
    let layouts = &source.document().data().editor.layouts;
    let patch_layout = layouts
        .iter()
        .find(|layout| {
            layout.scope
                == EditorLayoutScope::Graph {
                    graph: instrument.patch.graph.id,
                }
        })
        .unwrap();
    let channel_layout = layouts
        .iter()
        .find(|layout| {
            layout.scope
                == EditorLayoutScope::Graph {
                    graph: instrument.channel.inserts.id,
                }
        })
        .unwrap();
    assert!(patch_layout.viewport.is_some());
    let export = prepare_preset_export(
        &source,
        Preset::BarePatch(instrument.patch.id),
        options(Policy::Preserve),
    )
    .unwrap();
    let ValidatedPackage::Preset(preset) = export.image().package() else {
        panic!("preset");
    };
    assert_eq!(preset.body().layouts, vec![patch_layout.clone()]);
    assert_eq!(
        export.report().changes(),
        [
            Change::InstrumentSettingsNotSelected {
                instrument: instrument.id
            },
            Change::LayoutNotSelected {
                layout: channel_layout.id,
                scope: channel_layout.scope
            },
        ]
    );
    let mut exact = options(Policy::Preserve);
    exact.selection_report = SelectionReportCount::new(2);
    assert!(prepare_preset_export(&source, Preset::BarePatch(instrument.patch.id), exact).is_ok());
    exact.selection_report = SelectionReportCount::new(1);
    assert!(
        matches!(prepare_preset_export(&source, Preset::BarePatch(instrument.patch.id), exact), Err(Error::ReportLimit { required, limit }) if required.as_usize() == 2 && limit.as_usize() == 1)
    );
    assert!(scene.owner.is_current(&source));
}

#[test]
fn template_exports_capture_all_roles_exact_chain_subsequences_boundaries_and_output_omissions() {
    let scene = scene(false);
    let snapshot = scene.owner.snapshot();
    for (group, role) in [
        (scene.patch, Role::Patch),
        (scene.channel, Role::Channel),
        (scene.master, Role::Master),
        (scene.returns, Role::Return),
    ] {
        let selection = select(&snapshot, group);
        let source_layout = snapshot
            .document()
            .data()
            .editor
            .layouts
            .iter()
            .find(|layout| layout.id == selection.layout)
            .unwrap();
        let source_group = source_layout
            .groups
            .iter()
            .find(|item| item.id == group)
            .unwrap();
        let export =
            prepare_template_export(&snapshot, selection, metadata(), options(Policy::Preserve))
                .unwrap();
        let body = template(export.image().package());
        assert_eq!(body.graph.nodes.len(), 2);
        assert_eq!(body.graph.edges.len(), 1);
        assert_eq!(body.graph.output, None);
        assert_eq!(body.layout.groups, vec![source_group.clone()]);
        assert_eq!(body.layout.nodes.len(), 2);
        assert_eq!(body.layout.viewport, None);
        let TemplateOrigin::Captured {
            role: actual,
            processing_order,
        } = &body.origin
        else {
            panic!("captured");
        };
        assert_eq!(*actual, role);
        let source = snapshot
            .document()
            .dsp_graph_capture(body.graph.id)
            .unwrap();
        let expected = source.processing_order().map(|order| {
            order
                .iter()
                .copied()
                .filter(|node| source_group.members.contains(node))
                .collect::<Vec<_>>()
        });
        assert_eq!(processing_order, &expected);
        assert_eq!(
            export
                .report()
                .changes()
                .iter()
                .filter(|change| matches!(change, Change::BoundaryEdgeNotSelected { .. }))
                .count(),
            2
        );
        assert!(
            export
                .report()
                .changes()
                .iter()
                .any(|change| matches!(change, Change::RootOutputNotSelected { .. }))
        );
        assert_eq!(
            body.resources.sampling.samples().len(),
            usize::from(role == Role::Patch)
        );
        assert_eq!(
            export.image().package().assets().iter().count(),
            if role == Role::Patch { 2 } else { 0 }
        );
        assert_eq!(body.source_context.as_ref().unwrap().inherited_tuning, None);
        assert_eq!(body.source_context.as_ref().unwrap().inherited_glide, None);
    }
    assert!(scene.owner.is_current(&snapshot));
}

#[test]
fn instrument_scoped_group_projection_uses_the_members_actual_graph() {
    let scene = scene(true);
    let snapshot = scene.owner.snapshot();
    let selection = select(&snapshot, scene.channel);
    let export =
        prepare_template_export(&snapshot, selection, metadata(), options(Policy::Preserve))
            .unwrap();
    let body = template(export.image().package());
    assert_eq!(
        body.graph.id,
        snapshot.document().data().instruments[0].channel.inserts.id
    );
    assert_eq!(
        body.layout.scope,
        EditorLayoutScope::Graph {
            graph: body.graph.id
        }
    );
    assert!(
        export
            .report()
            .changes()
            .iter()
            .any(|change| matches!(change, Change::LayoutScopeProjected { .. }))
    );
    let wrong = Group {
        graph: Some(snapshot.document().data().instruments[0].patch.graph.id),
        ..selection
    };
    assert!(matches!(
        prepare_template_export(&snapshot, wrong, metadata(), options(Policy::Preserve)),
        Err(Error::GroupGraphMismatch { .. })
    ));
}

#[test]
fn redaction_and_selection_record_limits_are_explicit_and_the_source_is_unchanged() {
    let scene = scene(true);
    let snapshot = scene.owner.snapshot();
    let source = snapshot.document().clone();
    let selection = select(&snapshot, scene.patch);
    let export =
        prepare_template_export(&snapshot, selection, metadata(), options(Policy::Redact)).unwrap();
    let package = export.image().package();
    let body = template(package);
    assert_eq!(
        body.source_context.as_ref().unwrap().seed_provenance,
        SourceSeedProvenance::Redacted
    );
    assert_eq!(package.assets().iter().count(), 1);
    assert_eq!(export.image().redactions().len(), 3);
    assert!(
        !package
            .encode(FormatReadLimits::DEFAULT)
            .unwrap()
            .contains(PATH)
    );
    let exact = SelectionReportCount::new(export.report().changes().len());
    let mut settings = options(Policy::Redact);
    settings.selection_report = exact;
    let _exact = prepare_template_export(&snapshot, selection, metadata(), settings).unwrap();
    settings.selection_report = SelectionReportCount::new(exact.as_usize() - 1);
    assert!(matches!(
        prepare_template_export(&snapshot, selection, metadata(), settings),
        Err(Error::ReportLimit { .. })
    ));
    assert_eq!(snapshot.document(), &source);
    assert!(scene.owner.is_current(&snapshot));
    let text = package.encode(FormatReadLimits::DEFAULT).unwrap();
    let decoded = DecodedPackage::decode(&text, FormatReadLimits::DEFAULT)
        .unwrap()
        .validate(package.assets().clone())
        .unwrap();
    assert_eq!(
        decoded.semantic_digest().unwrap(),
        package.semantic_digest().unwrap()
    );
}

fn edit(scene: &mut Scene, change: impl FnOnce(&mut perty_project::document::ProjectCandidate)) {
    let before = scene.owner.snapshot();
    let mut data = before.document().candidate();
    change(&mut data);
    let prepared = scene
        .owner
        .prepare(before.revision().expected(), data, before.assets().clone())
        .unwrap();
    let _publication = scene.owner.commit(prepared).unwrap();
}

#[test]
fn explicit_tuning_and_glide_do_not_capture_unused_project_defaults() {
    let mut scene = scene(false);
    edit(&mut scene, |data| {
        let tuning = data.tunings[1].id();
        data.instruments[0].performance.tuning = TuningSelection::Definition { tuning };
        data.instruments[0].performance.glide_override = Some(serde_json::from_str("0.5").unwrap());
    });
    let source = scene.owner.snapshot();
    let data = source.document().data();
    let export = prepare_preset_export(
        &source,
        Preset::Instrument(data.instruments[0].id),
        options(Policy::Preserve),
    )
    .unwrap();
    let ValidatedPackage::Preset(preset) = export.image().package() else {
        panic!("preset");
    };
    let context = preset.body().source_context.as_ref().unwrap();
    assert_eq!(context.inherited_tuning, None);
    assert_eq!(context.inherited_glide, None);
    let TuningSelection::Definition { tuning } = data.instruments[0].performance.tuning else {
        panic!("definition");
    };
    assert_ne!(tuning, data.default_tuning);
    assert_eq!(preset.body().resources.tunings.len(), 1);
    assert_eq!(preset.body().resources.tunings[0].id(), tuning);
}

#[test]
fn mixed_patch_channel_groups_are_retained_for_full_instruments_but_refuse_single_graph_exports() {
    let mut scene = scene(true);
    let selected = scene.patch;
    let channel_group = scene.channel;
    edit(&mut scene, |data| {
        let node = data.instruments[0].channel.inserts.nodes[0].id;
        let layout = &mut data.editor.layouts[0];
        for group in &mut layout.groups {
            if group.id == channel_group {
                group.members.retain(|member| *member != node);
            }
            if group.id == selected {
                group.members.push(node);
            }
        }
    });
    let source = scene.owner.snapshot();
    let instance = &source.document().data().instruments[0];
    let complete = prepare_preset_export(
        &source,
        Preset::Instrument(instance.id),
        options(Policy::Preserve),
    )
    .unwrap();
    let ValidatedPackage::Preset(complete) = complete.image().package() else {
        panic!("preset");
    };
    assert_eq!(
        complete.body().layouts[0],
        source.document().data().editor.layouts[0]
    );
    assert!(
        matches!(prepare_preset_export(&source,Preset::BarePatch(instance.patch.id),options(Policy::Preserve)),Err(Error::MixedGraphGroup{group,..})if group==selected)
    );
    for graph in [None, Some(instance.patch.graph.id)] {
        let selection = Group {
            graph,
            ..select(&source, selected)
        };
        assert!(
            matches!(prepare_template_export(&source,selection,metadata(),options(Policy::Preserve)),Err(Error::MixedGraphGroup{group,..})if group==selected)
        );
    }
    assert!(scene.owner.is_current(&source));
}

#[test]
fn empty_instrument_groups_need_an_explicit_covered_graph_and_never_invent_nodes() {
    let mut scene = scene(true);
    let mut selected = None;
    edit(&mut scene, |data| {
        let authority = AllocationAuthority::open(data.allocation.clone());
        let mut batch = authority.begin();
        let empty = group(&mut batch, "Empty component", vec![]);
        selected = Some(empty.id);
        data.editor.layouts[0].groups.push(empty);
        data.allocation = batch.candidate_snapshot(&authority).unwrap();
    });
    let source = scene.owner.snapshot();
    let selected = selected.unwrap();
    let selection = select(&source, selected);
    assert!(
        matches!(prepare_template_export(&source,selection,metadata(),options(Policy::Preserve)),Err(Error::AmbiguousEmptyGroup(group))if group==selected)
    );
    for graph in [
        source.document().data().instruments[0].patch.graph.id,
        source.document().data().instruments[0].channel.inserts.id,
    ] {
        let export = prepare_template_export(
            &source,
            Group {
                graph: Some(graph),
                ..selection
            },
            metadata(),
            options(Policy::Preserve),
        )
        .unwrap();
        let body = template(export.image().package());
        assert!(body.graph.nodes.is_empty());
        assert!(body.graph.edges.is_empty());
        assert_eq!(body.graph.output, None);
        assert!(body.resources.sampling.samples().is_empty());
        assert_eq!(export.image().package().assets().iter().count(), 0);
    }
    assert!(matches!(
        prepare_template_export(
            &source,
            Group {
                graph: Some(source.document().data().master.effects.id),
                ..selection
            },
            metadata(),
            options(Policy::Preserve)
        ),
        Err(Error::GraphNotCovered { .. })
    ));
}

#[test]
fn external_instrument_sidechain_is_a_named_refusal_even_under_redaction() {
    use perty_project::document::{AudioTap, AudioTapOwner, TapPosition};
    let mut scene = scene(false);
    edit(&mut scene, |data| {
        data.instruments[0].performance.sidechain = Some(AudioTap {
            owner: AudioTapOwner::Bus(data.master.id),
            position: TapPosition::PostFader,
        });
    });
    let source = scene.owner.snapshot();
    let instance = &source.document().data().instruments[0];
    for policy in [Policy::Preserve, Policy::Redact] {
        let error =
            prepare_preset_export(&source, Preset::Instrument(instance.id), options(policy))
                .err()
                .unwrap();
        let Error::Validation(error) = error else {
            panic!("validation");
        };
        assert!(matches!(
            *error,
            perty_project::standalone::PackageValidationError::Document(
                perty_project::document::DocumentError::Reference {
                    field: "sidechain.bus",
                    ..
                }
            )
        ));
    }
    let _bare = prepare_preset_export(
        &source,
        Preset::BarePatch(instance.patch.id),
        options(Policy::Preserve),
    )
    .unwrap();
    assert!(scene.owner.is_current(&source));
}

#[test]
fn old_immutable_captures_export_their_actual_context_without_changing_the_current_owner() {
    let mut scene = scene(false);
    let old = scene.owner.snapshot();
    edit(&mut scene, |data| {
        data.default_glide = serde_json::from_str("0.5").unwrap();
        data.metadata.name = "Later source".into();
    });
    let current = scene.owner.snapshot();
    assert!(!scene.owner.is_current(&old));
    let export = prepare_preset_export(
        &old,
        Preset::Instrument(old.document().data().instruments[0].id),
        options(Policy::Preserve),
    )
    .unwrap();
    assert_eq!(export.report().source_revision, old.revision());
    let ValidatedPackage::Preset(preset) = export.image().package() else {
        panic!("preset");
    };
    assert_eq!(
        preset
            .body()
            .source_context
            .as_ref()
            .unwrap()
            .inherited_glide,
        Some(old.document().data().default_glide)
    );
    assert_ne!(
        old.document().data().default_glide,
        current.document().data().default_glide
    );
    assert!(scene.owner.is_current(&current));
}

#[test]
fn baseline_snapshot_export_matches_the_independent_canonical_candidate_fixture() {
    let expected = fixture::preset();
    let (document, assets) = fixture::source_with_assets();
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(1));
    let owner = registry
        .open_with(document.candidate(), assets, |bytes| {
            bytes.fill(87);
            Ok(())
        })
        .unwrap();
    let source = owner.snapshot();
    let export = prepare_preset_export(
        &source,
        Preset::Instrument(source.document().data().instruments[0].id),
        options(Policy::Preserve),
    )
    .unwrap();
    let ValidatedPackage::Preset(preset) = export.image().package() else {
        panic!("preset");
    };
    assert_eq!(preset.body(), &expected);
    assert_eq!(registry.registered_count().get(), 1);
}

#[test]
fn exported_images_keep_exact_pcm_alive_after_all_source_owners_and_captures_are_dropped() {
    for policy in [Policy::Preserve, Policy::Redact] {
        let scene = scene(false);
        let source = scene.owner.snapshot();
        let instrument = &source.document().data().instruments[0];
        let pcm = source.document().data().sampling.samples()[0].pcm();
        let asset = source.assets().get(pcm, AssetEncoding::PcmF32LeV1).unwrap();
        let bytes = asset.bytes().to_vec();
        let pointer = asset.bytes().as_ptr();
        let shape = asset.pcm_shape();
        let exports = [
            prepare_preset_export(&source, Preset::Instrument(instrument.id), options(policy))
                .unwrap(),
            prepare_preset_export(
                &source,
                Preset::BarePatch(instrument.patch.id),
                options(policy),
            )
            .unwrap(),
            prepare_template_export(
                &source,
                select(&source, scene.patch),
                metadata(),
                options(policy),
            )
            .unwrap(),
        ];
        drop(source);
        drop(scene);
        for export in exports {
            let package = export.image().package();
            let asset = package
                .assets()
                .get(pcm, AssetEncoding::PcmF32LeV1)
                .unwrap();
            assert_eq!(asset.bytes(), bytes);
            assert_eq!(asset.bytes().as_ptr(), pointer);
            assert_eq!(asset.pcm_shape(), shape);
            let encoded = package.encode(FormatReadLimits::DEFAULT).unwrap();
            let decoded = DecodedPackage::decode(&encoded, FormatReadLimits::DEFAULT)
                .unwrap()
                .validate(package.assets().clone())
                .unwrap();
            assert_eq!(
                decoded.semantic_digest().unwrap(),
                package.semantic_digest().unwrap()
            );
        }
    }
}

#[test]
fn note_and_mod_grid_groups_have_named_non_dsp_refusals() {
    use perty_project::{
        mod_grid::{ModGridCandidate, ModGridDefinition, ModGridScope, ModGridVersion},
        note_grid::{NoteGrid, NoteGridOutput},
    };
    for note in [false, true] {
        let mut scene = scene(false);
        let mut selection = None;
        let mut graph_id = None;
        edit(&mut scene, |data| {
            let authority = AllocationAuthority::open(data.allocation.clone());
            let mut batch = authority.begin();
            let id = batch.allocate::<GraphId>().unwrap();
            graph_id = Some(id);
            if note {
                data.note_graphs.push(NoteGrid {
                    id,
                    name: "Note Grid".into(),
                    description: String::new(),
                    color: None,
                    nodes: vec![],
                    edges: vec![],
                    output: NoteGridOutput::Source,
                });
            } else {
                data.mod_grids.push(
                    ModGridDefinition::try_from(ModGridCandidate {
                        version: ModGridVersion,
                        id,
                        name: "Mod Grid".into(),
                        description: String::new(),
                        color: None,
                        scope: ModGridScope::Global,
                        assigned_tracks: vec![],
                        nodes: vec![],
                        edges: vec![],
                    })
                    .unwrap(),
                );
            }
            let empty = group(&mut batch, "Non-DSP group", vec![]);
            let layout = GraphLayout {
                version: perty_project::editor::EditorLayoutVersion,
                id: batch.allocate().unwrap(),
                scope: EditorLayoutScope::Graph { graph: id },
                nodes: vec![],
                groups: vec![empty],
                viewport: None,
            };
            selection = Some(Group {
                layout: layout.id,
                group: layout.groups[0].id,
                graph: None,
            });
            data.editor.layouts.push(layout);
            data.allocation = batch.candidate_snapshot(&authority).unwrap();
        });
        let source = scene.owner.snapshot();
        let selection = selection.unwrap();
        assert!(
            matches!(prepare_template_export(&source,selection,metadata(),options(Policy::Preserve)),Err(Error::NonDspGroup{group,graph})if group==selection.group&&Some(graph)==graph_id)
        );
        assert!(scene.owner.is_current(&source));
    }
}

#[test]
fn script_and_matrix_boundaries_report_incoming_references_and_refuse_outgoing_references() {
    use perty_project::{
        document::DocumentError,
        identity::ScriptStateId,
        mod_matrix::{ModMatrixDefinition, ModMatrixPosition, ModMatrixSlot, ModulationParameter},
        parameter_reference::ParameterSelector,
        script_bindings::{
            ScriptBinding, ScriptBindingTable, ScriptBindingTarget, ScriptModuleInstance,
            ScriptModuleSelector,
        },
        script_parameters::ScriptParameterState,
        scripts::{ScriptDefinition, ScriptDomain, ScriptParameterHistory, ScriptSourceText},
        standalone::PackageValidationError,
    };
    for script in [false, true] {
        for incoming in [false, true] {
            let mut scene = scene(false);
            let selected = scene.patch;
            let mut outside = None;
            let mut binding_owner = None;
            edit(&mut scene, |data| {
                let authority = AllocationAuthority::open(data.allocation.clone());
                let mut batch = authority.begin();
                let graph = &mut data.instruments[0].patch.graph;
                let target = graph.nodes[if incoming { 1 } else { 2 }].id;
                outside = Some(target);
                let definition = if script {
                    NodeDefinition::Script(ScriptDefinition::new(
                        ScriptDomain::Control,
                        ScriptSourceText::from("out0 = 0.0;".to_owned()),
                        batch.allocate::<ScriptStateId>().unwrap(),
                        ScriptParameterState::new(ScriptParameterHistory::empty(), vec![]).unwrap(),
                        ScriptBindingTable::new(vec![ScriptBinding {
                            selector: ScriptModuleSelector::new(
                                "outside".to_owned().try_into().unwrap(),
                                ScriptModuleInstance::new(0),
                                "out".to_owned().try_into().unwrap(),
                            )
                            .unwrap(),
                            target: ScriptBindingTarget::Signal {
                                node: target,
                                port: "out".to_owned().try_into().unwrap(),
                            },
                        }])
                        .unwrap(),
                    ))
                } else {
                    let slots = (0_u8..16)
                        .map(|position| ModMatrixSlot {
                            position: ModMatrixPosition::try_from(position).unwrap(),
                            source: None,
                            destination: if position == 0 {
                                Some(ModulationParameter {
                                    node: target,
                                    parameter: ParameterSelector::Native(
                                        "level".to_owned().try_into().unwrap(),
                                    ),
                                })
                            } else {
                                None
                            },
                            amount: serde_json::from_str("0.5").unwrap(),
                            enabled: true,
                            script: None,
                        })
                        .collect();
                    NodeDefinition::ModMatrix(Box::new(
                        ModMatrixDefinition::new(
                            perty_project::choices::ModMatrixGridSize::Grid4x4,
                            slots,
                        )
                        .unwrap(),
                    ))
                };
                let node = GraphNode {
                    id: batch.allocate().unwrap(),
                    description: "Selected external reference".into(),
                    definition,
                };
                binding_owner = Some(node.id);
                for layout in &mut data.editor.layouts {
                    for group in &mut layout.groups {
                        if group.id == selected && !incoming {
                            group.members.push(node.id);
                        }
                    }
                }
                graph.nodes.push(node);
                data.allocation = batch.candidate_snapshot(&authority).unwrap();
            });
            let source = scene.owner.snapshot();
            let selection = select(&source, selected);
            for policy in [Policy::Preserve, Policy::Redact] {
                if incoming {
                    let export =
                        prepare_template_export(&source, selection, metadata(), options(policy))
                            .unwrap();
                    let changes: Vec<_> = export
                        .report()
                        .changes()
                        .iter()
                        .filter(|change| {
                            matches!(change, Change::IncomingNodeReferenceNotSelected { .. })
                        })
                        .collect();
                    assert_eq!(
                        changes,
                        vec![&Change::IncomingNodeReferenceNotSelected {
                            graph: source.document().data().instruments[0].patch.graph.id,
                            source: binding_owner.unwrap(),
                            target: perty_project::identity_table::EntityIdentity::of(
                                outside.unwrap()
                            ),
                        }]
                    );
                    assert!(
                        !template(export.image().package())
                            .graph
                            .nodes
                            .iter()
                            .any(|node| Some(node.id) == binding_owner)
                    );
                    let mut limited = options(policy);
                    limited.selection_report = SelectionReportCount::new(0);
                    assert!(
                        matches!(prepare_template_export(&source, selection, metadata(), limited), Err(Error::ReportLimit { required, .. }) if required.as_usize() == 1)
                    );
                    continue;
                }
                let error =
                    prepare_template_export(&source, selection, metadata(), options(policy))
                        .err()
                        .unwrap();
                let Error::Validation(error) = error else {
                    panic!("closed package validation");
                };
                assert!(
                    matches!(*error, PackageValidationError::Document(DocumentError::Reference {
                    error: perty_project::identity_table::IdentityTableError::Missing(target), ..
                }) if target == perty_project::identity_table::EntityIdentity::of(outside.unwrap()))
                );
            }
            assert!(scene.owner.is_current(&source));
        }
    }
}
