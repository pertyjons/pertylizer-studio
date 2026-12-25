//! Refused and settled mixed onsets.
use super::*;

#[test]
fn mixed_onset_result_after_source_release_keeps_exact_release_owner() {
    let (prepared, candidate) = history_tests::one_shot_with_boundary_on(true);
    let (mut control, mut audio) = prepared
        .arm_one_shot(candidate, &history_tests::mixed_profile())
        .unwrap();
    let mut model = Model::new(limits(1), 2);
    let id = model
        .submit_at(
            ModelSource::First,
            input(0x90, 60, 100),
            Some(SampleTime::new(140)),
        )
        .unwrap();
    assert_eq!(model.service(ModelSource::First, false, true), id);
    let (command, request) = model.submit_ingress_onset(&mut control, id).unwrap();
    assert_eq!(
        model.offer_release_at(
            ModelSource::First,
            input(0x80, 60, 0),
            Some(SampleTime::new(150)),
        ),
        Ok(ReleaseOffer::Queued(id))
    );
    assert_eq!(
        model.service_release(ModelSource::First),
        ReleaseRoute {
            id,
            raw: false,
            ingress: true,
        }
    );
    assert_eq!(
        model.settle_ingress_release(id),
        Err(IngressResultBindError::State)
    );
    audio.service_test_ingress_queue();
    let result = control.collect_ingress_result().unwrap();
    assert_eq!((result.id, result.request), (command, request));
    model.apply_ingress_onset_result(id, &result).unwrap();
    let IngressDisposition::Accepted(identity) = model.entry_mut(id).ingress_disposition else {
        panic!("the onset must be accepted");
    };
    let occurrence = model.entry_mut(id).ingress_occurrence.unwrap();
    let (release_command, release) = model.submit_ingress_release(&mut control, id).unwrap();
    assert_eq!(
        model.settle_ingress_release(id),
        Err(IngressResultBindError::State)
    );
    audio.service_test_ingress_queue();
    let release_result = control.collect_ingress_result().unwrap();
    assert_eq!(
        release_result,
        MixedIngressResult {
            owner: control.ingress_owner,
            id: release_command,
            request: release,
            outcome: MixedIngressOutcome::Release(Ok(MixedRetired {
                occurrence,
                cause: MixedRetireCause::Released(identity),
            })),
        }
    );
    assert_eq!(
        model.apply_ingress_release_result(
            id,
            &MixedIngressResult {
                id: command,
                ..release_result
            }
        ),
        Err(IngressResultBindError::WrongCommand)
    );
    assert_eq!(
        model.apply_ingress_release_result(
            id,
            &MixedIngressResult {
                request,
                ..release_result
            }
        ),
        Err(IngressResultBindError::WrongRequest)
    );
    assert_eq!(
        model.settle_ingress_release(id),
        Err(IngressResultBindError::State)
    );
    model
        .apply_ingress_release_result(id, &release_result)
        .unwrap();
    model.settle_ingress_release(id).unwrap();
    model.collect_result(id).unwrap();
    assert_eq!(model.used, limits(0));
    assert!(model.entries.is_empty());
    assert_eq!(
        model.apply_ingress_release_result(id, &release_result),
        Err(IngressResultBindError::State)
    );
    assert_eq!(
        model.settle_ingress_release(id),
        Err(IngressResultBindError::State)
    );
}

