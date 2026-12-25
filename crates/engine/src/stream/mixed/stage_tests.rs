//! Reduced bounded mixed lane after independent raw source service.

use std::collections::VecDeque;

use crate::quantities::MidiChannel;

use super::{
    EventPayload, MixedCollection, MixedCollectionEnd, MixedIngressOriginId, MixedIngressOutcome,
    MixedIngressRequest, MixedOneShotAudio, MixedOneShotControl, MixedOneShotRenderError,
    MixedOneShotTeardown, MixedPedalSubmitted, TimedEvent, history_tests, ledger_tests,
    occurrence::{
        LiveOccurrenceId, MixedBendSubmitError, MixedLiveScope, MixedLiveSource,
        MixedOnsetSubmitError, MixedPedalSubmitError, MixedRetireCause, MixedRetired,
    },
    source_set::{MixedBoundSource, MixedSourceSet},
};
use crate::{
    host::{
        ConnectionGeneration, EndpointId,
        input::{
            InputCapacity, InputCaptureError, InputCaptureHalt, InputCaptureSession,
            InputCustodyPreflight, InputError, InputEventId, InputLimits, InputObservation,
            InputOutcome, InputRate, InputReceipt, InputTick, InputTickSpan, SimulatedInputClock,
            SimulatedNoteInput,
        },
        session::SessionSourceOutcome,
    },
    identity::NoteIdentity,
    ingress::{ExhaustedResource, IngressRefused},
    quantities::{ChannelLayout, EventCount, PreparedBytes},
    recording::{
        CaptureOutcome,
        notes::{Midi1Event, Midi1Input, PerformedOccurrenceId},
    },
    render::{AudioBlockMut, NoteEdge},
    time::{FrameCount, SampleTime, issue_epoch},
};

mod bridge;
use bridge::*;
mod bridge_types;
use bridge_types::*;
mod model;
use model::*;
mod pedals;
mod teardown;
use teardown::*;

fn input(status: u8, note: u8, velocity: u8) -> Midi1Input {
    Midi1Input::from_bytes([status, note, velocity]).expect("valid MIDI fixture")
}

fn onset(id: u64, at: u64) -> Packet {
    let original = input(0x90, 60, 100);
    assert!(matches!(original.event(), Midi1Event::NoteOn { .. }));
    Packet {
        occurrence: Occurrence(id),
        original,
        at: SampleTime::new(at),
        release: false,
    }
}

fn release(id: u64, at: u64) -> Packet {
    Packet {
        occurrence: Occurrence(id),
        original: input(0x80, 60, 0),
        at: SampleTime::new(at),
        release: true,
    }
}

#[test]
fn saturated_waiting_source_cannot_spend_peer_progress_credit() {
    let mut stage = Stage::new(2);
    stage.onset(Source::First, onset(1, 150)).unwrap();
    assert_eq!(stage.pressure(Source::First), (1, 1));
    assert_eq!(
        stage.onset(Source::First, onset(2, 151)),
        Err(StageRefusal::NoPacketCredit)
    );
    assert_eq!(stage.next(), None);

    stage.onset(Source::Second, onset(3, 140)).unwrap();
    assert_eq!(stage.pop_next(), Some((Source::Second, onset(3, 140))));
    stage.release(Source::Second, release(3, 145)).unwrap();
    assert_eq!(stage.pop_next(), Some((Source::Second, release(3, 145))));
    assert_eq!(stage.next(), None);
    stage
        .frontier(Source::Second, SampleTime::new(150))
        .unwrap();
    assert_eq!(stage.next(), None);
    stage
        .frontier(Source::Second, SampleTime::new(151))
        .unwrap();
    assert_eq!(stage.pop_next(), Some((Source::First, onset(1, 150))));
    assert_eq!(stage.pressure(Source::First), (0, 1));
    stage.release(Source::First, release(1, 160)).unwrap();
    assert_eq!(stage.pressure(Source::First), (1, 0));
    assert_eq!(
        stage.release(Source::First, release(1, 161)),
        Err(StageRefusal::NoReleaseReservation)
    );
}

