//! Selection from one real source snapshot; no source authority is fabricated.
use super::{
    PackageResources, PackageValidationError, PortablePackageError, PreparedPortablePackage,
    PresetCandidate, PresetContent, ProvenanceRedactionCount, SourceContextCandidate,
    SourceSeedProvenance, TemplateCandidate, TemplateMetadata, TemplateOrigin,
    prepare_portable_package,
};
use crate::{
    authoring::revision::{ProjectRevision, ProjectSnapshot},
    document::{DocumentError, DocumentWalk, InstrumentInstance, PerformanceSettings},
    editor::{EditorLayoutScope, GraphLayout, Viewport},
    format::{FormatReadLimits, package::ValidatedPackage},
    graph::{GraphEdge, GraphEndpoint},
    identity::{EditorLayoutId, GraphId, GroupId, InstrumentId, NodeId, PatchId, ProjectNamespace},
    identity_table::EntityIdentity,
    sampling::{SamplingData, SamplingError, SourceProvenancePolicy},
};
use std::collections::BTreeSet;
mod template;
pub use template::prepare_template_export;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresetExportSelection {
    Instrument(InstrumentId),
    BarePatch(PatchId),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TemplateGroupSelection {
    pub layout: EditorLayoutId,
    pub group: GroupId,
    pub graph: Option<GraphId>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackageExportSelection {
    Preset(PresetExportSelection),
    Template(TemplateGroupSelection),
}

/// Selected/excluded data records, not source indices or persistent identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
pub struct ExportItemCount(usize);
impl ExportItemCount {
    pub const fn as_usize(self) -> usize {
        self.0
    }
}
/// Local selection-report events only; this is not a byte/heap grant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
pub struct SelectionReportCount(usize);
impl SelectionReportCount {
    pub const fn new(value: usize) -> Self {
        Self(value)
    }
    pub const fn as_usize(self) -> usize {
        self.0
    }
}

#[derive(Debug, Clone, Copy)]
pub struct PackageExportOptions {
    pub provenance: SourceProvenancePolicy,
    pub members: FormatReadLimits,
    pub redactions: ProvenanceRedactionCount,
    pub selection_report: SelectionReportCount,
}

/// Explicit selection dispositions, not an automatic public export companion.
#[derive(Debug, Clone, PartialEq)]
pub enum PackageExtractionChange {
    /// Performance, channel controls, insert graph and order are outside a bare
    /// patch. Associated editor data has separate layout dispositions.
    InstrumentSettingsNotSelected {
        instrument: InstrumentId,
    },
    /// The complete separate layout, including groups and viewport, is excluded.
    LayoutNotSelected {
        layout: EditorLayoutId,
        scope: EditorLayoutScope,
    },
    LayoutScopeProjected {
        layout: EditorLayoutId,
        from: EditorLayoutScope,
        graph: GraphId,
    },
    NodePositionsNotSelected {
        layout: EditorLayoutId,
        count: ExportItemCount,
    },
    GroupsNotSelected {
        layout: EditorLayoutId,
        count: ExportItemCount,
    },
    ViewportNotSelected {
        layout: EditorLayoutId,
        viewport: Viewport,
    },
    BoundaryEdgeNotSelected {
        graph: GraphId,
        edge: GraphEdge,
    },
    /// A graph-local binding owned by an excluded root node targets a selected
    /// node. Repeated references from that root to the same target are one event.
    IncomingNodeReferenceNotSelected {
        graph: GraphId,
        source: NodeId,
        target: EntityIdentity,
    },
    RootOutputNotSelected {
        graph: GraphId,
        output: GraphEndpoint,
    },
}
#[derive(Debug)]
#[must_use]
pub struct PackageExtractionReport {
    pub source_revision: ProjectRevision,
    pub source_namespace: ProjectNamespace,
    pub selection: PackageExportSelection,
    pub graphs: Vec<GraphId>,
    changes: Vec<PackageExtractionChange>,
}
impl PackageExtractionReport {
    pub fn changes(&self) -> &[PackageExtractionChange] {
        &self.changes
    }
}

#[derive(Debug, thiserror::Error)]
pub enum PackageExportError {
    #[error(transparent)]
    Portable(#[from] PortablePackageError),
    #[error(transparent)]
    Sampling(#[from] SamplingError),
    #[error("source snapshot census: {0}")]
    Source(#[source] Box<DocumentError>),
    #[error("selected package is not closed: {0}")]
    Validation(#[source] Box<PackageValidationError>),
    #[error("source instrument {0} is absent")]
    InstrumentMissing(InstrumentId),
    #[error("source patch {0} is absent")]
    PatchMissing(PatchId),
    #[error("source layout {0} is absent")]
    LayoutMissing(EditorLayoutId),
    #[error("source group {group} is absent from layout {layout}")]
    GroupMissing {
        layout: EditorLayoutId,
        group: GroupId,
    },
    #[error("source group {group} spans graphs {graphs:?}")]
    MixedGraphGroup {
        group: GroupId,
        graphs: Vec<GraphId>,
    },
    #[error("source graph {graph} is not covered by layout {layout}")]
    GraphNotCovered {
        layout: EditorLayoutId,
        graph: GraphId,
    },
    #[error("source group {group} belongs to {actual}, not requested graph {requested}")]
    GroupGraphMismatch {
        group: GroupId,
        actual: GraphId,
        requested: GraphId,
    },
    #[error("empty instrument-scoped group {0} requires an explicit graph")]
    AmbiguousEmptyGroup(GroupId),
    #[error("source group {group} has no DSP graph representation in {graph}")]
    NonDspGroup { group: GroupId, graph: GraphId },
    #[error("source group {group} has an invalid direct graph owner")]
    GroupOwner { group: GroupId },
    #[error("selection report requires {required:?}, exceeding {limit:?}")]
    ReportLimit {
        required: SelectionReportCount,
        limit: SelectionReportCount,
    },
    #[error("selection report count overflowed")]
    ReportOverflow,
    #[error("selection report allocation: {0}")]
    Allocation(#[from] std::collections::TryReserveError),
}

#[must_use]
pub struct PreparedPackageExport {
    image: PreparedPortablePackage,
    report: PackageExtractionReport,
}
impl PreparedPackageExport {
    pub const fn image(&self) -> &PreparedPortablePackage {
        &self.image
    }
    pub const fn report(&self) -> &PackageExtractionReport {
        &self.report
    }
    #[must_use = "retain the explicit export image policy and local selection report"]
    pub fn into_parts(self) -> (PreparedPortablePackage, PackageExtractionReport) {
        (self.image, self.report)
    }
}

struct Report {
    report: PackageExtractionReport,
    limit: SelectionReportCount,
}
impl Report {
    fn new(
        source: &ProjectSnapshot,
        selection: PackageExportSelection,
        graphs: Vec<GraphId>,
        limit: SelectionReportCount,
    ) -> Self {
        Self {
            report: PackageExtractionReport {
                source_revision: source.revision(),
                source_namespace: source.document().data().allocation.namespace(),
                selection,
                graphs,
                changes: vec![],
            },
            limit,
        }
    }
    fn push(&mut self, change: PackageExtractionChange) -> Result<(), PackageExportError> {
        let required = SelectionReportCount::new(
            self.report
                .changes
                .len()
                .checked_add(1)
                .ok_or(PackageExportError::ReportOverflow)?,
        );
        if required > self.limit {
            return Err(PackageExportError::ReportLimit {
                required,
                limit: self.limit,
            });
        }
        self.report.changes.try_reserve(1)?;
        self.report.changes.push(change);
        Ok(())
    }
}

fn context(
    source: &ProjectSnapshot,
    performance: Option<&PerformanceSettings>,
) -> SourceContextCandidate {
    let data = source.document().data();
    SourceContextCandidate {
        inherited_tuning: performance.and_then(|settings| match settings.tuning {
            crate::tuning::TuningSelection::ProjectDefault {} => Some(data.default_tuning),
            crate::tuning::TuningSelection::Definition { .. } => None,
        }),
        inherited_glide: performance
            .filter(|settings| settings.glide_override.is_none())
            .map(|_| data.default_glide),
        seed_provenance: data
            .seed
            .map_or(SourceSeedProvenance::Unseeded, SourceSeedProvenance::Value),
    }
}
fn resources(
    source: &ProjectSnapshot,
    walk: &DocumentWalk,
) -> Result<PackageResources, PackageExportError> {
    use crate::identity_table::EntityIdentity;
    let data = source.document().data();
    let mut required: BTreeSet<_> = walk.referenced_entities().collect();
    let maps: Vec<_> = data
        .sampling
        .maps()
        .iter()
        .filter(|map| required.contains(&EntityIdentity::of(map.id())))
        .cloned()
        .collect();
    for map in &maps {
        required.extend(
            map.zones()
                .iter()
                .map(|zone| EntityIdentity::of(zone.sample())),
        );
    }
    let samples = data
        .sampling
        .samples()
        .iter()
        .filter(|sample| required.contains(&EntityIdentity::of(sample.id())))
        .cloned()
        .collect();
    let tunings = data
        .tunings
        .iter()
        .filter(|tuning| required.contains(&EntityIdentity::of(tuning.id())))
        .cloned()
        .collect();
    Ok(PackageResources {
        allocation: data.allocation.clone(),
        sampling: SamplingData::new(samples, maps)?,
        tunings,
    })
}

/// Export an explicit canonical root from this actual immutable capture. No live
/// source mutation, new identity, owner, file receipt or saved marker is created.
/// Cold source cloning/scratch is separately admitted by the trusted caller;
/// options bound selected members and local records, not retained/transient heap.
pub fn prepare_preset_export(
    source: &ProjectSnapshot,
    selection: PresetExportSelection,
    options: PackageExportOptions,
) -> Result<PreparedPackageExport, PackageExportError> {
    let data = source.document().data();
    let instrument = match selection {
        PresetExportSelection::Instrument(id) => data
            .instruments
            .iter()
            .find(|instrument| instrument.id == id)
            .ok_or(PackageExportError::InstrumentMissing(id))?,
        PresetExportSelection::BarePatch(id) => data
            .instruments
            .iter()
            .find(|instrument| instrument.patch.id == id)
            .ok_or(PackageExportError::PatchMissing(id))?,
    };
    let graphs = match selection {
        PresetExportSelection::Instrument(_) => {
            vec![instrument.patch.graph.id, instrument.channel.inserts.id]
        }
        PresetExportSelection::BarePatch(_) => vec![instrument.patch.graph.id],
    };
    let mut report = Report::new(
        source,
        PackageExportSelection::Preset(selection),
        graphs,
        options.selection_report,
    );
    let (content, layouts, performance) = match selection {
        PresetExportSelection::Instrument(_) => (
            PresetContent::Instrument(Box::new(instrument.clone())),
            associated_layouts(source, instrument),
            Some(&instrument.performance),
        ),
        PresetExportSelection::BarePatch(_) => {
            report.push(PackageExtractionChange::InstrumentSettingsNotSelected {
                instrument: instrument.id,
            })?;
            (
                PresetContent::Patch(Box::new(instrument.patch.clone())),
                bare_layouts(source, instrument, &mut report)?,
                None,
            )
        }
    };
    let context = context(source, performance);
    let mut walk = DocumentWalk::new();
    match &content {
        PresetContent::Instrument(instrument) => instrument.walk(&mut walk),
        PresetContent::Patch(patch) => {
            walk.root(patch.id);
            patch.graph.walk(patch.id, &mut walk);
        }
    }
    super::validation::context(Some(&context), performance, &mut walk)
        .map_err(|error| PackageExportError::Validation(Box::new(error)))?;
    let resources = resources(source, &walk)?;
    let assets = source
        .assets()
        .referenced_snapshot(resources.sampling.asset_references())
        .map_err(PortablePackageError::from)?;
    let body = PresetCandidate {
        resources,
        source_context: Some(context),
        content,
        layouts,
    };
    let validated = body
        .validate(assets)
        .map_err(|error| PackageExportError::Validation(Box::new(error)))?;
    let image = prepare_portable_package(
        ValidatedPackage::Preset(Box::new(validated)),
        options.provenance,
        options.members,
        options.redactions,
    )?;
    Ok(PreparedPackageExport {
        image,
        report: report.report,
    })
}
fn associated_layouts(
    source: &ProjectSnapshot,
    instrument: &InstrumentInstance,
) -> Vec<GraphLayout> {
    source
        .document()
        .data()
        .editor
        .layouts
        .iter()
        .filter(|layout| match layout.scope {
            EditorLayoutScope::Graph { graph } => {
                graph == instrument.patch.graph.id || graph == instrument.channel.inserts.id
            }
            EditorLayoutScope::Instrument { instrument: id } => id == instrument.id,
        })
        .cloned()
        .collect()
}
fn bare_layouts(
    source: &ProjectSnapshot,
    instrument: &InstrumentInstance,
    report: &mut Report,
) -> Result<Vec<GraphLayout>, PackageExportError> {
    let graph = instrument.patch.graph.id;
    let members: BTreeSet<_> = instrument
        .patch
        .graph
        .nodes
        .iter()
        .map(|node| node.id)
        .collect();
    let mut layouts = Vec::new();
    for source_layout in &source.document().data().editor.layouts {
        match source_layout.scope {
            EditorLayoutScope::Graph { graph: id } if id == graph => {
                layouts.push(source_layout.clone())
            }
            EditorLayoutScope::Graph { graph: id } if id == instrument.channel.inserts.id => {
                report.push(PackageExtractionChange::LayoutNotSelected {
                    layout: source_layout.id,
                    scope: source_layout.scope,
                })?;
            }
            EditorLayoutScope::Instrument { instrument: id } if id == instrument.id => {
                let mut layout = source_layout.clone();
                for group in &layout.groups {
                    let selected = group.members.iter().any(|member| members.contains(member));
                    if selected && group.members.iter().any(|member| !members.contains(member)) {
                        return Err(PackageExportError::MixedGraphGroup {
                            group: group.id,
                            graphs: vec![graph, instrument.channel.inserts.id],
                        });
                    }
                }
                layout.nodes.retain(|node| members.contains(&node.node));
                layout.groups.retain(|group| {
                    group.members.is_empty()
                        || group.members.iter().any(|member| members.contains(member))
                });
                excluded_entries(
                    source_layout,
                    layout.nodes.len(),
                    layout.groups.len(),
                    report,
                )?;
                report.push(PackageExtractionChange::LayoutScopeProjected {
                    layout: layout.id,
                    from: layout.scope,
                    graph,
                })?;
                omit_viewport(&mut layout, report)?;
                layout.scope = EditorLayoutScope::Graph { graph };
                layouts.push(layout);
            }
            EditorLayoutScope::Graph { .. } | EditorLayoutScope::Instrument { .. } => {}
        }
    }
    Ok(layouts)
}
fn excluded_entries(
    layout: &GraphLayout,
    nodes: usize,
    groups: usize,
    report: &mut Report,
) -> Result<(), PackageExportError> {
    let excluded_nodes = layout
        .nodes
        .len()
        .checked_sub(nodes)
        .ok_or(PackageExportError::ReportOverflow)?;
    let excluded_groups = layout
        .groups
        .len()
        .checked_sub(groups)
        .ok_or(PackageExportError::ReportOverflow)?;
    if excluded_nodes > 0 {
        report.push(PackageExtractionChange::NodePositionsNotSelected {
            layout: layout.id,
            count: ExportItemCount(excluded_nodes),
        })?;
    }
    if excluded_groups > 0 {
        report.push(PackageExtractionChange::GroupsNotSelected {
            layout: layout.id,
            count: ExportItemCount(excluded_groups),
        })?;
    }
    Ok(())
}
fn omit_viewport(layout: &mut GraphLayout, report: &mut Report) -> Result<(), PackageExportError> {
    if let Some(viewport) = layout.viewport.take() {
        report.push(PackageExtractionChange::ViewportNotSelected {
            layout: layout.id,
            viewport,
        })?;
    }
    Ok(())
}
