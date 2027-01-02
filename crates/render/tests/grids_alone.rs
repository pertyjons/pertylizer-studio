//! Mod Grids while one instrument plays alone, for a held key or a pattern loop.
use perty_core::{midi::MidiNote, units::DeviceSampleRate};
use perty_project::{
    archive::{self, ArchiveLimits, DecodedArchive},
    authoring::{
        operations::{
            ApplicationCore, ApplicationLimits, AtomicEdit, DocumentByteCount, GridEdit,
            HistoryByteCount, HistoryUnitCount, OperationCount, OperationEffect,
            PreparationByteCount, ProjectOperation, RetainedAssetByteCount,
        },
        parameter_fields::FieldChange,
        revision::{OpenInstanceCount, OpenInstanceRegistry, ProjectSnapshot},
    },
    document::ProjectCandidate,
    identity::{EdgeId, GraphId, NodeId},
};
use perty_render::owned_patch::jobs::{
    MidiExpression,
    audition::{Audition, LiveControls},
    pattern_loop::{PatternLoopPlayback, PatternUpdateOutcome},
};
use serde_json::{Value, json};

type Test = Result<(), Box<dyn std::error::Error>>;

/// An instrument (5, channel 7, filter 23) on track 10, a return (12) and a master (3) with
/// one effect (30).
const RETURNS: &[u8] =
    include_bytes!("../../../fixtures/native-projects/sends-returns-master.ptz.zip");
/// The same instrument (filter 21), and a master without effects.
const PLAIN: &[u8] = include_bytes!("../../../fixtures/native-projects/subtractive-voice.ptz.zip");
const RATE: DeviceSampleRate = DeviceSampleRate::DVD_QUALITY;

fn song(
    source: &[u8],
    grids: &[Value],
    edit: impl FnOnce(&mut ProjectCandidate),
) -> Result<ApplicationCore, Box<dyn std::error::Error>> {
    let DecodedArchive::Native {
        document, assets, ..
    } = archive::decode(&mut std::io::Cursor::new(source), ArchiveLimits::DEFAULT)?
    else {
        return Err("no native project".into());
    };
    let mut data = document.into_candidate();
    data.mod_grids = serde_json::from_str(&json!(grids).to_string())?;
    let mut allocation = serde_json::to_value(&data.allocation)?;
    allocation["high_water"] = json!("999");
    data.allocation = serde_json::from_str(&allocation.to_string())?;
    edit(&mut data);
    let owner = OpenInstanceRegistry::new(OpenInstanceCount::new(1)).open(data, assets)?;
    let limits = ApplicationLimits {
        operations: OperationCount::new(8),
        document_bytes: DocumentByteCount::new(10_000_000),
        history_units: HistoryUnitCount::new(8),
        history_bytes: HistoryByteCount::new(1 << 28),
        restoration_bytes: HistoryByteCount::new(1 << 28),
        retained_asset_bytes: RetainedAssetByteCount::new(10_000_000),
        preparation_bytes: PreparationByteCount::new(10_000_000),
    };
    Ok(ApplicationCore::new(owner, limits)?)
}

/// One source and one target, numbered from `first`. Without tracks the grid is global.
fn grid(first: u32, tracks: &[u32], source: &Value, target: &Value, amount: f32) -> Value {
    let id = |at: u32| (first + at).to_string();
    let tracks: Vec<_> = tracks.iter().map(ToString::to_string).collect();
    json!({
        "version": 2, "id": id(0), "name": "Motion", "description": "", "color": null,
        "scope": if tracks.is_empty() { "global" } else { "track" },
        "assigned_tracks": tracks,
        "nodes": [
            {"id": id(1), "description": "", "config": source},
            {"id": id(2), "description": "", "config": {"target": {
                "target": target, "amount": amount, "combine": "add"}}},
        ],
        "edges": [{"id": id(3),
            "from": {"node": id(1), "port": "out"}, "to": {"node": id(2), "port": "in"}}],
    })
}

