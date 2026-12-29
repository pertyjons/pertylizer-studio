//! Bounds the storage that automation needs.
use super::*;

fn channel_slot_bound(snapshot: &ProjectSnapshot, channel_id: ChannelId, is_mute: bool) -> usize {
    let data = snapshot.document().data();
    let mut count = 1usize;
    if let Some(inst) = data.instruments.iter().find(|i| i.channel.id == channel_id) {
        for track in &data.tracks {
            if let Track::Instrument(it) = track
                && it.instrument == Some(inst.id)
            {
                count += it
                    .sends
                    .iter()
                    .filter(|s| !s.pre_fader && (!is_mute || s.enabled))
                    .count();
            }
        }
    }
    count
}

fn absolute_slot_bound(snapshot: &ProjectSnapshot, target: &AbsoluteTarget) -> usize {
    match &target.owner {
        TargetOwner::Channel(channel_id) => {
            let is_mute =
                matches!(&target.parameter, ParameterSelector::Native(k) if k.as_str() == "mute");
            channel_slot_bound(snapshot, *channel_id, is_mute)
        }
        owner => 1 + send_chains::copies(snapshot.document().data(), owner),
    }
}

fn clip_lane_slot_bound(
    snapshot: &ProjectSnapshot,
    placement_id: perty_project::identity::PlacementId,
    lane: &ClipLane,
) -> usize {
    match snapshot
        .document()
        .resolve_clip_target(placement_id, lane.id)
    {
        Ok(ClipTargetResolution::Resolved(ResolvedClipTarget::ChannelMix {
            channel,
            parameter,
        })) => channel_slot_bound(snapshot, channel, matches!(parameter, MixParameter::Mute)),
        Ok(ClipTargetResolution::Resolved(ResolvedClipTarget::BoundTarget {
            owner,
            parameter,
        })) => absolute_slot_bound(snapshot, &AbsoluteTarget { owner, parameter }),
        Ok(ClipTargetResolution::Resolved(ResolvedClipTarget::InstanceTrim(id))) => {
            1 + send_chains::copies(snapshot.document().data(), &TargetOwner::Instance(id))
        }
        Ok(ClipTargetResolution::Resolved(ResolvedClipTarget::Node { node, .. })) => {
            1 + send_chains::copies(snapshot.document().data(), &TargetOwner::Node(node))
        }
        _ => 1,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub(in super::super) struct AutomationStorageQuote {
    pub(super) max_lanes: source_storage::SourceStorageEntries,
    pub(super) max_slots: source_storage::SourceStorageEntries,
    pub(super) max_segments: source_storage::SourceStorageEntries,
    pub(super) max_events: source_storage::SourceStorageEntries,
    pub(super) construction: perty_project::authoring::recording::RuntimeBytes,
}

impl AutomationStorageQuote {
    pub(in super::super) const EMPTY: Self = Self {
        max_lanes: source_storage::SourceStorageEntries::new(0),
        max_slots: source_storage::SourceStorageEntries::new(0),
        max_segments: source_storage::SourceStorageEntries::new(0),
        max_events: source_storage::SourceStorageEntries::new(0),
        construction: perty_project::authoring::recording::RuntimeBytes::new(0),
    };
    pub(in super::super) const fn max_lanes(self) -> source_storage::SourceStorageEntries {
        self.max_lanes
    }
    pub(in super::super) const fn max_slots(self) -> source_storage::SourceStorageEntries {
        self.max_slots
    }
    pub(in super::super) const fn max_segments(self) -> source_storage::SourceStorageEntries {
        self.max_segments
    }
    pub(in super::super) const fn max_events(self) -> source_storage::SourceStorageEntries {
        self.max_events
    }
    pub(in super::super) const fn construction_bytes(
        self,
    ) -> perty_project::authoring::recording::RuntimeBytes {
        self.construction
    }
    pub(in super::super) fn for_snapshot(
        snapshot: &ProjectSnapshot,
        requests: &[PlacementSourceRequest],
        limits: &NativeLimits,
    ) -> Result<Self> {
        if !has_automation(snapshot) {
            return Ok(Self::EMPTY);
        }
        let data = snapshot.document().data();
        let stop_tick = requests.iter().map(|r| r.stop()).max();
        let max_events_limit = limits.notes.events.get();
        let limit_entries = source_storage::SourceStorageEntries::new(max_events_limit);
        let over = |name: &'static str| -> Fault {
            source_storage::SourceStorageError::Capacity {
                name,
                limit: limit_entries,
            }
            .into()
        };
        let mut total_lanes = 0usize;
        let mut total_slots = 0usize;
        let mut total_segments = 0usize;
        let mut add_lane = |slots: usize, segments: usize| -> Result<()> {
            total_lanes = total_lanes
                .checked_add(1)
                .ok_or_else(|| over("automation lanes"))?;
            total_slots = total_slots
                .checked_add(slots)
                .ok_or_else(|| over("automation target slots"))?;
            total_segments = total_segments
                .checked_add(segments)
                .ok_or_else(|| over("automation segments"))?;
            if total_lanes > max_events_limit {
                return Err(over("automation lanes"));
            }
            if total_slots > max_events_limit {
                return Err(over("automation target slots"));
            }
            if total_segments > max_events_limit {
                return Err(over("automation segments"));
            }
            Ok(())
        };
        for lane in &data.automation {
            if !lane.points.is_empty() {
                add_lane(
                    absolute_slot_bound(snapshot, &lane.target),
                    lane.points.len(),
                )?;
            }
        }
        for track in &data.tracks {
            match track {
                Track::Instrument(t) => {
                    for lane in &t.automation {
                        if !lane.points.is_empty() {
                            let slots = match &lane.target {
                                TrackLaneTarget::Absolute(abs) => {
                                    absolute_slot_bound(snapshot, abs)
                                }
                                TrackLaneTarget::ThisTarget(_) => 1,
                            };
                            add_lane(slots, lane.points.len())?;
                        }
                    }
                }
                Track::Automation(t) if t.enabled => {
                    for lane in &t.automation {
                        if !lane.points.is_empty() {
                            let slots = match &lane.target {
                                TrackLaneTarget::Absolute(abs) => {
                                    absolute_slot_bound(snapshot, abs)
                                }
                                TrackLaneTarget::ThisTarget(param) => {
                                    t.target.as_ref().map_or(1, |owner| {
                                        absolute_slot_bound(
                                            snapshot,
                                            &AbsoluteTarget {
                                                owner: owner.clone(),
                                                parameter: param.clone(),
                                            },
                                        )
                                    })
                                }
                            };
                            add_lane(slots, lane.points.len())?;
                        }
                    }
                }
                Track::Automation(_) => {}
            }
        }
        let clip_bound = |start: SongTick,
                          clip_len: u64,
                          placed_span: u64,
                          loop_mode: LoopMode,
                          lane_points: usize|
         -> Result<usize> {
            if lane_points == 0 || clip_len == 0 || placed_span == 0 {
                return Ok(0);
            }
            let max_offset =
                effective_clip_span(start, clip_len, placed_span, loop_mode, stop_tick);
            if max_offset == 0 {
                return Ok(0);
            }
            let cycles = match loop_mode {
                LoopMode::Clip => 1_u64,
                LoopMode::Repeat => max_offset.div_ceil(clip_len),
            };
            let cycles = usize::try_from(cycles).map_err(|_| over("automation segments"))?;
            cycles
                .checked_mul(lane_points)
                .ok_or_else(|| over("automation segments"))
        };
        for placement in &data.placements {
            match placement {
                Placement::Pattern(pp) => {
                    let Some(pattern) = data.patterns.iter().find(|p| p.id == pp.pattern) else {
                        continue;
                    };
                    let clip_len = pattern.length.as_u64();
                    let placed_span = pp.length_override.map_or(clip_len, |v| v.as_u64());
                    for lane in &pattern.automation {
                        let segs = clip_bound(
                            pp.start,
                            clip_len,
                            placed_span,
                            pp.loop_mode,
                            lane.points.len(),
                        )?;
                        if segs > 0 {
                            add_lane(clip_lane_slot_bound(snapshot, pp.id, lane), segs)?;
                        }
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
                    let Some(clip) = data.automation_clips.iter().find(|c| c.id == ap.clip) else {
                        continue;
                    };
                    let clip_len = clip.length.as_u64();
                    let placed_span = ap.length_override.map_or(clip_len, |v| v.as_u64());
                    for lane in &clip.lanes {
                        let segs = clip_bound(
                            ap.start,
                            clip_len,
                            placed_span,
                            ap.loop_mode,
                            lane.points.len(),
                        )?;
                        if segs > 0 {
                            add_lane(clip_lane_slot_bound(snapshot, ap.id, lane), segs)?;
                        }
                    }
                }
            }
        }
        if total_segments == 0 {
            return Ok(Self::EMPTY);
        }
        let max_lanes = source_storage::SourceStorageEntries::new(total_lanes);
        let max_slots = source_storage::SourceStorageEntries::new(total_slots);
        let max_segments = source_storage::SourceStorageEntries::new(total_segments);
        let max_events = limit_entries;
        let mut construction =
            source_storage::bytes::<ExpandedLane>(max_lanes, "automation lanes")?;
        for part in [
            source_storage::bytes::<(ParameterSlot, ValueMap)>(
                max_slots,
                "automation target slots",
            )?,
            source_storage::bytes::<AutomationSegment>(max_segments, "automation segments")?,
            source_storage::bytes::<(u64, u64)>(max_segments, "automation segment frames")?,
            source_storage::bytes::<(u64, usize, ParameterSlot, f32)>(
                max_events,
                "automation raw events",
            )?,
            source_storage::bytes::<(u64, usize, ParameterSlot, f32)>(
                max_events,
                "automation deduped events",
            )?,
            source_storage::bytes::<ExactPlanEvent>(max_events, "automation exact events")?,
        ] {
            construction = source_storage::add(construction, part)?;
        }
        Ok(Self {
            max_lanes,
            max_slots,
            max_segments,
            max_events,
            construction,
        })
    }
}
