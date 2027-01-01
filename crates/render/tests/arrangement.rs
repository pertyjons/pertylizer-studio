use perty_core::units::{DeviceSampleRate, Gain};
use perty_project::{
    archive::{self, ArchiveLimits, DecodedArchive},
    authoring::revision::{OpenInstanceCount, OpenInstanceRegistry},
    format::SemanticProjectDigest,
};
use perty_render::owned_patch::jobs::Dial;
use perty_render::owned_patch::jobs::{arrangement_end, inspect_arrangement};
use std::io::Cursor;

#[test]
fn production_compiler_prepares_the_bundled_song_at_two_rates_and_reports_empty_arrangements() {
    let source = include_bytes!("../../../fixtures/native-projects/subtractive-voice.ptz.zip");
    let DecodedArchive::Native {
        document, assets, ..
    } = archive::decode(&mut Cursor::new(source), ArchiveLimits::DEFAULT).unwrap()
    else {
        panic!("expected native project")
    };
    let digest = SemanticProjectDigest::of(&document).unwrap();
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(2));
    let mut candidate = document.into_candidate();
    let song = registry
        .open(candidate.clone(), assets.clone())
        .unwrap()
        .snapshot();
    assert!(arrangement_end(&song).unwrap().as_u64() > 0);
    for rate in [DeviceSampleRate::CD_QUALITY, DeviceSampleRate::DVD_QUALITY] {
        inspect_arrangement(&song, rate).unwrap();
        assert_eq!(SemanticProjectDigest::of(song.document()).unwrap(), digest);
    }
    candidate.placements.clear();
    let empty = registry.open(candidate, assets).unwrap().snapshot();
    assert!(
        inspect_arrangement(&empty, DeviceSampleRate::DVD_QUALITY)
            .unwrap_err()
            .to_string()
            .contains("no placed patterns")
    );
}

#[test]
fn unplaced_instrument_admits_the_full_preview_budget_and_releases() {
    use perty_core::midi::MidiNote;
    use perty_project::document::StealingStrategy;
    use perty_render::owned_patch::jobs::audition::{Audition, LiveControls};
    let source = include_bytes!("../../../fixtures/native-projects/subtractive-voice.ptz.zip");
    let DecodedArchive::Native {
        document, assets, ..
    } = archive::decode(&mut Cursor::new(source), ArchiveLimits::DEFAULT).unwrap()
    else {
        panic!("native project")
    };
    let mut candidate = document.into_candidate();
    candidate.placements.clear();
    candidate.tracks.clear();
    let instrument = &mut candidate.instruments[0];
    instrument.performance.stealing_strategy = StealingStrategy::None;
    let id = instrument.id;
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(1));
    let snapshot = registry.open(candidate, assets).unwrap().snapshot();
    let mut audition = Audition::prepare(
        &snapshot,
        id,
        MidiNote::new(69).unwrap(),
        DeviceSampleRate::DVD_QUALITY,
        LiveControls::Off,
    )
    .unwrap();
    assert_eq!(audition.voices().get(), 8);
    let mut samples = [0.; 512];
    audition.press().unwrap();
    audition.render(&mut samples).unwrap();
    assert!(samples.iter().any(|v| *v != 0.));
    audition.release().unwrap();
    audition.render(&mut samples).unwrap();
    assert!(audition.released());
}