fn lfo() -> Value {
    json!({"module": {"definition": {"lfo": {
        "waveform": "Sine", "rate": 4.0, "depth": 1.0, "phase": 0.0,
        "tempo_sync": false, "sync_division": 1.0, "retrigger": false}}, "seed": null}})
}

fn constant() -> Value {
    json!({"macro": {"name": "Macro", "value": 1.0}})
}

fn wheel() -> Value {
    json!({"midi_cc": {"version": 2, "cc": 1, "channel": {"omni": {}}}})
}

fn this_track(what: &str) -> Value {
    json!({"relative": {"this_track_performance_mix": what}})
}

fn absolute(owner: Value, parameter: &str) -> Value {
    json!({"absolute": {"owner": owner, "parameter": {"native": parameter}}})
}

fn cutoff(filter: &str) -> Value {
    absolute(json!({"node": filter}), "cutoff")
}

fn key(snapshot: &ProjectSnapshot) -> Result<Audition, Box<dyn std::error::Error>> {
    let instrument = snapshot.document().data().instruments[0].id;
    let mut key = Audition::prepare(
        snapshot,
        instrument,
        MidiNote::new(60)?,
        RATE,
        LiveControls::On,
    )?;
    key.press()?;
    Ok(key)
}

fn held(key: &mut Audition, blocks: usize) -> Result<Vec<[f32; 2]>, Box<dyn std::error::Error>> {
    let mut all = Vec::new();
    for _ in 0..blocks {
        let mut block = [[0.0; 2]; 256];
        key.render(block.as_flattened_mut())?;
        all.extend(block);
    }
    Ok(all)
}

/// About half a second of a held key, which plays everything that it should.
fn heard(source: &[u8], grids: &[Value]) -> Result<Vec<[f32; 2]>, Box<dyn std::error::Error>> {
    let mut key = key(&song(source, grids, |_| {})?.snapshot())?;
    assert_eq!(key.live_warning(), None);
    held(&mut key, 100)
}

fn most(a: &[[f32; 2]], b: &[[f32; 2]]) -> f32 {
    assert_eq!(a.len(), b.len());
    let pairs = a.as_flattened().iter().zip(b.as_flattened());
    pairs.fold(0.0, |most, (a, b)| most.max((a - b).abs()))
}

fn level(samples: &[[f32; 2]]) -> f32 {
    let samples = samples.as_flattened().iter();
    samples.fold(0.0, |peak, value| peak.max(value.abs()))
}

#[test]
fn a_key_hears_what_moves_its_instrument_its_track_and_the_master() -> Test {
    let plain = heard(RETURNS, &[])?;
    let beat = json!({"transport": {"source": "beat_phase"}});
    for (name, grid) in [
        ("filter", grid(100, &[], &beat, &cutoff("23"), -0.9)),
        (
            "channel",
            grid(
                100,
                &[],
                &lfo(),
                &absolute(json!({"channel": "7"}), "pan"),
                0.9,
            ),
        ),
        (
            "trim",
            grid(
                100,
                &[],
                &constant(),
                &absolute(json!({"instance": "5"}), "trim"),
                -0.5,
            ),
        ),
        (
            "track",
            grid(100, &[10], &lfo(), &this_track("volume"), -0.5),
        ),
        (
            "named track",
            grid(
                100,
                &[],
                &lfo(),
                &absolute(json!({"track": "10"}), "pan"),
                0.9,
            ),
        ),
        (
            "master",
            grid(
                100,
                &[],
                &lfo(),
                &absolute(json!({"bus": "3"}), "volume"),
                -0.9,
            ),
        ),
    ] {
        let moved = heard(RETURNS, &[grid])?;
        assert!(most(&plain, &moved) > 0.01, "{name}");
    }
    Ok(())
}

