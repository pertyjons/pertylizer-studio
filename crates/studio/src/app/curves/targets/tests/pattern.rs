//! Lanes of a pattern, which mean something else on every track.
use super::{super::standing::Standing, *};
use perty_core::{Gain, Semitones};
use perty_project::{
    authoring::operations::{ClipSource, PlaceClip, TrackEdit, TrackTarget},
    automation::SongTick,
    timeline::{LoopMode, Placement, RelativeTarget},
    values::{LinearGain, Transpose},
};

/// Adds a lane, and gives how it stands and why the arrangement refuses it.
fn tried(song: &mut Song, owner: Owner, target: &Target) -> Checked<(Standing, Option<String>)> {
    let point = Knot {
        at: TickSpan::new(0),
        value: UnitValue::MAX,
        curve: AutomationCurve::Linear,
    };
    with_lane(song, owner, target, point)
}

fn with_lane(
    song: &mut Song,
    owner: Owner,
    target: &Target,
    point: Knot,
) -> Checked<(Standing, Option<String>)> {
    let before = song.core.snapshot();
    song.apply(owner.create_with(before.document().data(), target.clone(), &[point])?)?;
    let snapshot = song.core.snapshot();
    let lanes = owner.lanes(snapshot.document().data()).ok_or("lanes")?;
    // A new slot gives the lane another target than was asked for.
    let lane = lanes.last().ok_or("lane")?;
    let standing = standing(&snapshot, owner, lane)?;
    let reason = inspect_arrangement(&snapshot, DeviceSampleRate::DVD_QUALITY).err();
    let revision = snapshot.revision().expected();
    song.core.change_history(revision, HistoryDirection::Undo)?;
    Ok((standing, reason.map(|error| error.to_string())))
}

/// Every choice agrees with the compiled song, before and after there is a lane.
fn agrees(song: &mut Song) -> Checked<BTreeSet<&'static str>> {
    let snapshot = song.core.snapshot();
    inspect_arrangement(&snapshot, DeviceSampleRate::DVD_QUALITY)?;
    let mut seen = BTreeSet::new();
    let data = snapshot.document().data();
    for pattern in data.patterns.iter().take(12) {
        let owner = Owner::Pattern(pattern.id);
        for section in sections(&snapshot, owner)? {
            for choice in section.choices {
                let (standing, reason) = tried(song, owner, &choice.target)?;
                let name = format!("P{} {}", pattern.id.as_u64(), choice.label);
                assert_eq!(standing.scale, choice.scale, "{name}");
                assert_eq!(standing.refusal, choice.refusal, "{name}");
                assert_eq!(
                    standing.refusal.is_some(),
                    reason.is_some(),
                    "{name}: {reason:?}"
                );
                assert_eq!(standing.clip.is_some(), reason.is_some(), "{name}");
                seen.extend(choice.refusal.map(Refusal::text));
            }
        }
    }
    Ok(seen)
}

#[test]
fn a_pattern_changes_the_track_that_it_lies_on() -> Checked {
    let seen = agrees(&mut open("Expression & Note-Processor Demo")?)?;
    assert_eq!(seen, BTreeSet::from([Refusal::Pitch.text()]));
    Ok(())
}

#[test]
fn a_pattern_on_a_shared_instrument_leaves_the_track_mix_alone() -> Checked {
    let seen = agrees(&mut open("Chrome & Graph Teaching Demo")?)?;
    assert!(seen.contains(Refusal::Shared.text()));
    Ok(())
}

const VOLUME: Target = Target::Pattern(RelativeTarget::ThisTrackPerformanceMix(
    MixParameter::Volume,
));

/// Puts a clip of `pattern` after the song's other clips.
fn place(pattern: PatternId, track: TrackId, bar: u64, length: Option<u64>) -> Checked<Op> {
    Ok(Op::PlaceClip(PlaceClip {
        source: ClipSource::Pattern {
            pattern,
            transpose: Transpose::try_from(Semitones::ZERO)?,
            gain: LinearGain::try_from(Gain::UNITY)?,
        },
        track: TrackTarget::Existing(track),
        start: SongTick::new(BAR.as_u64() * bar),
        length_override: length.map(TickSpan::new),
        loop_mode: LoopMode::Clip,
        node_bindings: Vec::new(),
    }))
}

