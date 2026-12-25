//! Cold body admission. No fabricated project and no file/application authority.
use super::*;
use crate::{
    assets::{AssetId, CanonicalAssets},
    document::{DocumentError, DocumentWalk, PerformanceSettings, validate_order},
    editor::{EditorLayoutScope, validate_graph_layouts, walk_graph_layouts},
    identity::EntityKind,
    identity_table::{EntityIdentity, IdentityTable},
    sampling::SamplingError,
    tuning::TuningSelection,
};
use std::collections::BTreeSet;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum PackageValidationError {
    #[error(transparent)]
    Document(#[from] DocumentError),
    #[error(transparent)]
    Sampling(#[from] SamplingError),
    #[error("standalone source context has inconsistent {0}")]
    Context(&'static str),
    #[error("standalone package contains unrelated resource {0:?}")]
    UnexpectedResource(EntityIdentity),
    #[error("standalone package is missing resource {0:?}")]
    MissingResource(EntityIdentity),
    #[error("standalone package contains unrelated asset {0}")]
    UnexpectedAsset(AssetId),
    #[error(
        "standalone template requires one graph-scoped group containing exactly its graph nodes"
    )]
    TemplateShape,
    #[error("standalone captured template has inconsistent order for {0:?}")]
    TemplateOrder(DspGraphRole),
}

/// A fully validated body and its exact immutable source assets. It is not a
/// file receipt, an open instance, an executable program or a publication grant.
///
/// ```compile_fail
/// use perty_project::standalone::ValidatedPreset;
/// let unchecked: ValidatedPreset = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug)]
#[must_use]
pub struct ValidatedPreset {
    body: PresetCandidate,
    assets: CanonicalAssets,
    census: IdentityTable,
}

impl ValidatedPreset {
    pub(super) fn into_parts(self) -> (PresetCandidate, CanonicalAssets) {
        (self.body, self.assets)
    }
    pub const fn body(&self) -> &PresetCandidate {
        &self.body
    }
    pub const fn assets(&self) -> &CanonicalAssets {
        &self.assets
    }
    pub const fn identity_table(&self) -> &IdentityTable {
        &self.census
    }
}

/// Validated component data only. Instantiation still requires explicit target,
/// role/order/output/default policies and one destination allocation batch.
///
/// ```compile_fail
/// use perty_project::standalone::ValidatedTemplate;
/// let unchecked: ValidatedTemplate = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug)]
#[must_use]
pub struct ValidatedTemplate {
    body: TemplateCandidate,
    assets: CanonicalAssets,
    census: IdentityTable,
}

impl ValidatedTemplate {
    pub(super) fn into_parts(self) -> (TemplateCandidate, CanonicalAssets) {
        (self.body, self.assets)
    }
    pub const fn body(&self) -> &TemplateCandidate {
        &self.body
    }
    pub const fn assets(&self) -> &CanonicalAssets {
        &self.assets
    }
    pub const fn identity_table(&self) -> &IdentityTable {
        &self.census
    }
}

type Result<T> = std::result::Result<T, PackageValidationError>;

impl PresetCandidate {
    /// Caller-owned DTO/assets must already satisfy trusted input/allocation
    /// limits. This does no I/O and never consults a destination project.
    pub fn validate(mut self, assets: CanonicalAssets) -> Result<ValidatedPreset> {
        let mut walk = DocumentWalk::new();
        match &mut self.content {
            PresetContent::Patch(patch) => {
                patch.graph.canonicalize();
                walk.root(patch.id);
                patch.graph.walk(patch.id, &mut walk);
            }
            PresetContent::Instrument(instrument) => {
                instrument.patch.graph.canonicalize();
                instrument.channel.inserts.canonicalize();
                instrument.walk(&mut walk);
            }
        }
        let instruments = match &self.content {
            PresetContent::Patch(_) => &[][..],
            PresetContent::Instrument(instrument) => std::slice::from_ref(instrument.as_ref()),
        };
        context(
            self.source_context.as_ref(),
            instruments.first().map(|instance| &instance.performance),
            &mut walk,
        )?;
        for layout in &mut self.layouts {
            layout.nodes.sort_by_key(|node| node.node);
        }
        walk_graph_layouts(&self.layouts, &mut walk, instruments)?;
        let census = resources(&mut self.resources, walk, &assets)?;
        validate_graph_layouts(&self.layouts, instruments)?;
        match &self.content {
            PresetContent::Patch(patch) => graph(&patch.graph)?,
            PresetContent::Instrument(instrument) => {
                graph(&instrument.patch.graph)?;
                graph(&instrument.channel.inserts)?;
                validate_order(
                    &instrument.channel.inserts,
                    &instrument.channel.insert_order,
                )?;
            }
        }
        Ok(ValidatedPreset {
            body: self,
            assets,
            census,
        })
    }
}

impl TemplateCandidate {
    /// Complete body/resource validation, separate from version/container decode
    /// and from applying this component to an existing destination graph.
    pub fn validate(mut self, assets: CanonicalAssets) -> Result<ValidatedTemplate> {
        self.graph.canonicalize();
        self.layout.nodes.sort_by_key(|node| node.node);
        let mut walk = DocumentWalk::new();
        self.graph.walk_root(&mut walk);
        context(self.source_context.as_ref(), None, &mut walk)?;
        if self.layout.scope
            != (EditorLayoutScope::Graph {
                graph: self.graph.id,
            })
            || self.layout.groups.len() != 1
        {
            return Err(PackageValidationError::TemplateShape);
        }
        let nodes: BTreeSet<_> = self.graph.nodes.iter().map(|node| node.id).collect();
        if self
            .layout
            .groups
            .first()
            .is_none_or(|group| group.members.iter().copied().collect::<BTreeSet<_>>() != nodes)
        {
            return Err(PackageValidationError::TemplateShape);
        }
        walk_graph_layouts(std::slice::from_ref(&self.layout), &mut walk, &[])?;
        let census = resources(&mut self.resources, walk, &assets)?;
        validate_graph_layouts(std::slice::from_ref(&self.layout), &[])?;
        match &self.origin {
            TemplateOrigin::Unhosted {} => {}
            TemplateOrigin::Captured {
                role: DspGraphRole::Patch,
                processing_order: None,
            } => {}
            TemplateOrigin::Captured {
                role: DspGraphRole::Patch,
                processing_order: Some(_),
            } => {
                return Err(PackageValidationError::TemplateOrder(DspGraphRole::Patch));
            }
            TemplateOrigin::Captured {
                role: role @ (DspGraphRole::Channel | DspGraphRole::Master | DspGraphRole::Return),
                processing_order,
            } => {
                let order = processing_order
                    .as_deref()
                    .ok_or(PackageValidationError::TemplateOrder(*role))?;
                validate_order(&self.graph, order)?;
            }
        }
        graph(&self.graph)?;
        Ok(ValidatedTemplate {
            body: self,
            assets,
            census,
        })
    }
}

pub(super) fn context(
    context: Option<&SourceContextCandidate>,
    performance: Option<&PerformanceSettings>,
    walk: &mut DocumentWalk,
) -> Result<()> {
    let Some(context) = context else {
        return Ok(());
    };
    let tuning = performance.is_some_and(|performance| {
        matches!(performance.tuning, TuningSelection::ProjectDefault {})
    });
    if tuning != context.inherited_tuning.is_some() {
        return Err(PackageValidationError::Context("inherited_tuning"));
    }
    if let Some(tuning) = context.inherited_tuning {
        walk.reference(tuning, "standalone.inherited_tuning");
    }
    let glide = performance.is_some_and(|performance| performance.glide_override.is_none());
    if glide != context.inherited_glide.is_some() {
        return Err(PackageValidationError::Context("inherited_glide"));
    }
    Ok(())
}

fn graph(graph: &GraphDefinition) -> Result<()> {
    graph.validate_script_bindings()?;
    graph.validate_parameter_selectors()?;
    Ok(())
}

fn exact(actual: BTreeSet<EntityIdentity>, required: &BTreeSet<EntityIdentity>) -> Result<()> {
    if let Some(extra) = actual.difference(required).next() {
        return Err(PackageValidationError::UnexpectedResource(*extra));
    }
    if let Some(missing) = required.difference(&actual).next() {
        return Err(PackageValidationError::MissingResource(*missing));
    }
    Ok(())
}

fn resources(
    resources: &mut PackageResources,
    mut walk: DocumentWalk,
    assets: &CanonicalAssets,
) -> Result<IdentityTable> {
    // Capture content/context references before resource rows add their own
    // references. Resource declarations never select themselves as roots.
    let maps: BTreeSet<_> = walk
        .referenced_entities()
        .filter(|id| id.kind() == EntityKind::SampleMap)
        .collect();
    let mut samples: BTreeSet<_> = walk
        .referenced_entities()
        .filter(|id| id.kind() == EntityKind::Sample)
        .collect();
    let tunings: BTreeSet<_> = walk
        .referenced_entities()
        .filter(|id| id.kind() == EntityKind::Tuning)
        .collect();
    resources.tunings.sort_by_key(TuningDefinition::id);
    for tuning in &resources.tunings {
        walk.add_declarations(tuning.identity_declarations());
    }
    walk.add_declarations(resources.sampling.identity_declarations());
    for map in resources.sampling.maps() {
        for zone in map.zones() {
            walk.reference(zone.sample(), "sample_zone.sample");
        }
    }
    let census = walk.validate(&resources.allocation)?;
    exact(
        resources
            .sampling
            .maps()
            .iter()
            .map(|map| EntityIdentity::of(map.id()))
            .collect(),
        &maps,
    )?;
    for map in resources.sampling.maps() {
        samples.extend(
            map.zones()
                .iter()
                .map(|zone| EntityIdentity::of(zone.sample())),
        );
    }
    exact(
        resources
            .sampling
            .samples()
            .iter()
            .map(|sample| EntityIdentity::of(sample.id()))
            .collect(),
        &samples,
    )?;
    exact(
        resources
            .tunings
            .iter()
            .map(|tuning| EntityIdentity::of(tuning.id()))
            .collect(),
        &tunings,
    )?;
    resources.sampling.validate(&resources.allocation, assets)?;
    let referenced: BTreeSet<_> = resources
        .sampling
        .asset_references()
        .map(|(id, _)| id)
        .collect();
    for asset in assets.iter() {
        if !referenced.contains(&asset.id()) {
            return Err(PackageValidationError::UnexpectedAsset(asset.id()));
        }
    }
    Ok(census)
}