/// Where the fader of the track stands is not heard, also when a grid moves it.
#[test]
fn a_grid_on_the_track_leaves_the_level_of_a_key() -> Test {
    let still = [grid(100, &[10], &constant(), &this_track("volume"), 0.0)];
    let quiet = song(RETURNS, &still, |data| {
        let perty_project::document::Track::Instrument(track) = &mut data.tracks[0] else {
            panic!("an instrument track");
        };
        track.mix.volume = 0.1_f32.try_into().unwrap();
        track.mix.mute = true;
    })?;
    let heard_quiet = held(&mut key(&quiet.snapshot())?, 100)?;
    assert!(level(&heard_quiet) > 0.01);
    assert!(most(&heard_quiet, &heard(RETURNS, &[])?) < 1e-6);
    Ok(())
}

/// What a grid does elsewhere is left out without a message, and the rest of it plays.
#[test]
fn what_is_not_heard_with_a_key_is_left_out_quietly() -> Test {
    let other_track = |data: &mut ProjectCandidate| {
        let mut track = serde_json::to_value(&data.tracks[0]).unwrap();
        track["instrument"]["id"] = json!("90");
        track["instrument"]["instrument"] = Value::Null;
        (data.tracks).push(serde_json::from_str(&track.to_string()).unwrap());
    };
    let on_return = absolute(json!({"bus": "12"}), "volume");
    let tap = json!({"audio_tap": {"source": {"point":
        {"owner": {"bus": "12"}, "position": "post_fader"}}}});
    // This one could not run in a song either, but it is not about this instrument.
    let broken = json!({"midi_cc": {"version": 2, "cc": 1, "channel": {"channel_request": 3}}});
    let away = [
        grid(100, &[], &lfo(), &on_return, -0.9),
        grid(110, &[90], &lfo(), &this_track("volume"), -0.9),
        grid(120, &[], &tap, &cutoff("23"), -0.9),
        grid(130, &[90], &broken, &this_track("pan"), 0.9),
    ];
    let song = song(RETURNS, &away, other_track)?;
    let mut alone = key(&song.snapshot())?;
    assert_eq!(alone.live_warning(), None);
    let plain = heard(RETURNS, &[])?;
    assert_eq!(held(&mut alone, 100)?, plain);

    let mut both = grid(100, &[], &lfo(), &on_return, -0.9);
    let target = json!({"id": "104", "description": "", "config": {"target": {
        "target": cutoff("23"), "amount": -0.9, "combine": "add"}}});
    let edge = json!({"id": "105",
        "from": {"node": "101", "port": "out"}, "to": {"node": "104", "port": "in"}});
    both["nodes"].as_array_mut().ok_or("nodes")?.push(target);
    both["edges"].as_array_mut().ok_or("edges")?.push(edge);
    assert!(most(&heard(RETURNS, &[both])?, &plain) > 0.01);
    Ok(())
}

#[test]
fn a_part_that_belongs_to_the_key_and_cannot_play_is_named() -> Test {
    let broken = json!({"midi_cc": {"version": 2, "cc": 1, "channel": {"channel_request": 3}}});
    let song = song(
        RETURNS,
        &[grid(100, &[], &broken, &cutoff("23"), 0.5)],
        |_| {},
    )?;
    let key = key(&song.snapshot())?;
    let warning = key.live_warning().ok_or("no warning")?;
    assert!(
        warning.contains("can only listen to all MIDI channels"),
        "{warning}"
    );

    let pitch = json!({"relative": "this_track_pitch"});
    let song = self::song(RETURNS, &[grid(100, &[10], &lfo(), &pitch, 0.5)], |_| {})?;
    let key = self::key(&song.snapshot())?;
    let warning = key.live_warning().ok_or("no warning")?;
    assert!(warning.contains("track pitch"), "{warning}");
    Ok(())
}

