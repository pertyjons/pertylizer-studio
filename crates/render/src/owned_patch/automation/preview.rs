//! Pattern-local curves on the isolated instrument path of a live loop.
use super::*;
use perty_project::{identity::PatternId, timeline::RelativeTarget};

fn lanes(snapshot: &ProjectSnapshot, id: PatternId) -> &[ClipLane] {
    snapshot
        .document()
        .data()
        .patterns
        .iter()
        .find(|p| p.id == id)
        .map_or(&[], |p| &p.automation)
}
pub(in crate::owned_patch) fn needs_mix(snapshot: &ProjectSnapshot, id: PatternId) -> bool {
    lanes(snapshot, id)
        .iter()
        .any(|lane| matches!(lane.target, RelativeTarget::ThisTrackPerformanceMix(_)))
}

fn module(
    snapshot: &ProjectSnapshot,
    id: PatternId,
    instrument: InstrumentId,
    target: &RelativeTarget,
) -> Option<NodeId> {
    let RelativeTarget::Node { slot, .. } = target else {
        return None;
    };
    let data = snapshot.document().data();
    let mut nodes = data.placements.iter().filter_map(|placement| {
        let Placement::Pattern(p) = placement else {
            return None;
        };
        if p.pattern != id || !route::tracks_of(&data.tracks, instrument).any(|t| t.id == p.track) {
            return None;
        }
        Some(
            p.node_bindings
                .iter()
                .find(|b| b.slot == *slot)
                .and_then(|b| b.node),
        )
    });
    let node = nodes.next()??;
    nodes.all(|other| other == Some(node)).then_some(node)
}

pub(in crate::owned_patch) fn declare(
    mut builder: perty_engine::ir::GraphIrBuilder,
    snapshot: &ProjectSnapshot,
    id: PatternId,
    instance: &InstrumentInstance,
    authored: &BTreeMap<NodeId, CoreNode>,
    derived: &BTreeMap<DerivedNodeIdentity, CoreNode>,
) -> perty_engine::ir::GraphIrBuilder {
    let players = driven::Players::new(snapshot, authored, derived);
    for lane in lanes(snapshot, id) {
        if let RelativeTarget::Node { parameter, .. } = &lane.target
            && let Some(node) = module(snapshot, id, instance.id, &lane.target)
            && let Some(node) = snapshot
                .document()
                .data()
                .dsp_nodes()
                .find(|n| n.id == node)
            && let Ok((param, _)) = node_parameter(node, parameter)
            && let Some(core) = players.of(node, parameter)
        {
            builder = builder.moves(core, param);
        }
    }
    builder
}

fn resolve(
    targets: &Targets<'_>,
    id: PatternId,
    instance: &InstrumentInstance,
    target: &RelativeTarget,
) -> Result<Vec<(ParameterSlot, ValueMap)>> {
    targets.resolve(match target {
        RelativeTarget::ThisTrackPerformanceMix(p) => return targets.loop_mix(instance.id, *p),
        RelativeTarget::ThisSourceChannelMix(p) => ResolvedClipTarget::ChannelMix {
            channel: instance.channel.id,
            parameter: *p,
        },
        RelativeTarget::ThisSourceInstanceTrim => ResolvedClipTarget::InstanceTrim(instance.id),
        RelativeTarget::ThisSourcePatchTrim => ResolvedClipTarget::PatchTrim(instance.patch.id),
        RelativeTarget::Node { parameter, .. } => ResolvedClipTarget::Node {
            node: module(targets.snapshot, id, instance.id, target)
                .ok_or_else(|| unsupported(id, "missing or conflicting loop module bindings"))?,
            parameter: parameter.clone(),
        },
        _ => return Err(unsupported(id, "loop automation target")),
    })
}

struct Point {
    frame: u64,
    value: f32,
    curve: AutomationCurve,
}
fn points(lane: &ClipLane, tempo: &TempoMap) -> Result<Vec<Point>> {
    lane.points
        .iter()
        .map(|p| {
            Ok(Point {
                frame: tempo.position_of(MusicalTick::new(p.at.as_u64()))?.as_u64(),
                value: p.value.as_normalized().as_f32(),
                curve: p.curve,
            })
        })
        .collect::<Result<Vec<_>>>()
}

pub(in crate::owned_patch) enum Change {
    Unchanged,
    Points,
    Destinations,
}

pub(in crate::owned_patch) fn change(
    before: &ProjectSnapshot,
    after: &ProjectSnapshot,
    id: PatternId,
    instrument: InstrumentId,
) -> Change {
    let old = lanes(before, id);
    let new = lanes(after, id);
    if old.len() != new.len()
        || old.iter().zip(new).any(|(a, b)| {
            a.target != b.target
                || a.points.is_empty() != b.points.is_empty()
                || module(before, id, instrument, &a.target)
                    != module(after, id, instrument, &b.target)
        })
    {
        Change::Destinations
    } else if old.iter().zip(new).any(|(a, b)| a.points != b.points) {
        Change::Points
    } else {
        Change::Unchanged
    }
}

