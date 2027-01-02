//! What Studio says about a lane, against what the renderer plays.
mod pattern;
use super::*;
use crate::song::Song;
use perty_core::units::DeviceSampleRate;
use perty_project::{
    archive::{self, ArchiveLimits, DecodedArchive},
    authoring::operations::{AtomicEdit, HistoryDirection},
    automation::AutomationCurve,
};
use perty_render::owned_patch::jobs::inspect_arrangement;
use std::collections::BTreeSet;

type Checked<T = ()> = Result<T, Error>;

/// A bundled song that plays by itself, without Mod Grids, whose own
/// refusals would hide those of a lane.
fn open(name: &str) -> Checked<Song> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../assets/examples/native-projects")
        .join(format!("{name}.ptz.zip"));
    let bytes = std::fs::read(path)?;
    let mut reader = std::io::Cursor::new(bytes);
    let DecodedArchive::Native {
        document, assets, ..
    } = archive::decode(&mut reader, ArchiveLimits::DEFAULT)?
    else {
        return Err("a native project".into());
    };
    let mut project = document.into_candidate();
    project.mod_grids.clear();
    project.editor.layouts.clear();
    Song::from_document(crate::document::open_core(project, assets)?)
}

/// Why the arrangement does not play after `ops`, if it does not. They are then undone.
fn refused(song: &mut Song, ops: Vec<Op>) -> Checked<Option<String>> {
    song.apply_all(AtomicEdit::new(ops))?;
    let snapshot = song.core.snapshot();
    let reason = inspect_arrangement(&snapshot, DeviceSampleRate::DVD_QUALITY)
        .unwrap_or_else(|error| Some(error.to_string()));
    let revision = snapshot.revision().expected();
    song.core.change_history(revision, HistoryDirection::Undo)?;
    Ok(reason)
}

/// An edit that gives the owner a lane with one point.
fn with_point(data: &ProjectCandidate, owner: Owner, target: &Target) -> Checked<Op> {
    let point = Knot {
        at: TickSpan::new(0),
        value: UnitValue::try_from(0.5)?,
        curve: AutomationCurve::Linear,
    };
    owner.create_with(data, target.clone(), &[point])
}

fn absolute(target: AbsoluteTarget) -> Target {
    Target::Track(TrackLaneTarget::Absolute(target))
}

/// What Studio says about a track's lane for `target`.
fn told(
    snapshot: &ProjectSnapshot,
    owner: Owner,
    target: &Target,
) -> Checked<(Scale, Option<Refusal>)> {
    let lane = Lane {
        id: AutomationLaneId::try_from(1)?,
        target: target.clone(),
        points: Vec::new(),
    };
    let standing = standing(snapshot, owner, &lane)?;
    Ok((standing.scale, standing.refusal))
}

/// What the renderer says when it refuses a target for that reason.
fn diagnostic(refusal: Refusal, target: &Target) -> Checked<&'static str> {
    let Target::Track(TrackLaneTarget::Absolute(target)) = target else {
        return Err("an absolute target".into());
    };
    Ok(match (refusal, &target.owner) {
        (Refusal::Silent, TargetOwner::Track(_)) => "automation track mix outside compiled graph",
        (Refusal::Silent, TargetOwner::Channel(_)) => "automation channel mix",
        (Refusal::Silent, TargetOwner::Instance(_)) => "automation instance trim",
        (Refusal::Silent, TargetOwner::Patch(_)) => "automation patch trim",
        (Refusal::Silent, TargetOwner::Node(_)) => "automation node outside compiled graph",
        (Refusal::Fixed, TargetOwner::Node(_)) => "automation node parameter",
        other => return Err(format!("no diagnostic for {other:?}").into()),
    })
}