#[test]
fn consecutive_frontiers_coalesce_behind_a_full_waiting_lane() {
    let mut stage = Stage::new(2);
    stage.onset(Source::First, onset(1, 150)).unwrap();
    stage.release(Source::First, release(1, 160)).unwrap();
    assert_eq!(stage.pressure(Source::First), (2, 0));
    for at in 161..=260 {
        stage.frontier(Source::First, SampleTime::new(at)).unwrap();
        assert_eq!(stage.pressure(Source::First), (2, 0));
    }
    stage
        .frontier(Source::Second, SampleTime::new(151))
        .unwrap();
    assert_eq!(stage.pop_next(), Some((Source::First, onset(1, 150))));
    assert_eq!(stage.next(), None);
    stage
        .frontier(Source::Second, SampleTime::new(161))
        .unwrap();
    assert_eq!(stage.pop_next(), Some((Source::First, release(1, 160))));
    assert_eq!(stage.lanes[0].frontier, Some(SampleTime::new(260)));
    stage.onset(Source::First, onset(2, 260)).unwrap();
    assert_eq!(stage.pressure(Source::First), (1, 1));
    assert_eq!(stage.next(), None);
    stage
        .frontier(Source::Second, SampleTime::new(261))
        .unwrap();
    assert_eq!(stage.pop_next(), Some((Source::First, onset(2, 260))));
}

#[test]
fn frontier_between_packets_does_not_close_its_equal_time() {
    let mut stage = Stage::new(4);
    stage.onset(Source::First, onset(1, 140)).unwrap();
    stage.frontier(Source::First, SampleTime::new(150)).unwrap();
    stage.onset(Source::First, onset(2, 150)).unwrap();
    stage.onset(Source::Second, onset(3, 150)).unwrap();

    assert_eq!(stage.pop_next(), Some((Source::First, onset(1, 140))));
    assert_eq!(stage.lanes[0].frontier, Some(SampleTime::new(150)));
    assert_eq!(stage.pop_next(), Some((Source::First, onset(2, 150))));
    assert_eq!(stage.next(), None);
    stage.frontier(Source::First, SampleTime::new(151)).unwrap();
    assert_eq!(stage.pop_next(), Some((Source::Second, onset(3, 150))));
}

