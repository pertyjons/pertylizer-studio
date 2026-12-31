//! Lower project, track, and clip automation lanes into sorted exact Core parameter events.
mod segments;
mod targets;
mod values;
use super::*;
use perty_engine::{
    ir::parameters,
    plan::{CompiledPlan, ParameterSlot},
    quantities::ParameterValue,
    schedule::exact::{ExactCompiledPayload, ExactPlanEvent, notes::ExactNoteEventCount},
    tempo::{MusicalTick, TempoMap},
    time::{PlanPosition, QUANTUM_FRAMES},
};
use perty_project::{
    automation::{
        AbsoluteTarget, AutomationCurve, AutomationPoint, SongTick, TargetOwner, TrackLaneTarget,
    },
    document::Track,
    graph::{GraphNode, NodeDefinition},
    identity::{BusId, ChannelId, InstrumentId, NodeId, PatchId, TrackId},
    parameter_reference::ParameterSelector,
    timeline::{
        ClipLane, ClipTargetResolution, LoopMode, MixParameter, Placement, ResolvedClipTarget,
    },
};
use segments::{
    AutomationSegment, ClipWindow, ExpandedLane, expand_absolute_segments, expand_clip_segments,
    first_staggered_sample, staggered_sample_count,
};
use targets::{resolve_absolute_target, resolve_clip_lane};
pub(super) use values::ValueMap;
use values::{evaluate_curve, find_authored_node, node_parameter};

/// Steps of automation curves written in one quantum. More curves than this take
/// turns, so that they stay cheap to play.
const RAMP_EVENTS_PER_QUANTUM: usize = 48;

pub(super) fn has_automation(snapshot: &ProjectSnapshot) -> bool {
    let data = snapshot.document().data();
    !data.automation.is_empty()
        || data.tracks.iter().any(|t| match t {
            Track::Instrument(t) => !t.automation.is_empty(),
            Track::Automation(t) => t.enabled && !t.automation.is_empty(),
        })
        || data.placements.iter().any(|p| match p {
            Placement::Automation(_) => true,
            Placement::Pattern(pp) => data
                .patterns
                .iter()
                .find(|pat| pat.id == pp.pattern)
                .is_some_and(|pat| !pat.automation.is_empty()),
        })
}

