use super::super::MidiVelocityByte;
use super::*;
use perty_project::archive::{self, ArchiveLimits, DecodedArchive};

fn snapshot(max_voices: Option<u32>) -> ProjectSnapshot {
    snapshot_with(
        max_voices,
        perty_project::document::AllocationMode::Polyphonic,
    )
}

fn snapshot_with(
    max_voices: Option<u32>,
    allocation: perty_project::document::AllocationMode,
) -> ProjectSnapshot {
    let source =
        include_bytes!("../../../../../../fixtures/native-projects/subtractive-voice.ptz.zip");
    let DecodedArchive::Native {
        document, assets, ..
    } = archive::decode(&mut std::io::Cursor::new(source), ArchiveLimits::DEFAULT).unwrap()
    else {
        panic!("native project")
    };
    let mut candidate = document.into_candidate();
    let performance = &mut candidate.instruments[0].performance;
    performance.allocation_mode = allocation;
    performance.stealing_strategy = perty_project::document::StealingStrategy::None;
    if let Some(voices) = max_voices {
        performance.max_voices = voices.try_into().unwrap();
    }
    crate::tests::owned_patch_cases::capture(candidate, assets)
}

fn held(snapshot: &ProjectSnapshot) -> Audition {
    let mut plan = Audition::prepare(
        snapshot,
        snapshot.document().data().instruments[0].id,
        MidiNote::new(60).unwrap(),
        DeviceSampleRate::DVD_QUALITY,
        CutoffControls::Available,
    )
    .unwrap();
    plan.press().unwrap();
    plan
}

/// Renders whole quanta and returns the samples.
fn blocks(plan: &mut Audition, count: usize) -> Vec<f32> {
    let mut all = Vec::new();
    for _ in 0..count {
        let mut pcm = [0.; 512];
        plan.render(&mut pcm).unwrap();
        all.extend(pcm);
    }
    all
}

#[test]
fn chord_keys_sound_together_and_end_on_their_own() {
    let snapshot = snapshot(None);
    let [mut single, mut chord] = [held(&snapshot), held(&snapshot)];
    for note in [64, 67] {
        chord
            .add_key(
                MidiChannel::CH1,
                MidiNote::new(note).unwrap(),
                MidiVelocityByte::MAX,
            )
            .unwrap();
    }
    assert_ne!(blocks(&mut single, 20), blocks(&mut chord, 20));
    assert_eq!(chord.stream.holds().get(), 3);
    // The first key can go before the others, and come back.
    let first = MidiNote::new(60).unwrap();
    chord.drop_key(MidiChannel::CH1, first).unwrap();
    blocks(&mut chord, 1);
    assert_eq!(chord.stream.holds().get(), 2);
    chord
        .add_key(MidiChannel::CH1, first, MidiVelocityByte::MAX)
        .unwrap();
    chord
        .add_key(MidiChannel::CH1, first, MidiVelocityByte::MAX)
        .unwrap();
    blocks(&mut chord, 1);
    assert_eq!(chord.stream.holds().get(), 3);
    chord.release_keys().unwrap();
    blocks(&mut chord, 2);
    assert!(chord.released());
    // The same plan plays the next key.
    chord
        .press_key(MidiChannel::CH1, first, MidiVelocityByte::MAX)
        .unwrap();
    blocks(&mut chord, 1);
    chord.release().unwrap();
    blocks(&mut chord, 1);
    assert!(chord.released());
    // A sequencer that reuses the plan after a chord still learns of a lost note.
    chord
        .press_key(MidiChannel::CH1, first, MidiVelocityByte::MAX)
        .unwrap();
    chord
        .add_key(
            MidiChannel::CH1,
            MidiNote::new(64).unwrap(),
            MidiVelocityByte::MAX,
        )
        .unwrap();
    chord.release_keys().unwrap();
    blocks(&mut chord, 2);
    chord.sequence_edge(first, None).unwrap();
    assert!(chord.render(&mut [0.; 512]).is_err());
    single.interrupt().unwrap();
}

#[test]
fn a_chord_larger_than_the_voice_limit_keeps_playing_and_releases() {
    let snapshot = snapshot(Some(2));
    let mut plan = held(&snapshot);
    for note in 61..=66 {
        plan.add_key(
            MidiChannel::CH1,
            MidiNote::new(note).unwrap(),
            MidiVelocityByte::MAX,
        )
        .unwrap();
    }
    assert!(blocks(&mut plan, 4).iter().any(|sample| *sample != 0.));
    plan.release_keys().unwrap();
    blocks(&mut plan, 4);
    assert!(plan.released());
}

