//! Independent instrument content and associated editor intent from one source capture.

use super::{
    CopyContext, CopyModelBindings, CopyModelError, editor::associated_layout, graph::owned,
};
use crate::{
    authoring::revision::{DocumentRevisionOwner, ProjectSnapshot},
    document::{
        Author, ChannelMix, ChannelStrip, InstrumentInstance, PatchDefinition, PatchMetadata,
        PerformanceSettings,
    },
    editor::GraphLayout,
    graph::DspGraphRole,
    identity::InstrumentId,
    identity_table::EntityIdentity,
};

/// Prepared plain content. Attach both parts and the plan's allocation to a whole
/// candidate and check captured destination custody before prepare/commit.
/// When using CopyIdentityPlan::copy_editor, use its aggregate editor section
/// instead of appending this instrument's layout delta as well.
#[derive(Debug)]
#[must_use]
pub struct CopiedInstrument {
    instrument: InstrumentInstance,
    layouts: Vec<GraphLayout>,
}
impl CopiedInstrument {
    pub const fn instrument(&self) -> &InstrumentInstance {
        &self.instrument
    }
    pub fn layouts(&self) -> &[GraphLayout] {
        &self.layouts
    }
    #[must_use]
    pub fn into_parts(self) -> (InstrumentInstance, Vec<GraphLayout>) {
        (self.instrument, self.layouts)
    }
}

impl DocumentRevisionOwner {
    /// Select the complete owned instrument and associated document-owned layouts
    /// before the one shared closure/mapping service allocates candidate IDs.
    pub fn plan_instrument_copy(
        &self,
        source: ProjectSnapshot,
        instrument: InstrumentId,
    ) -> Result<super::CopyIdentityPlan, CopyModelError> {
        let census = source
            .document()
            .identity_table()
            .map_err(|error| CopyModelError::SourceDocument(Box::new(error)))?;
        census.require(instrument)?;
        let data = source.document().data();
        let instance = data
            .instruments
            .iter()
            .find(|instance| instance.id == instrument)
            .ok_or(CopyModelError::MissingInstrument(instrument))?;
        let graphs = [instance.patch.graph.id, instance.channel.inserts.id];
        let selected = std::iter::once(EntityIdentity::of(instrument))
            .chain(
                data.editor
                    .layouts
                    .iter()
                    .filter(|layout| match layout.scope {
                        crate::editor::EditorLayoutScope::Graph { graph } => {
                            graphs.contains(&graph)
                        }
                        crate::editor::EditorLayoutScope::Instrument { instrument: scope } => {
                            scope == instrument
                        }
                    })
                    .map(|layout| EntityIdentity::of(layout.id)),
            )
            .collect::<Vec<_>>();
        Ok(self.plan_copy_identities(source, selected)?)
    }
}

pub(super) fn copied_source(
    plan: &CopyContext,
    id: InstrumentId,
) -> Result<&InstrumentInstance, CopyModelError> {
    let _qualification = plan.qualify_owned(id)?;
    plan.source
        .instruments()
        .iter()
        .find(|source| source.id == id)
        .ok_or(CopyModelError::MissingInstrument(id))
}

