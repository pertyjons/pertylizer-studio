//! Atomic component insertion into a real destination graph and covering layout.
use super::{
    CopyContext, CopyDestination, CopyIdentityError, CopyLimits, CopyModelBindings, CopyModelError,
    CopySource, IdentityRemapQualification, PackageCopyPlan,
};
use crate::{
    authoring::{
        copy::{
            admission::{admit_input, admit_result},
            composite::check_identity_delta_with_creations,
            editor::{copy_layout_groups, copy_layout_nodes},
            graph::{endpoint, owned, rewrite_edges, rewrite_nodes},
            stage_mapping_with,
        },
        revision::{DocumentRevisionOwner, PreparedDocumentSnapshot},
    },
    document::{DocumentError, ProjectDocument, validate_order},
    editor::{EditorLayoutScope, GraphLayout, Viewport},
    format::package::ValidatedPackage,
    graph::{DspGraphRole, GraphEndpoint},
    identity::{EditorLayoutId, EntityKind, GraphId, GroupId, NodeId, ProjectNamespace},
    identity_table::EntityIdentity,
    standalone::{SourceContextCandidate, TemplateMetadata, TemplateOrigin, ValidatedTemplate},
};
use std::{collections::BTreeSet, sync::Arc};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChainInsertionPoint {
    Start,
    End,
    Before(NodeId),
    After(NodeId),
}

