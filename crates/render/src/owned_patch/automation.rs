//! Lower project, track, and clip automation lanes into sorted exact Core parameter events.
mod lanes;
pub(super) mod preview;
mod segments;
mod targets;
mod values;
use super::*;
use lanes::{Points, lanes};
use perty_engine::{
    ir::{ParameterId, parameters},
    node::ParameterUnit,
    plan::{CompiledPlan, ParameterSlot},
    quantities::ParameterValue,
    schedule::exact::{ExactCompiledPayload, ExactPlanEvent, notes::ExactNoteEventCount},
    tempo::{MusicalTick, TempoMap},
    time::{PlanPosition, QUANTUM_FRAMES},
};
use perty_project::{
    automation::{AutomationCurve, AutomationPoint, SongTick, TargetOwner, TrackLaneTarget},
    document::{ProjectDocument, Track},
    graph::{GraphNode, NodeDefinition},
    identity::{BusId, ChannelId, InstrumentId, NodeId, PatchId, PlacementId, TrackId},
    parameter_reference::ParameterSelector,
    timeline::{
        ClipLane, ClipPoint, ClipTargetResolution, LoopMode, MixParameter, Placement,
        ResolvedClipTarget,
    },
};
use segments::{
    AutomationSegment, ClipWindow, ExpandedLane, expand_absolute_segments, expand_clip_segments,
    first_staggered_sample, staggered_sample_count,
};
use targets::Targets;
pub(super) use values::ValueMap;
use values::{evaluate_curve, node_parameter};

/// Steps of automation curves written in one quantum. More curves than this take
/// turns, so that they stay cheap to play.
const RAMP_EVENTS_PER_QUANTUM: usize = 48;

