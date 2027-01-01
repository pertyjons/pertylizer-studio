//! The order of live edits, and what a step may change to be played live.
use super::*;
use crate::{document::Error, scripting::script_tests, song::Song};
use perty_core::units::Gain;
use perty_project::{
    authoring::operations::{AtomicEdit, ProjectOperation as Op, RoutingEdit, TrackEdit},
    document::{ProjectCandidate, TrackSendBinding},
    sampling::UnitValue,
    script_parameters::ScriptKnobValue,
    values::{LinearGain, Pan},
};
use serde_json::json;

type TestResult = Result<(), Error>;

const RETURN: u64 = 57;

/// The connection lab with a return and a track that sends to it.
fn routed() -> Result<Song, Error> {
    let lab = Song::connection_lab()?.core.snapshot();
    let mut project = serde_json::to_value(lab.document().data())?;
    let mut bus = project["master"]["effects"].clone();
    bus["id"] = json!("58");
    bus["nodes"] = json!([]);
    let track = project["tracks"][0]["instrument"].clone();
    project["returns"] = json!([{
        "id": RETURN.to_string(),
        "metadata": track["metadata"],
        "mix": track["mix"],
        "effects": bus,
        "effect_order": [],
        "sends": [],
    }]);
    project["tracks"][0]["instrument"]["sends"] = json!([{
        "target": RETURN.to_string(), "level": 0.5, "pre_fader": false, "enabled": true,
    }]);
    project["allocation"]["high_water"] = json!("58");
    Song::of(serde_json::from_value(project)?)
}

/// One change of every live value, listed in the opposite order of the edits.
struct Changes {
    master: Vec<Op>,
    returns: Vec<Op>,
    track: Vec<Op>,
    instrument: Vec<Op>,
}

fn sends(data: &ProjectCandidate, change: impl FnOnce(&mut TrackSendBinding)) -> Result<Op, Error> {
    let Track::Instrument(track) = &data.tracks[0] else {
        return Err("track".into());
    };
    let mut sends = track.sends.clone();
    change(&mut sends[0]);
    Ok(Op::Track(TrackEdit::SetSends {
        track: track.id,
        sends,
    }))
}

fn changes(data: &ProjectCandidate) -> Result<Changes, Error> {
    let volume = UnitValue::try_from(0.25)?;
    let pan = Pan::try_from(-0.5)?;
    let trim = LinearGain::try_from(Gain::new(0.75)?)?;
    let Track::Instrument(track) = &data.tracks[0] else {
        return Err("track".into());
    };
    let mut mix = track.mix.clone();
    (mix.volume, mix.pan) = (volume, pan);
    let instrument = &data.instruments[0];
    let mut channel = instrument.channel.mix.clone();
    (channel.volume, channel.pan) = (volume, pan);
    Ok(Changes {
        master: vec![Op::Routing(RoutingEdit::SetMasterVolume {
            master: data.master.id,
            volume: trim,
        })],
        returns: vec![Op::Routing(RoutingEdit::SetReturnMix {
            bus: data.returns[0].id,
            mix: mix.clone(),
        })],
        track: vec![
            sends(data, |send| send.level = volume)?,
            Op::Track(TrackEdit::SetMix {
                track: track.id,
                mix,
            }),
        ],
        instrument: vec![
            Op::Routing(RoutingEdit::SetChannelMix {
                instrument: instrument.id,
                channel: instrument.channel.id,
                mix: channel,
            }),
            Op::Routing(RoutingEdit::SetPatchTrim {
                instrument: instrument.id,
                patch: instrument.patch.id,
                trim,
            }),
            Op::Routing(RoutingEdit::SetInstanceTrim {
                instrument: instrument.id,
                trim,
            }),
        ],
    })
}

/// Applies the operations as one step and classifies it.
fn step(song: &mut Song, operations: Vec<Op>, scope: Scope) -> Result<Option<Vec<Edit>>, Error> {
    let before = song.core.snapshot();
    song.apply_all(AtomicEdit::new(operations))?;
    Ok(classify(&before, &song.core.snapshot(), scope))
}

fn targets(edits: &[Edit]) -> Vec<LiveParameterTarget> {
    edits.iter().map(|edit| edit.target.clone()).collect()
}

fn instrument_targets(data: &ProjectCandidate) -> Result<Vec<LiveParameterTarget>, Error> {
    let instrument = &data.instruments[0];
    let mix = |parameter| LiveParameterTarget::ChannelMix {
        channel: instrument.channel.id,
        parameter,
    };
    Ok(vec![
        LiveParameterTarget::InstanceTrim {
            instrument: instrument.id,
        },
        LiveParameterTarget::PatchTrim {
            patch: instrument.patch.id,
        },
        mix(MixParameter::Volume),
        mix(MixParameter::Pan),
    ])
}

