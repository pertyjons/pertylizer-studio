//! Raw capture credit and capacity.
use super::*;

#[test]
fn queued_two_source_releases_preserve_payload_and_recorder_pairing() {
    let epoch = issue_epoch().unwrap();
    let mut recorder =
        SimulatedNoteRecorder::prepare_fixture(epoch, bridge_recorder_limits()).unwrap();
    let recorder_sources = [
        recorder
            .bind_fixture_source(Some(ControllerSnapshot::neutral()))
            .unwrap(),
        recorder
            .bind_fixture_source(Some(ControllerSnapshot::neutral()))
            .unwrap(),
    ];
    let context = NoteArmContext::prepare(NoteArmInput {
        target: FixtureTargetId::new(1).unwrap(),
        expected_revision: FixtureRevision::new(0),
        interval: MusicalInterval::new(MusicalTick::ZERO, MusicalTick::new(8)).unwrap(),
        mode: CaptureMode::Overdub,
        quantization: CaptureQuantization::Off,
        epoch,
        anchor: StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
        tempo: TempoMap::new(
            Bpm::new(120.0).unwrap(),
            &[],
            SampleRate::new(48_000.0).unwrap(),
        )
        .unwrap(),
    })
    .unwrap();
    let ticket = recorder.arm(context, &recorder_sources).unwrap();
    for source in recorder_sources {
        recorder
            .fence(
                source,
                epoch,
                SampleTime::ZERO,
                recorder.source_sequence(source).unwrap(),
            )
            .unwrap();
    }
    recorder.start(ticket).unwrap();

    let mut raw = [bridge_raw_input(epoch, 0), bridge_raw_input(epoch, 1)];
    let mut model = Model::new(limits(3), 4);
    let onsets = [
        (ModelSource::First, input(0x90, 60, 100), 10),
        (ModelSource::Second, input(0x90, 60, 110), 11),
        (ModelSource::First, input(0x90, 60, 120), 12),
    ];
    let ids = onsets.map(|(source, note, _)| model.submit(source, note).unwrap());
    let mut identities = Vec::new();
    for ((source, onset, time), expected_id) in onsets.into_iter().zip(ids) {
        let (id, key, queued) = model.service_with_input(source, true, false);
        assert_eq!(id, expected_id);
        assert_eq!(key.source, source);
        assert_eq!(key.channel, queued.channel());
        assert_eq!(
            key.note,
            match queued.event() {
                Midi1Event::NoteOn { key, .. } => key,
                _ => panic!("queued onset must remain an onset"),
            }
        );
        assert_eq!(queued, onset);
        let index = key.source.index();
        let at = SampleTime::new(time);
        let observation = crate::host::input::InputObservation::Message {
            tick: InputTick::new(at.as_u64()),
            arrival: at,
            input: queued,
        };
        let (owner, generation) = &mut raw[index];
        assert_eq!(
            owner.preflight_observation(*generation, observation),
            Ok(())
        );
        let raw_id = owner
            .offer_message(*generation, InputTick::new(at.as_u64()), at, queued)
            .unwrap();
        assert_eq!(raw_id.generation(), *generation);
        let receipt = recorder
            .publish(
                recorder_sources[index],
                CaptureStamp::exact_fixture(epoch, at, at).unwrap(),
                queued,
                AuditionTrace::NotOffered,
            )
            .unwrap();
        assert_eq!(receipt.capture, CaptureDisposition::Recorded);
        let recorder_id = receipt.occurrence.unwrap();
        assert_eq!(recorder_id.source(), recorder_sources[index]);
        identities.push((id, key, raw_id, recorder_id));
    }
    let releases = [
        (ModelSource::First, input(0x90, 60, 0), ids[0], 20),
        (ModelSource::Second, input(0x90, 60, 0), ids[1], 21),
        (ModelSource::First, input(0x80, 60, 0), ids[2], 22),
    ];
    for (source, release, id, _) in releases {
        assert_eq!(
            model.offer_release(source, release),
            Ok(ReleaseOffer::Queued(id))
        );
    }
    for (source, release, expected_id, time) in releases {
        let (route, key, queued) = model.service_release_with_input(source);
        assert_eq!(route.id, expected_id);
        assert_eq!(key.source, source);
        assert!(route.raw);
        assert!(!route.ingress);
        assert_eq!(queued, release);
        let (model_id, original_key, raw_onset, recorder_onset) = identities
            .iter()
            .find(|(id, _, _, _)| *id == route.id)
            .unwrap();
        assert_eq!(*model_id, route.id);
        assert_eq!(*original_key, key);
        assert_eq!(key.channel, queued.channel());
        assert_eq!(
            key.note,
            match queued.event() {
                Midi1Event::KeyRelease { key, .. } => key,
                _ => panic!("queued release must remain a release"),
            }
        );
        let index = key.source.index();
        let at = SampleTime::new(time);
        let observation = crate::host::input::InputObservation::Message {
            tick: InputTick::new(at.as_u64()),
            arrival: at,
            input: queued,
        };
        let (owner, generation) = &mut raw[index];
        assert_eq!(raw_onset.generation(), *generation);
        assert_eq!(
            owner.preflight_observation(*generation, observation),
            Ok(())
        );
        let raw_release = owner
            .offer_message(*generation, InputTick::new(at.as_u64()), at, queued)
            .unwrap();
        assert_eq!(raw_release.generation(), raw_onset.generation());
        assert!(raw_release.serial() > raw_onset.serial());
        let receipt = recorder
            .publish(
                recorder_sources[index],
                CaptureStamp::exact_fixture(epoch, at, at).unwrap(),
                queued,
                AuditionTrace::NotOffered,
            )
            .unwrap();
        assert_eq!(receipt.capture, CaptureDisposition::Recorded);
        assert_eq!(receipt.occurrence, Some(*recorder_onset));
    }
    // Pairing is observed in the recorder. The model's raw, result and ledger
    // credits stay held until outcomes and raw input receipts can be joined.
    assert_eq!(
        model.used,
        Counts {
            tracker: 3,
            ingress: 0,
            results: 3,
            ledger: 3,
        }
    );
    for (owner, _) in &mut raw {
        assert_eq!(owner.state(), crate::host::ConnectionState::Running);
        assert_eq!(owner.discontinuity(), None);
        assert!(owner.collect().is_none());
    }
}