#[test]
fn bounded_stage_feeds_actual_mixed_command_results_in_time_order() {
    for compiled_first in [true, false] {
        let (prepared, candidate) = history_tests::one_shot_with_boundary_on(compiled_first);
        let (mut control, mut audio) = prepared
            .arm_one_shot(candidate, &history_tests::mixed_profile())
            .unwrap();
        let mut stage = Stage::new(2);
        stage.onset(Source::First, onset(1, 150)).unwrap();
        stage.onset(Source::Second, onset(2, 140)).unwrap();
        stage.release(Source::Second, release(2, 145)).unwrap();
        stage
            .frontier(Source::Second, SampleTime::new(151))
            .unwrap();
        assert_eq!(stage.pressure(Source::Second), (2, 0));

        let (source, first) = stage.pop_next().unwrap();
        assert_eq!(source, Source::Second);
        let Midi1Event::NoteOn { key, velocity } = first.original.event() else {
            panic!("first staged packet must be an onset");
        };
        let (first_command, first_request) = control
            .submit_onset(
                MixedIngressOriginId(first.occurrence.0),
                super::TEST_SCOPE,
                first.at,
                key,
                velocity,
            )
            .unwrap();
        let MixedIngressRequest::Onset {
            occurrence: first_handle,
            ..
        } = first_request
        else {
            panic!("onset request");
        };
        audio.service_test_ingress_queue();
        let first_result = control.collect_ingress_result().unwrap();
        assert_eq!(
            (first_result.id, first_result.request),
            (first_command, first_request)
        );
        let MixedIngressOutcome::Onset(Ok(first_identity)) = first_result.outcome else {
            panic!("the earlier staged onset must be accepted");
        };

        let (source, second) = stage.pop_next().unwrap();
        assert_eq!((source, second), (Source::Second, release(2, 145)));
        let (second_command, second_request) = control
            .submit_release(
                MixedIngressOriginId(second.occurrence.0),
                first_handle,
                second.at,
            )
            .unwrap();
        audio.service_test_ingress_queue();
        let second_result = control.collect_ingress_result().unwrap();
        assert_eq!(
            (second_result.id, second_result.request),
            (second_command, second_request)
        );
        assert_eq!(
            second_result.outcome,
            MixedIngressOutcome::Release(Ok(MixedRetired {
                occurrence: first_handle,
                cause: MixedRetireCause::Released(first_identity),
            }))
        );

        let (source, third) = stage.pop_next().unwrap();
        assert_eq!((source, third), (Source::First, onset(1, 150)));
        let Midi1Event::NoteOn { key, velocity } = third.original.event() else {
            panic!("waiting staged packet must be an onset");
        };
        let (third_command, third_request) = control
            .submit_onset(
                MixedIngressOriginId(third.occurrence.0),
                super::TEST_SCOPE,
                third.at,
                key,
                velocity,
            )
            .unwrap();
        let MixedIngressRequest::Onset {
            occurrence: third_handle,
            ..
        } = third_request
        else {
            panic!("onset request");
        };
        audio.service_test_ingress_queue();
        let third_result = control.collect_ingress_result().unwrap();
        assert_eq!(
            (third_result.id, third_result.request),
            (third_command, third_request)
        );
        let MixedIngressOutcome::Onset(Ok(third_identity)) = third_result.outcome else {
            panic!("waiting staged onset must be accepted");
        };
        assert_ne!(first_identity, third_identity);

        stage.release(Source::First, release(1, 160)).unwrap();
        stage
            .frontier(Source::Second, SampleTime::new(161))
            .unwrap();
        let (source, last) = stage.pop_next().unwrap();
        assert_eq!((source, last), (Source::First, release(1, 160)));
        let (last_command, last_request) = control
            .submit_release(
                MixedIngressOriginId(last.occurrence.0),
                third_handle,
                last.at,
            )
            .unwrap();
        audio.service_test_ingress_queue();
        let last_result = control.collect_ingress_result().unwrap();
        assert_eq!(
            (last_result.id, last_result.request),
            (last_command, last_request)
        );
        assert_eq!(
            last_result.outcome,
            MixedIngressOutcome::Release(Ok(MixedRetired {
                occurrence: third_handle,
                cause: MixedRetireCause::Released(third_identity),
            }))
        );
        assert!(control.collect_ingress_result().is_none());
        assert_eq!(stage.pressure(Source::First), (0, 0));
        assert_eq!(stage.pressure(Source::Second), (0, 0));
    }
}

impl RawBackend for [RawSource; 2] {
    fn generation(&self, source: Source) -> ConnectionGeneration {
        self[source.index()].generation
    }

    fn preflight(
        &self,
        source: Source,
        at: SampleTime,
        original: Midi1Input,
    ) -> Result<InputCustodyPreflight, InputError> {
        let owner = &self[source.index()];
        owner.input.preflight_observation_custody(
            owner.generation,
            InputObservation::Message {
                tick: InputTick::new(at.as_u64()),
                arrival: at,
                input: original,
            },
        )
    }

    fn offer(
        &mut self,
        source: Source,
        at: SampleTime,
        original: Midi1Input,
    ) -> Result<InputEventId, InputError> {
        let owner = &mut self[source.index()];
        owner
            .input
            .offer_message(owner.generation, InputTick::new(at.as_u64()), at, original)
    }

    fn frontier(&mut self, source: Source, at: SampleTime) -> InputEventId {
        let owner = &mut self[source.index()];
        owner
            .input
            .advance_frontier(owner.generation, InputTick::new(at.as_u64()))
            .unwrap()
    }

    fn matched_onset(
        &self,
        source: Source,
        id: InputEventId,
    ) -> Result<Option<InputEventId>, InputError> {
        self[source.index()].input.matched_onset(id)
    }
}