impl CopyContext {
    pub fn copy_instrument(
        &self,
        instrument: InstrumentId,
        bindings: &CopyModelBindings<'_>,
    ) -> Result<CopiedInstrument, CopyModelError> {
        bindings.check_plan(self)?;
        let source = copied_source(self, instrument)?;
        let InstrumentInstance {
            id,
            name,
            description,
            category,
            color,
            performance: _,
            trim,
            patch,
            channel,
        } = source;
        let graphs = [patch.graph.id, channel.inserts.id];
        let layouts = self
            .source
            .layouts()
            .iter()
            .filter(|layout| match layout.scope {
                crate::editor::EditorLayoutScope::Graph { graph } => graphs.contains(&graph),
                crate::editor::EditorLayoutScope::Instrument { instrument: scope } => {
                    scope == instrument
                }
            })
            .map(|layout| {
                if !self.closure.contains(layout.id) {
                    return Err(CopyModelError::LayoutNotSelected(layout.id));
                }
                associated_layout(self, layout)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let copied_performance = copy_performance(source, bindings)?;
        let patch = copy_patch(self, patch, bindings)?;
        let channel = copy_channel(self, channel, bindings)?;
        Ok(CopiedInstrument {
            instrument: InstrumentInstance {
                id: owned(self, *id)?,
                name: name.clone(),
                description: description.clone(),
                category: *category,
                color: *color,
                performance: copied_performance,
                trim: *trim,
                patch,
                channel,
            },
            layouts,
        })
    }
}

fn copy_performance(
    source: &InstrumentInstance,
    bindings: &CopyModelBindings<'_>,
) -> Result<PerformanceSettings, CopyModelError> {
    let performance = &source.performance;
    let PerformanceSettings {
        midi_channel: _,
        key_range: _,
        transpose: _,
        max_voices: _,
        allocation_mode: _,
        stealing_strategy: _,
        oversampling: _,
        unison_detune: _,
        unison_spread: _,
        velocity_amp_sensitivity: _,
        velocity_filter_sensitivity: _,
        tuning: _,
        preview_octave: _,
        glide_override: _,
        sidechain: _,
    } = performance;
    let mut copied = performance.clone();
    copied.tuning = bindings.tuning(source)?;
    copied.glide_override = bindings.glide(source)?;
    copied.sidechain = bindings.sidechain(source)?;
    Ok(copied)
}
pub(super) fn copy_patch(
    plan: &CopyContext,
    source: &PatchDefinition,
    bindings: &CopyModelBindings<'_>,
) -> Result<PatchDefinition, CopyModelError> {
    let PatchDefinition {
        id,
        metadata,
        graph,
        output_trim,
    } = source;
    classify_metadata(metadata);
    let copied = plan.copy_dsp_graph(graph.id, bindings.references())?;
    if copied.role() != DspGraphRole::Patch {
        return Err(CopyModelError::GraphRole {
            graph: graph.id,
            expected: DspGraphRole::Patch,
            actual: copied.role(),
        });
    }
    let (graph_copy, order) = copied.into_parts();
    if order.is_some() {
        return Err(CopyModelError::GraphOrder(graph.id));
    }
    Ok(PatchDefinition {
        id: owned(plan, *id)?,
        metadata: metadata.clone(),
        graph: graph_copy,
        output_trim: *output_trim,
    })
}
fn copy_channel(
    plan: &CopyContext,
    source: &ChannelStrip,
    bindings: &CopyModelBindings<'_>,
) -> Result<ChannelStrip, CopyModelError> {
    let ChannelStrip {
        id,
        mix,
        inserts,
        insert_order: _,
    } = source;
    let ChannelMix {
        volume: _,
        pan: _,
        mute: _,
    } = mix;
    let copied = plan.copy_dsp_graph(inserts.id, bindings.references())?;
    if copied.role() != DspGraphRole::Channel {
        return Err(CopyModelError::GraphRole {
            graph: inserts.id,
            expected: DspGraphRole::Channel,
            actual: copied.role(),
        });
    }
    let (graph, order) = copied.into_parts();
    let order = order.ok_or(CopyModelError::GraphOrder(inserts.id))?;
    Ok(ChannelStrip {
        id: owned(plan, *id)?,
        mix: mix.clone(),
        inserts: graph,
        insert_order: order,
    })
}

fn classify_metadata(metadata: &PatchMetadata) {
    let PatchMetadata {
        name: _,
        version: _,
        description: _,
        notes: _,
        author,
        color: _,
        tags: _,
    } = metadata;
    if let Some(author) = author {
        let Author {
            name: _,
            email: _,
            website: _,
            license: _,
        } = author;
    }
}

impl super::CopyIdentityPlan {
    pub fn copy_instrument(
        &self,
        instrument: InstrumentId,
        bindings: &CopyModelBindings<'_>,
    ) -> Result<CopiedInstrument, CopyModelError> {
        self.context.copy_instrument(instrument, bindings)
    }
}