#[test]
fn arrangement_preview_inverts_tempo_ramps() -> Result<(), Box<dyn std::error::Error>> {
    use perty_engine::time::FrameCount;
    use perty_project::{
        automation::SongTick,
        transport::{TempoChange, TempoShape},
    };
    use perty_render::owned_patch::jobs::ArrangementPreview;
    let source = include_bytes!("../../../fixtures/native-projects/subtractive-voice.ptz.zip");
    let DecodedArchive::Native {
        document, assets, ..
    } = archive::decode(&mut Cursor::new(source), ArchiveLimits::DEFAULT)?
    else {
        return Err("native project".into());
    };
    let mut candidate = document.into_candidate();
    let quarter = SongTick::TICKS_PER_QUARTER;
    candidate.transport.tempo_changes = vec![
        TempoChange {
            at: SongTick::new(0),
            bpm: 120.0.try_into()?,
            shape: TempoShape::LinearPeriod,
        },
        TempoChange {
            at: SongTick::new(quarter),
            bpm: 60.0.try_into()?,
            shape: TempoShape::Step,
        },
    ];
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(1));
    let song = registry.open(candidate, assets)?.snapshot();
    let preview = ArrangementPreview::prepare(&song, DeviceSampleRate::DVD_QUALITY, || false)?
        .ok_or("cancelled")?;
    // The period rises from 0.5 to 1 second per quarter. The first half
    // averages 0.625 s per quarter and the whole ramp averages 0.75 s.
    for (tick, frame) in [(quarter / 2, 15_000), (quarter, 36_000)] {
        assert_eq!(preview.position(FrameCount::new(frame))?.as_u64(), tick);
        assert_eq!(preview.frame(SongTick::new(tick))?.as_u64(), frame);
        assert_eq!(
            preview.position(FrameCount::new(frame - 1))?.as_u64(),
            tick - 1
        );
    }
    Ok(())
}

#[test]
fn streaming_arrangement_matches_preview_and_supports_seek_and_loop()
-> Result<(), Box<dyn std::error::Error>> {
    use perty_project::automation::SongTick;
    use perty_render::owned_patch::jobs::{ArrangementPlayback, ArrangementPreview};

    let source = include_bytes!("../../../fixtures/native-projects/subtractive-voice.ptz.zip");
    let DecodedArchive::Native {
        document, assets, ..
    } = archive::decode(&mut Cursor::new(source), ArchiveLimits::DEFAULT)?
    else {
        return Err("native project".into());
    };
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(1));
    let song = registry.open(document.into_candidate(), assets)?.snapshot();
    let rate = DeviceSampleRate::DVD_QUALITY;

    let preview = ArrangementPreview::prepare(&song, rate, || false)?.ok_or("cancelled")?;
    let mut live = ArrangementPlayback::prepare(&song, rate)?;

    // Reject odd-length stereo buffer before advancing playback.
    let mut odd = [0.0f32; 3];
    assert!(live.render(&mut odd, false).is_err());

    // Stream the full pass in Studio's non-quantum 240-frame blocks and compare bit-for-bit.
    let mut streamed = Vec::new();
    let mut block = [0.0f32; 240 * 2];
    let mut finished = false;
    let mut finish_position = None;
    for _ in 0..2000 {
        let progress = live.render(&mut block, false)?;
        streamed.extend_from_slice(&block);
        if progress.finished {
            finished = true;
            finish_position = Some(progress.position);
            break;
        }
    }
    assert!(finished, "non-looping arrangement must finish naturally");
    assert_eq!(
        finish_position,
        Some(live.end_tick()),
        "first finished render must report exact end_tick"
    );
    let after = live.render(&mut block, false)?;
    assert!(after.finished);
    assert_eq!(after.position, live.end_tick());
    let expected: Vec<f32> = preview
        .stereo()
        .iter()
        .flat_map(|pair| pair.iter().copied())
        .collect();
    assert!(streamed.len() >= expected.len());
    assert_eq!(&streamed[..expected.len()], expected.as_slice());
    live.stop()?;

    // Verify looping continues seamlessly past one full pass and supports mid-song seek.
    let mut looping = ArrangementPlayback::prepare(&song, rate)?;
    let frames_per_pass = looping.end_frame().as_u64();
    let mut rendered_frames = 0_u64;
    let mut wrapped_nonzero = false;
    while rendered_frames < frames_per_pass + 4800 {
        let progress = looping.render(&mut block, true)?;
        assert!(!progress.finished);
        if rendered_frames >= frames_per_pass && block.iter().any(|s| *s != 0.0) {
            wrapped_nonzero = true;
        }
        rendered_frames += 240;
    }
    assert!(wrapped_nonzero, "loop wrap must continue rendering audio");

    looping.seek(SongTick::new(0))?;
    let progress = looping.render(&mut block, true)?;
    assert!(!progress.finished);
    assert!(progress.position.as_u64() < looping.end_tick().as_u64());
    looping.stop()?;
    Ok(())
}

