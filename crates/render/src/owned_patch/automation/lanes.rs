//! Walks the automation lanes that play, in the order in which the last one wins.
use super::*;

/// Where the points of a lane lie.
pub(super) enum Points<'a> {
    Song(&'a [AutomationPoint]),
    /// In a clip, which a placement shows a part of.
    Clip(&'a [ClipPoint], ClipWindow),
}

pub(super) struct Lane<'a> {
    pub(super) points: Points<'a>,
    /// A lane that points at something that is not there says so.
    pub(super) target: Result<ResolvedClipTarget>,
}

impl<'a> Lane<'a> {
    fn bound(
        points: &'a [AutomationPoint],
        owner: &TargetOwner,
        parameter: &ParameterSelector,
    ) -> Self {
        Self {
            points: Points::Song(points),
            target: Ok(ResolvedClipTarget::BoundTarget {
                owner: owner.clone(),
                parameter: parameter.clone(),
            }),
        }
    }

    fn placed(
        document: &ProjectDocument,
        placement: PlacementId,
        lane: &'a ClipLane,
        window: ClipWindow,
    ) -> Self {
        let target = match document.resolve_clip_target(placement, lane.id) {
            Ok(ClipTargetResolution::Resolved(target)) => Ok(target),
            Ok(ClipTargetResolution::Unavailable(_)) => Err("unavailable clip automation target"),
            Err(_) => Err("clip automation target resolution"),
        };
        Self {
            points: Points::Clip(&lane.points, window),
            target: target.map_err(|field| unsupported(placement, field)),
        }
    }
}

/// The lanes of the project, then of its tracks, then of what is placed on them.
pub(super) fn lanes(snapshot: &ProjectSnapshot) -> Result<Vec<Lane<'_>>> {
    let document = snapshot.document();
    let data = document.data();
    let mut found = Vec::new();
    for lane in &data.automation {
        let target = &lane.target;
        found.push(Lane::bound(&lane.points, &target.owner, &target.parameter));
    }
    for track in &data.tracks {
        let (id, lanes, owner) = match track {
            Track::Instrument(t) => (t.id, &t.automation, Some(TargetOwner::Track(t.id))),
            Track::Automation(t) if t.enabled => (t.id, &t.automation, t.target.clone()),
            Track::Automation(_) => continue,
        };
        for lane in lanes {
            found.push(match (&lane.target, &owner) {
                (TrackLaneTarget::Absolute(target), _) => {
                    Lane::bound(&lane.points, &target.owner, &target.parameter)
                }
                (TrackLaneTarget::ThisTarget(parameter), Some(owner)) => {
                    Lane::bound(&lane.points, owner, parameter)
                }
                (TrackLaneTarget::ThisTarget(_), None) => Lane {
                    points: Points::Song(&lane.points),
                    target: Err(unsupported(id, "unbound automation track target")),
                },
            });
        }
    }
    for placement in &data.placements {
        let (lanes, window) = match placement {
            Placement::Pattern(placed) => {
                let mut patterns = data.patterns.iter();
                let pattern = patterns
                    .find(|pattern| pattern.id == placed.pattern)
                    .ok_or_else(|| unsupported(placed.id, "pattern"))?;
                let clip_len = pattern.length.as_u64();
                let window = ClipWindow {
                    start: placed.start,
                    clip_len,
                    placed_span: placed.length_override.map_or(clip_len, |v| v.as_u64()),
                    loop_mode: placed.loop_mode,
                };
                (&pattern.automation, window)
            }
            Placement::Automation(placed) => {
                let plays = data.tracks.iter().any(|track| match track {
                    Track::Automation(track) => track.id == placed.track && track.enabled,
                    Track::Instrument(track) => track.id == placed.track,
                });
                if !plays {
                    continue;
                }
                let mut clips = data.automation_clips.iter();
                let clip = clips
                    .find(|clip| clip.id == placed.clip)
                    .ok_or_else(|| unsupported(placed.id, "automation clip"))?;
                let clip_len = clip.length.as_u64();
                let window = ClipWindow {
                    start: placed.start,
                    clip_len,
                    placed_span: placed.length_override.map_or(clip_len, |v| v.as_u64()),
                    loop_mode: placed.loop_mode,
                };
                (&clip.lanes, window)
            }
        };
        for lane in lanes {
            found.push(Lane::placed(document, placement.id(), lane, window));
        }
    }
    Ok(found)
}