/// Tells the graph which parameters of modules the lanes write, before it is compiled.
/// It may name more than what plays.
pub(super) fn declare(
    mut builder: perty_engine::ir::GraphIrBuilder,
    snapshot: &ProjectSnapshot,
    authored: &BTreeMap<NodeId, CoreNode>,
    derived: &BTreeMap<DerivedNodeIdentity, CoreNode>,
) -> Result<perty_engine::ir::GraphIrBuilder> {
    let document = snapshot.document();
    let data = document.data();
    let mut named: Vec<(TargetOwner, ParameterSelector)> = Vec::new();
    let project = data.automation.iter().map(|lane| &lane.target);
    named.extend(project.map(|target| (target.owner.clone(), target.parameter.clone())));
    for track in &data.tracks {
        let (lanes, owner) = match track {
            Track::Instrument(track) => (&track.automation, None),
            Track::Automation(track) => (&track.automation, track.target.as_ref()),
        };
        for lane in lanes {
            match (&lane.target, owner) {
                (TrackLaneTarget::Absolute(target), _) => {
                    named.push((target.owner.clone(), target.parameter.clone()));
                }
                (TrackLaneTarget::ThisTarget(parameter), Some(owner)) => {
                    named.push((owner.clone(), parameter.clone()));
                }
                (TrackLaneTarget::ThisTarget(_), None) => {}
            }
        }
    }
    for placement in &data.placements {
        let lanes = match placement {
            Placement::Pattern(placed) => data
                .patterns
                .iter()
                .find(|pattern| pattern.id == placed.pattern)
                .map(|pattern| &pattern.automation),
            Placement::Automation(placed) => data
                .automation_clips
                .iter()
                .find(|clip| clip.id == placed.clip)
                .map(|clip| &clip.lanes),
        };
        for lane in lanes.into_iter().flatten() {
            // `collect_events` reports a lane that points at nothing.
            let Ok(ClipTargetResolution::Resolved(target)) =
                document.resolve_clip_target(placement.id(), lane.id)
            else {
                continue;
            };
            match target {
                ResolvedClipTarget::Node { node, parameter } => {
                    named.push((TargetOwner::Node(node), parameter));
                }
                ResolvedClipTarget::BoundTarget { owner, parameter } => {
                    named.push((owner, parameter));
                }
                _ => {}
            }
        }
    }
    for (owner, selector) in named {
        let TargetOwner::Node(id) = owner else {
            continue;
        };
        let Some(node) = find_authored_node(snapshot, id) else {
            continue;
        };
        let Ok((parameter, _)) = node_parameter(node, &selector) else {
            continue;
        };
        let copies = send_chains::inserts(snapshot, derived, id)?;
        for core in authored.get(&id).copied().into_iter().chain(copies) {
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
    if !has_automation(snapshot) {
        return Ok(Vec::new());
    }
    let data = snapshot.document().data();
    let mut lanes: Vec<ExpandedLane> = Vec::new();
    let mut all_slots: Vec<(ParameterSlot, ValueMap)> = Vec::new();
    let mut all_segments: Vec<AutomationSegment> = Vec::new();
    // A lane that points at something that does not play is left out.
    let mut playable = |slots: &mut Vec<_>, start: usize, resolved: Result<usize>| match resolved {
        Ok(count) => Some(count),
        Err(fault) => {
            slots.truncate(start);
            let item = Disposition::left_out(snapshot, "an automation lane", &fault);
            note(dispositions, item);
            None
        }
    };

    // 1. Project-level automation lanes.
    for lane in &data.automation {
        if lane.points.is_empty() {
            continue;
        }
        let slot_start = all_slots.len();
        let resolved = resolve_absolute_target(
            snapshot,
            plan,
            authored,
            derived,
            &lane.target,
            &mut all_slots,
        );
        let Some(slot_len) = playable(&mut all_slots, slot_start, resolved) else {
            continue;
        };
        let seg_start = all_segments.len();
        let seg_len = expand_absolute_segments(&lane.points, &mut all_segments, limit)?;
        lanes.push(ExpandedLane {
            slot_start,
            slot_len,
            seg_start,
            seg_len,
            phase_bucket: 0,
        });
    }

    // 2. Track-level automation lanes (instrument tracks & enabled automation tracks).
    for track in &data.tracks {
        match track {
            Track::Instrument(t) => {
                for lane in &t.automation {
                    if lane.points.is_empty() {
                        continue;
                    }
                    let target = match &lane.target {
                        TrackLaneTarget::Absolute(abs) => abs.clone(),
                        TrackLaneTarget::ThisTarget(param) => AbsoluteTarget {
                            owner: TargetOwner::Track(t.id),
                            parameter: param.clone(),
                        },
                    };
                    let slot_start = all_slots.len();
                    let resolved = resolve_absolute_target(
                        snapshot,
                        plan,
                        authored,
                        derived,
                        &target,
                        &mut all_slots,
                    );
                    let Some(slot_len) = playable(&mut all_slots, slot_start, resolved) else {
                        continue;
                    };
                    let seg_start = all_segments.len();
                    let seg_len = expand_absolute_segments(&lane.points, &mut all_segments, limit)?;
                    lanes.push(ExpandedLane {
                        slot_start,
                        slot_len,
                        seg_start,
                        seg_len,
                        phase_bucket: 0,
                    });
                }
            }
            Track::Automation(t) => {
                if !t.enabled {
                    continue;
                }
                for lane in &t.automation {
                    if lane.points.is_empty() {
                        continue;
                    }
                    let target = match &lane.target {
                        TrackLaneTarget::Absolute(abs) => abs.clone(),
                        TrackLaneTarget::ThisTarget(param) => {
                            let Some(owner) = t.target.clone() else {
                                let fault = unsupported(t.id, "unbound automation track target");
                                let slots = all_slots.len();
                                let _none = playable(&mut all_slots, slots, Err(fault));
                                continue;
                            };
                            AbsoluteTarget {
                                owner,
                                parameter: param.clone(),
                            }
                        }
                    };
                    let slot_start = all_slots.len();
                    let resolved = resolve_absolute_target(
                        snapshot,
                        plan,
                        authored,
                        derived,
                        &target,
                        &mut all_slots,
                    );
                    let Some(slot_len) = playable(&mut all_slots, slot_start, resolved) else {
                        continue;
                    };
                    let seg_start = all_segments.len();
                    let seg_len = expand_absolute_segments(&lane.points, &mut all_segments, limit)?;
                    lanes.push(ExpandedLane {
                        slot_start,
                        slot_len,
                        seg_start,
                        seg_len,
                        phase_bucket: 0,
                    });
                }
            }
        }
    }

    // 3. Pattern & Automation clip placements.
    for placement in &data.placements {
        match placement {
            Placement::Pattern(pp) => {
                let pattern = data
                    .patterns
                    .iter()
                    .find(|p| p.id == pp.pattern)
                    .ok_or_else(|| unsupported(pp.id, "pattern"))?;
                if pattern.automation.is_empty() {
                    continue;
                }
                let clip_len = pattern.length.as_u64();
                let placed_span = pp.length_override.map_or(clip_len, |v| v.as_u64());
                for lane in &pattern.automation {
                    if lane.points.is_empty() {
                        continue;
                    }
                    let seg_start = all_segments.len();
                    let seg_len = expand_clip_segments(
                        lane,
                        ClipWindow {
                            start: pp.start,
                            clip_len,
                            placed_span,
                            loop_mode: pp.loop_mode,
                            stop_tick,
                        },
                        &mut all_segments,
                        limit,
                    )?;
                    if seg_len == 0 {
                        continue;
                    }
                    let slot_start = all_slots.len();
                    let resolved = resolve_clip_lane(
                        snapshot,
                        plan,
                        authored,
                        derived,
                        pp.id,
                        lane,
                        &mut all_slots,
                    );
                    let Some(slot_len) = playable(&mut all_slots, slot_start, resolved) else {
                        all_segments.truncate(seg_start);
                        continue;
                    };
                    lanes.push(ExpandedLane {
                        slot_start,
                        slot_len,
                        seg_start,
                        seg_len,
                        phase_bucket: 0,
                    });
                }
            }
            Placement::Automation(ap) => {
                let enabled = data.tracks.iter().find_map(|t| match t {
                    Track::Automation(at) if at.id == ap.track => Some(at.enabled),
                    Track::Instrument(it) if it.id == ap.track => Some(true),
                    _ => None,
                });
                if !enabled.unwrap_or(false) {
                    continue;
                }
                let clip = data
                    .automation_clips
                    .iter()
                    .find(|c| c.id == ap.clip)
                    .ok_or_else(|| unsupported(ap.id, "automation clip"))?;
                let clip_len = clip.length.as_u64();
                let placed_span = ap.length_override.map_or(clip_len, |v| v.as_u64());
                for lane in &clip.lanes {
                    if lane.points.is_empty() {
                        continue;
                    }
                    let seg_start = all_segments.len();
                    let seg_len = expand_clip_segments(
                        lane,
                        ClipWindow {
                            start: ap.start,
                            clip_len,
                            placed_span,
                            loop_mode: ap.loop_mode,
                            stop_tick,
                        },
                        &mut all_segments,
                        limit,
                    )?;
                    if seg_len == 0 {
                        continue;
                    }
                    let slot_start = all_slots.len();
                    let resolved = resolve_clip_lane(
                        snapshot,
                        plan,
                        authored,
                        derived,
                        ap.id,
                        lane,
                        &mut all_slots,
                    );
                    let Some(slot_len) = playable(&mut all_slots, slot_start, resolved) else {
                        all_segments.truncate(seg_start);
                        continue;
                    };
                    lanes.push(ExpandedLane {
                        slot_start,
                        slot_len,
                        seg_start,
                        seg_len,
                        phase_bucket: 0,
                    });
                }
            }
        }
    }

    if lanes.is_empty() {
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
    for lane in &lanes {
        let slot_count = lane.slot_len;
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
    for lane in &mut lanes {
        if cur_load > 0 && cur_load.saturating_add(lane.slot_len) > budget_per_quantum {
            cur_bucket = cur_bucket.saturating_add(1);
            cur_load = 0;
        }
        lane.phase_bucket = cur_bucket;
        cur_load = cur_load.saturating_add(lane.slot_len);
    }
    let min_buckets = cur_bucket.saturating_add(1);
    let mut stride_quanta = min_buckets;
    let min_step_at_buckets = min_buckets
        .checked_mul(u64::from(QUANTUM_FRAMES))
        .ok_or(Fault::Overflow("automation step frames"))?;
    let mut ramped_slots_needing_interior = 0usize;
    for lane in &lanes {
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
                    ramped_slots_needing_interior.saturating_add(lane.slot_len);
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
            for lane in &lanes {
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
                            u128::from(samples).saturating_mul(lane.slot_len as u128),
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
    for (lane_ord, lane) in lanes.iter().enumerate() {
        let lane_slots = &all_slots[lane.slot_start..lane.slot_start + lane.slot_len];
        let segs = &all_segments[lane.seg_start..lane.seg_start + lane.seg_len];
        let frames = &seg_frames[lane.seg_start..lane.seg_start + lane.seg_len];
        let phase_frames = lane
            .phase_bucket
            .checked_mul(u64::from(QUANTUM_FRAMES))
            .ok_or(Fault::Overflow("automation phase frames"))?;
        let emit_all = |raw: &mut Vec<(u64, usize, ParameterSlot, f32)>,
                        pos: u64,
                        unit_val: f32|
         -> Result<()> {
            if let Some(stop) = stop_pos
                && pos >= stop.as_u64()
            {
                return Ok(());
            }
            for &(slot, map) in lane_slots {
                raw.push((pos, lane_ord, slot, map.map(unit_val)));
            }
            Ok(())
        };
        for (seg, &(p0, emit_p1)) in segs.iter().zip(frames.iter()) {
            emit_all(&mut raw, p0, seg.start_val)?;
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
                    emit_all(&mut raw, pos, val)?;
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
                emit_all(&mut raw, emit_p1, end_val)?;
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