/// A new tap listens to the master after its effects, also where there are none.
#[test]
fn an_audio_tap_hears_the_instrument_and_the_master() -> Test {
    let plain = heard(PLAIN, &[])?;
    for (owner, position) in [
        (json!({"bus": "3"}), "post_effects"),
        (json!({"bus": "3"}), "pre_effects"),
        (json!({"bus": "3"}), "post_fader"),
        (json!({"channel": "7"}), "post_effects"),
    ] {
        let tap = json!({"audio_tap": {"source": {"point":
            {"owner": owner, "position": position}}}});
        let moved = heard(PLAIN, &[grid(100, &[], &tap, &cutoff("21"), -0.9)])?;
        assert!(most(&plain, &moved) > 0.01, "{owner} {position}");
    }
    Ok(())
}

/// A key does not say which track it is for, so the first one with a moving mix is heard.
#[test]
fn a_grid_on_the_second_track_of_an_instrument_is_heard() -> Test {
    let second = |data: &mut ProjectCandidate| {
        let mut track = serde_json::to_value(&data.tracks[0]).unwrap();
        track["instrument"]["id"] = json!("90");
        (data.tracks).push(serde_json::from_str(&track.to_string()).unwrap());
    };
    let pan = |tracks: &[u32]| {
        let song = song(
            RETURNS,
            &[grid(100, tracks, &lfo(), &this_track("pan"), 0.9)],
            second,
        )?;
        held(&mut key(&song.snapshot())?, 100)
    };
    let plain = heard(RETURNS, &[])?;
    let second_only = pan(&[90])?;
    assert!(most(&plain, &second_only) > 0.01);
    assert_eq!(pan(&[10, 90])?, second_only);

    // A target without a cable moves nothing, so it does not choose the track.
    let mut loose = grid(110, &[10], &lfo(), &this_track("volume"), 0.9);
    loose["edges"] = json!([]);
    let wired = grid(100, &[90], &lfo(), &this_track("pan"), 0.9);
    let song = song(RETURNS, &[loose, wired], second)?;
    assert_eq!(held(&mut key(&song.snapshot())?, 100)?, second_only);
    Ok(())
}

fn set_amount(
    core: &mut ApplicationCore,
    amount: &str,
) -> Result<ProjectSnapshot, Box<dyn std::error::Error>> {
    let edit = ProjectOperation::SetGridField {
        node: NodeId::try_from(102)?,
        change: FieldChange::new("/amount", amount)?,
    };
    let revision = core.snapshot().revision().expected();
    let edited = core.execute(revision, AtomicEdit::single(edit))?;
    assert_eq!(edited.effect(), OperationEffect::Complete);
    Ok(core.snapshot())
}

#[test]
fn the_amount_of_a_target_changes_under_a_held_key() -> Test {
    let mut core = song(
        PLAIN,
        &[grid(100, &[], &wheel(), &cutoff("21"), 0.0)],
        |_| {},
    )?;
    let mut key = key(&core.snapshot())?;
    let turned = MidiExpression::from_bytes([0xb0, 1, 127]).ok_or("no controller")?;
    key.expression(turned)?;
    let open = level(&held(&mut key, 100)?[20_000..]);
    let plan = key.plan().id();
    key.change_settings(&set_amount(&mut core, "-1.0")?)?;
    // The same program plays on, so the key does not start again.
    assert_eq!(key.plan().id(), plan);
    let closed = level(&held(&mut key, 100)?[20_000..]);
    assert!(closed < open * 0.5, "{open} {closed}");
    Ok(())
}

fn cut_cable(core: &mut ApplicationCore) -> Result<ProjectSnapshot, Box<dyn std::error::Error>> {
    let edit = ProjectOperation::Grid(GridEdit::Disconnect {
        graph: GraphId::try_from(110)?,
        edge: EdgeId::try_from(113)?,
    });
    let revision = core.snapshot().revision().expected();
    let edited = core.execute(revision, AtomicEdit::single(edit))?;
    assert_eq!(edited.effect(), OperationEffect::Complete);
    Ok(core.snapshot())
}

