use super::*;
use crate::song::Song;
use perty_core::units::{Gain, Semitones};
use perty_project::{
    authoring::operations::{
        AtomicEdit, AutomationEdit, AutomationLaneDraft, ClipSource, PlaceClip, TrackEdit,
        TrackTarget,
    },
    automation::TrackAutomationLane,
    automation::{AutomationCurve, AutomationPoint, SongTick, TrackLaneTarget},
    document::AutomationTrack,
    identity::ClipId,
    notes::ClipTick,
    parameter_reference::ParameterSelector,
    sampling::UnitValue,
    timeline::{AutomationClip, AutomationPlacement, ClipPoint},
    timeline::{LoopMode, MixParameter, RelativeTarget},
    values::{LinearGain, ParameterKey, Transpose},
};

type Checked<T = ()> = Result<T, Error>;

fn absolute(owner: TargetOwner, key: &str) -> Checked<AbsoluteTarget> {
    Ok(AbsoluteTarget {
        owner,
        parameter: ParameterKey::try_from(key.to_owned())?.into(),
    })
}

fn knot() -> Knot {
    Knot {
        at: TickSpan::new(0),
        value: UnitValue::MAX,
        curve: AutomationCurve::Linear,
    }
}

fn add(song: &mut Song, owner: Owner, target: Target) -> Checked {
    let snapshot = song.core.snapshot();
    song.apply(owner.create_with(snapshot.document().data(), target, &[knot()])?)?;
    Ok(())
}

/// What the panel says about the owner's lane at `index`.
fn said(song: &Song, owner: Owner, index: usize) -> Checked<String> {
    let snapshot = song.core.snapshot();
    let lanes = owner.lanes(snapshot.document().data()).ok_or("lanes")?;
    about(&snapshot, owner, lanes.get(index).ok_or("lane")?)
}

/// A song with a clip of its first pattern on its first track.
fn placed() -> Checked<(Song, TrackId, PatternId)> {
    let mut song = crate::app::arrangement::lab()?;
    let snapshot = song.core.snapshot();
    let data = snapshot.document().data();
    let (track, pattern) = (
        data.tracks.first().ok_or("track")?.id(),
        data.patterns.first().ok_or("pattern")?.id,
    );
    song.apply(Op::PlaceClip(PlaceClip {
        source: ClipSource::Pattern {
            pattern,
            transpose: Transpose::try_from(Semitones::ZERO)?,
            gain: LinearGain::try_from(Gain::UNITY)?,
        },
        track: TrackTarget::Existing(track),
        start: SongTick::new(0),
        length_override: None,
        loop_mode: LoopMode::Clip,
        node_bindings: Vec::new(),
    }))?;
    Ok((song, track, pattern))
}

#[test]
fn lanes_that_change_the_same_parameter_name_each_other() -> Checked {
    let (mut song, track, pattern) = placed()?;
    let on_track = Owner::Track(track);
    let in_pattern = Owner::Pattern(pattern);
    let volume = absolute(TargetOwner::Track(track), "volume")?;
    add(
        &mut song,
        on_track,
        Target::Track(TrackLaneTarget::Absolute(volume.clone())),
    )?;
    assert_eq!(said(&song, on_track, 0)?, "");
    let mix = |parameter| Target::Pattern(RelativeTarget::ThisTrackPerformanceMix(parameter));
    add(&mut song, in_pattern, mix(MixParameter::Pan))?;
    assert_eq!(said(&song, on_track, 0)?, "");
    add(&mut song, in_pattern, mix(MixParameter::Volume))?;
    assert!(said(&song, on_track, 0)?.contains(&format!("Pattern {}", pattern.as_u64())));
    assert!(said(&song, in_pattern, 1)?.contains(&format!("Track {}", track.as_u64())));
    assert_eq!(said(&song, in_pattern, 0)?, "");
    song.apply(Op::Automation(AutomationEdit::Create(
        AutomationLaneDraft::Project {
            target: volume,
            points: vec![AutomationPoint {
                at: SongTick::new(0),
                value: UnitValue::MAX,
                curve: AutomationCurve::Linear,
            }],
        },
    )))?;
    assert!(said(&song, on_track, 0)?.contains("the project"));
    Ok(())
}