#[test]
fn raw_release_links_carry_source_handoffs_into_staged_mixed_results() {
    let on = input(0x90, 60, 100);
    let off = input(0x80, 60, 0);
    for compiled_first in [true, false] {
        let (prepared, candidate) = history_tests::one_shot_with_boundary_on(compiled_first);
        let (mut control, mut audio) = prepared
            .arm_one_shot(candidate, &history_tests::mixed_profile())
            .unwrap();
        let mut bridge = RawStageBridge::new(4);

        // Source A repeats key 60; raw pairing, not the stage, decides which
        // occurrence each release redeems.
        let a_first = bridge.offer(Source::First, 150, on).unwrap();
        let a_second = bridge.offer(Source::First, 152, on).unwrap();
        let b_onset = bridge.offer(Source::Second, 140, on).unwrap();
        let b_release = bridge.offer(Source::Second, 145, off).unwrap();
        assert_eq!(b_release, b_onset);
        assert_eq!(bridge.stage.pressure(Source::First), (2, 2));
        assert_eq!(bridge.stage.pressure(Source::Second), (2, 0));

        let first = bridge.service(&mut control, &mut audio).unwrap();
        assert_eq!(
            (first.handoff.source, first.handoff.at, first.handoff.link),
            (Source::Second, SampleTime::new(140), None)
        );
        assert!(first.accepted());
        let second = bridge.service(&mut control, &mut audio).unwrap();
        assert_eq!(second.occurrence, b_onset);
        assert_eq!(second.handoff.link, Some(first.handoff.raw));
        assert!(second.accepted());
        // B's pair drains: the bend-credit budget leaves `2H` ordinary units, which
        // A's two held notes need.
        drain(&mut audio);
        // B has no frontier beyond A's head yet.
        assert!(bridge.service(&mut control, &mut audio).is_none());

        bridge.frontier(Source::Second, 153);
        let third = bridge.service(&mut control, &mut audio).unwrap();
        let fourth = bridge.service(&mut control, &mut audio).unwrap();
        assert_eq!((third.occurrence, fourth.occurrence), (a_first, a_second));
        assert!(third.accepted() && fourth.accepted());
        assert_ne!(third.disposition, fourth.disposition);

        let a_release_first = bridge.offer(Source::First, 160, off).unwrap();
        let a_release_second = bridge.offer(Source::First, 161, off).unwrap();
        assert_eq!((a_release_first, a_release_second), (a_first, a_second));
        bridge.frontier(Source::Second, 162);
        let fifth = bridge.service(&mut control, &mut audio).unwrap();
        let sixth = bridge.service(&mut control, &mut audio).unwrap();
        assert_eq!(fifth.handoff.link, Some(third.handoff.raw));
        assert_eq!(sixth.handoff.link, Some(fourth.handoff.raw));
        assert!(fifth.accepted() && sixth.accepted());
        assert!(bridge.service(&mut control, &mut audio).is_none());
        assert!(control.collect_ingress_result().is_none());
        assert_eq!(bridge.stage.pressure(Source::First), (0, 0));
        assert_eq!(bridge.stage.pressure(Source::Second), (0, 0));
        assert!(bridge.handoffs.is_empty() && bridge.onset_results.is_empty());
    }
}