/// A song with two tracks that share an instrument and one that has its own, and a new
/// pattern without clips.
fn shared() -> Checked<(Song, PatternId, [TrackId; 2])> {
    let mut song = open("Expression & Note-Processor Demo")?;
    let snapshot = song.core.snapshot();
    let mut tracks = instrument_tracks(snapshot.document().data());
    let mut next = || tracks.next().ok_or("track");
    let (first, second, own) = (next()?, next()?, next()?);
    song.apply(Op::Track(TrackEdit::BindInstrument {
        track: second.id,
        instrument: first.instrument,
    }))?;
    let ids = [first.id, own.id];
    song.apply(Op::CreatePattern(crate::app::phrase::empty()?))?;
    let after = song.core.snapshot();
    let created = (after.document().data().patterns.iter())
        .map(|pattern| pattern.id)
        .max()
        .ok_or("pattern")?;
    Ok((song, created, ids))
}

/// The clips that a pattern has, in the order of the document.
fn placed(song: &Song, pattern: PatternId) -> Vec<PlacementId> {
    let snapshot = song.core.snapshot();
    (snapshot.document().data().placements.iter())
        .filter(
            |placement| matches!(placement, Placement::Pattern(clip) if clip.pattern == pattern),
        )
        .map(Placement::id)
        .collect()
}

/// One clip on a track that shares its instrument is enough to stop the arrangement,
/// although the pattern's other clip could play.
#[test]
fn one_refusing_clip_is_named() -> Checked {
    for refusing_first in [false, true] {
        let (mut song, pattern, [shares, own]) = shared()?;
        let owner = Owner::Pattern(pattern);
        let order = if refusing_first {
            [shares, own]
        } else {
            [own, shares]
        };
        for (index, track) in order.into_iter().enumerate() {
            song.apply(place(pattern, track, 200 + index as u64, None)?)?;
        }
        let clips = placed(&song, pattern);
        assert_eq!(clips.len(), 2);
        let refusing = clips[usize::from(!refusing_first)];
        let offered = sections(&song.core.snapshot(), owner)?;
        let choice = find(&offered, &VOLUME).ok_or("volume")?.1;
        assert_eq!(choice.refusal, Some(Refusal::Shared));
        let (standing, reason) = tried(&mut song, owner, &VOLUME)?;
        assert_eq!(standing.refusal, Some(Refusal::Shared));
        assert_eq!(standing.clip, Some(refusing));
        let named = format!("Placement {}", refusing.as_u64());
        assert!(standing.warning().contains(&named));
        assert!(reason.is_some_and(|reason| reason.contains("shared-instrument")));
    }
    Ok(())
}

/// A pattern without clips stops nothing.
#[test]
fn a_pattern_without_clips_is_not_heard() -> Checked {
    let (mut song, pattern, _) = shared()?;
    let (standing, reason) = tried(&mut song, Owner::Pattern(pattern), &VOLUME)?;
    assert_eq!((standing.refusal, reason), (Some(Refusal::Unplaced), None));
    assert_eq!(standing.clip, None);
    Ok(())
}

/// The renderer never asks about a clip that ends before the lane's first point.
#[test]
fn a_clip_that_ends_before_the_first_point_refuses_nothing() -> Checked {
    let (mut song, pattern, [shares, _]) = shared()?;
    let owner = Owner::Pattern(pattern);
    song.apply(place(pattern, shares, 200, Some(960))?)?;
    for (at, refused) in [(959, true), (960, true), (961, false)] {
        let point = Knot {
            at: TickSpan::new(at),
            value: UnitValue::MAX,
            curve: AutomationCurve::Linear,
        };
        let (standing, reason) = with_lane(&mut song, owner, &VOLUME, point)?;
        assert_eq!(standing.refusal.is_some(), refused, "{at}");
        assert_eq!(reason.is_some(), refused, "{at}: {reason:?}");
    }
    Ok(())
}