fn lane(target: TrackLaneTarget) -> Checked<TrackAutomationLane> {
    Ok(TrackAutomationLane {
        id: AutomationLaneId::try_from(9000)?,
        target,
        points: vec![AutomationPoint {
            at: SongTick::new(0),
            value: UnitValue::MAX,
            curve: AutomationCurve::Linear,
        }],
    })
}

/// Studio does not edit automation tracks and clips, but the renderer plays them.
#[test]
fn automation_tracks_and_clips_are_rivals_while_they_play() -> Checked {
    let (mut song, track, _) = placed()?;
    let owner = Owner::Track(track);
    let volume = absolute(TargetOwner::Track(track), "volume")?;
    let target = Target::Track(TrackLaneTarget::Absolute(volume.clone()));
    add(&mut song, owner, target)?;
    // Leave room for the identities below.
    let mut base = serde_json::to_value(song.core.snapshot().document().data())?;
    base["allocation"]["high_water"] = "9100".into();
    let base: ProjectCandidate = serde_json::from_str(&base.to_string())?;
    let key = volume.parameter.clone();
    let pan = absolute(TargetOwner::Track(track), "pan")?.parameter;
    let Track::Instrument(first) = base.tracks.first().ok_or("track")? else {
        return Err("an instrument track".into());
    };
    let metadata = first.metadata.clone();
    let automation = |enabled, bound: Option<TargetOwner>, lanes| -> Checked<Track> {
        Ok(Track::Automation(AutomationTrack {
            id: TrackId::try_from(9001)?,
            metadata: metadata.clone(),
            enabled,
            target: bound,
            automation: lanes,
        }))
    };
    let bound = Some(TargetOwner::Track(track));
    let this = |key: &ParameterSelector| lane(TrackLaneTarget::ThisTarget(key.clone()));
    for (enabled, lanes, named) in [
        (true, vec![this(&key)?], true),
        (
            true,
            vec![lane(TrackLaneTarget::Absolute(volume.clone()))?],
            true,
        ),
        (true, vec![this(&pan)?], false),
        (false, vec![this(&key)?], false),
    ] {
        let mut project = base.clone();
        project
            .tracks
            .push(automation(enabled, bound.clone(), lanes)?);
        let said = said(&Song::of(project)?, owner, 0)?;
        assert_eq!(said.contains("Track 9001"), named, "{said}");
    }

    // A clip on the instrument's own track, or on an automation track with a target.
    for (on, enabled, first, named) in [
        (track, true, 0, true),
        (track, true, BAR.as_u64() + 1, false),
        (TrackId::try_from(9001)?, true, 0, true),
        (TrackId::try_from(9001)?, false, 0, false),
    ] {
        let mut project = base.clone();
        project
            .tracks
            .push(automation(enabled, bound.clone(), Vec::new())?);
        let own = on == track;
        project.automation_clips.push(AutomationClip {
            id: ClipId::try_from(9002)?,
            name: "Fade".to_owned(),
            description: String::new(),
            length: ClipLength::try_from(BAR.as_u64())?,
            node_slots: Vec::new(),
            lanes: vec![ClipLane {
                id: AutomationLaneId::try_from(9003)?,
                target: if own {
                    RelativeTarget::ThisTrackPerformanceMix(MixParameter::Volume)
                } else {
                    RelativeTarget::ThisTarget(key.clone())
                },
                points: vec![ClipPoint {
                    at: ClipTick::new(first),
                    value: UnitValue::MAX,
                    curve: AutomationCurve::Linear,
                }],
            }],
        });
        project
            .placements
            .push(Placement::Automation(AutomationPlacement {
                id: PlacementId::try_from(9004)?,
                clip: ClipId::try_from(9002)?,
                track: on,
                start: SongTick::new(0),
                length_override: None,
                loop_mode: LoopMode::Clip,
                node_bindings: Vec::new(),
            }));
        let said = said(&Song::of(project)?, owner, 0)?;
        assert_eq!(
            said.contains("Automation clip 9002"),
            named,
            "{own} {enabled} {said}"
        );
    }
    Ok(())
}