pub(super) fn assert_raw_pressure(
    model: &Model,
    owner: &InputCaptureSession,
    generations: [ConnectionGeneration; 2],
) {
    for (source, generation) in [ModelSource::First, ModelSource::Second]
        .into_iter()
        .zip(generations)
    {
        let shadow = model.raw_pressure(source);
        let actual = owner.input(generation).unwrap().pressure();
        assert_eq!(shadow.queued_onsets, 0);
        assert_eq!(shadow.queued_ordinary, 0);
        assert_eq!(shadow.occupied, actual.occupied().as_usize());
        assert_eq!(
            shadow.release_reservations,
            actual.release_reservations().as_usize()
        );
        assert_eq!(shadow.capacity, actual.capacity());
    }
}

#[test]
fn raw_capacity_preflight_matches_the_source_capture_boundary() {
    let epoch = issue_epoch().unwrap();
    let (mut raw, generation) = bridge_raw_input(epoch, 0);
    let mut model = Model::new(limits(3), 4).with_raw_capacity(InputCapacity::new(8).unwrap());
    for (key, time) in [(60, 10), (61, 20)] {
        let note = input(0x90, key, 100);
        let expected = model.submit(ModelSource::First, note).unwrap();
        let (id, _, queued) = model.service_with_input(ModelSource::First, true, false);
        assert_eq!(id, expected);
        let raw_id = raw
            .offer_message(
                generation,
                InputTick::new(time),
                SampleTime::new(time),
                queued,
            )
            .unwrap();
        model.bind_raw_onset(id, raw_id).unwrap();
    }
    let pressure = raw.pressure();
    let shadow = model.raw_pressure(ModelSource::First);
    assert_eq!(shadow.occupied, pressure.occupied().as_usize());
    assert_eq!(
        shadow.release_reservations,
        pressure.release_reservations().as_usize()
    );
    assert_eq!(shadow.capacity, pressure.capacity());

    let third = input(0x90, 62, 100);
    assert_eq!(
        model.onset_preflight(ModelSource::First),
        OnsetPreflight::NoCredit(NoCreditReason::RawCapture)
    );
    assert_eq!(
        raw.preflight_observation(
            generation,
            InputObservation::Message {
                tick: InputTick::new(30),
                arrival: SampleTime::new(30),
                input: third,
            },
        ),
        Err(InputError::ProtectedCapacity)
    );
}