#[test]
fn mixed_refusal_after_source_release_reaps_settled_entry() {
    let (prepared, candidate) = history_tests::one_shot_with_boundary_on(true);
    let (mut control, mut audio) = prepared
        .arm_one_shot(candidate, &history_tests::mixed_profile())
        .unwrap();
    let (first_command, first) = control
        .submit_onset(
            MixedIngressOriginId(999),
            super::super::TEST_SCOPE,
            SampleTime::new(150),
            MidiNote::new(60).unwrap(),
            Velocity::FULL,
        )
        .unwrap();
    audio.service_test_ingress_queue();
    let first_result = control.collect_ingress_result().unwrap();
    assert_eq!(
        (first_result.id, first_result.request),
        (first_command, first)
    );
    assert!(matches!(
        first_result.outcome,
        MixedIngressOutcome::Onset(Ok(_))
    ));

    let mut model = Model::new(limits(1), 2);
    let id = model
        .submit_at(
            ModelSource::Second,
            input(0x90, 60, 110),
            Some(SampleTime::new(140)),
        )
        .unwrap();
    assert_eq!(model.service(ModelSource::Second, false, true), id);
    let (command, request) = model.submit_ingress_onset(&mut control, id).unwrap();
    assert_eq!(
        model.offer_release_at(
            ModelSource::Second,
            input(0x80, 60, 0),
            Some(SampleTime::new(160)),
        ),
        Ok(ReleaseOffer::Queued(id))
    );
    assert_eq!(
        model.service_release(ModelSource::Second),
        ReleaseRoute {
            id,
            raw: false,
            ingress: true,
        }
    );
    model.collect_result(id).unwrap();
    assert_eq!(model.used.ingress, 1);
    assert_eq!(model.used.ledger, 1);
    audio.service_test_ingress_queue();
    let result = control.collect_ingress_result().unwrap();
    assert_eq!((result.id, result.request), (command, request));
    assert_eq!(
        result.outcome,
        MixedIngressOutcome::Onset(Err(IngressRefused::NonMonotoneStamp {
            time: SampleTime::new(140),
            last: SampleTime::new(150),
        }))
    );
    model.apply_ingress_onset_result(id, &result).unwrap();
    assert_eq!(model.used, limits(0));
    assert!(model.entries.is_empty());
}

#[test]
fn mixed_onset_refusal_after_halt_retains_ingress_credit() {
    let (prepared, candidate) = history_tests::one_shot_with_boundary_on(true);
    let (mut control, mut audio) = prepared
        .arm_one_shot(candidate, &history_tests::mixed_profile())
        .unwrap();
    let (first_command, first) = control
        .submit_onset(
            MixedIngressOriginId(999),
            super::super::TEST_SCOPE,
            SampleTime::new(150),
            MidiNote::new(60).unwrap(),
            Velocity::FULL,
        )
        .unwrap();
    audio.service_test_ingress_queue();
    let first_result = control.collect_ingress_result().unwrap();
    assert_eq!(
        (first_result.id, first_result.request),
        (first_command, first)
    );
    assert!(matches!(
        first_result.outcome,
        MixedIngressOutcome::Onset(Ok(_))
    ));

    let mut model = Model::new(limits(1), 2);
    let id = model
        .submit_at(
            ModelSource::Second,
            input(0x90, 60, 110),
            Some(SampleTime::new(140)),
        )
        .unwrap();
    assert_eq!(model.service(ModelSource::Second, false, true), id);
    let (command, request) = model.submit_ingress_onset(&mut control, id).unwrap();
    let prior = input(0x91, 61, 100);
    model.fault(ModelSource::First, prior, TerminalReason::Order);
    audio.service_test_ingress_queue();
    let result = control.collect_ingress_result().unwrap();
    assert_eq!((result.id, result.request), (command, request));
    let reason = IngressRefused::NonMonotoneStamp {
        time: SampleTime::new(140),
        last: SampleTime::new(150),
    };
    assert_eq!(result.outcome, MixedIngressOutcome::Onset(Err(reason)));
    model.apply_ingress_onset_result(id, &result).unwrap();
    assert_eq!(
        model.entry_mut(id).ingress_disposition,
        IngressDisposition::Refused(reason)
    );
    assert_eq!(model.used.ingress, 1);
    assert_eq!(model.used.results, 1);
    assert_eq!(model.used.ledger, 1);
    assert_eq!(model.collect_result(id), Err(IngressResultBindError::State));
    assert_eq!(
        model.terminal_fault,
        Some((
            ModelSource::First,
            TerminalFault {
                original: prior,
                reason: TerminalReason::Order,
            }
        ))
    );
}