#[test]
fn keys_beyond_the_limit_are_refused_and_rapid_presses_drain() {
    let snapshot = snapshot(None);
    let mut plan = held(&snapshot);
    let notes: Vec<_> = (61..=76).map(|n| MidiNote::new(n).unwrap()).collect();
    let (last, fits) = notes.split_last().unwrap();
    for note in fits {
        plan.add_key(MidiChannel::CH1, *note, MidiVelocityByte::MAX)
            .unwrap();
    }
    assert!(
        plan.add_key(MidiChannel::CH1, *last, MidiVelocityByte::MAX)
            .is_err()
    );
    let mut refused = false;
    for _ in 0..200 {
        for note in fits {
            plan.drop_key(MidiChannel::CH1, *note).unwrap();
        }
        for note in fits {
            refused |= plan
                .add_key(MidiChannel::CH1, *note, MidiVelocityByte::MAX)
                .is_err();
        }
        assert!(plan.waiting.len() <= 64 + 15);
    }
    assert!(refused);
    plan.release_keys().unwrap();
    blocks(&mut plan, 12);
    assert!(plan.released());
}

#[test]
fn a_burst_of_keys_does_not_stop_a_mono_or_a_full_instrument() {
    use perty_project::document::AllocationMode::{Mono, Polyphonic};
    for mode in [Mono, Polyphonic] {
        let mut plan = held(&snapshot_with(None, mode));
        let notes: Vec<_> = (61..=75).map(|n| MidiNote::new(n).unwrap()).collect();
        for note in &notes {
            plan.add_key(MidiChannel::CH1, *note, MidiVelocityByte::MAX)
                .unwrap();
        }
        // Everything below reaches the plan before it renders a block.
        for note in notes.iter().rev().take(8) {
            plan.drop_key(MidiChannel::CH1, *note).unwrap();
            plan.add_key(MidiChannel::CH1, *note, MidiVelocityByte::MAX)
                .unwrap();
        }
        assert!(blocks(&mut plan, 8).iter().any(|sample| *sample != 0.));
        plan.release_keys().unwrap();
        blocks(&mut plan, 4);
        assert!(plan.released(), "{mode:?}");
    }
}

#[test]
fn interrupting_a_chord_accounts_for_every_key() {
    let mut plan = held(&snapshot(None));
    plan.add_key(
        MidiChannel::CH1,
        MidiNote::new(64).unwrap(),
        MidiVelocityByte::MAX,
    )
    .unwrap();
    blocks(&mut plan, 1);
    plan.add_key(
        MidiChannel::CH1,
        MidiNote::new(67).unwrap(),
        MidiVelocityByte::MAX,
    )
    .unwrap();
    plan.interrupt().unwrap();
}

#[test]
fn unavailable_control_budget_preserves_optional_notes_but_refuses_required_cutoff() {
    let snapshot = snapshot(None);
    let instrument = snapshot.document().data().instruments[0].id;
    let key = MidiNote::new(69).unwrap();
    let rate = DeviceSampleRate::DVD_QUALITY;
    let filter = NodeId::try_from(21).unwrap();
    let required = CutoffControls::Required(filter);
    // Exhaust the parameter memory grant without changing note admission.
    let prepare = |controls| {
        Audition::prepare_with_control_budget(
            &snapshot,
            instrument,
            Some(key),
            rate,
            controls,
            PreparedBytes::measured(0),
        )
    };
    assert!(prepare(required).is_err());
    let mut plan = prepare(CutoffControls::Available).unwrap();
    assert_eq!(plan.live_targets().count(), 0);
    assert!(
        plan.cutoff_warning()
            .unwrap()
            .starts_with("All live cutoffs unavailable:")
    );
    plan.press().unwrap();
    let mut pcm = [0.; 512];
    plan.render(&mut pcm).unwrap();
    assert!(pcm.iter().any(|sample| *sample != 0.));
    plan.release().unwrap();
    plan.render(&mut pcm).unwrap();
    assert!(plan.released());
}