/// Tells the graph which parameters of modules the lanes write, before it is compiled.
/// It may name more than what plays.
pub(super) fn declare(
    mut builder: perty_engine::ir::GraphIrBuilder,
    snapshot: &ProjectSnapshot,
    authored: &BTreeMap<NodeId, CoreNode>,
    derived: &BTreeMap<DerivedNodeIdentity, CoreNode>,
) -> Result<perty_engine::ir::GraphIrBuilder> {
    let players = driven::Players::new(snapshot, authored, derived);
    for lane in lanes(snapshot)? {
        let Ok(
            ResolvedClipTarget::Node {
                node: id,
                parameter: selector,
            }
            | ResolvedClipTarget::BoundTarget {
                owner: TargetOwner::Node(id),
                parameter: selector,
            },
        ) = lane.target
        else {
            continue;
        };
        let mut nodes = snapshot.document().data().dsp_nodes();
        let Some(node) = nodes.find(|node| node.id == id) else {
            continue;
        };
        let Ok((parameter, _)) = node_parameter(node, &selector) else {
            continue;
        };
        let copies = send_chains::inserts(snapshot, derived, id)?;
        for core in players.of(node, &selector).into_iter().chain(copies) {
            builder = builder.moves(core, parameter);
        }
    }
    Ok(builder)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn collect_events(
    snapshot: &ProjectSnapshot,
    plan: &CompiledPlan,
    authored: &BTreeMap<NodeId, CoreNode>,
    derived: &BTreeMap<DerivedNodeIdentity, CoreNode>,
    tempo_map: &TempoMap,
    stop_tick: Option<SongTick>,
    limit: ExactNoteEventCount,
    reserved_note_events: usize,
    dispositions: &mut Vec<Disposition>,
) -> Result<Vec<ExactPlanEvent>> {
    let targets = Targets {
        snapshot,
        plan,
        authored,
        derived,
    };
    let mut expanded: Vec<ExpandedLane> = Vec::new();
    let mut all_segments: Vec<AutomationSegment> = Vec::new();
    for lane in lanes(snapshot)? {
        let seg_start = all_segments.len();
        let seg_len = match lane.points {
            Points::Song(points) => expand_absolute_segments(points, &mut all_segments, limit)?,
            Points::Clip(points, window) => {
                expand_clip_segments(points, window, stop_tick, &mut all_segments, limit)?
            }
        };
        if seg_len == 0 {
            continue;
        }
        match lane.target.and_then(|target| targets.resolve(target)) {
            Ok(slots) => expanded.push(ExpandedLane {
                slots,
                seg_start,
                seg_len,
                phase_bucket: 0,
            }),
            // A lane that points at something that does not play is left out.
            Err(fault) => {
                all_segments.truncate(seg_start);
                let item = Disposition::left_out(snapshot, "an automation lane", &fault);
                note(dispositions, item);
            }
        }
    }

    if expanded.is_empty() {
        return Ok(Vec::new());
    }

    let stop_pos = match stop_tick {
        Some(tick) => Some(tempo_map.position_of(MusicalTick::new(tick.as_u64()))?),
        None => None,
    };

    // Pre-project segment endpoints once into a single flat buffer so we can compute
    // exact ramp strides within both compiled_event_share and the event limit.
    let mut seg_frames: Vec<(u64, u64)> = Vec::new();
    let mut breakpoint_events = 0usize;
    let mut total_ramp_slot_frames = 0u128;
    for lane in &expanded {
        let slot_count = lane.slots.len();
        let segs = &all_segments[lane.seg_start..lane.seg_start + lane.seg_len];
        for seg in segs {
            let p0 = tempo_map
                .position_of(MusicalTick::new(seg.orig_start_tick.as_u64()))?
                .as_u64();
            let p1 = tempo_map
                .position_of(MusicalTick::new(seg.emit_end_tick.as_u64()))?
                .as_u64();
            seg_frames.push((p0, p1));
            if stop_pos.is_none_or(|stop| p0 < stop.as_u64()) {
                breakpoint_events = breakpoint_events
                    .checked_add(slot_count)
                    .ok_or(Fault::AutomationEvents { limit })?;
            }
            if seg.emit_end && stop_pos.is_none_or(|stop| p1 < stop.as_u64()) {
                breakpoint_events = breakpoint_events
                    .checked_add(slot_count)
                    .ok_or(Fault::AutomationEvents { limit })?;
            }
            if !matches!(seg.curve, AutomationCurve::Step) && p1 > p0 {
                let end = stop_pos.map_or(p1, |stop| p1.min(stop.as_u64()));
                if end > p0 {
                    total_ramp_slot_frames = total_ramp_slot_frames
                        .saturating_add(u128::from(end - p0).saturating_mul(slot_count as u128));
                }
            }
        }
    }

    let max_events = limit.get();
    if breakpoint_events > max_events {
        return Err(Fault::AutomationEvents { limit });
    }

    // Respect compiled_event_share and the event limit (minus reserved note events)
    // by packing whole lanes (keeping channel fader + post-fader sends synchronized) into
    // quantum phase buckets and choosing a stride that preserves ramp interpolation.
    let share = usize::try_from(plan.compiled_event_share().get()).unwrap_or(1);
    let budget_per_quantum = (share / 2).clamp(1, RAMP_EVENTS_PER_QUANTUM);
    let mut cur_bucket = 0u64;
    let mut cur_load = 0usize;
    for lane in &mut expanded {
        if cur_load > 0 && cur_load.saturating_add(lane.slots.len()) > budget_per_quantum {
            cur_bucket = cur_bucket.saturating_add(1);
            cur_load = 0;
        }
        lane.phase_bucket = cur_bucket;
        cur_load = cur_load.saturating_add(lane.slots.len());
    }
    let min_buckets = cur_bucket.saturating_add(1);
    let mut stride_quanta = min_buckets;
    let min_step_at_buckets = min_buckets
        .checked_mul(u64::from(QUANTUM_FRAMES))
        .ok_or(Fault::Overflow("automation step frames"))?;
    let mut ramped_slots_needing_interior = 0usize;
    for lane in &expanded {
        let phase_frames = lane
            .phase_bucket
            .checked_mul(u64::from(QUANTUM_FRAMES))
            .ok_or(Fault::Overflow("automation phase frames"))?;
        let segs = &all_segments[lane.seg_start..lane.seg_start + lane.seg_len];
        let frames = &seg_frames[lane.seg_start..lane.seg_start + lane.seg_len];
        for (seg, &(p0, emit_p1)) in segs.iter().zip(frames.iter()) {
            let orig_span = seg
                .orig_end_tick
                .as_u64()
                .saturating_sub(seg.orig_start_tick.as_u64());
            let end = stop_pos.map_or(emit_p1, |stop| emit_p1.min(stop.as_u64()));
            if !matches!(seg.curve, AutomationCurve::Step)
                && end > p0
                && orig_span > 0
                && staggered_sample_count(p0, end, min_step_at_buckets, phase_frames) > 0
            {
                ramped_slots_needing_interior =
                    ramped_slots_needing_interior.saturating_add(lane.slots.len());
            }
        }
    }

    let available_events = max_events.saturating_sub(reserved_note_events);
    let ramp_budget = available_events.saturating_sub(breakpoint_events);
    if ramped_slots_needing_interior > 0 {
        if ramp_budget < ramped_slots_needing_interior {
            return Err(Fault::AutomationEvents { limit });
        }
        if total_ramp_slot_frames > 0 {
            let min_step_frames = total_ramp_slot_frames.div_ceil(ramp_budget as u128).max(1);
            let min_quanta = min_step_frames.div_ceil(u128::from(QUANTUM_FRAMES));
            let min_quanta = u64::try_from(min_quanta).unwrap_or(u64::MAX);
            if min_quanta > stride_quanta {
                stride_quanta = min_quanta;
            }
        }
        // Guarantee the exact staggered lane sample count fits within ramp_budget without
        // silently collapsing authored ramps to zero interior samples.
        let final_samples: u128;
        loop {
            let Some(candidate_step) = stride_quanta.checked_mul(u64::from(QUANTUM_FRAMES)) else {
                return Err(Fault::AutomationEvents { limit });
            };
            let mut exact_samples: u128 = 0;
            for lane in &expanded {
                let phase_frames = lane
                    .phase_bucket
                    .checked_mul(u64::from(QUANTUM_FRAMES))
                    .ok_or(Fault::Overflow("automation phase frames"))?;
                let segs = &all_segments[lane.seg_start..lane.seg_start + lane.seg_len];
                let frames = &seg_frames[lane.seg_start..lane.seg_start + lane.seg_len];
                for (seg, &(p0, emit_p1)) in segs.iter().zip(frames.iter()) {
                    let orig_span = seg
                        .orig_end_tick
                        .as_u64()
                        .saturating_sub(seg.orig_start_tick.as_u64());
                    let end = stop_pos.map_or(emit_p1, |stop| emit_p1.min(stop.as_u64()));
                    if !matches!(seg.curve, AutomationCurve::Step) && end > p0 && orig_span > 0 {
                        let samples = staggered_sample_count(p0, end, candidate_step, phase_frames);
                        exact_samples = exact_samples.saturating_add(
                            u128::from(samples).saturating_mul(lane.slots.len() as u128),
                        );
                    }
                }
            }
            if exact_samples <= ramp_budget as u128 {
                final_samples = exact_samples;
                break;
            }
            let Some(doubled) = stride_quanta.checked_mul(2) else {
                return Err(Fault::AutomationEvents { limit });
            };
            stride_quanta = doubled;
        }
        if final_samples == 0 {
            return Err(Fault::AutomationEvents { limit });
        }
    }
    let step_frames = if ramped_slots_needing_interior == 0 {
        u64::MAX
    } else {
        stride_quanta
            .checked_mul(u64::from(QUANTUM_FRAMES))
            .ok_or(Fault::Overflow("automation step frames"))?
    };

    let ticks_per_beat = f64::from(perty_engine::tempo::TICKS_PER_QUARTER);

    // Collect (position, lane_order, slot, physical_value) within the event limit.
    let mut raw: Vec<(u64, usize, ParameterSlot, f32)> = Vec::new();
    for (lane_ord, lane) in expanded.iter().enumerate() {
        let segs = &all_segments[lane.seg_start..lane.seg_start + lane.seg_len];
        let frames = &seg_frames[lane.seg_start..lane.seg_start + lane.seg_len];
        let phase_frames = lane
            .phase_bucket
            .checked_mul(u64::from(QUANTUM_FRAMES))
            .ok_or(Fault::Overflow("automation phase frames"))?;
        let emit_all =
            |raw: &mut Vec<(u64, usize, ParameterSlot, f32)>, pos: u64, unit_val: f32| {
                if let Some(stop) = stop_pos
                    && pos >= stop.as_u64()
                {
                    return;
                }
                for &(slot, map) in &lane.slots {
                    raw.push((pos, lane_ord, slot, map.map(unit_val)));
                }
            };
        for (seg, &(p0, emit_p1)) in segs.iter().zip(frames.iter()) {
            emit_all(&mut raw, p0, seg.start_val);
            let orig_span = seg
                .orig_end_tick
                .as_u64()
                .saturating_sub(seg.orig_start_tick.as_u64());
            let end = stop_pos.map_or(emit_p1, |stop| emit_p1.min(stop.as_u64()));
            if !matches!(seg.curve, AutomationCurve::Step)
                && end > p0
                && orig_span > 0
                && step_frames < u64::MAX
            {
                let orig_start = seg.orig_start_tick.as_u64() as f64;
                let orig_span_f64 = orig_span as f64;
                let mut next_pos = first_staggered_sample(p0, step_frames, phase_frames);
                while let Some(pos) = next_pos {
                    if pos >= end {
                        break;
                    }
                    // Evaluate musical progress in tick space via TempoMap so ramps stay true
                    // across tempo steps/ramps and preserve original nonlinear curve shapes
                    // even when clipped, emitting every fan-out slot together at `pos`.
                    let sample_tick = tempo_map.beats_at(PlanPosition::new(pos)) * ticks_per_beat;
                    let frac = ((sample_tick - orig_start) / orig_span_f64).clamp(0.0, 1.0);
                    let val = evaluate_curve(seg.start_val, seg.end_val, frac, seg.curve);
                    emit_all(&mut raw, pos, val);
                    next_pos = pos.checked_add(step_frames);
                }
            }
            if seg.emit_end && orig_span > 0 {
                let emit_span = seg
                    .emit_end_tick
                    .as_u64()
                    .saturating_sub(seg.orig_start_tick.as_u64());
                let end_frac = (emit_span as f64 / orig_span as f64).clamp(0.0, 1.0);
                let end_val = evaluate_curve(seg.start_val, seg.end_val, end_frac, seg.curve);
                emit_all(&mut raw, emit_p1, end_val);
            }
        }
    }

    // Sort by (position, slot index, lane_ord) to deduplicate same-(position, slot) keeping the last writer.
    raw.sort_by_key(|&(pos, lane_ord, slot, _)| (pos, slot.index(), lane_ord));
    let mut deduped: Vec<(u64, usize, ParameterSlot, f32)> = Vec::new();
    for entry in raw {
        if let Some(last) = deduped.last_mut()
            && last.0 == entry.0
            && last.2 == entry.2
        {
            *last = entry;
        } else {
            deduped.push(entry);
        }
    }
    // Re-sort strictly by (position, lane_ord, slot) for deterministic emission order.
    deduped.sort_by_key(|&(pos, lane_ord, slot, _)| (pos, lane_ord, slot.index()));

    let mut events = Vec::new();
    for (pos, _, slot, value) in deduped {
        let param_val = ParameterValue::new(value)?;
        events.push(ExactPlanEvent::new(
            PlanPosition::new(pos),
            ExactCompiledPayload::SetParameter {
                slot,
                value: param_val,
            },
        ));
    }
    Ok(events)
}