#[test]
fn streaming_arrangement_applies_live_parameters_and_running_replacement_with_last_valid_plan()
-> Result<(), Box<dyn std::error::Error>> {
    use perty_project::{
        graph::NodeDefinition, identity::NodeId, timeline::MixParameter, values::LinearGain,
    };
    use perty_render::owned_patch::jobs::{
        ArrangementPlayback, LiveParameterTarget, ParameterValue, ReplaceAttempt, ReplacementStatus,
    };
    use std::collections::BTreeMap;

    let source = include_bytes!("../../../fixtures/native-projects/subtractive-voice.ptz.zip");
    let DecodedArchive::Native {
        document, assets, ..
    } = archive::decode(&mut Cursor::new(source), ArchiveLimits::DEFAULT)?
    else {
        return Err("native project".into());
    };
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(4));
    let base_candidate = document.into_candidate();
    let filter_node = base_candidate.instruments[0]
        .patch
        .graph
        .nodes
        .iter()
        .find(|n| matches!(n.definition, NodeDefinition::Filter(_)))
        .map(|n| n.id)
        .ok_or("missing filter")?;
    let master_bus = base_candidate.master.id;
    let first_track = base_candidate
        .tracks
        .iter()
        .find_map(|t| match t {
            perty_project::document::Track::Instrument(track) => Some(track.id),
            _ => None,
        })
        .ok_or("missing instrument track")?;

    let song = registry
        .open(base_candidate.clone(), assets.clone())?
        .snapshot();
    let rate = DeviceSampleRate::DVD_QUALITY;

    let mut live = ArrangementPlayback::prepare(&song, rate)?;
    let mut reference = ArrangementPlayback::prepare(&song, rate)?;
    let cutoff_target = LiveParameterTarget::node_field(filter_node, "/cutoff");
    let master_target = LiveParameterTarget::MasterVolume { bus: master_bus };
    let track_vol_target = LiveParameterTarget::TrackMix {
        track: first_track,
        parameter: MixParameter::Volume,
    };
    assert!(live.has_live_target(&cutoff_target));
    assert!(live.has_live_target(&master_target));
    assert!(live.has_live_target(&track_vol_target));
    // TrackMix::Volume is a native UnitValue [0.0, 1.0]: values above 1.0 must be rejected.
    assert!(
        live.set_parameter(&track_vol_target, ParameterValue::new(1.5)?, Dial::Held)
            .is_err()
    );
    assert!(live.has_live_target(&LiveParameterTarget::NodeField {
        node: filter_node,
        path: "/resonance".to_owned(),
    }));

    // Render 2 blocks identically on both.
    let mut block = [0.0f32; 240 * 2];
    let mut ref_block = [0.0f32; 240 * 2];
    for _ in 0..2 {
        assert!(!live.render(&mut block, true)?.finished);
        assert!(!reference.render(&mut ref_block, true)?.finished);
        assert_eq!(block, ref_block);
    }

    // Live-edit master trim to 0.25 without recompiling and confirm audible attenuation.
    let version = live.set_parameter(&master_target, ParameterValue::new(0.25)?, Dial::Held)?;
    let mut differed = false;
    for _ in 0..4 {
        assert!(!live.render(&mut block, true)?.finished);
        assert!(!reference.render(&mut ref_block, true)?.finished);
        if block != ref_block {
            differed = true;
        }
    }
    assert!(differed, "live master trim edit must alter rendered audio");
    assert_eq!(live.applied_parameter(&master_target), Some(version));

    // Invalid project edit (empty placements) must fail replace_running while keeping incumbent alive!
    let mut broken = base_candidate.clone();
    broken.placements.clear();
    let broken_snap = registry.open(broken, assets.clone())?.snapshot();
    assert!(
        live.replace_running(&broken_snap, &BTreeMap::new())
            .is_err()
    );
    let progress = live.render(&mut block, true)?;
    assert!(!progress.finished);
    assert!(block.iter().any(|s| *s != 0.0));

    // Valid structural edit (change master trim & keep notes) with a seeded live override
    // must swap seamlessly across non-quantum 240-frame blocks.
    let mut edited = base_candidate;
    edited.master.volume = LinearGain::try_from(Gain::new(0.8)?)?;
    let edited_snap = registry.open(edited, assets)?.snapshot();
    let mut overrides = BTreeMap::new();
    overrides.insert(cutoff_target.clone(), ParameterValue::new(500.0)?);
    assert_eq!(
        live.replace_running(&edited_snap, &overrides)?,
        ReplaceAttempt::Queued
    );
    let mut installed = false;
    for _ in 0..4 {
        let progress = live.render(&mut block, true)?;
        if progress.replacement == Some(ReplacementStatus::Installed) {
            installed = true;
            break;
        }
    }
    assert!(installed, "running replacement must install cleanly");
    assert!(live.applied_parameter(&cutoff_target).is_some());
    // Unknown node target refuses cleanly without faulting playback.
    assert!(
        live.set_parameter(
            &LiveParameterTarget::node_field(NodeId::try_from(999_999)?, "/cutoff"),
            ParameterValue::new(1000.0)?,
            Dial::Held
        )
        .is_err()
    );
    live.stop()?;
    reference.stop()?;
    Ok(())
}