#[test]
fn lane_refusals_after_raw_admission_keep_the_raw_handoff_and_its_link() {
    let on = input(0x90, 60, 100);
    let off = input(0x80, 60, 0);
    let mut bridge = RawStageBridge::new(2);

    let staged = bridge.offer(Source::First, 150, on).unwrap();
    let Err(BridgeRefused::Lane {
        handoff: full,
        reason: LaneRefusal::Stage(StageRefusal::NoPacketCredit),
    }) = bridge.offer(Source::First, 151, on)
    else {
        panic!("a saturated lane must refuse after raw admission");
    };
    assert_eq!((full.link, full.at), (None, SampleTime::new(151)));
    assert_eq!(bridge.stage.pressure(Source::First), (1, 1));

    // Raw FIFO pairs the first release with the staged onset and the second
    // with the onset the stage refused.
    assert_eq!(bridge.offer(Source::First, 160, off), Ok(staged));
    let Err(BridgeRefused::Lane {
        handoff: orphan,
        reason: LaneRefusal::UnstagedOnset,
    }) = bridge.offer(Source::First, 161, off)
    else {
        panic!("a release of a lane-refused onset must be refused exactly");
    };
    assert_eq!(orphan.link, Some(full.raw));
    assert_eq!(orphan.original, off);

    let Err(BridgeRefused::Lane {
        handoff: unmatched,
        reason: LaneRefusal::UnmatchedRelease,
    }) = bridge.offer(Source::First, 162, input(0x80, 61, 0))
    else {
        panic!("an unmatched raw release must not reach the stage");
    };
    assert_eq!(unmatched.link, None);
    let pedal = input(0xB0, 64, 127);
    let Err(BridgeRefused::Lane {
        handoff: split_pedal,
        reason: LaneRefusal::Stage(StageRefusal::NoPacketCredit),
    }) = bridge.offer(Source::First, 163, pedal)
    else {
        panic!("a full lane keeps the raw pedal-down in its split latch");
    };
    assert_eq!((split_pedal.original, split_pedal.link), (pedal, None));
    assert_eq!(bridge.stage.pressure(Source::First), (2, 0));
    assert_eq!(bridge.unstaged_pedal_downs[0].3, split_pedal.raw);
    let wheel = input(0xe0, 0, 64);
    let Err(BridgeRefused::Lane {
        handoff: split_bend,
        reason: LaneRefusal::Stage(StageRefusal::NoPacketCredit),
    }) = bridge.offer(Source::First, 164, wheel)
    else {
        panic!("a full lane keeps the raw bend handoff with its stage refusal");
    };
    assert_eq!((split_bend.original, split_bend.link), (wheel, None));
    assert_eq!(
        bridge.raw_issued.last(),
        Some(&(Source::First, split_bend.raw, None))
    );
    assert_eq!(bridge.stage.pressure(Source::First), (2, 0));
    // A raw refusal owns its original and never touches the stage.
    assert_eq!(
        bridge.offer(Source::First, 149, on),
        Err(BridgeRefused::Raw {
            source: Source::First,
            original: on,
            at: SampleTime::new(149),
            error: InputError::Order,
        })
    );
    assert_eq!(bridge.stage.pressure(Source::First), (2, 0));
    assert_eq!(bridge.stage.pressure(Source::Second), (0, 0));
}

