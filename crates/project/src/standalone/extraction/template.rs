//! Closed component selection from the real source layout and graph ownership.
use super::*;
use crate::{
    graph::GraphDefinition,
    identity::EntityKind,
    identity_table::{EntityIdentity, EntityOwner},
};

fn graph_for_group(
    source: &ProjectSnapshot,
    layout: &GraphLayout,
    group: &crate::editor::ModuleGroup,
    explicit: Option<GraphId>,
) -> Result<GraphId, PackageExportError> {
    let covered = layout
        .scope
        .graphs(&source.document().data().instruments)
        .map_err(|error| PackageExportError::Source(Box::new(error)))?;
    let census = source
        .document()
        .identity_table()
        .map_err(|error| PackageExportError::Source(Box::new(error)))?;
    let mut owners = BTreeSet::new();
    for node in &group.members {
        let owner = census
            .owner_of(EntityIdentity::of(*node))
            .map_err(|error| {
                PackageExportError::Source(Box::new(DocumentError::Identity(error)))
            })?;
        let EntityOwner::Entity(owner) = owner else {
            return Err(PackageExportError::GroupOwner { group: group.id });
        };
        if owner.kind() != EntityKind::Graph {
            return Err(PackageExportError::GroupOwner { group: group.id });
        }
        let graph = GraphId::try_from(owner.ordinal().as_u64())
            .map_err(|_| PackageExportError::GroupOwner { group: group.id })?;
        owners.insert(graph);
    }
    if owners.len() > 1 {
        return Err(PackageExportError::MixedGraphGroup {
            group: group.id,
            graphs: owners.into_iter().collect(),
        });
    }
    let actual = owners.iter().next().copied();
    if let (Some(actual), Some(requested)) = (actual, explicit)
        && actual != requested
    {
        return Err(PackageExportError::GroupGraphMismatch {
            group: group.id,
            actual,
            requested,
        });
    }
    let graph = match (actual, explicit, covered.as_slice()) {
        (Some(graph), _, _) | (None, Some(graph), _) => graph,
        (None, None, [graph]) => *graph,
        (None, None, _) => return Err(PackageExportError::AmbiguousEmptyGroup(group.id)),
    };
    if !covered.contains(&graph) {
        return Err(PackageExportError::GraphNotCovered {
            layout: layout.id,
            graph,
        });
    }
    Ok(graph)
}

/// Extract the exact selected group's component and captured role/order. The
/// caller authors catalogue metadata explicitly. Boundary cables/output and
/// unrelated layout intent and incoming Script/matrix references are reported.
/// Outgoing Script/matrix references refuse through ordinary package validation.
/// No source project is synthesized.
pub fn prepare_template_export(
    source: &ProjectSnapshot,
    selection: TemplateGroupSelection,
    metadata: TemplateMetadata,
    options: PackageExportOptions,
) -> Result<PreparedPackageExport, PackageExportError> {
    let data = source.document().data();
    let source_layout = data
        .editor
        .layouts
        .iter()
        .find(|layout| layout.id == selection.layout)
        .ok_or(PackageExportError::LayoutMissing(selection.layout))?;
    let group = source_layout
        .groups
        .iter()
        .find(|group| group.id == selection.group)
        .ok_or(PackageExportError::GroupMissing {
            layout: selection.layout,
            group: selection.group,
        })?;
    let graph = graph_for_group(source, source_layout, group, selection.graph)?;
    let capture =
        source
            .document()
            .dsp_graph_capture(graph)
            .ok_or(PackageExportError::NonDspGroup {
                group: group.id,
                graph,
            })?;
    let members: BTreeSet<_> = group.members.iter().copied().collect();
    let nodes: Vec<_> = capture
        .graph()
        .nodes
        .iter()
        .filter(|node| members.contains(&node.id))
        .cloned()
        .collect();
    if nodes.len() != members.len() {
        return Err(PackageExportError::GroupOwner { group: group.id });
    }
    let mut report = Report::new(
        source,
        PackageExportSelection::Template(selection),
        vec![graph],
        options.selection_report,
    );
    let selected_targets: BTreeSet<_> = members.iter().copied().map(EntityIdentity::of).collect();
    for node in &capture.graph().nodes {
        if !members.contains(&node.id) {
            let mut walk = DocumentWalk::new();
            node.definition.walk(node.id, graph, &mut walk);
            let incoming: BTreeSet<_> = walk
                .referenced_entities()
                .filter(|target| selected_targets.contains(target))
                .collect();
            for target in incoming {
                report.push(PackageExtractionChange::IncomingNodeReferenceNotSelected {
                    graph,
                    source: node.id,
                    target,
                })?;
            }
        }
    }
    let mut edges = Vec::new();
    for edge in &capture.graph().edges {
        match (
            members.contains(&edge.from.node),
            members.contains(&edge.to.node),
        ) {
            (true, true) => edges.push(edge.clone()),
            (true, false) | (false, true) => {
                report.push(PackageExtractionChange::BoundaryEdgeNotSelected {
                    graph,
                    edge: edge.clone(),
                })?
            }
            (false, false) => {}
        }
    }
    let output = match &capture.graph().output {
        Some(output) if members.contains(&output.node) => Some(output.clone()),
        Some(output) => {
            report.push(PackageExtractionChange::RootOutputNotSelected {
                graph,
                output: output.clone(),
            })?;
            None
        }
        None => None,
    };
    let graph = GraphDefinition {
        id: graph,
        nodes,
        edges,
        output,
    };
    let scope = EditorLayoutScope::Graph { graph: graph.id };
    if source_layout.scope != scope {
        report.push(PackageExtractionChange::LayoutScopeProjected {
            layout: source_layout.id,
            from: source_layout.scope,
            graph: graph.id,
        })?;
    }
    let mut layout = GraphLayout {
        version: source_layout.version,
        id: source_layout.id,
        scope,
        nodes: source_layout
            .nodes
            .iter()
            .filter(|position| members.contains(&position.node))
            .cloned()
            .collect(),
        groups: vec![group.clone()],
        viewport: source_layout.viewport,
    };
    excluded_entries(
        source_layout,
        layout.nodes.len(),
        layout.groups.len(),
        &mut report,
    )?;
    omit_viewport(&mut layout, &mut report)?;
    let origin = TemplateOrigin::Captured {
        role: capture.role(),
        processing_order: capture.processing_order().map(|order| {
            order
                .iter()
                .copied()
                .filter(|node| members.contains(node))
                .collect()
        }),
    };
    let mut walk = DocumentWalk::new();
    graph.walk_root(&mut walk);
    let resources = resources(source, &walk)?;
    let assets = source
        .assets()
        .referenced_snapshot(resources.sampling.asset_references())
        .map_err(PortablePackageError::from)?;
    let body = TemplateCandidate {
        resources,
        source_context: Some(context(source, None)),
        metadata,
        origin,
        graph,
        layout,
    };
    let validated = body
        .validate(assets)
        .map_err(|error| PackageExportError::Validation(Box::new(error)))?;
    let image = prepare_portable_package(
        ValidatedPackage::Template(Box::new(validated)),
        options.provenance,
        options.members,
        options.redactions,
    )?;
    Ok(PreparedPackageExport {
        image,
        report: report.report,
    })
}