#[test]
fn a_new_tempo_keeps_the_beat_that_is_playing() -> Result<(), Box<dyn std::error::Error>> {
    use perty_project::automation::SongTick;
    use perty_render::owned_patch::jobs::{ArrangementPlayback, ReplaceAttempt, ReplacementStatus};
    use std::collections::BTreeMap;

    let source = include_bytes!("../../../fixtures/native-projects/subtractive-voice.ptz.zip");
    let DecodedArchive::Native {
        document, assets, ..
    } = archive::decode(&mut Cursor::new(source), ArchiveLimits::DEFAULT)?
    else {
        return Err("native project".into());
    };
    let candidate = document.into_candidate();
    assert_eq!(candidate.transport.default_tempo.as_f64(), 120.0);
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(3));
    let song = registry.open(candidate.clone(), assets.clone())?.snapshot();
    let quarter = SongTick::TICKS_PER_QUARTER;
    for bpm in [60.0, 240.0] {
        let mut live = ArrangementPlayback::prepare(&song, DeviceSampleRate::DVD_QUALITY)?;
        let mut block = [0.0_f32; 240 * 2];
        // A block is 5 ms, so 220 of them pass two beats and a bit.
        let mut before = 0;
        for _ in 0..220 {
            before = live.render(&mut block, false)?.position.as_u64();
        }
        assert!((2 * quarter..3 * quarter).contains(&before), "{before}");

        let mut faster = candidate.clone();
        faster.transport.default_tempo = bpm.try_into()?;
        let next = registry.open(faster, assets.clone())?.snapshot();
        let queued = live.replace_running(&next, &BTreeMap::new())?;
        assert_eq!(queued, ReplaceAttempt::Queued);
        let progress = live.render(&mut block, false)?;
        assert_eq!(progress.replacement, Some(ReplacementStatus::Installed));
        // One block is at most 20 ticks at 240 BPM.
        let after = progress.position.as_u64();
        assert!((before..=before + 20).contains(&after), "{before} {after}");

        for _ in 0..40 {
            before = live.render(&mut block, false)?.position.as_u64();
        }
        // A fifth of a second at the new tempo.
        let expected = after + (bpm as u64) * quarter / 300;
        assert!(before.abs_diff(expected) <= 2, "{before} {expected}");
        live.stop()?;
    }
    Ok(())
}