#[test]
fn mixed_onset_refusal_retires_its_raw_linked_release_against_the_tombstone() {
    let on = input(0x90, 60, 100);
    let off = input(0x80, 60, 0);
    let hold = IngressRefused::Dropped {
        resource: ExhaustedResource::Hold,
    };
    for compiled_first in [true, false] {
        let (prepared, candidate) = history_tests::one_shot_with_boundary_on(compiled_first);
        let (mut control, mut audio) = prepared
            .arm_one_shot(candidate, &history_tests::mixed_profile())
            .unwrap();
        let mut bridge = RawStageBridge::new(4);

        // Two release holds: A's second key-60 onset is the third live note.
        let a_kept = bridge.offer(Source::First, 140, on).unwrap();
        let b_onset = bridge.offer(Source::Second, 141, on).unwrap();
        let a_dropped = bridge.offer(Source::First, 142, on).unwrap();
        bridge.frontier(Source::Second, 143);
        let kept = bridge.service(&mut control, &mut audio).unwrap();
        let peer = bridge.service(&mut control, &mut audio).unwrap();
        let dropped = bridge.service(&mut control, &mut audio).unwrap();
        assert_eq!(
            (kept.occurrence, peer.occurrence, dropped.occurrence),
            (a_kept, b_onset, a_dropped)
        );
        assert!(kept.accepted() && peer.accepted());
        assert_eq!(
            dropped.disposition,
            MixedDisposition::Result(MixedIngressOutcome::Onset(Err(hold)))
        );
        assert_eq!(audio.test_ingress.counters().dropped_hold(), 1);

        // Raw FIFO links the second release to the mixed-refused onset.
        assert_eq!(bridge.offer(Source::First, 150, off), Ok(a_kept));
        assert_eq!(bridge.offer(Source::First, 151, off), Ok(a_dropped));
        assert_eq!(bridge.offer(Source::Second, 152, off), Ok(b_onset));
        assert_eq!(bridge.stage.pressure(Source::First), (2, 0));
        let released = bridge.service(&mut control, &mut audio).unwrap();
        assert_eq!(released.handoff.link, Some(kept.handoff.raw));
        assert!(released.accepted());

        let disposed = bridge.service(&mut control, &mut audio).unwrap();
        assert_eq!(
            (
                disposed.occurrence,
                disposed.handoff.link,
                disposed.handoff.at
            ),
            (a_dropped, Some(dropped.handoff.raw), SampleTime::new(151))
        );
        // The release names the refused onset's handle; audio consumes it against
        // the tombstone and retires the cell without touching the ingress queue.
        assert_eq!(disposed.handle, dropped.handle);
        assert_eq!(
            disposed.disposition,
            MixedDisposition::Result(MixedIngressOutcome::Release(Ok(MixedRetired {
                occurrence: dropped.handle,
                cause: MixedRetireCause::AfterRefusal(hold),
            })))
        );
        assert!(!disposed.accepted());
        assert_eq!(
            audio.occurrences.released_after_refusal(),
            crate::quantities::EventCount::measured(1)
        );
        assert_eq!(
            audio.test_ingress.holds_outstanding(),
            crate::quantities::EventCount::measured(1)
        );
        assert!(control.collect_ingress_result().is_none());
        assert_eq!(bridge.stage.pressure(Source::First), (0, 0));

        // B's release still waits for A's frontier beyond its stamp.
        assert!(bridge.service(&mut control, &mut audio).is_none());
        bridge.frontier(Source::First, 153);
        let peer_released = bridge.service(&mut control, &mut audio).unwrap();
        assert_eq!(peer_released.handoff.link, Some(peer.handoff.raw));
        assert!(peer_released.accepted());

        // The actual releases returned both holds; once their edges drain from the
        // `2H` ordinary units, a later onset is accepted.
        drain(&mut audio);
        let later = bridge.offer(Source::First, 160, on).unwrap();
        bridge.frontier(Source::Second, 161);
        let reused = bridge.service(&mut control, &mut audio).unwrap();
        assert_eq!(reused.occurrence, later);
        assert!(reused.accepted());
        assert_eq!(audio.test_ingress.counters().dropped_hold(), 1);
        assert!(bridge.handoffs.is_empty());
        assert_eq!(bridge.onset_results.len(), 1);
        assert_eq!(bridge.stage.pressure(Source::First), (0, 1));
        assert_eq!(bridge.stage.pressure(Source::Second), (0, 0));
    }
}

/// Publish the serial session and join every issued raw ID to exactly one
/// delivered receipt with its admission link; only each input's prepared
/// tick-0 frontier is extra. Capture must complete.
fn publish_serial(
    raw: &mut SerialRaw,
    mut remaining: Vec<(Source, InputEventId, Option<InputEventId>)>,
) -> Vec<InputReceipt> {
    raw.owner.pump().unwrap();
    let mut samples = [0.0_f32; 512];
    raw.owner
        .render(AudioBlockMut::new(&mut samples, 512, ChannelLayout::Mono).unwrap())
        .unwrap();
    raw.owner.pump().unwrap();
    let mut delivered = Vec::new();
    let mut prepared_frontiers = Vec::new();
    for (source, generation) in [Source::First, Source::Second]
        .into_iter()
        .zip(raw.generations)
    {
        while let Some(receipt) = raw.owner.collect_input(generation).unwrap() {
            assert!(matches!(receipt.outcome, InputOutcome::Delivered(_)));
            if let Some(position) = remaining
                .iter()
                .position(|&(owner, id, _)| owner == source && id == receipt.id)
            {
                let (_, _, link) = remaining.swap_remove(position);
                assert_eq!(receipt.matched_onset, link);
                delivered.push(receipt);
            } else {
                assert_eq!(
                    receipt.observation,
                    InputObservation::Frontier {
                        tick: InputTick::new(0)
                    }
                );
                prepared_frontiers.push(source);
            }
        }
    }
    assert!(
        remaining.is_empty(),
        "every issued raw ID must be delivered"
    );
    assert_eq!(prepared_frontiers, vec![Source::First, Source::Second]);
    raw.owner.finalize().unwrap();
    assert_eq!(
        raw.owner.result().unwrap().sealed_outcome(),
        CaptureOutcome::Complete
    );
    delivered
}

