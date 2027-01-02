//! What the panel says about the lane on screen: why it is not heard, or what else
//! happens when it is.
use super::{
    targets::{hears, meant, module, plain, reached, standing},
    *,
};
use perty_project::{
    automation::{AbsoluteTarget, AutomationCurve, TargetOwner, TrackLaneTarget},
    document::Track,
    patterns::ClipLength,
    timeline::ClipLane,
};
use std::collections::{BTreeMap, BTreeSet};

/// The most important thing to know, or nothing.
pub(super) fn notice(
    snapshot: &ProjectSnapshot,
    subject: Subject,
    chosen: Option<AutomationLaneId>,
) -> String {
    // The curve says why it is empty.
    if subject.unruled(snapshot).is_some() {
        return String::new();
    }
    let Some(shown) = Curves::shown(snapshot, subject, chosen) else {
        return String::new();
    };
    // A lane without points changes nothing, so it stops nothing either.
    let Some(lane) = shown.lane().filter(|lane| !lane.points.is_empty()) else {
        return String::new();
    };
    about(snapshot, shown.owner, lane).unwrap_or_else(|error| error.to_string())
}

fn about(snapshot: &ProjectSnapshot, owner: Owner, lane: &Lane) -> Result<String, Error> {
    let refusal = standing(snapshot, owner, lane)?.warning();
    if !refusal.is_empty() {
        return Ok(refusal);
    }
    let data = snapshot.document().data();
    let targets = reached(snapshot, owner, lane)?;
    if let Some(other) = rival(snapshot, owner, lane.id, &targets)? {
        return Ok(format!(
            "{other} changes the same parameter. The latest change is heard"
        ));
    }
    if let Owner::Pattern(id) = owner {
        let end = (data.patterns.iter())
            .find(|pattern| pattern.id == id)
            .map(|pattern| pattern.length.as_u64());
        let beyond = (lane.points.iter()).position(|point| Some(point.at.as_u64()) > end);
        if let Some(beyond) = beyond {
            let Some(last) = beyond.checked_sub(1).and_then(|at| lane.points.get(at)) else {
                return Ok(
                    "The pattern ends before the first point, so the lane is not heard".into(),
                );
            };
            // A line that is under way at the end is cut there.
            let cut = Some(last.at.as_u64()) < end && last.curve != AutomationCurve::Step;
            return Ok(if cut {
                "The line is cut where the pattern ends. Points after that are not reached"
            } else {
                "Points after the end of the pattern are not reached"
            }
            .into());
        }
    }
    let sharing = (targets.iter())
        .map(|target| listeners(data, &target.owner))
        .max()
        .unwrap_or_default();
    Ok(if sharing > 1 {
        format!("{sharing} tracks share this instrument, and all of them change")
    } else {
        String::new()
    })
}

/// Another lane that changes one of `targets`, by whose it is. These are the lanes that
/// the renderer plays: of the project, of tracks, and of the clips on them.
fn rival(
    snapshot: &ProjectSnapshot,
    owner: Owner,
    lane: AutomationLaneId,
    targets: &[AbsoluteTarget],
) -> Result<Option<String>, Error> {
    if targets.is_empty() {
        return Ok(None);
    }
    let data = snapshot.document().data();
    let same = |target: AbsoluteTarget| -> Result<bool, Error> {
        Ok(targets.contains(&plain(data, target)?))
    };
    for other in &data.automation {
        if other.id != lane && !other.points.is_empty() && same(other.target.clone())? {
            return Ok(Some("A lane of the project".to_owned()));
        }
    }
    for track in &data.tracks {
        let (lanes, bound) = match track {
            Track::Instrument(track) => (&track.automation, None),
            Track::Automation(track) if track.enabled => (&track.automation, track.target.as_ref()),
            Track::Automation(_) => continue,
        };
        for other in lanes {
            if other.id == lane || other.points.is_empty() {
                continue;
            }
            let target = match (&other.target, bound) {
                (TrackLaneTarget::Absolute(target), _) => target.clone(),
                (TrackLaneTarget::ThisTarget(parameter), Some(owner)) => AbsoluteTarget {
                    owner: owner.clone(),
                    parameter: parameter.clone(),
                },
                (TrackLaneTarget::ThisTarget(_), None) => continue,
            };
            if same(target)? {
                return Ok(Some(if owner == Owner::Track(track.id()) {
                    "Another lane here".to_owned()
                } else {
                    format!("A lane of Track {}", track.id().as_u64())
                }));
            }
        }
    }
    clip_rival(snapshot, owner, lane, targets)
}