/// Points beyond a shortened pattern shape its line only when one lies before its end.
#[test]
fn points_after_the_end_of_a_pattern_are_explained() -> Checked {
    let (mut song, _, pattern) = placed()?;
    let owner = Owner::Pattern(pattern);
    let at = |at| Knot {
        at: TickSpan::new(at),
        ..knot()
    };
    let end = BAR.as_u64();
    let pan = RelativeTarget::ThisTrackPerformanceMix(MixParameter::Pan);
    let snapshot = song.core.snapshot();
    let data = snapshot.document().data();
    song.apply(owner.create_with(data, Target::Pattern(pan), &[at(end), at(end + 1)])?)?;
    assert!(said(&song, owner, 0)?.starts_with("Points after the end"));
    let snapshot = song.core.snapshot();
    let lane = owner
        .lanes(snapshot.document().data())
        .ok_or("lanes")?
        .remove(0);
    let hold = Knot {
        curve: AutomationCurve::Step,
        ..at(end - 1)
    };
    song.apply(owner.update(&lane, &[hold, at(end + 1)])?)?;
    assert!(said(&song, owner, 0)?.starts_with("Points after the end"));
    let line = Knot {
        curve: AutomationCurve::Linear,
        ..at(end - 1)
    };
    song.apply(owner.update(&lane, &[line, at(end + 1)])?)?;
    assert!(said(&song, owner, 0)?.starts_with("The line is cut"));
    song.apply(owner.update(&lane, &[at(end + 1), at(end + 2)])?)?;
    assert!(said(&song, owner, 0)?.contains("not heard"));
    Ok(())
}

/// A trim is called trim or volume, and is one parameter. Other names are not.
#[test]
fn both_names_of_a_trim_are_one_parameter() -> Checked {
    let (mut song, track, _) = placed()?;
    let snapshot = song.core.snapshot();
    let instrument = snapshot
        .document()
        .data()
        .instruments
        .first()
        .ok_or("instrument")?
        .id;
    let owner = Owner::Track(track);
    for key in ["trim", "volume"] {
        let target = absolute(TargetOwner::Instance(instrument), key)?;
        add(
            &mut song,
            owner,
            Target::Track(TrackLaneTarget::Absolute(target)),
        )?;
    }
    assert!(said(&song, owner, 0)?.contains("Another lane here"));
    let snapshot = song.core.snapshot();
    let data = snapshot.document().data();
    let other = absolute(TargetOwner::Instance(instrument), "width")?;
    assert_eq!(plain(data, other.clone())?, other);
    Ok(())
}

#[test]
fn a_shared_instrument_changes_for_all_its_tracks() -> Checked {
    let (mut song, track, _) = placed()?;
    let snapshot = song.core.snapshot();
    let data = snapshot.document().data();
    let instrument = data.instruments.first().ok_or("instrument")?;
    let other = data.tracks.get(1).ok_or("second track")?.id();
    let owner = Owner::Track(track);
    let target = absolute(TargetOwner::Channel(instrument.channel.id), "volume")?;
    add(
        &mut song,
        owner,
        Target::Track(TrackLaneTarget::Absolute(target)),
    )?;
    assert_eq!(said(&song, owner, 0)?, "");
    song.apply_all(AtomicEdit::new(vec![Op::Track(
        TrackEdit::BindInstrument {
            track: other,
            instrument: Some(instrument.id),
        },
    )]))?;
    assert!(said(&song, owner, 0)?.starts_with("2 tracks share"));
    Ok(())
}