#[test]
fn a_new_tempo_change_behind_the_playhead_keeps_the_beat() -> Result<(), Box<dyn std::error::Error>>
{
    use perty_project::{
        automation::SongTick,
        transport::{TempoChange, TempoShape},
    };
    use perty_render::owned_patch::jobs::{ArrangementPlayback, ReplaceAttempt};
    use std::collections::BTreeMap;

    let source = include_bytes!("../../../fixtures/native-projects/subtractive-voice.ptz.zip");
    let DecodedArchive::Native {
        document, assets, ..
    } = archive::decode(&mut Cursor::new(source), ArchiveLimits::DEFAULT)?
    else {
        return Err("native project".into());
    };
    let mut candidate = document.into_candidate();
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(2));
    let song = registry.open(candidate.clone(), assets.clone())?.snapshot();
    let quarter = SongTick::TICKS_PER_QUARTER;
    let change = |at, bpm: f64, shape| -> Result<_, Box<dyn std::error::Error>> {
        Ok(TempoChange {
            at: SongTick::new(at),
            bpm: bpm.try_into()?,
            shape,
        })
    };
    // A ramp from the start, and the tempo after it, which is twice the old one.
    candidate.transport.tempo_changes = vec![
        change(0, 60.0, TempoShape::LinearPeriod)?,
        change(quarter, 240.0, TempoShape::Step)?,
    ];
    let changed = registry.open(candidate, assets)?.snapshot();
    let mut live = ArrangementPlayback::prepare(&song, DeviceSampleRate::DVD_QUALITY)?;
    let mut block = [0.0_f32; 240 * 2];
    let mut before = 0;
    for _ in 0..220 {
        before = live.render(&mut block, false)?.position.as_u64();
    }
    assert!(before > 2 * quarter, "{before}");
    let queued = live.replace_running(&changed, &BTreeMap::new())?;
    assert_eq!(queued, ReplaceAttempt::Queued);
    let after = live.render(&mut block, false)?.position.as_u64();
    assert!((before..=before + 20).contains(&after), "{before} {after}");
    let mut last = after;
    for _ in 0..40 {
        last = live.render(&mut block, false)?.position.as_u64();
    }
    // A fifth of a second at 240 BPM.
    let expected = after + 240 * quarter / 300;
    assert!(last.abs_diff(expected) <= 2, "{last} {expected}");
    live.stop()?;
    Ok(())
}

#[test]
fn audition_exposes_and_applies_general_live_parameters_beyond_cutoff()
-> Result<(), Box<dyn std::error::Error>> {
    use perty_core::midi::MidiNote;
    use perty_project::{document::StealingStrategy, graph::NodeDefinition};
    use perty_render::owned_patch::jobs::{
        LiveParameterTarget, ParameterValue,
        audition::{Audition, LiveControls},
    };

    let source = include_bytes!("../../../fixtures/native-projects/subtractive-voice.ptz.zip");
    let DecodedArchive::Native {
        document, assets, ..
    } = archive::decode(&mut Cursor::new(source), ArchiveLimits::DEFAULT)?
    else {
        return Err("native project".into());
    };
    let mut candidate = document.into_candidate();
    candidate.placements.clear();
    candidate.tracks.clear();
    candidate.instruments[0].performance.stealing_strategy = StealingStrategy::None;
    let inst_id = candidate.instruments[0].id;
    let amp_node = candidate.instruments[0]
        .patch
        .graph
        .nodes
        .iter()
        .find(|n| matches!(n.definition, NodeDefinition::Amplifier(_)))
        .map(|n| n.id)
        .ok_or("missing amplifier")?;
    let filter_node = candidate.instruments[0]
        .patch
        .graph
        .nodes
        .iter()
        .find(|n| matches!(n.definition, NodeDefinition::Filter(_)))
        .map(|n| n.id)
        .ok_or("missing filter")?;

    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(1));
    let snapshot = registry.open(candidate, assets)?.snapshot();
    let mut audition = Audition::prepare(
        &snapshot,
        inst_id,
        MidiNote::new(69)?,
        DeviceSampleRate::DVD_QUALITY,
        LiveControls::On,
    )?;

    let res_target = LiveParameterTarget::NodeField {
        node: filter_node,
        path: "/resonance".to_owned(),
    };
    let amp_level_target = LiveParameterTarget::NodeField {
        node: amp_node,
        path: "/level".to_owned(),
    };
    assert!(audition.has_live_target(&res_target));
    assert!(audition.has_live_target(&amp_level_target));

    audition.press()?;
    let mut pcm = [0.0f32; 240 * 2];
    audition.render(&mut pcm)?;
    let peak_before = pcm.iter().map(|s| s.abs()).fold(0.0f32, f32::max);
    assert!(peak_before > 0.0);

    // Drop amplifier level to 0.0 live without restarting the voice.
    let v_res = audition.set_parameter(&res_target, ParameterValue::new(0.7)?, Dial::Held)?;
    let v_amp = audition.set_parameter(&amp_level_target, ParameterValue::new(0.0)?, Dial::Held)?;
    for _ in 0..4 {
        audition.render(&mut pcm)?;
    }
    let peak_after = pcm.iter().map(|s| s.abs()).fold(0.0f32, f32::max);
    assert_eq!(audition.applied_parameter(&res_target), Some(v_res));
    assert_eq!(audition.applied_parameter(&amp_level_target), Some(v_amp));
    assert!(peak_after < peak_before * 0.05);
    audition.interrupt()?;
    Ok(())
}