fn recorded_occurrence(delivered: &[InputReceipt], raw: InputEventId) -> PerformedOccurrenceId {
    let receipt = delivered.iter().find(|receipt| receipt.id == raw).unwrap();
    let InputOutcome::Delivered(SessionSourceOutcome::Published(record)) = &receipt.outcome else {
        panic!("a raw note must reach the recorder: {receipt:?}");
    };
    record.occurrence.unwrap()
}

#[test]
fn delivered_raw_receipts_join_bridge_results_to_recorder_occurrences() {
    let on = input(0x90, 60, 100);
    let off = input(0x80, 60, 0);
    let hold = IngressRefused::Dropped {
        resource: ExhaustedResource::Hold,
    };
    for compiled_first in [true, false] {
        let (prepared, candidate) = history_tests::one_shot_with_boundary_on(compiled_first);
        let (mut control, mut audio) = prepared
            .arm_one_shot(candidate, &history_tests::mixed_profile())
            .unwrap();
        let (owner, generations) = ledger_tests::bridge_serial_owner(256);
        let mut bridge = RawStageBridge::with_raw(4, SerialRaw { owner, generations });

        let a_live = bridge.offer(Source::First, 140, on).unwrap();
        let b_live = bridge.offer(Source::Second, 141, on).unwrap();
        let a_refused = bridge.offer(Source::First, 142, on).unwrap();
        bridge.frontier(Source::Second, 143);
        let onsets: Vec<_> =
            std::iter::from_fn(|| bridge.service(&mut control, &mut audio)).collect();
        assert_eq!(onsets.len(), 3);
        assert!(onsets[0].accepted() && onsets[1].accepted());
        assert_eq!(
            (onsets[2].occurrence, onsets[2].disposition),
            (
                a_refused,
                MixedDisposition::Result(MixedIngressOutcome::Onset(Err(hold)))
            )
        );

        assert_eq!(bridge.offer(Source::First, 150, off), Ok(a_live));
        assert_eq!(bridge.offer(Source::First, 151, off), Ok(a_refused));
        assert_eq!(bridge.offer(Source::Second, 152, off), Ok(b_live));
        bridge.frontier(Source::First, 153);
        let releases: Vec<_> =
            std::iter::from_fn(|| bridge.service(&mut control, &mut audio)).collect();
        let released = |onset: &CombinedResult| {
            let MixedDisposition::Result(MixedIngressOutcome::Onset(Ok(identity))) =
                onset.disposition
            else {
                panic!("an accepted onset");
            };
            MixedDisposition::Result(MixedIngressOutcome::Release(Ok(MixedRetired {
                occurrence: onset.handle,
                cause: MixedRetireCause::Released(identity),
            })))
        };
        assert_eq!(
            releases
                .iter()
                .map(|result| (result.occurrence, result.disposition))
                .collect::<Vec<_>>(),
            vec![
                (a_live, released(&onsets[0])),
                (
                    a_refused,
                    MixedDisposition::Result(MixedIngressOutcome::Release(Ok(MixedRetired {
                        occurrence: onsets[2].handle,
                        cause: MixedRetireCause::AfterRefusal(hold),
                    })))
                ),
                (b_live, released(&onsets[1])),
            ]
        );

        // The mixed side is fully settled before the raw session publishes.
        let (teardown, mut raw, ended) = bridge.tear_down(control, audio);
        assert_eq!(ended.end, MixedCollectionEnd::Pending);
        assert!(teardown.unoffered.is_empty() && teardown.reservations.is_empty());
        assert!(teardown.onsets.is_empty());
        let mut remaining = teardown.raw_issued.clone();
        assert_eq!(remaining.len(), 8);
        for (source, generation) in [Source::First, Source::Second]
            .into_iter()
            .zip(raw.generations)
        {
            let frontier = raw
                .owner
                .advance_frontier(generation, InputTick::new(256))
                .unwrap();
            remaining.push((source, frontier, None));
        }
        let delivered = publish_serial(&mut raw, remaining);

        // Join each combined result to its recorder occurrence. The onset that
        // mixed ingress refused is still recorded and paired by the recorder.
        let recorded =
            |result: &CombinedResult| recorded_occurrence(&delivered, result.handoff.raw);
        let mut occurrences = Vec::new();
        for (onset, release) in onsets
            .iter()
            .zip([&releases[0], &releases[2], &releases[1]])
        {
            assert_eq!(onset.occurrence, release.occurrence);
            assert_eq!(release.handoff.link, Some(onset.handoff.raw));
            assert_eq!(recorded(onset), recorded(release));
            occurrences.push(recorded(onset));
        }
        assert_ne!(occurrences[0], occurrences[1]);
        assert_ne!(occurrences[0], occurrences[2]);
        assert_ne!(occurrences[1], occurrences[2]);
    }
}