#[test]
fn edits_follow_the_signal_from_instrument_to_master() -> TestResult {
    let mut song = routed()?;
    let snapshot = song.core.snapshot();
    let data = snapshot.document().data();
    let changes = changes(data)?;
    let operations = [
        changes.master,
        changes.returns,
        changes.track,
        changes.instrument,
    ]
    .concat();
    let edits = step(&mut song, operations, Scope::Arrangement)?.ok_or("live")?;

    let track = data.tracks[0].id();
    let bus = data.returns[0].id;
    let track_mix = |parameter| LiveParameterTarget::TrackMix { track, parameter };
    let return_mix = |parameter| LiveParameterTarget::ReturnMix { bus, parameter };
    let mut expected = instrument_targets(data)?;
    expected.extend([
        track_mix(MixParameter::Volume),
        track_mix(MixParameter::Pan),
        LiveParameterTarget::TrackSend {
            track,
            target: bus,
            parameter: SendParameter::Level,
        },
        return_mix(MixParameter::Volume),
        return_mix(MixParameter::Pan),
        LiveParameterTarget::MasterVolume {
            bus: data.master.id,
        },
    ]);
    assert_eq!(targets(&edits), expected);
    let after = song.core.snapshot();
    for edit in &edits {
        assert_eq!(edit.phase, Phase::Committed);
        assert_eq!(edit.revision, after.revision());
        assert_eq!(read_target_value(&after, &edit.target), Some(edit.value));
    }
    Ok(())
}

#[test]
fn an_auditioned_instrument_takes_its_own_and_the_masters_edits() -> TestResult {
    let mut song = routed()?;
    let snapshot = song.core.snapshot();
    let data = snapshot.document().data();
    let instrument = Scope::Instrument(data.instruments[0].id);
    let own = changes(data)?;
    let edits =
        step(&mut song, [own.master, own.instrument].concat(), instrument)?.ok_or("live")?;
    let mut expected = instrument_targets(data)?;
    expected.extend([LiveParameterTarget::MasterVolume {
        bus: data.master.id,
    }]);
    assert_eq!(targets(&edits), expected);
    // Tracks and returns do not play in an audition.
    assert!(step(&mut song, own.track, instrument)?.is_none());
    assert!(step(&mut song, own.returns, instrument)?.is_none());
    Ok(())
}

#[test]
fn one_change_that_is_not_live_refuses_the_whole_step() -> TestResult {
    let snapshot = routed()?.core.snapshot();
    let data = snapshot.document().data();
    let Track::Instrument(track) = &data.tracks[0] else {
        return Err("track".into());
    };
    let mut muted = track.mix.clone();
    muted.mute = !muted.mute;
    let mut channel = data.instruments[0].channel.mix.clone();
    channel.mute = !channel.mute;
    let level = UnitValue::try_from(0.25)?;
    let trim = Op::Routing(RoutingEdit::SetInstanceTrim {
        instrument: data.instruments[0].id,
        trim: LinearGain::try_from(Gain::new(0.75)?)?,
    });
    let refused = [
        Op::Track(TrackEdit::SetMix {
            track: track.id,
            mix: muted.clone(),
        }),
        Op::Routing(RoutingEdit::SetReturnMix {
            bus: data.returns[0].id,
            mix: muted,
        }),
        Op::Routing(RoutingEdit::SetChannelMix {
            instrument: data.instruments[0].id,
            channel: data.instruments[0].channel.id,
            mix: channel,
        }),
        sends(data, |send| {
            (send.level, send.enabled) = (level, !send.enabled);
        })?,
        sends(data, |send| {
            (send.level, send.pre_fader) = (level, !send.pre_fader);
        })?,
        Op::Track(TrackEdit::SetSends {
            track: track.id,
            sends: Vec::new(),
        }),
    ];
    for operation in refused {
        // The trim alone would qualify.
        assert!(step(&mut routed()?, vec![trim.clone()], Scope::Arrangement)?.is_some());
        let operations = vec![trim.clone(), operation.clone()];
        assert!(
            step(&mut routed()?, operations, Scope::Arrangement)?.is_none(),
            "{operation:?}"
        );
    }
    Ok(())
}

fn script_values(
    project: &script_tests::Project,
    values: &[(&str, f32)],
) -> Result<Vec<Op>, Error> {
    let snapshot = project.song.core.snapshot();
    let effects = &snapshot.document().data().master.effects;
    let node = effects.nodes.iter().find(|node| node.id == project.script);
    let Some(NodeDefinition::Script(script)) = node.map(|node| &node.definition) else {
        return Err("script".into());
    };
    values
        .iter()
        .map(|(name, value)| {
            let parameter = script.parameters().get(&script_tests::key(name)?);
            Ok(Op::SetDeclaredScriptParameter {
                node: project.script,
                parameter: parameter.ok_or("parameter")?,
                value: ScriptKnobValue::try_from(*value)?,
            })
        })
        .collect()
}

#[test]
fn script_values_are_live_together_or_not_at_all() -> TestResult {
    let source = format!(
        "{}\n{}\nout1 = depth + offset",
        script_tests::DEPTH,
        script_tests::OFFSET
    );
    let mut project = script_tests::Project::with(source)?;
    let mut set = |values: &[(&str, f32)]| -> Result<_, Error> {
        let operations = script_values(&project, values)?;
        let edits = step(&mut project.song, operations, Scope::Arrangement)?;
        Ok(edits.map(|edits| {
            edits
                .iter()
                .map(|edit| edit.value.as_f32())
                .collect::<Vec<_>>()
        }))
    };
    // New and changed values are live, unchanged ones give no edit.
    assert_eq!(
        set(&[("depth", 0.25), ("offset", -0.5)])?,
        Some(vec![0.25, -0.5])
    );
    assert_eq!(set(&[("depth", 0.25), ("offset", 0.5)])?, Some(vec![0.5]));
    // One value outside its range refuses the valid one beside it.
    assert!(set(&[("depth", 0.75), ("offset", 5.0)]).is_err());
    assert_eq!(
        set(&[("depth", 0.5), ("offset", 0.0)])?,
        Some(vec![0.5, 0.0])
    );
    Ok(())
}
