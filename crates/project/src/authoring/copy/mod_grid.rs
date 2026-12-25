//! Exhaustive Mod Grid materialization through the shared captured copy context.
use std::collections::BTreeSet;

use super::{
    CopyContext, CopyModelBindings, CopyModelError,
    graph::{endpoint, node_definition, owned},
    timeline::target_owner,
};
use crate::{
    automation::AbsoluteTarget,
    document::{AudioTap, AudioTapOwner},
    identity_table::EntityIdentity,
    mod_grid::{
        ModCombine, ModGridAudioTap, ModGridCandidate, ModGridConfig, ModGridDataError,
        ModGridDefinition, ModGridEdge, ModGridNode, ModGridScope, ModGridTarget,
        ModTransportSource,
    },
    timeline::RelativeTarget,
};

impl CopyContext {
    pub(super) fn copy_mod_grids(
        &self,
        bindings: &CopyModelBindings<'_>,
    ) -> Result<Vec<ModGridDefinition>, CopyModelError> {
        bindings.check_plan(self)?;
        let source = &self.source.project()?.data().mod_grids;
        let generated = source
            .iter()
            .filter(|grid| self.closure.contains(grid.data().id))
            .map(|grid| rewrite_grid(self, bindings, grid))
            .collect::<Result<Vec<_>, _>>()?;
        let source_ids: BTreeSet<_> = identities(source).collect();
        let mut remaining: BTreeSet<_> = self
            .mappings()
            .filter(|(src, _)| source_ids.contains(src))
            .map(|(_, dst)| dst)
            .collect();
        for id in identities(&generated) {
            if !remaining.remove(&id) {
                return Err(CopyModelError::ModGridCoverage(id));
            }
        }
        if let Some(id) = remaining.first() {
            return Err(CopyModelError::ModGridCoverage(*id));
        }
        let mut result = self.destination.document().data().mod_grids.clone();
        result.extend(generated);
        Ok(result)
    }
}
impl super::CopyIdentityPlan {
    /// Retain the captured destination sequence, then append selected fresh
    /// definitions in captured source order. This method does not publish.
    pub fn copy_mod_grids(
        &self,
        bindings: &CopyModelBindings<'_>,
    ) -> Result<Vec<ModGridDefinition>, CopyModelError> {
        self.context.copy_mod_grids(bindings)
    }
}
fn identities(graphs: &[ModGridDefinition]) -> impl Iterator<Item = EntityIdentity> + '_ {
    graphs.iter().flat_map(|graph| {
        let graph = graph.data();
        std::iter::once(EntityIdentity::of(graph.id))
            .chain(graph.nodes.iter().map(|node| EntityIdentity::of(node.id)))
            .chain(graph.edges.iter().map(|edge| EntityIdentity::of(edge.id)))
    })
}
fn rewrite_grid(
    plan: &CopyContext,
    bindings: &CopyModelBindings<'_>,
    source: &ModGridDefinition,
) -> Result<ModGridDefinition, CopyModelError> {
    let ModGridCandidate {
        version,
        id,
        name,
        description,
        color,
        scope,
        assigned_tracks,
        nodes,
        edges,
    } = source.data();
    let candidate = ModGridCandidate {
        version: *version,
        id: owned(plan, *id)?,
        name: name.clone(),
        description: description.clone(),
        color: *color,
        scope: match scope {
            ModGridScope::Global => ModGridScope::Global,
            ModGridScope::Track => ModGridScope::Track,
        },
        assigned_tracks: assigned_tracks
            .iter()
            .map(|track| bindings.references().required(*track))
            .collect::<Result<_, _>>()?,
        nodes: nodes
            .iter()
            .map(|node| {
                let ModGridNode {
                    id,
                    description,
                    config,
                } = node;
                Ok(ModGridNode {
                    id: owned(plan, *id)?,
                    description: description.clone(),
                    config: rewrite_config(plan, bindings, *id, config)?,
                })
            })
            .collect::<Result<_, CopyModelError>>()?,
        edges: edges
            .iter()
            .map(|edge| {
                let ModGridEdge { id, from, to } = edge;
                Ok(ModGridEdge {
                    id: owned(plan, *id)?,
                    from: endpoint(plan, from)?,
                    to: endpoint(plan, to)?,
                })
            })
            .collect::<Result<_, CopyModelError>>()?,
    };
    Ok(ModGridDefinition::try_from(candidate)?)
}
fn rewrite_config(
    plan: &CopyContext,
    bindings: &CopyModelBindings<'_>,
    node: crate::identity::NodeId,
    source: &ModGridConfig,
) -> Result<ModGridConfig, CopyModelError> {
    Ok(match source {
        ModGridConfig::Module { definition, seed } => ModGridConfig::Module {
            definition: Box::new(node_definition(plan, definition, bindings.references())?),
            seed: *seed,
        },
        ModGridConfig::Macro { name, value } => ModGridConfig::Macro {
            name: name.clone(),
            value: *value,
        },
        ModGridConfig::Transport { source } => ModGridConfig::Transport {
            source: match source {
                ModTransportSource::BeatPhase => ModTransportSource::BeatPhase,
                ModTransportSource::BarPhase => ModTransportSource::BarPhase,
                ModTransportSource::Tempo => ModTransportSource::Tempo,
                ModTransportSource::PositionBeats => ModTransportSource::PositionBeats,
            },
        },
        ModGridConfig::MidiCc {
            version,
            cc,
            channel,
        } => ModGridConfig::MidiCc {
            version: *version,
            cc: *cc,
            channel: *channel,
        },
        ModGridConfig::AudioTap { source } => ModGridConfig::AudioTap {
            source: match source {
                ModGridAudioTap::TrackSourceChannel { track, position } => {
                    ModGridAudioTap::TrackSourceChannel {
                        track: bindings.references().required(*track)?,
                        position: *position,
                    }
                }
                ModGridAudioTap::Point(AudioTap { owner, position }) => {
                    ModGridAudioTap::Point(AudioTap {
                        owner: match owner {
                            AudioTapOwner::Channel(id) => {
                                AudioTapOwner::Channel(bindings.references().required(*id)?)
                            }
                            AudioTapOwner::Bus(id) => {
                                AudioTapOwner::Bus(bindings.references().required(*id)?)
                            }
                        },
                        position: *position,
                    })
                }
            },
        },
        ModGridConfig::Target {
            target,
            amount,
            combine,
        } => ModGridConfig::Target {
            target: match target {
                ModGridTarget::Absolute(AbsoluteTarget { owner, parameter }) => {
                    ModGridTarget::Absolute(AbsoluteTarget {
                        owner: target_owner(bindings, owner)?,
                        parameter: parameter.clone(),
                    })
                }
                ModGridTarget::Relative(relative) => ModGridTarget::Relative(match relative {
                    RelativeTarget::ThisTrackPerformanceMix(value) => {
                        RelativeTarget::ThisTrackPerformanceMix(*value)
                    }
                    RelativeTarget::ThisTrackPitch => RelativeTarget::ThisTrackPitch,
                    RelativeTarget::ThisSourceChannelMix(_)
                    | RelativeTarget::ThisSourceInstanceTrim
                    | RelativeTarget::ThisSourcePatchTrim
                    | RelativeTarget::Node { .. }
                    | RelativeTarget::ThisTarget(_) => {
                        return Err(ModGridDataError::RelativeContext { node }.into());
                    }
                }),
            },
            amount: *amount,
            combine: match combine {
                ModCombine::Add => ModCombine::Add,
            },
        },
    })
}