/// The lanes of one source of clips.
struct Source<'a> {
    name: String,
    length: ClipLength,
    lanes: &'a [ClipLane],
}

fn clip_rival(
    snapshot: &ProjectSnapshot,
    owner: Owner,
    lane: AutomationLaneId,
    targets: &[AbsoluteTarget],
) -> Result<Option<String>, Error> {
    let data = snapshot.document().data();
    let patterns: BTreeMap<_, _> = (data.patterns.iter())
        .filter(|pattern| !pattern.automation.is_empty())
        .map(|pattern| {
            let name = if owner == Owner::Pattern(pattern.id) {
                "Another lane here".to_owned()
            } else {
                format!("A lane of Pattern {}", pattern.id.as_u64())
            };
            let source = Source {
                name,
                length: pattern.length,
                lanes: &pattern.automation,
            };
            (pattern.id, source)
        })
        .collect();
    let clips: BTreeMap<_, _> = (data.automation_clips.iter())
        .map(|clip| {
            let source = Source {
                name: format!("A lane of Automation clip {}", clip.id.as_u64()),
                length: clip.length,
                lanes: &clip.lanes,
            };
            (clip.id, source)
        })
        .collect();
    let silent: BTreeSet<_> = (data.tracks.iter())
        .filter(|track| matches!(track, Track::Automation(track) if !track.enabled))
        .map(Track::id)
        .collect();
    // Most placements repeat a source on the same track.
    let mut asked = BTreeSet::new();
    for placement in &data.placements {
        let (source, length) = match placement {
            Placement::Pattern(clip) => (patterns.get(&clip.pattern), clip.length_override),
            Placement::Automation(clip) if !silent.contains(&clip.track) => {
                (clips.get(&clip.clip), clip.length_override)
            }
            Placement::Automation(_) => continue,
        };
        let Some(source) = source else {
            continue;
        };
        let track = placement.track();
        for other in source.lanes {
            let first = other.points.first().map(|point| point.at);
            if other.id == lane
                || !hears(length, source.length, first)
                || !asked.insert((other.id, track, module(&other.target, placement.bindings())))
            {
                continue;
            }
            let target = meant(snapshot, placement.id(), other.id)?;
            if target.is_some_and(|target| targets.contains(&target)) {
                return Ok(Some(source.name.clone()));
            }
        }
    }
    Ok(None)
}

/// How many tracks hear a change to the owner through a shared instrument.
fn listeners(data: &ProjectCandidate, owner: &TargetOwner) -> usize {
    let instrument = data.instruments.iter().find(|entry| match owner {
        TargetOwner::Channel(id) => entry.channel.id == *id,
        TargetOwner::Instance(id) => entry.id == *id,
        TargetOwner::Patch(id) => entry.patch.id == *id,
        TargetOwner::Node(id) => (entry.patch.graph.nodes.iter())
            .chain(&entry.channel.inserts.nodes)
            .any(|node| node.id == *id),
        TargetOwner::Track(_) | TargetOwner::Bus(_) => false,
    });
    let Some(instrument) = instrument else {
        return 0;
    };
    (data.tracks.iter())
        .filter(|track| {
            matches!(track, Track::Instrument(track) if track.instrument == Some(instrument.id))
        })
        .count()
}

#[cfg(test)]
mod tests;