/// Every choice of every track agrees with the compiled song.
fn agrees(song: &mut Song) -> Checked<BTreeSet<&'static str>> {
    let snapshot = song.core.snapshot();
    inspect_arrangement(&snapshot, DeviceSampleRate::DVD_QUALITY)?;
    let mut seen = BTreeSet::new();
    for track in instrument_tracks(snapshot.document().data()) {
        let owner = Owner::Track(track.id);
        let mut playing = Vec::new();
        for section in sections(&snapshot, owner)? {
            for choice in section.choices {
                let op = with_point(snapshot.document().data(), owner, &choice.target)?;
                let Some(refusal) = choice.refusal else {
                    playing.push(op);
                    continue;
                };
                seen.insert(refusal.text());
                let name = format!("{} → {}", section.label, choice.label);
                let error = (self::refused(song, vec![op])?)
                    .ok_or_else(|| format!("{name} plays, but is refused"))?;
                let expected = diagnostic(refusal, &choice.target)?;
                assert!(error.contains(expected), "{name}: {error}");
            }
        }
        for ops in playing.chunks(16) {
            assert_eq!(
                refused(song, ops.to_vec())?,
                None,
                "{}",
                track.metadata.name
            );
        }
    }
    Ok(seen)
}

#[test]
fn songs_with_effects_and_returns_agree() -> Checked {
    for name in [
        "echoing",
        "Expression & Note-Processor Demo",
        "Neuro F#m 174-extended",
        "Escape from Stockholm",
    ] {
        agrees(&mut open(name)?).map_err(|error| format!("{name}: {error}"))?;
    }
    Ok(())
}

/// Whether the module does not play, so that its refusals say nothing about others.
fn refusal_of_module(offered: &[Section], node: perty_project::identity::NodeId) -> bool {
    let key = format!("node-{}", node.as_u64());
    (offered.iter().find(|section| section.key == key)).is_some_and(|section| {
        section
            .choices
            .iter()
            .any(|choice| choice.refusal.is_some())
    })
}

/// The parameters that Studio leaves out are those that the renderer refuses.
#[test]
fn a_parameter_that_is_not_offered_does_not_play() -> Checked {
    let mut tried = BTreeSet::new();
    for name in ["echoing", "Neuro F#m 174-extended"] {
        let mut song = open(name)?;
        let snapshot = song.core.snapshot();
        inspect_arrangement(&snapshot, DeviceSampleRate::DVD_QUALITY)?;
        let data = snapshot.document().data();
        for track in instrument_tracks(data) {
            let owner = Owner::Track(track.id);
            let offered = sections(&snapshot, owner)?;
            let instrument = (data.instruments.iter())
                .find(|entry| Some(entry.id) == track.instrument)
                .ok_or("instrument")?;
            let inserts = &instrument.channel.inserts.nodes;
            for node in instrument.patch.graph.nodes.iter().chain(inserts) {
                if refusal_of_module(&offered, node.id) {
                    continue;
                }
                for parameter in addressable(&node.definition)? {
                    let target = absolute(AbsoluteTarget {
                        owner: TargetOwner::Node(node.id),
                        parameter: parameter.selector,
                    });
                    let kind = std::mem::discriminant(&node.definition);
                    if find(&offered, &target).is_some()
                        || !tried.insert(format!("{kind:?} {}", parameter.key))
                    {
                        continue;
                    }
                    let op = with_point(snapshot.document().data(), owner, &target)?;
                    let error = refused(&mut song, vec![op])?.ok_or(parameter.path)?;
                    assert_eq!(told(&snapshot, owner, &target)?.1, Some(Refusal::Fixed));
                    assert!(
                        error.contains(diagnostic(Refusal::Fixed, &target)?),
                        "{error}"
                    );
                }
            }
        }
    }
    assert!(tried.len() > 20, "only {} parameters", tried.len());
    Ok(())
}

#[test]
fn tracks_that_share_an_instrument_have_a_mix_each() -> Checked {
    agrees(&mut open("Chrome & Graph Teaching Demo")?)?;
    Ok(())
}