#[test]
fn refused_mixed_release_retains_original_and_halts_model_credit() {
    let (prepared, candidate) = history_tests::one_shot_with_boundary_on(true);
    let (mut control, mut audio) = prepared
        .arm_one_shot(candidate, &history_tests::mixed_profile())
        .unwrap();
    let mut model = Model::new(limits(2), 4);
    let id = model
        .submit_at(
            ModelSource::First,
            input(0x90, 60, 100),
            Some(SampleTime::new(140)),
        )
        .unwrap();
    assert_eq!(model.service(ModelSource::First, false, true), id);
    let (onset_command, onset_request) = model.submit_ingress_onset(&mut control, id).unwrap();
    audio.service_test_ingress_queue();
    let onset_result = control.collect_ingress_result().unwrap();
    assert_eq!(
        (onset_result.id, onset_result.request),
        (onset_command, onset_request)
    );
    model.apply_ingress_onset_result(id, &onset_result).unwrap();

    let peer = model
        .submit_at(
            ModelSource::Second,
            input(0x90, 62, 100),
            Some(SampleTime::new(150)),
        )
        .unwrap();
    assert_eq!(model.next_merged_onset(), None);
    assert_eq!(model.service(ModelSource::Second, false, true), peer);
    let (peer_command, peer_request) = model.submit_ingress_onset(&mut control, peer).unwrap();
    audio.service_test_ingress_queue();
    let peer_result = control.collect_ingress_result().unwrap();
    assert_eq!(
        (peer_result.id, peer_result.request),
        (peer_command, peer_request)
    );
    model
        .apply_ingress_onset_result(peer, &peer_result)
        .unwrap();

    let original = input(0x80, 60, 0);
    assert_eq!(
        model.offer_release_at(ModelSource::First, original, Some(SampleTime::new(145))),
        Ok(ReleaseOffer::Queued(id))
    );
    assert_eq!(model.service_release(ModelSource::First).id, id);
    let (command, request) = model.submit_ingress_release(&mut control, id).unwrap();
    let identity = match model.entry_mut(id).ingress_disposition {
        IngressDisposition::Accepted(identity) => identity,
        other => panic!("accepted identity required, got {other:?}"),
    };
    let occurrence = model.entry_mut(id).ingress_occurrence.unwrap();
    assert_eq!(
        request,
        MixedIngressRequest::Release {
            origin: MixedIngressOriginId(id.0),
            occurrence,
            at: SampleTime::new(145),
        }
    );
    audio.service_test_ingress_queue();
    let result = control.collect_ingress_result().unwrap();
    assert_eq!((result.id, result.request), (command, request));
    let reason = IngressRefused::NonMonotoneStamp {
        time: SampleTime::new(145),
        last: SampleTime::new(150),
    };
    assert_eq!(result.outcome, MixedIngressOutcome::Release(Err(reason)));
    // A refused release offer leaves the occurrence sounding and returns the open
    // handle, with its reserved place, to the merger.
    assert!(control.occurrence_ledger.is_open(occurrence));
    assert!(audio.occurrences.occupied().contains(&(
        occurrence,
        super::super::MixedOccurrenceState::Sounding(identity)
    )));
    model.apply_ingress_release_result(id, &result).unwrap();
    assert_eq!(
        model.terminal_fault,
        Some((
            ModelSource::First,
            TerminalFault {
                original,
                reason: TerminalReason::IngressRelease(reason),
            },
        ))
    );
    assert_eq!(
        model.submit_ingress_release(&mut control, id),
        Err(IngressReleaseSubmitError::TerminalRefused(reason))
    );
    assert_eq!(
        model.settle_ingress_release(id),
        Err(IngressResultBindError::State)
    );
    assert_eq!(model.used.ingress, 2);
    assert_eq!(model.used.ledger, 2);
    assert!(matches!(
        model.submit(ModelSource::Second, input(0x90, 61, 100)),
        Err(SubmitError::Halted(_))
    ));
}

