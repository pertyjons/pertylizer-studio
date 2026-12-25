//! Audio, source and control threads together.
use super::*;

#[test]
fn source_audio_and_control_threads_join_in_order_with_complete_custody() {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    };

    let mut rig = Rig::new(Setup {
        cells: 6,
        peer_wait: 1 << 20,
        ..Setup::default()
    });
    let stop = Arc::new(AtomicBool::new(false));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    // The simulated source clock is locked to audio: a callback renders only frames whose
    // raw packets control has already sent, as a real host's source timestamps would
    // guarantee. Without it the free-running thread would make raw delivery late.
    let paced = Arc::new(AtomicU64::new(0));
    let mut callback = rig.callback.take().expect("host callback");
    let audio_stop = Arc::clone(&stop);
    let audio_paced = Arc::clone(&paced);
    let audio_thread = std::thread::spawn(move || {
        let mut callbacks = 0_usize;
        let mut samples = vec![0.0_f32; 256];
        while !audio_stop.load(Ordering::Acquire) {
            assert!(
                std::time::Instant::now() < deadline,
                "threaded host progress deadline"
            );
            let next = 256 * (callbacks as u64 + 1);
            if next > audio_paced.load(Ordering::Acquire) {
                // Between callbacks the audio half still takes raw packets off its ring.
                callback.service_between_callbacks();
                std::thread::yield_now();
                continue;
            }
            let rendered = callback.render(&mut samples);
            assert_eq!(
                rendered,
                Rendered {
                    mixed: Ok(()),
                    raw_ok: true
                },
                "fault-free callback"
            );
            callbacks += 1;
            std::thread::yield_now();
        }
        (callback, callbacks)
    });
    let sources: Vec<_> = [FIRST, SECOND]
        .into_iter()
        .map(|source| {
            let mut producer = rig.producers[source].take().expect("producer");
            std::thread::spawn(move || {
                for observation in source_script(source) {
                    let mut attempt = producer.submit_owned(observation);
                    while let Err(SourceOwnedSendError::Retry(token)) = attempt {
                        assert!(
                            std::time::Instant::now() < deadline,
                            "source retry deadline"
                        );
                        std::thread::yield_now();
                        attempt = producer.retry_owned(token);
                    }
                    let (_attempt, _queue) = attempt
                        .expect("the source ring accepts every observation")
                        .parts();
                }
                producer
            })
        })
        .collect();
    // Everything both sources' raw frontiers cover has been sent to raw once nothing is
    // left unsent.
    let pace = |rig: &Rig| {
        if rig.raw_unsent.is_some() {
            return;
        }
        let frontier = |source| {
            rig.admitted
                .iter()
                .filter_map(|admitted| match admitted.observation {
                    InputObservation::Frontier { tick } if admitted.source == source => {
                        Some(tick.as_u64())
                    }
                    _ => None,
                })
                .max()
                .unwrap_or(0)
        };
        paced.store(frontier(FIRST).min(frontier(SECOND)), Ordering::Release);
    };
    while !sources.iter().all(std::thread::JoinHandle::is_finished) {
        rig.service();
        pace(&rig);
        std::thread::yield_now();
    }
    for (source, handle) in sources.into_iter().enumerate() {
        rig.producers[source] = Some(handle.join().expect("source thread"));
    }
    let expected: usize = [FIRST, SECOND]
        .into_iter()
        .map(|source| {
            source_script(source)
                .iter()
                .filter(|observation| matches!(observation, InputObservation::Message { .. }))
                .count()
        })
        .sum();
    // Sound settles when audio serves a command; raw settles once audio has rendered the
    // message's stamp. Both must finish before the audio thread stops.
    let raw_settled = |rig: &Rig| {
        rig.receipts
            .iter()
            .filter(|receipt| matches!(receipt.observation, InputObservation::Message { .. }))
            .count()
    };
    while (rig.settled.len() < expected || raw_settled(&rig) < expected)
        && !audio_thread.is_finished()
    {
        rig.service();
        pace(&rig);
        assert!(rig.errors.is_empty(), "{:?}", rig.errors);
        std::thread::yield_now();
    }
    stop.store(true, Ordering::Release);
    let (callback, callbacks) = audio_thread.join().expect("audio thread");
    assert!(callbacks > 0);
    rig.callback = Some(callback);
    assert_eq!(rig.messages().count(), expected);
    assert!(rig.raw_refused.is_empty());
    // Raw pacing does not pace mixed acceptance: control may submit enough short
    // notes before publication to fill the bounded ingress queue. A named slot
    // drop is legal, but its exact tombstone must consume exactly its own key-up.
    for (packet, settled) in &rig.settled {
        let Settled::Report(onset_report) = settled else {
            continue;
        };
        if let MixedBridgeOutcome::KeyUp { onset, .. } = onset_report.outcome() {
            let paired_onset = rig
                .report_of(onset)
                .expect("every reported key-up has its onset report");
            assert!(
                matches!(paired_onset.outcome(), MixedBridgeOutcome::NoteOn(_)),
                "key-up {packet:?} must name a reported onset, not another outcome"
            );
        }
        let MixedBridgeOutcome::NoteOn(onset_result) = onset_report.outcome() else {
            continue;
        };
        let paired: Vec<_> = rig
            .settled
            .iter()
            .filter_map(|(_, settled)| {
                let Settled::Report(report) = settled else {
                    return None;
                };
                match report.outcome() {
                    MixedBridgeOutcome::KeyUp { onset, result } if onset == *packet => Some(result),
                    _ => None,
                }
            })
            .collect();
        assert_eq!(
            paired.len(),
            1,
            "one exact reported key-up for onset {packet:?}"
        );
        let expected = match onset_result {
            Ok(identity) => MixedKeyUpRetired::Released(identity),
            Err(
                refused @ perty_engine::ingress::IngressRefused::Dropped {
                    resource: perty_engine::ingress::ExhaustedResource::Slot,
                },
            ) => MixedKeyUpRetired::AfterRefusal(refused),
            Err(other) => panic!("unexpected threaded onset refusal for {packet:?}: {other:?}"),
        };
        assert_eq!(
            paired[0],
            Ok(expected),
            "exact paired retirement for onset {packet:?}"
        );
    }
    let joined = rig.join();
    joined.assert_each_packet_once();
    assert_eq!(joined.teardown.fault(), None);
    assert_eq!(
        joined.teardown.transfer().custody(),
        MixedTransferCustody::Complete
    );
    assert!(joined.teardown.held().is_empty());
    assert!(joined.teardown.open().is_empty());
    assert!(joined.unexamined.is_empty() && joined.retired.is_empty());
    assert!(!joined.raw_halted, "raw capture ran to the join's stop");
    for (packet, state, _) in joined.ledger() {
        assert_eq!(
            state,
            RawState::Published(CaptureDisposition::Recorded),
            "packet {packet:?} was captured on time beside the sound path"
        );
    }
}