#[test]
fn streaming_arrangement_preserves_seeks_intervening_edits_and_monotonic_versions()
-> Result<(), Box<dyn std::error::Error>> {
    use perty_project::{automation::SongTick, identity::NodeId, values::LinearGain};
    use perty_render::owned_patch::jobs::{
        ArrangementPlayback, LiveParameterTarget, ParameterValue, ReplaceAttempt, ReplacementStatus,
    };
    use std::collections::BTreeMap;

    let source = include_bytes!("../../../fixtures/native-projects/subtractive-voice.ptz.zip");
    let DecodedArchive::Native {
        document, assets, ..
    } = archive::decode(&mut Cursor::new(source), ArchiveLimits::DEFAULT)?
    else {
        return Err("native project".into());
    };
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(4));
    let snapshot = registry
        .open(document.clone().into_candidate(), assets.clone())?
        .snapshot();
    let master_target = LiveParameterTarget::MasterVolume {
        bus: snapshot.document().data().master.id,
    };

    // 1. Seek immediately after `prepare` (while initial Play is outstanding) and coalesce rapid
    //    scrubs; playback must jump to the latest requested tick instead of discarding the seek.
    let mut live = ArrangementPlayback::prepare(&snapshot, DeviceSampleRate::DVD_QUALITY)?;
    let end_tick = live.end_tick().as_u64();
    assert!(end_tick > 960);
    live.seek(SongTick::new(240))?;
    live.seek(SongTick::new(end_tick / 2))?;
    let mut block = [0.0f32; 240 * 2];
    let _ = live.render(&mut block, true)?;
    let progress = live.render(&mut block, true)?;
    assert!(
        progress.position.as_u64() >= end_tick / 2,
        "immediate/coalesced seek was lost: position={}",
        progress.position.as_u64()
    );

    // 2. Out-of-domain override on an existing target fails cleanly without corrupting incumbent
    //    state or consuming replacement credits; removed targets are ignored cleanly.
    let mut invalid_overrides = BTreeMap::new();
    invalid_overrides.insert(master_target.clone(), ParameterValue::new(-1.0)?);
    assert!(live.replace_running(&snapshot, &invalid_overrides).is_err());

    // 3. Monotonic parameter versions across replacement + intervening edit while queued (!fading)
    //    survives installation and confirms with the exact monotonic version returned.
    let v1 = live.set_parameter(&master_target, ParameterValue::new(0.7)?, Dial::Held)?;
    let _ = live.render(&mut block, true)?;
    assert_eq!(live.applied_parameter(&master_target), Some(v1));

    let mut edited = document.clone().into_candidate();
    edited.master.volume = LinearGain::try_from(Gain::new(0.8)?)?;
    let edited_snapshot = registry.open(edited, assets.clone())?.snapshot();

    let mut seed_overrides = BTreeMap::new();
    seed_overrides.insert(master_target.clone(), ParameterValue::new(0.6)?);
    seed_overrides.insert(
        LiveParameterTarget::node_field(NodeId::try_from(999_999)?, "/cutoff"),
        ParameterValue::new(1000.0)?,
    );
    assert_eq!(
        live.replace_running(&edited_snapshot, &seed_overrides)?,
        ReplaceAttempt::Queued
    );
    // Intervening edit while queued (before boundary): version must stay strictly greater than
    // both v1 and the internally seeded version, and must NOT confirm on the incumbent before
    // the successor installs.
    let v_queued = live.set_parameter(&master_target, ParameterValue::new(0.25)?, Dial::Held)?;
    assert!(v_queued > v1);
    assert_ne!(live.applied_parameter(&master_target), Some(v_queued));

    // Render one 240-frame block: fade completes at 64 frames and the remaining 176 frames run
    // through the ordinary successor loop, immediately applying `v_queued` within the same block!
    let progress = live.render(&mut block, true)?;
    assert_eq!(progress.replacement, Some(ReplacementStatus::Installed));
    assert_eq!(live.applied_parameter(&master_target), Some(v_queued));

    // 4. Intervening edit during a split mid-fade (32 frames into the 64-frame fade) also targets
    //    the successor cleanly and keeps versions monotonic.
    let mut edited2 = document.clone().into_candidate();
    edited2.master.volume = LinearGain::try_from(Gain::new(0.9)?)?;
    let edited2_snapshot = registry.open(edited2, assets.clone())?.snapshot();
    // Advance until boundary has non-zero carry or zero carry; queue replacement.
    let _ = live.render(&mut [0.0f32; 32 * 2], true)?;
    assert_eq!(
        live.replace_running(&edited2_snapshot, &BTreeMap::new())?,
        ReplaceAttempt::Queued
    );
    // Drain the 32 carry frames to cross the boundary and enter the first 32 frames of fade.
    let mut half_fade = [0.0f32; 64 * 2];
    let p_mid = live.render(&mut half_fade, true)?;
    assert_eq!(p_mid.replacement, None);
    let v_mid_fade = live.set_parameter(&master_target, ParameterValue::new(0.1)?, Dial::Held)?;
    assert!(v_mid_fade > v_queued);
    let p_done = live.render(&mut block, true)?;
    assert_eq!(p_done.replacement, Some(ReplacementStatus::Installed));
    assert_eq!(live.applied_parameter(&master_target), Some(v_mid_fade));

    // 5. Live override (MasterVolume = 0.0) survives BOTH seek and loop wrap without reverting,
    //    checked across EVERY block from block 0 through a full pass and wrap, AND an edit
    //    followed immediately by seek before rendering still confirms its caller version!
    let v_zero = live.set_parameter(&master_target, ParameterValue::new(0.0)?, Dial::Held)?;
    // Settle the live override onto the incumbent before seeking so block 0 is already silent.
    let _ = live.render(&mut block, true)?;
    let _ = live.render(&mut block, true)?;
    assert_eq!(live.applied_parameter(&master_target), Some(v_zero));
    live.seek(SongTick::new(0))?;
    let frames_per_pass = live.end_frame().as_u64();
    let blocks_to_check = usize::try_from((frames_per_pass + 4800) / 240).unwrap_or(100);
    let mut max_after_seek = 0.0f32;
    for _ in 0..blocks_to_check {
        let _ = live.render(&mut block, true)?;
        let block_peak = block.iter().map(|s| s.abs()).fold(0.0f32, f32::max);
        max_after_seek = max_after_seek.max(block_peak);
    }
    assert!(
        max_after_seek < 1e-5,
        "live master=0.0 override was clobbered by seek or loop wrap (peak={max_after_seek})"
    );
    // Caller-visible version remains `v_zero` across seek and loop wrap (no internal version leak).
    assert_eq!(live.applied_parameter(&master_target), Some(v_zero));
    // Publishing a new edit and seeking immediately before rendering still confirms that exact version.
    let v_before_seek =
        live.set_parameter(&master_target, ParameterValue::new(0.4)?, Dial::Held)?;
    live.seek(SongTick::new(0))?;
    let _ = live.render(&mut block, true)?;
    let _ = live.render(&mut block, true)?;
    assert_eq!(live.applied_parameter(&master_target), Some(v_before_seek));
    live.stop()?;

    // 6. Non-quantum-aligned arrangement loops with exact `end_frame` period (zero drift).
    let mut odd_tempo = document.into_candidate();
    // 117 BPM at 48 kHz produces a non-64-divisible bar length.
    odd_tempo.transport.tempo_changes = vec![perty_project::transport::TempoChange {
        at: SongTick::new(0),
        bpm: 117.0.try_into()?,
        shape: perty_project::transport::TempoShape::Step,
    }];
    let odd_snapshot = registry.open(odd_tempo, assets)?.snapshot();
    let mut exact_loop =
        ArrangementPlayback::prepare(&odd_snapshot, DeviceSampleRate::DVD_QUALITY)?;
    let pass_frames = usize::try_from(exact_loop.end_frame().as_u64())?;
    assert_ne!(
        pass_frames % 64,
        0,
        "test requires a non-quantum-aligned arrangement duration"
    );
    let mut capture = Vec::with_capacity((64 + pass_frames * 3 + 240) * 2);
    while capture.len() / 2 < 64 + pass_frames * 3 {
        let _ = exact_loop.render(&mut block, true)?;
        capture.extend_from_slice(&block);
    }
    // Pass 1 begins right after the 64-frame initial priming carry; Pass 2 begins at
    // `64 + pass_frames` and Pass 3 at `64 + 2 * pass_frames` with exact `pass_frames`
    // period (not rounded up to a multiple of 64). Compare Pass 2 vs Pass 3 (both include
    // the exact same wrap-around release tail) AND verify shifting by the quantum remainder
    // diverges strongly.
    let pass2_start = (64 + pass_frames) * 2;
    let pass3_start = (64 + pass_frames * 2) * 2;
    let compare_samples = 4096 * 2;
    let exact_diff = capture[pass2_start..pass2_start + compare_samples]
        .iter()
        .zip(&capture[pass3_start..pass3_start + compare_samples])
        .map(|(a, b)| (a - b).abs())
        .fold(0.0f32, f32::max);
    let drifted_offset = (64 - (pass_frames % 64)) * 2;
    let drifted_diff = capture[pass2_start..pass2_start + compare_samples]
        .iter()
        .zip(&capture[pass3_start + drifted_offset..pass3_start + drifted_offset + compare_samples])
        .map(|(a, b)| (a - b).abs())
        .fold(0.0f32, f32::max);
    assert!(
        exact_diff < 1e-3 && drifted_diff > exact_diff * 10.0,
        "non-quantum-aligned loop period drifted (exact_diff={exact_diff}, drifted_diff={drifted_diff}, period={pass_frames})"
    );
    exact_loop.stop()?;
    Ok(())
}