#[test]
fn later_mixed_release_refusal_keeps_prior_terminal_fault_and_local_original() {
    let (prepared, candidate) = history_tests::one_shot_with_boundary_on(true);
    let (mut control, mut audio) = prepared
        .arm_one_shot(candidate, &history_tests::mixed_profile())
        .unwrap();
    let mut model = Model::new(limits(2), 4);
    let id = model
        .submit_at(
            ModelSource::First,
            input(0x90, 60, 100),
            Some(SampleTime::new(140)),
        )
        .unwrap();
    assert_eq!(model.service(ModelSource::First, false, true), id);
    let (onset_command, onset_request) = model.submit_ingress_onset(&mut control, id).unwrap();
    audio.service_test_ingress_queue();
    let onset_result = control.collect_ingress_result().unwrap();
    assert_eq!(
        (onset_result.id, onset_result.request),
        (onset_command, onset_request)
    );
    model.apply_ingress_onset_result(id, &onset_result).unwrap();
    let peer = model
        .submit_at(
            ModelSource::Second,
            input(0x90, 62, 100),
            Some(SampleTime::new(150)),
        )
        .unwrap();
    assert_eq!(model.next_merged_onset(), None);
    assert_eq!(model.service(ModelSource::Second, false, true), peer);
    let (peer_command, peer_request) = model.submit_ingress_onset(&mut control, peer).unwrap();
    audio.service_test_ingress_queue();
    let peer_result = control.collect_ingress_result().unwrap();
    assert_eq!(
        (peer_result.id, peer_result.request),
        (peer_command, peer_request)
    );
    model
        .apply_ingress_onset_result(peer, &peer_result)
        .unwrap();
    let original = input(0x80, 60, 0);
    assert_eq!(
        model.offer_release_at(ModelSource::First, original, Some(SampleTime::new(145))),
        Ok(ReleaseOffer::Queued(id))
    );
    assert_eq!(model.service_release(ModelSource::First).id, id);
    let (release_command, release_request) =
        model.submit_ingress_release(&mut control, id).unwrap();

    let earlier_fault = input(0x91, 61, 100);
    model.fault(ModelSource::Second, earlier_fault, TerminalReason::Order);
    audio.service_test_ingress_queue();
    let result = control.collect_ingress_result().unwrap();
    assert_eq!(
        (result.id, result.request),
        (release_command, release_request)
    );
    let reason = IngressRefused::NonMonotoneStamp {
        time: SampleTime::new(145),
        last: SampleTime::new(150),
    };
    assert_eq!(result.outcome, MixedIngressOutcome::Release(Err(reason)));
    model.apply_ingress_release_result(id, &result).unwrap();
    assert_eq!(
        model.terminal_fault,
        Some((
            ModelSource::Second,
            TerminalFault {
                original: earlier_fault,
                reason: TerminalReason::Order,
            }
        ))
    );
    let entry = model.entry_mut(id);
    assert_eq!(
        entry.source_release,
        Some((original, Some(SampleTime::new(145))))
    );
    assert_eq!(entry.ingress_release_result, Some(Err(reason)));
    assert_eq!(model.collect_result(id), Err(IngressResultBindError::State));
    assert_eq!(
        model.settle_ingress_release(id),
        Err(IngressResultBindError::State)
    );
    assert_eq!(model.used.ingress, 2);
    assert_eq!(model.used.ledger, 2);
}