#[test]
fn queued_ordinary_packets_count_against_later_raw_onset_admission() {
    let epoch = issue_epoch().unwrap();
    let (mut raw, generation) = bridge_raw_input(epoch, 0);
    let mut model = Model::new(limits(1), 4).with_raw_capacity(InputCapacity::new(8).unwrap());
    let ordinary = input(0xe0, 0, 64);
    for _ in 0..4 {
        model.offer_ordinary(ModelSource::First);
    }
    assert_eq!(model.raw_pressure(ModelSource::First).queued_ordinary, 4);
    assert_eq!(
        model.onset_preflight(ModelSource::First),
        OnsetPreflight::NoCredit(NoCreditReason::RawCapture)
    );
    for time in 10..14 {
        let _id = raw
            .offer_message(
                generation,
                InputTick::new(time),
                SampleTime::new(time),
                ordinary,
            )
            .unwrap();
        model.service_ordinary(ModelSource::First);
    }
    let shadow = model.raw_pressure(ModelSource::First);
    let pressure = raw.pressure();
    assert_eq!(shadow.occupied, pressure.occupied().as_usize());
    assert_eq!(shadow.queued_ordinary, 0);
    assert_eq!(
        shadow.release_reservations,
        pressure.release_reservations().as_usize()
    );
    assert_eq!(
        model.onset_preflight(ModelSource::First),
        OnsetPreflight::NoCredit(NoCreditReason::RawCapture)
    );
    assert_eq!(
        raw.preflight_observation(
            generation,
            InputObservation::Message {
                tick: InputTick::new(20),
                arrival: SampleTime::new(20),
                input: input(0x90, 60, 100),
            },
        ),
        Err(InputError::ProtectedCapacity)
    );
}

#[test]
fn retiring_a_source_retry_returns_its_pending_raw_charge() {
    let mut model = Model::new(limits(1), 4).with_raw_capacity(InputCapacity::new(8).unwrap());
    for _ in 0..3 {
        model.offer_ordinary(ModelSource::First);
    }
    let retry = match model.submit(ModelSource::First, input(0x90, 60, 100)) {
        Err(SubmitError::Retry(token)) => token,
        other => panic!("expected pending retry: {other:?}"),
    };
    let pending = model.raw_pressure(ModelSource::First);
    assert_eq!(
        (
            pending.occupied,
            pending.queued_onsets,
            pending.release_reservations
        ),
        (1, 1, 1)
    );
    model.retire(retry).unwrap();
    let retired = model.raw_pressure(ModelSource::First);
    assert_eq!(
        (
            retired.occupied,
            retired.queued_onsets,
            retired.release_reservations
        ),
        (1, 0, 0)
    );
}