struct Lane {
    index: usize,
    points: Vec<Point>,
    map: ValueMap,
}
impl Lane {
    fn sample(&self, frame: u64) -> Option<(u64, f32)> {
        let i = self.points.partition_point(|p| p.frame <= frame);
        let point = self.points.get(i.checked_sub(1)?)?;
        let value = if let Some(next) = self.points.get(i) {
            let t = (frame - point.frame) as f64 / (next.frame - point.frame) as f64;
            evaluate_curve(point.value, next.value, t, point.curve)
        } else {
            point.value
        };
        Some((point.frame, value))
    }
}

struct Output {
    slot: ParameterSlot,
    held: bool,
    sources: Vec<Lane>,
}

pub(in crate::owned_patch) struct Preview {
    outputs: Vec<Output>,
    writes: Vec<(ParameterSlot, ParameterValue)>,
}

impl Preview {
    pub(in crate::owned_patch) fn prepare<T>(
        snapshot: &ProjectSnapshot,
        id: PatternId,
        instance: &InstrumentInstance,
        graph: &GraphProduct<T>,
        tempo: &TempoMap,
        warning: &mut Option<String>,
    ) -> Result<Self> {
        let targets = Targets {
            snapshot,
            plan: &graph.plan,
            authored: &graph.authored,
            derived: &graph.derived,
        };
        let mut prepared: Vec<Output> = Vec::new();
        for (index, lane) in lanes(snapshot, id).iter().enumerate() {
            if lane.points.is_empty() {
                continue;
            }
            let outputs = match resolve(&targets, id, instance, &lane.target) {
                Ok(outputs) => outputs,
                Err(error) => {
                    let message = warning.get_or_insert_with(String::new);
                    if !message.is_empty() {
                        message.push(' ');
                    }
                    message.push_str(&format!("Loop skips lane {}: {error}.", lane.id.as_u64()));
                    continue;
                }
            };
            for (slot, map) in outputs {
                let lane = Lane {
                    index,
                    map,
                    points: points(lane, tempo)?,
                };
                if let Some(output) = prepared.iter_mut().find(|o| o.slot == slot) {
                    output.sources.push(lane);
                } else {
                    prepared.push(Output {
                        slot,
                        held: false,
                        sources: vec![lane],
                    });
                }
            }
        }
        if prepared.len() > graph.plan.compiled_event_share().get() as usize {
            return Err(unsupported(id, "loop automation event capacity"));
        }
        Ok(Self {
            writes: Vec::with_capacity(prepared.len()),
            outputs: prepared,
        })
    }

    // Keep a sounding voice and its envelopes for point edits. Only a change
    // of destinations needs new slots or a different graph.
    pub(in crate::owned_patch) fn edited(
        &self,
        after: &ProjectSnapshot,
        id: PatternId,
        tempo: &TempoMap,
    ) -> Result<Self> {
        let new = lanes(after, id);
        let mut outputs = Vec::with_capacity(self.outputs.len());
        for output in &self.outputs {
            let sources = output
                .sources
                .iter()
                .map(|lane| {
                    let source = new
                        .get(lane.index)
                        .ok_or_else(|| unsupported(id, "loop lane"))?;
                    Ok(Lane {
                        index: lane.index,
                        map: lane.map,
                        points: points(source, tempo)?,
                    })
                })
                .collect::<Result<_>>()?;
            outputs.push(Output {
                slot: output.slot,
                held: false,
                sources,
            });
        }
        Ok(Self {
            writes: Vec::with_capacity(outputs.len()),
            outputs,
        })
    }

    pub(in crate::owned_patch) fn release(&mut self) {
        for output in &mut self.outputs {
            output.held = false;
        }
    }

    pub(in crate::owned_patch) fn is_empty(&self) -> bool {
        self.outputs.is_empty()
    }

    pub(in crate::owned_patch) fn hold(&mut self, slots: &[ParameterSlot], held: bool) {
        for output in &mut self.outputs {
            if slots.contains(&output.slot) {
                output.held = held;
            }
        }
    }

    pub(in crate::owned_patch) fn writes(
        &mut self,
        plan: &CompiledPlan,
        frame: u64,
        end: u64,
        repeated: bool,
    ) -> Result<&[(ParameterSlot, ParameterValue)]> {
        self.writes.clear();
        for output in &self.outputs {
            if output.held {
                continue;
            }
            // Two slots in the pattern may bind to the same module. The latest
            // point wins, with lane order breaking ties.
            let at = |time| {
                output
                    .sources
                    .iter()
                    .filter_map(|lane| {
                        let (start, value) = lane.sample(time)?;
                        Some((start, lane.map.map(value)))
                    })
                    .max_by_key(|&(start, _)| start)
            };
            let value = match at(frame).or_else(|| if repeated { at(end) } else { None }) {
                Some((_, value)) => ParameterValue::new(value)?,
                // Seeking back before the first point must undo a later override.
                None => {
                    plan.parameter_targets()
                        .get(output.slot.index())
                        .ok_or(Fault::Overflow("loop parameter slot"))?
                        .base
                }
            };
            self.writes.push((output.slot, value));
        }
        Ok(&self.writes)
    }
}