/// A cable makes a new program. The wheel is not turned again, so it has to stay.
#[test]
fn a_controller_stays_where_it_was_when_a_cable_is_removed() -> Test {
    let grids = [
        grid(100, &[], &wheel(), &cutoff("21"), -1.0),
        grid(110, &[10], &lfo(), &this_track("pan"), 0.9),
    ];
    let turned = MidiExpression::from_bytes([0xb0, 1, 127]).ok_or("no controller")?;

    let mut core = song(PLAIN, &grids, |_| {})?;
    let mut key = key(&core.snapshot())?;
    let open = level(&held(&mut key, 100)?[20_000..]);
    key.expression(turned)?;
    let _ = held(&mut key, 100)?;
    let plan = key.plan().id();
    key.change_settings(&cut_cable(&mut core)?)?;
    assert_ne!(key.plan().id(), plan);
    let closed = level(&held(&mut key, 100)?[20_000..]);
    assert!(closed > 0.0 && closed < open * 0.5, "{open} {closed}");

    let mut core = song(PLAIN, &grids, |_| {})?;
    let start = core.snapshot();
    let data = start.document().data();
    let (pattern, instrument) = (data.patterns[0].id, data.instruments[0].id);
    let mut looped = PatternLoopPlayback::prepare_pattern(&start, pattern, instrument, RATE)?;
    assert!(looped.monitor_expression(turned)?);
    let closed = looped_level(&mut looped, 400)?;
    let _ = looped.apply_snapshot_update(&start, &cut_cable(&mut core)?)?;
    let _ = looped_level(&mut looped, 20)?;
    let after = looped_level(&mut looped, 400)?;
    assert!(after > 0.0 && after < closed * 1.5, "{closed} {after}");
    Ok(())
}

fn looped_level(
    looped: &mut PatternLoopPlayback,
    blocks: usize,
) -> Result<f32, Box<dyn std::error::Error>> {
    let mut peak = 0.0_f32;
    for _ in 0..blocks {
        let mut block = [[0.0; 2]; 256];
        let _progress = looped.render(block.as_flattened_mut())?;
        peak = peak.max(level(&block));
    }
    Ok(peak)
}

#[test]
fn a_loop_hears_its_grids_and_plays_on_while_they_are_edited() -> Test {
    let target = this_track("pan");
    let mut core = song(PLAIN, &[grid(100, &[10], &lfo(), &target, 0.0)], |_| {})?;
    let start = core.snapshot();
    let data = start.document().data();
    let (pattern, instrument) = (data.patterns[0].id, data.instruments[0].id);
    let mut looped = PatternLoopPlayback::prepare_pattern(&start, pattern, instrument, RATE)?;
    let side = |looped: &mut PatternLoopPlayback, blocks| {
        let (mut apart, mut peak) = (0.0_f32, 0.0_f32);
        for _ in 0..blocks {
            let mut block = [[0.0; 2]; 256];
            let _progress = looped.render(block.as_flattened_mut())?;
            for [left, right] in block {
                apart = apart.max((left - right).abs());
                peak = peak.max(left.abs());
            }
        }
        Ok::<_, Box<dyn std::error::Error>>((apart, peak))
    };
    let (apart, peak) = side(&mut looped, 200)?;
    assert!(apart < 1e-6 && peak > 0.01, "{apart} {peak}");
    let edited = set_amount(&mut core, "0.9")?;
    let report = looped.apply_snapshot_update(&start, &edited)?;
    assert_eq!(report.outcome, PatternUpdateOutcome::EditorOnlyNoOp);
    while looped.clock().producer_position()?.pass().as_u64() < 2 {
        let _ = side(&mut looped, 50)?;
    }
    let (apart, _) = side(&mut looped, 400)?;
    assert!(apart > 0.01, "{apart}");
    Ok(())
}