#[test]
fn sampler_position_reports_the_selected_source_while_playing() {
    use crate::tests::owned_patch_cases::{capture, fixture};
    let (data, assets) = fixture();
    let snapshot = capture(data, assets);
    let data = snapshot.document().data();
    let mut plan = Audition::prepare(
        &snapshot,
        data.instruments[0].id,
        MidiNote::A4,
        DeviceSampleRate::DVD_QUALITY,
        CutoffControls::Available,
    )
    .unwrap();
    assert!(plan.sample_positions().next().is_none());
    plan.press().unwrap();
    blocks(&mut plan, 1);
    let (sample, frame) = plan.sample_positions().next().unwrap();
    assert_eq!(sample, data.sampling.samples()[0].id());
    assert!((100..260).contains(&frame.as_u64()));
    blocks(&mut plan, 24);
    assert!(plan.sample_positions().next().is_none());
}

#[test]
fn map_velocity_selects_the_same_layer_as_the_audition_key() {
    use crate::owned_patch::jobs::MidiVelocityByte;
    use crate::tests::owned_patch_cases::{capture, fixture};
    use perty_project::{notes::NoteVelocity, sampling::*};
    let (mut data, assets) = fixture();
    let map = &data.sampling.maps()[0];
    let zone = map.zones()[0];
    let s = zone.settings();
    let level = |n: f32| SampleVelocity::new(UnitValue::try_from(n).unwrap());
    let quiet = SampleZoneSettings::new(
        s.keys(),
        VelocityRange::new(level(0.), level(0.5)).unwrap(),
        s.root_key(),
        s.fine_tune(),
        s.region(),
        s.loop_region(),
        s.gain(),
    )
    .unwrap();
    let map = SampleMap::new(
        map.id(),
        map.name().into(),
        map.selection(),
        vec![SampleZone::new(zone.id(), zone.sample(), quiet)],
    )
    .unwrap();
    data.sampling = SamplingData::new(data.sampling.samples().to_vec(), vec![map]).unwrap();
    let snapshot = capture(data, assets);
    let play = |velocity| {
        let mut plan = Audition::prepare(
            &snapshot,
            snapshot.document().data().instruments[0].id,
            MidiNote::A4,
            DeviceSampleRate::DVD_QUALITY,
            CutoffControls::Available,
        )
        .unwrap();
        plan.press_at(MidiChannel::CH1, velocity).unwrap();
        let pcm = blocks(&mut plan, 2);
        plan.release().unwrap();
        blocks(&mut plan, 2);
        assert!(plan.released());
        pcm.into_iter().any(|v| v != 0.)
    };
    let byte = |v| MidiVelocityByte::from_note_velocity(NoteVelocity::new(level(v).as_unit()));
    assert_eq!(byte(0.), None);
    assert_eq!(byte(0.001).unwrap().as_u8(), 1);
    assert!(play(byte(0.4).unwrap()));
    assert!(!play(MidiVelocityByte::MAX));
}

#[test]
fn chord_press_keeps_its_own_velocity() {
    let mut plan = held(&snapshot(None));
    let soft = perty_project::notes::NoteVelocity::new(
        perty_project::sampling::UnitValue::try_from(0.25).unwrap(),
    );
    plan.add_key(
        MidiChannel::CH1,
        MidiNote::new(67).unwrap(),
        MidiVelocityByte::from_note_velocity(soft).unwrap(),
    )
    .unwrap();
    assert_eq!(plan.waiting.back(), Some(&[0x90, 67, 32]));
}

#[test]
fn midi_bend_is_scoped_to_its_channel_and_unisons_release_independently() {
    use super::super::MidiExpression;
    let snapshot = snapshot(None);
    let [mut plain, mut bent] = [held(&snapshot), held(&snapshot)];
    let two = MidiChannel::new(2).unwrap();
    bent.expression(MidiExpression::from_bytes([0xe1, 127, 127]).unwrap())
        .unwrap();
    assert_eq!(blocks(&mut plain, 5), blocks(&mut bent, 5));
    bent.expression(MidiExpression::from_bytes([0xe0, 0, 0]).unwrap())
        .unwrap();
    assert_ne!(blocks(&mut plain, 5), blocks(&mut bent, 5));
    bent.add_key(two, MidiNote::C4, MidiVelocityByte::MAX)
        .unwrap();
    blocks(&mut bent, 2);
    assert_eq!(bent.stream.holds().get(), 2);
    bent.drop_key(two, MidiNote::C4).unwrap();
    blocks(&mut bent, 2);
    assert_eq!(bent.stream.holds().get(), 1);
    bent.release_keys().unwrap();
    blocks(&mut bent, 2);
    assert!(bent.released());
}