/// Removes the clips of the first track.
fn silence_first_track(song: &mut Song) -> Checked<TrackId> {
    use perty_project::authoring::operations::DeleteEntity;
    let snapshot = song.core.snapshot();
    let data = snapshot.document().data();
    let track = (instrument_tracks(data).next()).ok_or("track")?.id;
    let clips = (data.placements.iter())
        .filter(|placement| placement.track() == track)
        .map(|placement| Op::Delete(DeleteEntity::Placement(placement.id())))
        .collect();
    song.apply_all(AtomicEdit::new(clips))?;
    Ok(track)
}

/// A track that lost its clips takes its instrument with it.
#[test]
fn a_track_without_clips_is_silent() -> Checked {
    let mut song = open("Expression & Note-Processor Demo")?;
    let _track = silence_first_track(&mut song)?;
    assert!(agrees(&mut song)?.contains(Refusal::Silent.text()));
    Ok(())
}

/// A lane without points stops nothing, whatever it is for.
#[test]
fn an_empty_lane_never_stops_the_arrangement() -> Checked {
    let mut song = open("Expression & Note-Processor Demo")?;
    let track = silence_first_track(&mut song)?;
    let snapshot = song.core.snapshot();
    let owner = Owner::Track(track);
    let sections = sections(&snapshot, owner)?;
    let silent = (sections.iter().flat_map(|section| &section.choices))
        .find(|choice| choice.refusal.is_some())
        .ok_or("refused")?;
    assert_eq!(
        refused(
            &mut song,
            vec![owner.create(snapshot.document().data(), silent.target.clone())?]
        )?,
        None
    );
    Ok(())
}

#[test]
fn values_read_as_their_parameter() -> Checked {
    assert_eq!(Scale::Pan.text(0.5), "Center");
    assert_eq!(Scale::Pan.text(0.25), "50% L");
    assert_eq!(Scale::Pan.text(1.), "100% R");
    assert_eq!(Scale::Mute.text(1.), "Muted");
    let value = |scale: Scale, raw| scale.value(raw).map(|v| v.as_normalized().as_f32());
    assert_eq!(value(Scale::Mute, 0.6)?, 1.);
    assert_eq!(value(Scale::Percent, 1.4)?, 1.);
    Ok(())
}

/// A track that changed its instrument keeps lanes for the old one.
#[test]
fn a_lane_for_an_instrument_that_no_longer_plays_is_refused() -> Checked {
    use perty_project::authoring::operations::TrackEdit;
    let mut song = open("Expression & Note-Processor Demo")?;
    let snapshot = song.core.snapshot();
    let mut tracks = instrument_tracks(snapshot.document().data());
    let (first, second) = (
        tracks.next().ok_or("first")?,
        tracks.next().ok_or("second")?,
    );
    let owner = Owner::Track(second.id);
    let before = sections(&snapshot, owner)?;
    song.apply(Op::Track(TrackEdit::BindInstrument {
        track: second.id,
        instrument: first.instrument,
    }))?;
    let snapshot = song.core.snapshot();
    inspect_arrangement(&snapshot, DeviceSampleRate::DVD_QUALITY)?;
    let now = sections(&snapshot, owner)?;
    let old: Vec<_> = (before.iter().flat_map(|section| &section.choices))
        .filter(|choice| find(&now, &choice.target).is_none())
        .collect();
    assert!(old.len() > 5, "{}", old.len());
    for choice in old {
        let told = told(&snapshot, owner, &choice.target)?;
        assert_eq!(told, (choice.scale, Some(Refusal::Silent)));
        let op = with_point(snapshot.document().data(), owner, &choice.target)?;
        let error = refused(&mut song, vec![op])?.ok_or("refused")?;
        assert!(
            error.contains(diagnostic(Refusal::Silent, &choice.target)?),
            "{error}"
        );
    }
    let unknown = absolute(AbsoluteTarget {
        owner: TargetOwner::Track(first.id),
        parameter: ParameterKey::try_from("width".to_owned())?.into(),
    });
    let told = told(&snapshot, owner, &unknown)?.1;
    assert_eq!(told, Some(Refusal::Fixed));
    Ok(())
}