/// Split-outcome rule: raw capture is never refused for a mixed-lane shortage.
/// A combined positive outcome needs raw admission, stage credit and a positive
/// audio result; a note may be recorded while its mixed disposition is refused.
#[test]
fn a_silent_peer_saturating_the_stage_never_refuses_raw_capture() {
    let on = input(0x90, 60, 100);
    let off = input(0x80, 60, 0);
    for compiled_first in [true, false] {
        let (prepared, candidate) = history_tests::one_shot_with_boundary_on(compiled_first);
        let (mut control, mut audio) = prepared
            .arm_one_shot(candidate, &history_tests::mixed_profile())
            .unwrap();
        let (owner, generations) = ledger_tests::bridge_serial_owner(256);
        let mut bridge = RawStageBridge::with_raw(2, SerialRaw { owner, generations });

        // Source B stays silent, so A's staged onset waits and fills A's lane.
        let staged = bridge.offer(Source::First, 150, on).unwrap();
        assert_eq!(bridge.stage.pressure(Source::First), (1, 1));
        let Err(BridgeRefused::Lane {
            handoff: shortage,
            reason: LaneRefusal::Stage(StageRefusal::NoPacketCredit),
        }) = bridge.offer(Source::First, 151, on)
        else {
            panic!("the saturated lane must refuse only its own admission");
        };
        assert_eq!(bridge.offer(Source::First, 160, off), Ok(staged));
        let Err(BridgeRefused::Lane {
            handoff: orphan,
            reason: LaneRefusal::UnstagedOnset,
        }) = bridge.offer(Source::First, 161, off)
        else {
            panic!("the shortage onset's release has no staged occurrence");
        };
        assert_eq!(orphan.link, Some(shortage.raw));
        bridge.frontier(Source::First, 256);
        assert!(bridge.service(&mut control, &mut audio).is_none());

        // B's first progress releases the waiting lane; only the staged note
        // reaches mixed ingress.
        bridge.frontier(Source::Second, 256);
        let onset = bridge.service(&mut control, &mut audio).unwrap();
        let release = bridge.service(&mut control, &mut audio).unwrap();
        assert!(bridge.service(&mut control, &mut audio).is_none());
        assert_eq!((onset.occurrence, release.occurrence), (staged, staged));
        assert!(onset.accepted() && release.accepted());

        let (teardown, mut raw, ended) = bridge.tear_down(control, audio);
        assert_eq!(ended.end, MixedCollectionEnd::Pending);
        assert!(teardown.unoffered.is_empty() && teardown.reservations.is_empty());
        assert!(teardown.onsets.is_empty());
        let delivered = publish_serial(&mut raw, teardown.raw_issued);

        // Both notes are recorded and paired, including the one whose mixed
        // lane refused it; their recorder occurrences are distinct.
        let combined = recorded_occurrence(&delivered, onset.handoff.raw);
        assert_eq!(
            recorded_occurrence(&delivered, release.handoff.raw),
            combined
        );
        let split = recorded_occurrence(&delivered, shortage.raw);
        assert_eq!(recorded_occurrence(&delivered, orphan.raw), split);
        assert_ne!(combined, split);
    }
}

mod bend;
