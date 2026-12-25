//! Per-bus data copies. Attaching a singleton master is an explicit caller action.

use super::{
    CopyContext, CopyModelBindings, CopyModelError, editor::associated_layout, graph::owned,
};
use crate::{
    document::{MasterBus, ReturnBus, ReturnSend, TrackMetadata, TrackPerformanceMix},
    editor::GraphLayout,
    graph::{DspGraphRole, GraphDefinition},
    identity::{BusId, GraphId, NodeId},
};

/// Fresh bus data and associated layout deltas, without publication authority.
/// When using CopyIdentityPlan::copy_editor, use its aggregate editor section
/// instead of appending these layout deltas as well.
#[derive(Debug)]
#[must_use]
pub enum CopiedBus {
    Master {
        bus: MasterBus,
        layouts: Vec<GraphLayout>,
    },
    Return {
        bus: ReturnBus,
        layouts: Vec<GraphLayout>,
    },
}
impl CopyContext {
    pub fn copy_bus(
        &self,
        bus: BusId,
        bindings: &CopyModelBindings<'_>,
    ) -> Result<CopiedBus, CopyModelError> {
        bindings.check_plan(self)?;
        let _source = self.qualify_owned(bus)?;
        let source = self.source.project()?.data();
        if source.master.id == bus {
            let MasterBus {
                id,
                volume,
                effects: source_graph,
                effect_order: _,
            } = &source.master;
            let (effects, effect_order, layouts) =
                effects(self, bindings, source_graph.id, DspGraphRole::Master)?;
            return Ok(CopiedBus::Master {
                bus: MasterBus {
                    id: owned(self, *id)?,
                    volume: *volume,
                    effects,
                    effect_order,
                },
                layouts,
            });
        }
        let source = source
            .returns
            .iter()
            .find(|source| source.id == bus)
            .ok_or(CopyModelError::MissingBus(bus))?;
        let ReturnBus {
            id,
            metadata,
            mix,
            effects: source_graph,
            effect_order: _,
            sends,
        } = source;
        let TrackMetadata {
            name: _,
            description: _,
            color: _,
        } = metadata;
        let TrackPerformanceMix {
            volume: _,
            pan: _,
            mute: _,
        } = mix;
        let (effects, effect_order, layouts) =
            effects(self, bindings, source_graph.id, DspGraphRole::Return)?;
        let sends = sends
            .iter()
            .map(|send| {
                let ReturnSend {
                    target,
                    level,
                    enabled,
                } = send;
                Ok(ReturnSend {
                    target: bindings.references().required(*target)?,
                    level: *level,
                    enabled: *enabled,
                })
            })
            .collect::<Result<_, CopyModelError>>()?;
        Ok(CopiedBus::Return {
            bus: ReturnBus {
                id: owned(self, *id)?,
                metadata: metadata.clone(),
                mix: mix.clone(),
                effects,
                effect_order,
                sends,
            },
            layouts,
        })
    }
}
fn effects(
    plan: &CopyContext,
    bindings: &CopyModelBindings<'_>,
    graph: GraphId,
    expected: DspGraphRole,
) -> Result<(GraphDefinition, Vec<NodeId>, Vec<GraphLayout>), CopyModelError> {
    let copied = plan.copy_dsp_graph(graph, bindings.references())?;
    if copied.role() != expected {
        return Err(CopyModelError::GraphRole {
            graph,
            expected,
            actual: copied.role(),
        });
    }
    let (effects, order) = copied.into_parts();
    let order = order.ok_or(CopyModelError::GraphOrder(graph))?;
    let layouts = plan
        .source
        .project()?
        .data()
        .editor
        .layouts
        .iter()
        .filter(|l| l.scope.graph() == Some(graph))
        .map(|layout| {
            if !plan.closure.contains(layout.id) {
                return Err(CopyModelError::LayoutNotSelected(layout.id));
            }
            associated_layout(plan, layout)
        })
        .collect::<Result<_, _>>()?;
    Ok((effects, order, layouts))
}

impl super::CopyIdentityPlan {
    pub fn copy_bus(
        &self,
        bus: BusId,
        bindings: &CopyModelBindings<'_>,
    ) -> Result<CopiedBus, CopyModelError> {
        self.context.copy_bus(bus, bindings)
    }
}