#[test]
fn modeled_ring_releases_settle_raw_credit_from_delivered_serial_receipts() {
    let (mut owner, generations) = bridge_serial_owner(128);

    let mut model = Model::new(limits(3), 4).with_raw_capacity(InputCapacity::new(8).unwrap());
    let onsets = [
        (ModelSource::First, input(0x90, 60, 100), 10),
        (ModelSource::Second, input(0x90, 60, 110), 11),
        (ModelSource::First, input(0x90, 60, 120), 12),
    ];
    let ids = onsets.map(|(source, note, _)| model.submit(source, note).unwrap());
    let mut admitted: Vec<(OccurrenceId, Key, InputEventId)> = Vec::new();
    for (source, note, time) in onsets {
        let (id, key, queued) = model.service_with_input(source, true, false);
        assert_eq!(queued, note);
        let generation = generations[source.index()];
        let at = SampleTime::new(time);
        let raw_id = owner
            .offer_message(generation, InputTick::new(time), at, queued)
            .unwrap();
        if id == ids[1] {
            assert_eq!(
                model.bind_raw_onset(id, admitted[0].2),
                Err(RawOnsetBindError::Duplicate)
            );
        }
        model.bind_raw_onset(id, raw_id).unwrap();
        admitted.push((id, key, raw_id));
    }
    assert_raw_pressure(&model, &owner, generations);
    let releases = [
        (ModelSource::First, input(0x90, 60, 0), ids[0], 20),
        (ModelSource::Second, input(0x90, 60, 0), ids[1], 21),
        (ModelSource::First, input(0x80, 60, 0), ids[2], 22),
    ];
    for (source, release, expected, _) in releases {
        assert_eq!(
            model.offer_release(source, release),
            Ok(ReleaseOffer::Queued(expected))
        );
    }
    let mut routed = Vec::new();
    for (source, release, expected, time) in releases {
        let (route, key, queued) = model.service_release_with_input(source);
        assert_eq!(route.id, expected);
        assert!(route.raw);
        assert!(!route.ingress);
        assert_eq!(queued, release);
        let generation = generations[source.index()];
        let at = SampleTime::new(time);
        let raw_id = owner
            .offer_message(generation, InputTick::new(time), at, queued)
            .unwrap();
        model.admit_raw_release(route.id, raw_id);
        routed.push((route.id, key, raw_id));
    }
    assert_raw_pressure(&model, &owner, generations);
    assert_eq!(
        model.used,
        Counts {
            tracker: 3,
            ingress: 0,
            results: 3,
            ledger: 3
        }
    );
    for (source, generation) in [ModelSource::First, ModelSource::Second]
        .into_iter()
        .zip(generations)
    {
        let _frontier = owner
            .advance_frontier(generation, InputTick::new(128))
            .unwrap();
        model.admit_raw_frontier(source);
    }
    assert_raw_pressure(&model, &owner, generations);
    owner.pump().unwrap();
    let mut audio = vec![0.0; 512];
    assert_eq!(
        crate::tests::render_allocation::count_allocs(|| owner
            .render(AudioBlockMut::new(&mut audio, 512, ChannelLayout::Mono).unwrap())
            .unwrap()),
        0
    );
    owner.pump().unwrap();
    let receipts: Vec<_> = generations
        .into_iter()
        .flat_map(|generation| {
            std::iter::from_fn(|| owner.collect_input(generation).unwrap()).collect::<Vec<_>>()
        })
        .collect();
    assert_eq!(receipts.len(), 10);
    for (source, generation) in [ModelSource::First, ModelSource::Second]
        .into_iter()
        .zip(generations)
    {
        model.collect_raw_receipts(
            source,
            receipts
                .iter()
                .filter(|receipt| receipt.id.generation() == generation)
                .count(),
        );
    }
    assert_raw_pressure(&model, &owner, generations);
    owner.finalize().unwrap();
    assert_eq!(
        owner.result().unwrap().sealed_outcome(),
        CaptureOutcome::Complete
    );
    assert_eq!(model.used.tracker, 3);
    let receipt = |raw_id| {
        receipts
            .iter()
            .find(|receipt| receipt.id == raw_id)
            .unwrap()
    };
    assert_eq!(
        model.settle_delivered_raw_release(ids[0], receipt(admitted[0].2), receipt(routed[1].2)),
        Err(RawReceiptSettlementError::WrongRelease)
    );
    let original_release = receipt(routed[0].2);
    let cancelled_release = InputReceipt {
        audition: original_release.audition,
        id: original_release.id,
        matched_onset: original_release.matched_onset,
        observation: original_release.observation,
        clock: original_release.clock,
        outcome: InputOutcome::Cancelled,
    };
    assert_eq!(
        model.settle_delivered_raw_release(ids[0], receipt(admitted[0].2), &cancelled_release),
        Err(RawReceiptSettlementError::Undelivered)
    );
    assert_eq!(
        model.settle_fake_raw_release(ids[0]),
        Err(RawReceiptSettlementError::BoundToRealInput)
    );
    assert_eq!(model.used.tracker, 3);
    let foreign_release_raw = routed[1].2;
    let mut recorded = Vec::new();
    for (id, key, release_raw) in routed {
        let (_, original_key, onset_raw) = admitted
            .iter()
            .find(|(candidate, _, _)| *candidate == id)
            .unwrap();
        assert_eq!(*original_key, key);
        let onset_receipt = receipt(*onset_raw);
        let release_receipt = receipt(release_raw);
        assert_eq!(
            model.settle_delivered_raw_release(id, onset_receipt, release_receipt),
            Ok(())
        );
        let InputOutcome::Delivered(SessionSourceOutcome::Published(record)) =
            &onset_receipt.outcome
        else {
            panic!("settled onset must have a recorder publication");
        };
        recorded.push(record.occurrence.unwrap());
    }
    assert_ne!(recorded[0], recorded[1]);
    assert_ne!(recorded[0], recorded[2]);
    assert_ne!(recorded[1], recorded[2]);
    // The receipt-checked operation settles tracker credit. The model already
    // returned ingress credit for its refused disposition at source service;
    // no real mixed ingress or combined result is involved.
    assert_eq!(
        model.used,
        Counts {
            tracker: 0,
            ingress: 0,
            results: 3,
            ledger: 3
        }
    );
    model.collect_result(ids[0]).unwrap();
    assert!(model.entries.iter().all(|entry| entry.id != ids[0]));
    let replay = model
        .submit(ModelSource::First, input(0x90, 62, 100))
        .unwrap();
    assert_eq!(model.service(ModelSource::First, true, false), replay);
    assert_eq!(
        model.bind_raw_onset(replay, admitted[0].2),
        Err(RawOnsetBindError::Duplicate)
    );
    assert_eq!(
        model.bind_raw_onset(replay, foreign_release_raw),
        Err(RawOnsetBindError::SourceGeneration)
    );
}