/// Every chain role requires an explicit stable anchor or boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TemplateDestination {
    Patch {
        graph: GraphId,
    },
    Channel {
        graph: GraphId,
        at: ChainInsertionPoint,
    },
    Master {
        graph: GraphId,
        at: ChainInsertionPoint,
    },
    Return {
        graph: GraphId,
        at: ChainInsertionPoint,
    },
}
impl TemplateDestination {
    pub const fn graph(self) -> GraphId {
        match self {
            Self::Patch { graph }
            | Self::Channel { graph, .. }
            | Self::Master { graph, .. }
            | Self::Return { graph, .. } => graph,
        }
    }
    pub const fn role(self) -> DspGraphRole {
        match self {
            Self::Patch { .. } => DspGraphRole::Patch,
            Self::Channel { .. } => DspGraphRole::Channel,
            Self::Master { .. } => DspGraphRole::Master,
            Self::Return { .. } => DspGraphRole::Return,
        }
    }
    fn at(self) -> Option<ChainInsertionPoint> {
        match self {
            Self::Patch { .. } => None,
            Self::Channel { at, .. } | Self::Master { at, .. } | Self::Return { at, .. } => {
                Some(at)
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TemplateOutputPolicy {
    KeepDestination,
    UseTemplateOutput,
}

#[derive(Debug, Clone)]
pub struct TemplateInsertionOptions {
    pub destination: TemplateDestination,
    /// Required only for unhosted chain content. Captured order cannot be overridden.
    /// IDs are interpreted in this supplied package, never as destination or
    /// other-plan capabilities; validation requires exactly its root nodes.
    pub unhosted_order: Option<Vec<NodeId>>,
    pub output: TemplateOutputPolicy,
}

#[derive(Debug, thiserror::Error)]
pub enum TemplateInsertionError {
    #[error(transparent)]
    Model(#[from] CopyModelError),
    #[error("template insertion requires a validated template package")]
    TemplateRequired,
    #[error("destination {0} is not a DSP graph")]
    DestinationGraph(GraphId),
    #[error("destination {graph} has role {actual:?}, expected {expected:?}")]
    DestinationRole {
        graph: GraphId,
        expected: DspGraphRole,
        actual: DspGraphRole,
    },
    #[error("captured template role {source_role:?} cannot be inserted into {destination:?}")]
    CapturedRole {
        source_role: DspGraphRole,
        destination: DspGraphRole,
    },
    #[error(
        "source order or destination chain order is inconsistent with the chosen template binding"
    )]
    OrderChoice,
    #[error("invalid unhosted template order: {0}")]
    SourceOrder(#[source] Box<DocumentError>),
    #[error("chain anchor {node} is not in destination graph {graph}")]
    Anchor { graph: GraphId, node: NodeId },
    #[error("template resource selection cannot include {0:?}")]
    ResourceRoot(EntityIdentity),
    #[error("template has no root output to select")]
    OutputUnavailable,
    #[error("destination graph {0} has overlapping layout containers")]
    LayoutOverlap(GraphId),
    #[error("destination layout {0} is absent from the captured candidate")]
    LayoutMissing(EditorLayoutId),
}

#[derive(Debug, Clone, Copy)]
enum LayoutTarget {
    Existing(EditorLayoutId),
    Created(EditorLayoutId),
}
impl LayoutTarget {
    const fn id(self) -> EditorLayoutId {
        match self {
            Self::Existing(id) | Self::Created(id) => id,
        }
    }
    const fn created(self) -> bool {
        matches!(self, Self::Created(_))
    }
}

/// Component declarations are remapped; graph/layout containers are projected.
#[derive(Debug)]
#[must_use]
pub struct TemplateInsertionPlan {
    copy: PackageCopyPlan,
    destination: TemplateDestination,
    source_order: Option<Vec<NodeId>>,
    output: TemplateOutputPolicy,
    layout: LayoutTarget,
}
impl TemplateInsertionPlan {
    pub const fn copy_plan(&self) -> &PackageCopyPlan {
        &self.copy
    }
    pub const fn destination_graph(&self) -> GraphId {
        self.destination.graph()
    }
    pub const fn destination_layout(&self) -> EditorLayoutId {
        self.layout.id()
    }
    pub const fn creates_layout(&self) -> bool {
        self.layout.created()
    }
}

fn template(package: &ValidatedPackage) -> Result<&ValidatedTemplate, TemplateInsertionError> {
    match package {
        ValidatedPackage::Template(template) => Ok(template),
        ValidatedPackage::Preset(_) => Err(TemplateInsertionError::TemplateRequired),
    }
}
fn source_order(
    template: &ValidatedTemplate,
    role: DspGraphRole,
    explicit: Option<Vec<NodeId>>,
) -> Result<Option<Vec<NodeId>>, TemplateInsertionError> {
    match &template.body().origin {
        TemplateOrigin::Captured {
            role: captured,
            processing_order,
        } => {
            if *captured != role {
                return Err(TemplateInsertionError::CapturedRole {
                    source_role: *captured,
                    destination: role,
                });
            }
            if explicit.is_some() {
                return Err(TemplateInsertionError::OrderChoice);
            }
            Ok(processing_order.clone())
        }
        TemplateOrigin::Unhosted {} => {
            if role == DspGraphRole::Patch {
                if explicit.is_some() {
                    return Err(TemplateInsertionError::OrderChoice);
                }
                return Ok(None);
            }
            let order = explicit.ok_or(TemplateInsertionError::OrderChoice)?;
            validate_order(&template.body().graph, &order)
                .map_err(|error| TemplateInsertionError::SourceOrder(Box::new(error)))?;
            Ok(Some(order))
        }
    }
}
fn insertion_index(
    point: ChainInsertionPoint,
    graph: GraphId,
    order: &[NodeId],
) -> Result<usize, TemplateInsertionError> {
    match point {
        ChainInsertionPoint::Start => Ok(0),
        ChainInsertionPoint::End => Ok(order.len()),
        ChainInsertionPoint::Before(node) => order
            .iter()
            .position(|entry| *entry == node)
            .ok_or(TemplateInsertionError::Anchor { graph, node }),
        ChainInsertionPoint::After(node) => order
            .iter()
            .position(|entry| *entry == node)
            .map(|index| index + 1)
            .ok_or(TemplateInsertionError::Anchor { graph, node }),
    }
}
fn covering_layout(
    document: &ProjectDocument,
    graph: GraphId,
) -> Result<Option<EditorLayoutId>, TemplateInsertionError> {
    let mut covering = None;
    for layout in &document.data().editor.layouts {
        let graphs = layout
            .scope
            .graphs(&document.data().instruments)
            .map_err(|error| CopyModelError::CopyCensus(Box::new(error)))?;
        if graphs.contains(&graph) {
            if covering.is_some() {
                return Err(TemplateInsertionError::LayoutOverlap(graph));
            }
            covering = Some(layout.id);
        }
    }
    Ok(covering)
}

impl DocumentRevisionOwner {
    /// Container binding and role/order/output decisions precede ID allocation.
    /// Resource roots are selected explicitly; other resource references need bindings.
    pub fn plan_template_insertion(
        &self,
        source: Arc<ValidatedPackage>,
        options: TemplateInsertionOptions,
        resources: impl IntoIterator<Item = EntityIdentity>,
    ) -> Result<TemplateInsertionPlan, TemplateInsertionError> {
        let component = template(&source)?;
        let destination = self.snapshot();
        let graph = options.destination.graph();
        let capture = destination
            .document()
            .dsp_graph_capture(graph)
            .ok_or(TemplateInsertionError::DestinationGraph(graph))?;
        let role = options.destination.role();
        if capture.role() != role {
            return Err(TemplateInsertionError::DestinationRole {
                graph,
                expected: role,
                actual: capture.role(),
            });
        }
        if let Some(point) = options.destination.at() {
            let order = capture
                .processing_order()
                .ok_or(TemplateInsertionError::OrderChoice)?;
            let _index = insertion_index(point, graph, order)?;
        }
        let source_order = source_order(component, role, options.unhosted_order)?;
        if options.output == TemplateOutputPolicy::UseTemplateOutput
            && component.body().graph.output.is_none()
        {
            return Err(TemplateInsertionError::OutputUnavailable);
        }
        let covering = covering_layout(destination.document(), graph)?;
        let body = component.body();
        let mut selected: Vec<_> = body
            .graph
            .nodes
            .iter()
            .map(|node| EntityIdentity::of(node.id))
            .chain(
                body.graph
                    .edges
                    .iter()
                    .map(|edge| EntityIdentity::of(edge.id)),
            )
            .chain(
                body.layout
                    .groups
                    .iter()
                    .map(|group| EntityIdentity::of(group.id)),
            )
            .collect();
        for root in resources {
            if !matches!(
                root.kind(),
                EntityKind::Sample | EntityKind::SampleMap | EntityKind::Tuning
            ) {
                return Err(TemplateInsertionError::ResourceRoot(root));
            }
            selected.push(root);
        }
        let census = component.identity_table().clone();
        let closure = census
            .owned_closure(selected)
            .map_err(CopyModelError::from)?;
        let captured = CopySource::package(Arc::clone(&source)).map_err(CopyModelError::from)?;
        let (mappings, allocation, layout) = stage_mapping_with(
            &closure,
            captured.allocation(),
            &destination.document().data().allocation,
            |batch| match covering {
                Some(id) => Ok(LayoutTarget::Existing(id)),
                None => batch.allocate().map(LayoutTarget::Created),
            },
        )
        .map_err(CopyIdentityError::from)
        .map_err(CopyModelError::from)?;
        let copy = PackageCopyPlan {
            source,
            destination: destination.clone(),
            context: CopyContext {
                source: captured,
                destination: CopyDestination::Existing(destination),
                census,
                closure,
                mappings,
                allocation,
                token: Arc::new(()),
                source_is_destination: false,
            },
        };
        Ok(TemplateInsertionPlan {
            copy,
            destination: options.destination,
            source_order,
            output: options.output,
            layout,
        })
    }

    /// Stage a complete graph/layout/resource candidate. Only ordinary guarded
    /// owner commit publishes it; no source container, host input or execution is invented.
    pub fn prepare_template_insertion(
        &self,
        plan: &TemplateInsertionPlan,
        bindings: &CopyModelBindings<'_>,
        limits: CopyLimits,
    ) -> Result<PreparedTemplateInsertion, TemplateInsertionError> {
        let copy = &plan.copy;
        copy.check_destination(self).map_err(CopyModelError::from)?;
        let source = template(copy.source.as_ref())?.body();
        let captured = &copy.context;
        bindings.check_plan(captured)?;
        admit_input(captured, bindings, limits)?;
        let before = copy
            .destination
            .document()
            .identity_table()
            .map_err(|error| CopyModelError::CopyCensus(Box::new(error)))?;
        let (audited, audit) = bindings.audited();
        let nodes = rewrite_nodes(captured, &source.graph.nodes, audited.references())
            .map_err(CopyModelError::from)?;
        let edges = rewrite_edges(captured, &source.graph.edges).map_err(CopyModelError::from)?;
        let positions = copy_layout_nodes(captured, &source.layout.nodes)?;
        let groups = copy_layout_groups(captured, &source.layout.groups)?;
        let inserted_groups = groups.iter().map(|group| group.id).collect();
        let available_output = source
            .graph
            .output
            .as_ref()
            .map(|output| endpoint(captured, output))
            .transpose()
            .map_err(CopyModelError::from)?;
        let inserted_order = plan
            .source_order
            .as_ref()
            .map(|order| {
                order
                    .iter()
                    .map(|node| owned(captured, *node))
                    .collect::<Result<Vec<_>, _>>()
            })
            .transpose()
            .map_err(CopyModelError::from)?;
        let mut candidate = copy.destination.document().candidate();
        candidate.allocation = captured.allocation.clone();
        candidate.tunings = captured.copy_tunings(&audited)?.into_definitions();
        let (sampling, assets) = captured.copy_sampling(&audited)?.into_parts();
        candidate.sampling = sampling;
        let graph_id = plan.destination.graph();
        let (output_before, output_after) = {
            let target = candidate
                .dsp_graph_captures_mut()
                .find(|capture| capture.graph.id == graph_id)
                .ok_or(TemplateInsertionError::DestinationGraph(graph_id))?;
            if target.role != plan.destination.role() {
                return Err(TemplateInsertionError::DestinationRole {
                    graph: graph_id,
                    expected: plan.destination.role(),
                    actual: target.role,
                });
            }
            let previous = target.graph.output.clone();
            target.graph.nodes.extend(nodes);
            target.graph.edges.extend(edges);
            if plan.output == TemplateOutputPolicy::UseTemplateOutput {
                target.graph.output = Some(
                    available_output
                        .clone()
                        .ok_or(TemplateInsertionError::OutputUnavailable)?,
                );
            }
            if let Some(order) = target.order {
                let point = plan
                    .destination
                    .at()
                    .ok_or(TemplateInsertionError::OrderChoice)?;
                let index = insertion_index(point, graph_id, order)?;
                let inserted = inserted_order
                    .as_ref()
                    .ok_or(TemplateInsertionError::OrderChoice)?;
                let _removed = order.splice(index..index, inserted.iter().copied());
            } else if inserted_order.is_some() {
                return Err(TemplateInsertionError::OrderChoice);
            }
            (previous, target.graph.output.clone())
        };
        let scope = match plan.layout {
            LayoutTarget::Existing(id) => {
                let layout = candidate
                    .editor
                    .layouts
                    .iter_mut()
                    .find(|layout| layout.id == id)
                    .ok_or(TemplateInsertionError::LayoutMissing(id))?;
                layout.nodes.extend(positions);
                layout.groups.extend(groups);
                layout.scope
            }
            LayoutTarget::Created(id) => {
                let scope = EditorLayoutScope::Graph { graph: graph_id };
                candidate.editor.layouts.push(GraphLayout {
                    version: source.layout.version,
                    id,
                    scope,
                    nodes: positions,
                    groups,
                    viewport: None,
                });
                scope
            }
        };
        audit.finish(&bindings.expected_uses())?;
        let report = TemplateImportReport {
            source_graph: source.graph.id,
            destination: plan.destination,
            source_layout: source.layout.id,
            destination_layout: plan.layout.id(),
            destination_layout_scope: scope,
            created_layout: plan.layout.created(),
            inserted_groups,
            source_namespace: captured.source.allocation().namespace(),
            destination_namespace: candidate.allocation.namespace(),
            source_origin: source.origin.clone(),
            source_context: source.source_context.clone(),
            inserted_order,
            output_policy: plan.output,
            output_before,
            output_after,
            available_template_output: available_output,
            catalogue_metadata_not_written: source.metadata.clone(),
            source_viewport_not_applied: source.layout.viewport,
            randomness: IdentityRemapQualification::RandomnessMayChange,
        };
        let prepared = self
            .prepare(copy.destination.revision().expected(), candidate, assets)
            .map_err(|error| CopyModelError::Publication(Box::new(error)))?;
        let created = if plan.layout.created() {
            BTreeSet::from([EntityIdentity::of(plan.layout.id())])
        } else {
            BTreeSet::new()
        };
        check_identity_delta_with_creations(
            captured,
            &before,
            prepared.candidate(),
            &BTreeSet::new(),
            &created,
        )?;
        admit_result(prepared.encoded_length(), prepared.assets(), limits)?;
        Ok(PreparedTemplateInsertion { prepared, report })
    }
}

/// Explicit container projection, output/order result and unapplied library intent.
/// Catalogue metadata stays in this report; group metadata stays in the project.
#[derive(Debug)]
#[must_use]
pub struct TemplateImportReport {
    pub source_graph: GraphId,
    pub destination: TemplateDestination,
    pub source_layout: EditorLayoutId,
    pub destination_layout: EditorLayoutId,
    pub destination_layout_scope: EditorLayoutScope,
    pub created_layout: bool,
    pub inserted_groups: Vec<GroupId>,
    pub source_namespace: ProjectNamespace,
    pub destination_namespace: ProjectNamespace,
    pub source_origin: TemplateOrigin,
    pub source_context: Option<SourceContextCandidate>,
    pub inserted_order: Option<Vec<NodeId>>,
    pub output_policy: TemplateOutputPolicy,
    pub output_before: Option<GraphEndpoint>,
    pub output_after: Option<GraphEndpoint>,
    pub available_template_output: Option<GraphEndpoint>,
    pub catalogue_metadata_not_written: TemplateMetadata,
    pub source_viewport_not_applied: Option<Viewport>,
    pub randomness: IdentityRemapQualification,
}

#[must_use]
pub struct PreparedTemplateInsertion {
    prepared: PreparedDocumentSnapshot,
    report: TemplateImportReport,
}
impl PreparedTemplateInsertion {
    pub const fn report(&self) -> &TemplateImportReport {
        &self.report
    }
    pub fn candidate(&self) -> &ProjectDocument {
        self.prepared.candidate()
    }
    #[must_use = "commit the prepared snapshot and retain the template report"]
    pub fn into_parts(self) -> (PreparedDocumentSnapshot, TemplateImportReport) {
        (self.prepared, self.report)
    }
}