#[test]
fn mixed_hold_refusal_and_later_fault_leave_serial_capture_receipts_independent() {
    let (mut owner, generations) = bridge_serial_owner(256);
    let (prepared, candidate) = history_tests::one_shot_with_boundary_on(true);
    let (mut control, mut mixed) = prepared
        .arm_one_shot(candidate, &history_tests::mixed_profile())
        .unwrap();
    let mut model = Model::new(limits(3), 4).with_raw_capacity(InputCapacity::new(8).unwrap());
    let onsets = [
        (ModelSource::First, input(0x90, 60, 100), 140),
        (ModelSource::Second, input(0x90, 60, 110), 141),
        (ModelSource::First, input(0x90, 60, 120), 142),
    ];
    let ids = onsets.map(|(source, note, time)| {
        model
            .submit_at(source, note, Some(SampleTime::new(time)))
            .unwrap()
    });
    let mut admitted = Vec::new();
    for (source, note, time) in onsets {
        let (id, key, queued) = model.service_with_input(source, true, true);
        assert_eq!(queued, note);
        let at = SampleTime::new(time);
        let raw_id = owner
            .offer_message(
                generations[source.index()],
                InputTick::new(time),
                at,
                queued,
            )
            .unwrap();
        model.bind_raw_onset(id, raw_id).unwrap();
        admitted.push((id, key, raw_id));
        assert_eq!(queued.channel(), key.channel);
        let (command, request) = model.submit_ingress_onset(&mut control, id).unwrap();
        mixed.service_test_ingress_queue();
        let result = control.collect_ingress_result().unwrap();
        assert_eq!((result.id, result.request), (command, request));
        match result.outcome {
            MixedIngressOutcome::Onset(Ok(_)) => {
                assert_ne!(id, ids[2], "third onset must hit the mixed hold limit");
            }
            MixedIngressOutcome::Onset(Err(IngressRefused::Dropped {
                resource: ExhaustedResource::Hold,
            })) if id == ids[2] => {}
            other => panic!("unexpected mixed onset disposition: {other:?}"),
        }
        model.apply_ingress_onset_result(id, &result).unwrap();
    }
    assert_raw_pressure(&model, &owner, generations);
    assert_eq!(mixed.test_ingress.counters().dropped_hold(), 1);
    assert_eq!(
        model.entry_mut(ids[2]).ingress_disposition,
        IngressDisposition::Refused(IngressRefused::Dropped {
            resource: ExhaustedResource::Hold,
        })
    );
    assert_eq!(
        model.used,
        Counts {
            tracker: 3,
            ingress: 2,
            results: 3,
            ledger: 3,
        }
    );
    let releases = [
        (ModelSource::First, input(0x90, 60, 0), ids[0], 150),
        (ModelSource::Second, input(0x80, 60, 0), ids[1], 151),
        (ModelSource::First, input(0x80, 60, 0), ids[2], 152),
    ];
    for (source, release, id, time) in releases {
        assert_eq!(
            model.offer_release_at(source, release, Some(SampleTime::new(time))),
            Ok(ReleaseOffer::Queued(id))
        );
    }
    let mut routed = Vec::new();
    for (source, release, expected, time) in releases {
        let (route, key, queued) = model.service_release_with_input(source);
        assert_eq!(route.id, expected);
        assert_eq!(queued, release);
        assert_eq!(queued.channel(), key.channel);
        assert!(
            matches!(queued.event(), Midi1Event::KeyRelease { key: released, .. } if released == key.note)
        );
        assert!(route.raw);
        assert_eq!(route.ingress, route.id != ids[2]);
        let at = SampleTime::new(time);
        let raw_id = owner
            .offer_message(
                generations[source.index()],
                InputTick::new(time),
                at,
                queued,
            )
            .unwrap();
        model.admit_raw_release(route.id, raw_id);
        if route.ingress {
            let (command, request) = model
                .submit_ingress_release(&mut control, route.id)
                .unwrap();
            mixed.service_test_ingress_queue();
            let result = control.collect_ingress_result().unwrap();
            assert_eq!((result.id, result.request), (command, request));
            let entry = model.entry_mut(route.id);
            let (IngressDisposition::Accepted(identity), Some(occurrence)) =
                (entry.ingress_disposition, entry.ingress_occurrence)
            else {
                panic!("an ingress release follows an accepted onset");
            };
            assert_eq!(
                result.outcome,
                MixedIngressOutcome::Release(Ok(MixedRetired {
                    occurrence,
                    cause: MixedRetireCause::Released(identity),
                }))
            );
            model
                .apply_ingress_release_result(route.id, &result)
                .unwrap();
        }
        routed.push((route.id, key, raw_id));
    }
    assert_raw_pressure(&model, &owner, generations);
    assert_eq!(mixed.test_ingress.holds_outstanding(), EventCount::NONE);
    let mut first = [0.0_f32; 128];
    mixed
        .render_private(AudioBlockMut::new(&mut first, 128, ChannelLayout::Mono).unwrap())
        .unwrap();
    assert!(!mixed.report().faulted);
    mixed.test_fail_after_ingress_at = Some(SampleTime::new(128));
    let mut second = [1.0_f32; 128];
    assert_eq!(
        mixed.render_private(AudioBlockMut::new(&mut second, 128, ChannelLayout::Mono).unwrap()),
        Err(MixedOneShotRenderError::InjectedAfterIngress)
    );
    assert!(second.iter().all(|sample| *sample == 0.0));
    let MixedCollection::Ended(ended) = control.collect(mixed).unwrap() else {
        panic!("faulted mixed owner must be classified at teardown");
    };
    assert_eq!(ended.end, MixedCollectionEnd::Faulted);
    assert!(ended.ingress.queued.is_empty());
    assert_eq!(ended.ingress.charged_in_faulted_callback.len(), 4);
    assert_eq!(ended.ingress.counters.dropped_hold(), 1);
    assert_eq!(ended.ingress.holds_outstanding, EventCount::NONE);
    assert!(ended.ingress.minted_live.is_empty());
    assert!(ended.sounding.live().is_empty());
    let mut ingress_identity = |id| {
        let IngressDisposition::Accepted(identity) = model.entry_mut(id).ingress_disposition else {
            panic!("accepted mixed onset lost its identity");
        };
        identity
    };
    assert_eq!(
        ended
            .ingress
            .charged_in_faulted_callback
            .iter()
            .map(|(event, redeems)| {
                let EventPayload::Note { identity, edge } = event.payload() else {
                    panic!("mixed fault journal contains only note edges");
                };
                (
                    event.envelope().time(),
                    identity,
                    matches!(edge, NoteEdge::Off),
                    *redeems,
                )
            })
            .collect::<Vec<_>>(),
        vec![
            (SampleTime::new(140), ingress_identity(ids[0]), false, false),
            (SampleTime::new(141), ingress_identity(ids[1]), false, false),
            (SampleTime::new(150), ingress_identity(ids[0]), true, true),
            (SampleTime::new(151), ingress_identity(ids[1]), true, true),
        ]
    );

    for (source, generation) in [ModelSource::First, ModelSource::Second]
        .into_iter()
        .zip(generations)
    {
        let _frontier = owner
            .advance_frontier(generation, InputTick::new(256))
            .unwrap();
        model.admit_raw_frontier(source);
    }
    assert_raw_pressure(&model, &owner, generations);
    owner.pump().unwrap();
    let mut samples = [0.0_f32; 512];
    owner
        .render(AudioBlockMut::new(&mut samples, 512, ChannelLayout::Mono).unwrap())
        .unwrap();
    owner.pump().unwrap();
    let receipts: Vec<_> = generations
        .into_iter()
        .flat_map(|generation| {
            std::iter::from_fn(|| owner.collect_input(generation).unwrap()).collect::<Vec<_>>()
        })
        .collect();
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
    assert_eq!(receipts.len(), 10);
    for (id, key, release_raw) in routed {
        let (_, original_key, onset_raw) = admitted
            .iter()
            .find(|(candidate, _, _)| *candidate == id)
            .unwrap();
        assert_eq!(*original_key, key);
        let onset_receipt = receipts
            .iter()
            .find(|receipt| receipt.id == *onset_raw)
            .unwrap();
        let release_receipt = receipts
            .iter()
            .find(|receipt| receipt.id == release_raw)
            .unwrap();
        assert_eq!(
            model.settle_delivered_raw_release(id, onset_receipt, release_receipt),
            Ok(())
        );
    }
    // The private owner has no per-occurrence outcome after the fault. The
    // model retains these ingress credits without a joined redemption rule.
    assert_eq!(
        model.used,
        Counts {
            tracker: 0,
            ingress: 2,
            results: 3,
            ledger: 3,
        }
    );
}