#[test]
fn large_multi_instrument_songs_prepare_and_stream_with_host_budgets()
-> Result<(), Box<dyn std::error::Error>> {
    use perty_render::owned_patch::jobs::ArrangementPlayback;

    // Neon Horizon (261 live targets) and Neuro F#m 174-extended (351 live targets) both
    // exceed the 128-tap / 128-session-event provisional defaults in `HostProfile::harness`.
    for (name, bytes) in [
        (
            "Neon Horizon",
            &include_bytes!("../../../assets/examples/native-projects/Neon Horizon.ptz.zip")[..],
        ),
        (
            "Neuro F#m 174-extended",
            &include_bytes!(
                "../../../assets/examples/native-projects/Neuro F#m 174-extended.ptz.zip"
            )[..],
        ),
    ] {
        let DecodedArchive::Native {
            document, assets, ..
        } = archive::decode(&mut Cursor::new(bytes), ArchiveLimits::DEFAULT)?
        else {
            panic!("expected native project for {name}");
        };
        let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(1));
        let snapshot = registry.open(document.into_candidate(), assets)?.snapshot();

        inspect_arrangement(&snapshot, DeviceSampleRate::DVD_QUALITY)?;
        let mut playback = ArrangementPlayback::prepare(&snapshot, DeviceSampleRate::DVD_QUALITY)?;
        assert!(
            playback.live_targets().count() > 128,
            "{name} should expose >128 live quantum-rate parameters"
        );
        let mut block = [0.0f32; 240 * 2];
        let _ = playback.render(&mut block, false)?;
        playback.stop()?;
    }
    Ok(())
}