/// The renderer knows some parameters by two names, and Studio by one of them.
#[test]
fn an_older_parameter_name_is_not_called_unplayable() -> Checked {
    let mut song = open("Expression & Note-Processor Demo")?;
    let snapshot = song.core.snapshot();
    let data = snapshot.document().data();
    for (current, older) in [
        ("high_cut_position", "tone"),
        ("unison_detune", "uni_detune"),
    ] {
        let mut found = None;
        for track in instrument_tracks(data) {
            let owner = Owner::Track(track.id);
            let offered = sections(&snapshot, owner)?;
            found = (offered.iter().flat_map(|section| &section.choices))
                .find(|choice| choice.key == current && choice.refusal.is_none())
                .map(|choice| (owner, choice.target.clone()))
                .or(found);
        }
        let Some((owner, Target::Track(TrackLaneTarget::Absolute(known)))) = found else {
            return Err(format!("no {current} plays").into());
        };
        let older = absolute(AbsoluteTarget {
            owner: known.owner,
            parameter: ParameterKey::try_from(older.to_owned())?.into(),
        });
        assert_eq!(told(&snapshot, owner, &older)?.1, None);
        let op = with_point(data, owner, &older)?;
        assert_eq!(refused(&mut song, vec![op])?, None);
    }
    Ok(())
}

/// Songs from V1 automate the detune, the reverb mix and the pulse width of a SID voice.
#[test]
fn songs_that_automate_module_fields_play() -> Checked {
    for name in ["Karu Sydän — Suomalainen Tango", "Nemesis_the_Warlock"] {
        let song = open(name)?;
        inspect_arrangement(&song.core.snapshot(), DeviceSampleRate::DVD_QUALITY)?;
    }
    Ok(())
}

/// The rows of a Mod Matrix play one by one.
#[test]
fn a_row_that_is_not_complete_silences_only_itself() -> Checked {
    let mut song = open("Neon Horizon")?;
    let snapshot = song.core.snapshot();
    let nodes = snapshot.document().data().dsp_nodes();
    let matrix = (nodes.into_iter())
        .find(|node| matches!(node.definition, NodeDefinition::ModMatrix(_)))
        .ok_or("matrix")?
        .id;
    song.write_field_json(
        snapshot.revision().expected(),
        matrix,
        "/slots/1/amount",
        "0.5",
    )?;
    let snapshot = song.core.snapshot();
    let mut refusals = Vec::new();
    for track in instrument_tracks(snapshot.document().data()) {
        for section in sections(&snapshot, Owner::Track(track.id))? {
            for choice in section.choices {
                if let Target::Track(TrackLaneTarget::Absolute(target)) = &choice.target
                    && target.owner == TargetOwner::Node(matrix)
                {
                    refusals.push((choice.key, choice.refusal));
                }
            }
        }
    }
    let row = |number| format!("slot_{number}_amount");
    assert_eq!(refusals, [(row(1), None), (row(2), Some(Refusal::Silent))]);
    agrees(&mut song)?;
    Ok(())
}

#[test]
fn master_and_return_mix_choices_agree_with_the_renderer() -> Checked {
    let mut tested = false;
    for name in ["echoing", "Escape from Stockholm", "Neuro F#m 174-extended"] {
        let mut song = open(name)?;
        let snapshot = song.core.snapshot();
        let data = snapshot.document().data();
        let sections = sections(&snapshot, Owner::Project)?;
        assert_eq!(sections.len(), 1 + data.returns.len());
        for section in sections {
            let master = section.key == "master";
            tested |= !master;
            assert_eq!(section.choices.len(), if master { 1 } else { 3 });
            for choice in section.choices {
                assert_eq!(
                    told(&snapshot, Owner::Project, &choice.target)?,
                    (choice.scale, choice.refusal)
                );
                let op = with_point(data, Owner::Project, &choice.target)?;
                assert_eq!(
                    refused(&mut song, vec![op])?.is_some(),
                    choice.refusal.is_some(),
                    "{} {}",
                    section.label,
                    choice.label
                );
            }
        }
    }
    assert!(tested);
    Ok(())
}
