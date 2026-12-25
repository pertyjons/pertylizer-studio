//! Frozen effect mapper/preparer from 3ece7c2d; import/caller adapters only.
use super::*;
use std::collections::{BTreeMap, BTreeSet};
fn kind_original(
    node: &perty_project::graph::GraphNode,
) -> Result<(IrNodeKind, Vec<&'static str>)> {
    Ok(match &node.definition {
        NodeDefinition::Distortion(fx) => {
            let drive = unit(fx.drive.as_normalized().as_f32())?;
            let tone = unit(fx.tone.as_normalized().as_f32())?;
            let mix = unit(fx.mix.as_normalized().as_f32())?;
            use perty_project::choices::DistortionMode;
            let kind = match fx.mode {
                DistortionMode::SoftClip => IrNodeKind::Distortion { drive, tone, mix },
                DistortionMode::HardClip => IrNodeKind::HardClipDistortion { drive, tone, mix },
                DistortionMode::Tube => IrNodeKind::TubeDistortion { drive, tone, mix },
                DistortionMode::Foldback => IrNodeKind::FoldbackDistortion { drive, tone, mix },
                DistortionMode::VariableClip => IrNodeKind::VariableDistortion { drive, tone, mix },
                DistortionMode::Bitcrush => IrNodeKind::BitcrushDistortion {
                    drive,
                    tone,
                    mix,
                    bit_depth: parameter(
                        node.id,
                        "bit_depth",
                        perty_engine::quantities::BitDepth::new(fx.bit_depth.as_f32()),
                    )?,
                },
            };
            let dormant = if fx.mode == DistortionMode::Bitcrush {
                Vec::new()
            } else {
                vec!["bit_depth"]
            };
            (kind, dormant)
        }
        NodeDefinition::Delay(fx) => {
            if fx.mode != perty_project::choices::DelayMode::Mono {
                return Err(unsupported(node.id, "delay mode"));
            }
            if fx.tempo_sync {
                return Err(unsupported(node.id, "tempo_sync"));
            }
            let _retained_division = fx.sync_division.as_f32();
            (
                IrNodeKind::Delay {
                    sync_division: None,
                    mode: perty_engine::inserts::DelayMode::Mono,
                    time_left: parameter(
                        node.id,
                        "time_left",
                        DelayTime::new(fx.time_left.as_seconds().as_f32()),
                    )?,
                    time_right: parameter(
                        node.id,
                        "time_right",
                        DelayTime::new(fx.time_right.as_seconds().as_f32()),
                    )?,
                    feedback: parameter(
                        node.id,
                        "feedback",
                        DelayFeedback::new(fx.feedback.as_normalized().as_f32()),
                    )?,
                    mix: unit(fx.mix.as_normalized().as_f32())?,
                    tone: unit(fx.high_cut_position.as_normalized().as_f32())?,
                },
                vec!["sync_division"],
            )
        }
        NodeDefinition::Compressor(fx) => {
            let cutoff = fx.sidechain_filter.as_hertz().as_f32();
            let (detector, dormant) = if fx.sidechain_enabled {
                (
                    CompressorDetector::External {
                        cutoff: parameter(
                            node.id,
                            "sidechain_filter",
                            CutoffFrequency::new(cutoff),
                        )?,
                    },
                    Vec::new(),
                )
            } else {
                (CompressorDetector::Internal, vec!["sidechain_filter"])
            };
            let settings = parameter(
                node.id,
                "compressor settings",
                CompressorSettings::new(
                    db(fx.threshold.as_decibels())?,
                    ratio(fx.ratio.as_ratio())?,
                    ms(fx.attack.as_milliseconds())?,
                    ms(fx.release.as_milliseconds())?,
                    db(fx.makeup.as_decibels())?,
                    unit(fx.mix.as_normalized().as_f32())?,
                    detector,
                ),
            )?;
            (IrNodeKind::Compressor { settings }, dormant)
        }
        _ => return Err(unsupported(node.id, "effect node kind")),
    })
}

impl PreparedChain {
    pub(in super::super) fn prepare_original(
        graph: &GraphDefinition,
        order: &[NodeId],
        scope: ExecutionScope,
        ns: CoreNamespace,
    ) -> Result<Self> {
        if !graph.edges.is_empty() || graph.output.is_some() {
            return Err(unsupported(graph.id, "effect graph topology"));
        }
        let nodes: BTreeMap<_, _> = graph.nodes.iter().map(|node| (node.id, node)).collect();
        let unique: BTreeSet<_> = order.iter().copied().collect();
        if unique.len() != order.len() || unique != nodes.keys().copied().collect() {
            return Err(unsupported(graph.id, "effect order"));
        }
        let mut effects = Vec::new();
        let mut dormant = Vec::new();
        for id in order {
            let node = nodes
                .get(id)
                .ok_or_else(|| unsupported(*id, "effect binding"))?;
            let (kind, fields) = kind_original(node)?;
            dormant.extend(
                fields
                    .into_iter()
                    .map(|field| Disposition::DormantEffectField { node: *id, field }),
            );
            effects.push(ReadyEffect {
                source: *id,
                identity: checked(LogicalNodeIdentity::new(ns, id.as_u64()))?,
                kind,
            });
        }
        Ok(Self {
            effects,
            scope,
            dormant,
        })
    }
}
