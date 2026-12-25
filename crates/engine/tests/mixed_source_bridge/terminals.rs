//! Terminal causes and custody faults.
use super::*;

// ---------------------------------------------------------------------------------------
// Bounded custody: a source beyond the declared holds is terminal and named.

#[test]
fn an_onset_beyond_the_declared_holds_is_terminal_and_raw_keeps_the_rest() {
    let mut rig = Rig::new(Setup {
        cells: 2,
        declared_holds: Some(3),
        ..Setup::default()
    });
    rig.send(SECOND, frontier(5_000));
    // One onset forwards and protects its key-up place; two more are refused at the full
    // stage and become tombstones, reaching the declared three held onsets.
    rig.send_all(
        FIRST,
        &[
            message(100, note_on(60)),
            message(110, note_on(61)),
            message(120, note_on(62)),
            frontier(200),
        ],
    );
    rig.service();
    rig.render(256).expect("callback");
    rig.collect();
    assert_eq!(
        rig.control.tombstone_count(rig.generation(FIRST)),
        Some(MixedTransferPlaces::new(2))
    );
    rig.send_all(FIRST, &[message(300, note_on(63)), frontier(400)]);
    rig.stage_all();
    let beyond = rig.packet_of(FIRST, 300);
    let fault = MixedBridgeFault::SourceHolds {
        connection: rig.generation(FIRST),
        onset: beyond,
    };
    assert_eq!(
        rig.settled_of(beyond),
        [Settled::Stage(Err(MixedBridgeError::Fault(fault)))]
    );
    rig.render(256)
        .expect_err("the terminal fault silences the next callback");
    assert!(silent(rig.frame_samples(256..rig.output_frames())));
    let joined = rig.join();
    joined.assert_each_packet_once();
    assert_eq!(joined.teardown.fault(), Some(fault));
    assert_eq!(
        joined.teardown.tombstones().len(),
        2,
        "no tombstone was dropped"
    );
    for frames in [100, 110, 120] {
        assert_eq!(
            joined.raw_state(joined.packet_of(FIRST, frames)),
            RawState::Published(CaptureDisposition::Recorded),
            "raw captured the onsets sound refused"
        );
    }
    assert_eq!(joined.raw_state(beyond), RawState::Cancelled);
}

#[test]
fn a_raw_self_halt_with_a_waiting_peer_packet_keeps_source_custody() {
    let mut rig = Rig::new(Setup::default());
    let peer = message(32, note_on(64));
    rig.send(SECOND, peer);
    rig.raw.halt.request_invalid();
    rig.service();
    assert!(rig.host_halt.is_requested());
    assert!(
        rig.raw_refused.is_empty(),
        "the peer did not cause the raw halt"
    );
    let joined = rig.join();
    assert_eq!(joined.teardown.fault(), Some(MixedBridgeFault::RawSelfHalt));
    assert!(joined.unexamined.contains(&(SECOND, peer)));
}

// ---------------------------------------------------------------------------------------
// Rule 1.8: one closed list of terminal causes; each silences the whole host from the
// callback that observes it, and joined teardown still finds every source ID.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Cause {
    /// The host hands the bridge a stamp behind its source's frontier.
    BridgeOrder,
    /// A source thread offers an observation stamped before its own frontier.
    PreRingOrder,
    /// A source ring stays full past the retry deadline and the producer retires.
    RetryExpired,
    /// The raw owner refuses a ring packet for capacity while raw capture runs.
    RawAdmission,
    /// The source hands over more held onsets than its bridge arm declared.
    SourceHolds,
    /// A source packet of an unbound connection reaches the bridge.
    ForeignSource,
    /// The host command queue loses an accepted command.
    LostCommand,
    /// The host result queue loses an accepted result.
    LostResult,
}

struct Terminal {
    joined: Joined,
    fault: Option<MixedBridgeFault>,
    callbacks: Vec<(usize, usize, Result<(), MixedTransferRenderError>)>,
    raw_refused: Vec<(usize, InputObservation, InputError)>,
    errors: Vec<MixedBridgeError>,
    foreign: Option<ConnectionGeneration>,
    generations: [ConnectionGeneration; 2],
}

/// The first packet of a connection neither bridge source is bound to.
fn foreign_packet() -> MixedSourcePacketId {
    let mut outsider = SimulatedNoteInput::new(
        EndpointId::new("outsider".to_owned()).expect("endpoint"),
        InputLimits {
            cells: InputCapacity::new(8).expect("cells"),
            bytes: PreparedBytes::measured(1 << 16),
        },
    )
    .expect("outsider input");
    MixedSourcePacketId::new(outsider.begin().expect("generation"), 1)
        .expect("nonzero packet serial")
}

fn terminal(cause: Cause, partition: &[usize]) -> Terminal {
    assert_eq!(partition.iter().sum::<usize>(), 256);
    let mut setup = Setup::default();
    match cause {
        Cause::LostCommand => setup.commands.lose_push = Some(3),
        Cause::LostResult => setup.results.lose_push = Some(3),
        Cause::RawAdmission => setup.raw_cells = 8,
        Cause::SourceHolds => setup.declared_holds = Some(1),
        _ => {}
    }
    let mut rig = Rig::new(setup);
    let generations = [rig.generation(FIRST), rig.generation(SECOND)];
    rig.send_all(FIRST, &[message(100, note_on(60)), frontier(300)]);
    rig.send_all(SECOND, &[message(120, note_on(64)), frontier(300)]);
    rig.service();
    assert_eq!(rig.forwarded.len(), 2);
    rig.render_all(partition);
    assert!(
        rig.callbacks.iter().all(|(_, _, result)| result.is_ok()),
        "the first round succeeds"
    );
    rig.collect();
    let mut foreign = None;
    match cause {
        Cause::BridgeOrder => {
            let input = note_on(61);
            let id = rig
                .raw
                .control
                .offer_observation(generations[FIRST], message(400, input))
                .expect("raw admits the message at its own time");
            // A host defect: the next source packet's handoff names a stamp
            // behind the source's frontier.
            let packet =
                MixedSourcePacketId::new(generations[FIRST], 3).expect("nonzero packet serial");
            rig.admitted.push(Admitted {
                source: FIRST,
                packet,
                observation: message(400, input),
                raw: RawAdmission::Admitted { id, link: None },
            });
            let staged = rig.control.stage(MixedSourceHandoff {
                packet,
                at: at(50),
                input,
            });
            rig.settled.push((packet, Settled::Stage(staged)));
        }
        Cause::PreRingOrder => {
            let refused = rig.producer(FIRST).submit_owned(message(200, note_on(61)));
            assert!(matches!(
                refused,
                Err(SourceOwnedSendError::Refused(
                    source_custody::SourceSendError::Invalid(_, InputError::Order)
                ))
            ));
        }
        Cause::RetryExpired => {
            for tick in 301..=316 {
                rig.send(FIRST, frontier(tick));
            }
            rig.send(FIRST, frontier(317));
            let token = rig.retries[FIRST]
                .take()
                .expect("a full ring returns its token");
            let retired = rig
                .producer(FIRST)
                .retire_owned(token)
                .expect("the producer's own token");
            assert_eq!(retired.observation(), frontier(317));
        }
        Cause::RawAdmission => {
            for note in 0..32_u8 {
                rig.send(FIRST, message(400 + u64::from(note), note_on(61 + note)));
                rig.stage_all();
                if !rig.raw_refused.is_empty() {
                    break;
                }
            }
            assert!(!rig.raw_refused.is_empty(), "the raw owner filled");
        }
        Cause::SourceHolds => {
            rig.send(FIRST, message(400, note_on(61)));
            rig.stage_all();
            assert!(matches!(
                rig.control.fault(),
                Some(MixedBridgeFault::SourceHolds { .. })
            ));
        }
        Cause::ForeignSource => {
            let packet = foreign_packet();
            foreign = Some(packet.connection());
            let staged = rig.control.stage(MixedSourceHandoff {
                packet,
                at: at(500),
                input: note_on(61),
            });
            assert_eq!(
                staged,
                Err(MixedBridgeError::Fault(MixedBridgeFault::ForeignSource {
                    generation: packet.connection(),
                }))
            );
        }
        Cause::LostCommand | Cause::LostResult => {
            rig.send_all(
                FIRST,
                &[
                    message(400, note_on(61)),
                    message(410, note_off(60)),
                    frontier(600),
                ],
            );
            rig.send(SECOND, frontier(600));
        }
    }
    rig.service();
    rig.render_all(partition);
    rig.collect();
    rig.render_all(partition);
    rig.render_all(partition);
    let fault = rig.control.fault();
    let callbacks = rig
        .callbacks
        .iter()
        .map(|&(start, frames, result)| {
            (
                start,
                frames,
                result.map_err(MixedHostRenderError::transfer_view),
            )
        })
        .collect();
    let raw_refused = rig.raw_refused.clone();
    let errors = rig.errors.clone();
    Terminal {
        joined: rig.join(),
        fault,
        callbacks,
        raw_refused,
        errors,
        foreign,
        generations,
    }
}

impl Terminal {
    /// From the first failing callback on, every callback failed and was silent;
    /// earlier callbacks succeeded, and the successful prefix sounded.
    fn first_failing(&self) -> (usize, MixedTransferRenderError) {
        let failing = self
            .callbacks
            .iter()
            .position(|(_, _, rendered)| rendered.is_err())
            .expect("the fault reached the audio half");
        for (index, &(start, frames, rendered)) in self.callbacks.iter().enumerate() {
            let samples = self.joined.frame_samples(start..start + frames);
            if index < failing {
                assert!(rendered.is_ok(), "callback {index} succeeds");
                if start >= 128 {
                    assert!(
                        !silent(samples),
                        "callback {index} sounds after both onsets"
                    );
                }
            } else {
                assert!(
                    rendered.is_err() && silent(samples),
                    "callback {index} is silent"
                );
            }
        }
        assert!(
            !silent(self.joined.frame_samples(0..self.callbacks[failing].0)),
            "the successful prefix sounds"
        );
        let (start, _, rendered) = self.callbacks[failing];
        (start, rendered.expect_err("failing callback"))
    }

    fn assert_terminal_raw_custody(&self, start: usize) {
        assert!(
            self.joined.raw_halted && self.joined.host_halted,
            "terminal fault halts capture and both sources"
        );
        for receipt in &self.joined.receipts {
            let tick = match receipt.observation {
                InputObservation::Message { tick, .. } | InputObservation::Frontier { tick } => {
                    tick
                }
            };
            let expected = match receipt.observation {
                _ if tick >= InputTick::new(start as u64) => RawState::Cancelled,
                InputObservation::Message { .. } => {
                    RawState::Published(CaptureDisposition::Recorded)
                }
                InputObservation::Frontier { .. } => RawState::Fenced,
            };
            assert_eq!(receipt.state, expected, "{receipt:?}");
        }
    }
}

#[test]
fn every_terminal_cause_silences_the_host_from_its_callback_and_keeps_raw_custody() {
    for cause in [
        Cause::BridgeOrder,
        Cause::PreRingOrder,
        Cause::RetryExpired,
        Cause::RawAdmission,
        Cause::SourceHolds,
        Cause::ForeignSource,
        Cause::LostCommand,
        Cause::LostResult,
    ] {
        let run = terminal(cause, &[256]);
        let first = run.generations[FIRST];
        let (start, error) = run.first_failing();
        let expected = match cause {
            Cause::BridgeOrder => MixedBridgeFault::SourceOrder {
                connection: first,
                at: at(50),
                frontier: at(300),
            },
            Cause::PreRingOrder => MixedBridgeFault::Source {
                connection: first,
                fault: MixedSourceFault::PreRing(InputError::Order),
            },
            Cause::RetryExpired => MixedBridgeFault::Source {
                connection: first,
                fault: MixedSourceFault::RetryExpired,
            },
            Cause::RawAdmission => MixedBridgeFault::Source {
                connection: first,
                fault: MixedSourceFault::RawAdmission(run.raw_refused[0].2),
            },
            Cause::SourceHolds => MixedBridgeFault::SourceHolds {
                connection: first,
                onset: run.joined.packet_of(FIRST, 400),
            },
            Cause::ForeignSource => MixedBridgeFault::ForeignSource {
                generation: run.foreign.expect("foreign generation"),
            },
            Cause::LostCommand => MixedBridgeFault::Transfer(MixedTransferFault::Remote),
            Cause::LostResult => MixedBridgeFault::Transfer(MixedTransferFault::ResultProtocol {
                received: run
                    .joined
                    .teardown
                    .transfer()
                    .invalid_result()
                    .expect("the out-of-order result is retained"),
                expected: run.joined.teardown.transfer().lost().first().copied(),
            }),
        };
        assert_eq!(run.fault, Some(expected), "{cause:?}");
        assert_eq!(run.joined.teardown.fault(), Some(expected), "{cause:?}");
        // The first cause wins: every later call or report observes the halt.
        let faults = run
            .errors
            .iter()
            .filter(|error| matches!(error, MixedBridgeError::Fault(_)))
            .count();
        assert!(faults <= 1, "{cause:?} reported {:?}", run.errors);
        assert!(
            run.errors
                .iter()
                .all(|error| matches!(error, MixedBridgeError::Fault(fault) | MixedBridgeError::Halted(fault) if *fault == expected)),
            "{cause:?} reported {:?}",
            run.errors
        );
        let expected_error = match cause {
            Cause::LostCommand => MixedTransferRenderError::CommandOrder,
            _ => MixedTransferRenderError::RemoteHalt,
        };
        assert_eq!(error, expected_error, "{cause:?}");
        // Control-detected causes before the second callback silence it; a lost result
        // is found by the collection after it.
        let expected_start = if cause == Cause::LostResult { 512 } else { 256 };
        assert_eq!(start, expected_start, "{cause:?}");
        run.joined.assert_each_packet_once();
        // One terminal scope: capture ends exactly where sound does. Everything raw
        // stamped before the failing callback was captured; everything else, including
        // packets raw already held for that callback, was cancelled.
        run.assert_terminal_raw_custody(start);
        let custody = run.joined.teardown.transfer().custody();
        if matches!(cause, Cause::LostCommand | Cause::LostResult) {
            assert_eq!(custody, MixedTransferCustody::Lost, "{cause:?}");
            let lost = run.joined.teardown.transfer().lost();
            assert_eq!(lost.len(), 1);
            assert!(
                run.joined
                    .teardown
                    .held()
                    .iter()
                    .any(|(_, custody)| matches!(
                        custody,
                        MixedSourceCustody::Command {
                            id,
                            place: MixedCommandPlace::Lost
                        } if *id == lost[0]
                    ))
            );
        } else {
            assert_eq!(custody, MixedTransferCustody::Complete, "{cause:?}");
        }
    }
}

#[test]
fn every_terminal_cause_keeps_its_first_fault_quantum_across_callback_partitions() {
    let partitions: [&[usize]; 4] = [&[256], &[64, 64, 64, 64], &[128, 128], &[1, 37, 90, 128]];
    for cause in [
        Cause::BridgeOrder,
        Cause::PreRingOrder,
        Cause::RetryExpired,
        Cause::RawAdmission,
        Cause::SourceHolds,
        Cause::ForeignSource,
        Cause::LostCommand,
        Cause::LostResult,
    ] {
        let reference = terminal(cause, partitions[0]);
        let reference_fault = reference.fault.expect("terminal fault");
        let reference_start = reference.first_failing().0;
        reference.joined.assert_each_packet_once();
        reference.assert_terminal_raw_custody(reference_start);
        for &partition in &partitions[1..] {
            let run = terminal(cause, partition);
            let fault = run.fault.expect("terminal fault");
            match (reference_fault, fault) {
                (
                    MixedBridgeFault::SourceOrder {
                        at: reference_at,
                        frontier: reference_frontier,
                        ..
                    },
                    MixedBridgeFault::SourceOrder {
                        connection,
                        at,
                        frontier,
                    },
                ) => {
                    assert_eq!(connection, run.generations[FIRST]);
                    assert_eq!((at, frontier), (reference_at, reference_frontier));
                }
                (
                    MixedBridgeFault::Source {
                        fault: reference_cause,
                        ..
                    },
                    MixedBridgeFault::Source {
                        connection,
                        fault: actual,
                    },
                ) => {
                    assert_eq!(connection, run.generations[FIRST]);
                    assert_eq!(actual, reference_cause);
                }
                (
                    MixedBridgeFault::ForeignSource { .. },
                    MixedBridgeFault::ForeignSource { generation },
                ) => assert_eq!(Some(generation), run.foreign),
                (
                    MixedBridgeFault::SourceHolds {
                        onset: expected, ..
                    },
                    MixedBridgeFault::SourceHolds { connection, onset },
                ) => {
                    assert_eq!(connection, run.generations[FIRST]);
                    assert_eq!(onset.serial(), expected.serial());
                }
                (MixedBridgeFault::Transfer(expected), MixedBridgeFault::Transfer(actual)) => {
                    assert_eq!(actual, expected)
                }
                _ => panic!("{cause:?} {partition:?}: {fault:?} differs from {reference_fault:?}"),
            }
            let start = run.first_failing().0;
            assert_eq!(start, reference_start, "{cause:?} {partition:?}");
            run.joined.assert_each_packet_once();
            run.assert_terminal_raw_custody(start);
        }
    }
}

#[test]
fn an_oversized_terminal_callback_reports_the_halt_before_shape_and_stops_raw() {
    let mut rig = Rig::new(Setup::default());
    rig.send(FIRST, message(100, note_on(60)));
    rig.stage_all();
    let raw = admitted_in(&rig.admitted, rig.packet_of(FIRST, 100))
        .raw_id()
        .expect("raw capture runs");
    let source = rig.generation(FIRST);
    assert_eq!(
        rig.control
            .report_source_fault(source, MixedSourceFault::RetryExpired),
        MixedBridgeError::Fault(MixedBridgeFault::Source {
            connection: source,
            fault: MixedSourceFault::RetryExpired,
        })
    );
    assert_eq!(
        rig.render(BLOCK as usize + 1),
        Err(MixedHostRenderError::Direct(
            MixedTransferRenderError::RemoteHalt
        ))
    );
    assert_eq!(rig.raw_callbacks.last(), Some(&false));
    assert!(rig.host_halt.is_requested() && rig.raw.halt.is_requested());
    assert!(
        rig.raw_completions.occupied_len() > 0,
        "the raw halt produced a completion in this callback"
    );
    rig.collect_raw();
    assert_eq!(
        rig.receipts
            .iter()
            .find(|receipt| receipt.id == raw)
            .map(|receipt| receipt.state),
        Some(RawState::Cancelled)
    );
    assert!(silent(&rig.rendered));
}

// ---------------------------------------------------------------------------------------
// Rule 1.9: one script under four callback partitions. The control schedule is fixed to
// whole 1024-frame rounds, as the rule requires for collector timing.

/// Everything a run produced that must not depend on the partition. Raw IDs, command
/// IDs and identities are renamed by first appearance, since each run issues fresh
/// connection generations and a fresh identity table.
#[derive(Debug, PartialEq)]
pub(super) struct Trace {
    pub(super) reports: Vec<String>,
    pub(super) splits: Vec<String>,
    fault: Option<MixedBridgeFault>,
    failing: Option<(usize, MixedTransferRenderError)>,
    held: Vec<String>,
    /// Every raw receipt, which joined teardown adds.
    raw: Vec<String>,
}

pub(super) fn trace(rig: &Rig, joined: Option<&MixedBridgeTeardown>) -> Trace {
    let mut identities: Vec<NoteIdentity> = Vec::new();
    let mut name = |identity: NoteIdentity| {
        let index = identities
            .iter()
            .position(|seen| *seen == identity)
            .unwrap_or_else(|| {
                identities.push(identity);
                identities.len() - 1
            });
        format!("n{index}")
    };
    let packet_name = |packet: MixedSourcePacketId| {
        let admitted = admitted_in(&rig.admitted, packet);
        format!("s{}#{}", admitted.source, packet.serial())
    };
    let anonymous = |text: String| {
        text.replace(&format!("{:?}", rig.generation(FIRST)), "first")
            .replace(&format!("{:?}", rig.generation(SECOND)), "second")
    };
    let mut reports = Vec::new();
    let mut splits = Vec::new();
    for (packet, settled) in &rig.settled {
        match settled {
            Settled::Report(report) => {
                let outcome = match report.outcome() {
                    MixedBridgeOutcome::NoteOn(Ok(identity)) => format!("on {}", name(identity)),
                    MixedBridgeOutcome::NoteOn(Err(refused)) => format!("on refused {refused:?}"),
                    MixedBridgeOutcome::KeyUp { onset, result } => {
                        let retired = match result {
                            Ok(MixedKeyUpRetired::Released(identity)) => {
                                format!("released {}", name(identity))
                            }
                            other => format!("{other:?}"),
                        };
                        format!("up {} {retired}", packet_name(onset))
                    }
                    other => format!("{other:?}"),
                };
                reports.push(format!(
                    "{} #{} {} {} {} {outcome}",
                    packet_name(*packet),
                    report.id().get(),
                    report.nominal_at(),
                    report.stamp(),
                    report.executed_at(),
                ));
            }
            other => splits.push(anonymous(format!("{} {other:?}", packet_name(*packet)))),
        }
    }
    let failing = rig.callbacks.iter().find_map(|&(start, _, rendered)| {
        rendered.err().map(|error| (start, error.transfer_view()))
    });
    let held = joined.map_or_else(Vec::new, |teardown| {
        teardown
            .held()
            .iter()
            .map(|(packet, custody)| format!("{} {custody:?}", packet_name(*packet)))
            .collect()
    });
    Trace {
        reports,
        splits,
        fault: rig.control.fault().map(|fault| match fault {
            MixedBridgeFault::Transfer(fault) => MixedBridgeFault::Transfer(fault),
            other => other,
        }),
        failing,
        held,
        raw: Vec::new(),
    }
}

/// Three rounds of control then 1024 rendered frames each, then one silent round. The
/// third round's first command is lost by the host queue, so audio faults at the first
/// boundary of that round, 2048, whatever the partition.
fn partitioned(partition: &[usize]) -> (Trace, Vec<f32>) {
    assert_eq!(partition.iter().sum::<usize>(), 1_024);
    let mut setup = Setup {
        cells: 4,
        ..Setup::default()
    };
    setup.commands.lose_push = Some(11);
    let mut rig = Rig::new(setup);
    let rounds: [(&[InputObservation], &[InputObservation]); 3] = [
        (
            &[
                message(100, note_on(60)),
                message(300, bend(12_288)),
                message(600, note_off(60)),
                frontier(1_000),
            ],
            &[
                message(200, note_on(64)),
                message(400, note_on(65)),
                frontier(1_000),
            ],
        ),
        (
            &[
                message(1_124, note_on(62)),
                message(1_400, note_on(63)),
                message(1_500, note_on(66)),
                message(1_600, note_off(66)),
                message(1_700, note_off(62)),
                frontier(2_024),
            ],
            &[
                message(1_200, note_off(64)),
                message(1_300, note_off(65)),
                frontier(2_024),
            ],
        ),
        (
            &[message(2_148, note_off(63)), frontier(3_048)],
            &[message(2_200, note_on(67)), frontier(3_048)],
        ),
    ];
    for (first, second) in rounds {
        rig.send_all(FIRST, first);
        rig.send_all(SECOND, second);
        rig.service();
        rig.render_all(partition);
        rig.collect();
    }
    rig.render_all(partition);
    rig.collect();
    let rendered = rig.rendered.clone();
    let partial = trace(&rig, None);
    let callbacks = rig.callbacks.clone();
    let joined = rig.join();
    joined.assert_each_packet_once();
    // Rebuild the trace with the teardown's held source IDs named the same way.
    let held = joined
        .teardown
        .held()
        .iter()
        .map(|(packet, custody)| {
            let admitted = admitted_in(&joined.admitted, *packet);
            format!("s{}#{} {custody:?}", admitted.source, packet.serial())
        })
        .collect();
    drop(callbacks);
    let raw = raw_trace(&joined.admitted, &joined.receipts);
    (
        Trace {
            held,
            raw,
            ..partial
        },
        rendered,
    )
}

#[test]
fn one_script_keeps_identities_outcomes_and_fault_quantum_across_partitions() {
    let irregular = [1, 63, 130, 7, 300, 2, 64, 457];
    let partitions: [Vec<usize>; 4] = [
        vec![1_024],
        vec![Q; 1_024 / Q],
        vec![256; 4],
        irregular.to_vec(),
    ];
    let (reference, audio) = partitioned(&partitions[0]);
    assert_eq!(
        reference.failing,
        Some((2_048, MixedTransferRenderError::CommandOrder)),
        "the lost command faults audio at the third round's first boundary"
    );
    assert_eq!(
        reference.fault,
        Some(MixedBridgeFault::Transfer(MixedTransferFault::Remote))
    );
    assert!(
        reference
            .splits
            .iter()
            .any(|split| split.contains("StageFull")),
        "the script exercises a stage split: {:?}",
        reference.splits
    );
    assert!(!silent(&audio[..2_048]), "the first two rounds sound");
    assert!(
        reference
            .raw
            .iter()
            .any(|receipt| receipt.contains("Published(Recorded)"))
            && reference
                .raw
                .iter()
                .any(|receipt| receipt.contains("Cancelled")),
        "raw captured the first rounds and cancelled the faulted one: {:?}",
        reference.raw
    );
    assert!(
        silent(&audio[2_048..]),
        "every sample from the fault on is silent"
    );
    for partition in &partitions[1..] {
        let (run, samples) = partitioned(partition);
        assert_eq!(run, reference, "partition {partition:?} changed the trace");
        assert!(
            samples[..2_048]
                .iter()
                .zip(&audio[..2_048])
                .all(|(a, b)| a.to_bits() == b.to_bits()),
            "partition {partition:?} changed the audio of the successful callbacks"
        );
    }
}

// ---------------------------------------------------------------------------------------
// Rule 1.10: a fault with packets in every custody state; teardown classifies each.

#[test]
fn a_fault_with_packets_in_every_custody_state_finds_each_source_id_exactly_once() {
    // The result queue really holds two results while reporting the admitted places, so
    // audio's third uncollected result push fails: a terminal `ResultPush`.
    let mut setup = Setup {
        cells: 6,
        ..Setup::default()
    };
    setup.results.reported_capacity = Some(places());
    setup.results.ring = HeapRb::new(2);
    let mut rig = Rig::new(setup);
    // Round one: one onset is served and its result settled; it stays open.
    rig.send_all(FIRST, &[message(100, note_on(60)), frontier(200)]);
    rig.send_all(SECOND, &[frontier(200)]);
    rig.service();
    rig.render(256).expect("first callback");
    rig.collect();
    let settled_onset = rig
        .report_of(rig.packet_of(FIRST, 100))
        .expect("settled onset");
    // Round two is staged whole before the pump: the open onset's protected cell and two
    // more onsets leave room for the bend but not for the onsets at 320 and 340, which
    // leave tombstones. Four commands go out; the key-up at 700 waits for the second
    // source's frontier in its cell.
    rig.send_all(
        FIRST,
        &[
            message(300, note_on(61)),
            message(310, note_on(62)),
            message(320, note_on(63)),
            message(330, bend(4_096)),
            message(340, note_on(64)),
            frontier(650),
            message(700, note_off(61)),
        ],
    );
    rig.send_all(SECOND, &[message(305, note_on(70)), frontier(600)]);
    rig.service();
    let tombstoned = rig.packet_of(FIRST, 320);
    assert_eq!(
        rig.settled_of(tombstoned),
        [Settled::Stage(Ok(MixedStaged::Split(
            MixedSplit::StageFull
        )))]
    );
    assert_eq!(rig.forwarded.len(), 5);
    // Source-side custody the raw owner never sees: a full ring and one owned retry.
    for tick in 701..=716 {
        rig.send(FIRST, frontier(tick));
    }
    rig.send(FIRST, frontier(717));
    assert!(rig.retries[FIRST].is_some(), "the producer owns a retry");
    // Audio pushes results 2 and 3, fails on 4 and leaves command 5 unserved. The
    // terminal callback halts the raw owner and both producers with it.
    rig.render(256).expect_err("the third result push fails");
    rig.send(SECOND, frontier(800));
    rig.collect();
    let fault = rig.control.fault();
    let joined = rig.join();
    // Raw classification: the onset captured before the fault is recorded; everything
    // after it, including the packets raw already held for the failing callback, was
    // cancelled when the terminal callback halted capture before raw rendered it.
    assert!(joined.raw_halted, "the terminal callback halted capture");
    for (packet, state, sound) in joined.ledger() {
        let expected = if packet == settled_onset.packet().expect("a source report") {
            RawState::Published(CaptureDisposition::Recorded)
        } else {
            RawState::Cancelled
        };
        assert_eq!(state, expected, "packet {packet:?} with sound {sound:?}");
    }
    assert_eq!(
        joined.teardown.transfer().audio_fault(),
        Some(MixedTransferRenderError::ResultPush)
    );
    assert_eq!(
        fault,
        Some(MixedBridgeFault::Transfer(MixedTransferFault::Remote))
    );
    assert_eq!(
        joined.teardown.transfer().custody(),
        MixedTransferCustody::Complete
    );
    joined.assert_each_packet_once();
    let held = joined.teardown.held();
    let place = |frames: u64| {
        let packet = joined
            .admitted
            .iter()
            .find(|admitted| admitted.at(FIRST, frames) || admitted.at(SECOND, frames))
            .expect("admitted")
            .packet;
        held.iter()
            .find(|(held, _)| *held == packet)
            .map(|(_, custody)| *custody)
    };
    let command = |frames: u64| match place(frames) {
        Some(MixedSourceCustody::Command { place, .. }) => place,
        other => panic!("{frames} is not a command: {other:?}"),
    };
    assert_eq!(command(300), MixedCommandPlace::Uncollected);
    assert_eq!(command(305), MixedCommandPlace::Uncollected);
    assert_eq!(command(310), MixedCommandPlace::PendingResult);
    assert_eq!(command(330), MixedCommandPlace::Unserved);
    assert_eq!(place(700), Some(MixedSourceCustody::Staged));
    assert_eq!(place(100), None, "the settled onset left the bridge");
    let second_tombstone = joined.packet_of(FIRST, 340);
    assert_eq!(
        joined.teardown.tombstones(),
        [
            (tombstoned, MixedOnsetRefusal::StageFull),
            (second_tombstone, MixedOnsetRefusal::StageFull),
        ]
    );
    // Every merger handle is named by its onset: the settled one and the three in flight.
    let open: Vec<_> = joined
        .teardown
        .open()
        .iter()
        .map(|(onset, state)| (onset.expect("named onset"), *state))
        .collect();
    assert!(open.contains(&(
        settled_onset.packet().expect("a source report"),
        MixedTransferHandleState::Open
    )));
    assert_eq!(open.len(), 4);
    // Ring and producer custody the raw owner never saw, and an observation the halted
    // host refused at its producer.
    assert_eq!(joined.unexamined.len(), 16);
    assert_eq!(joined.retired, [frontier(717)]);
    assert_eq!(joined.halted_sends, [(SECOND, frontier(800))]);
}

#[test]
fn a_failed_command_push_leaves_its_source_id_unsent_and_the_older_ones_unserved() {
    let mut setup = Setup::default();
    setup.commands.reported_capacity = Some(places());
    setup.commands.ring = HeapRb::new(2);
    let mut rig = Rig::new(setup);
    rig.send_all(
        FIRST,
        &[
            message(100, note_on(60)),
            message(200, note_on(61)),
            message(300, note_on(62)),
            frontier(400),
        ],
    );
    rig.send(SECOND, frontier(400));
    rig.service();
    assert_eq!(rig.forwarded.len(), 2);
    // The pump that met the failed push reports the fault; later calls see the halt.
    assert!(matches!(
        rig.errors.as_slice(),
        [
            MixedBridgeError::Fault(MixedBridgeFault::Transfer(
                MixedTransferFault::CommandPush { .. }
            )),
            MixedBridgeError::Halted(_),
        ]
    ));
    rig.render(256).expect_err("the halt silences audio");
    let joined = rig.join();
    joined.assert_each_packet_once();
    assert_eq!(
        joined.teardown.transfer().custody(),
        MixedTransferCustody::Complete
    );
    let places: Vec<_> = joined
        .teardown
        .held()
        .iter()
        .map(|(_, custody)| *custody)
        .collect();
    assert!(matches!(
        places.as_slice(),
        [
            MixedSourceCustody::Command {
                place: MixedCommandPlace::Unserved,
                ..
            },
            MixedSourceCustody::Command {
                place: MixedCommandPlace::Unserved,
                ..
            },
            MixedSourceCustody::Command {
                place: MixedCommandPlace::Unsent,
                ..
            },
        ]
    ));
    // The unsent onset's merger handle is still named by its source onset.
    assert_eq!(joined.teardown.open().len(), 3);
    assert!(
        joined
            .teardown
            .open()
            .iter()
            .all(|(onset, _)| onset.is_some())
    );
}

// ---------------------------------------------------------------------------------------
// A quiescent full command ring splits the selected onset rather than deadlocking it in
// front of the key-ups whose places it is waiting for.

#[test]
fn a_quiescent_full_command_ring_splits_the_selected_onset_and_consumes_its_key_up() {
    let mut rig = Rig::new(Setup {
        cells: 40,
        ..Setup::default()
    });
    // Thirty-two onsets: thirty-one reserve every place but one, so the
    // thirty-second can never take its own place and its key-up's.
    for note in 0..16_u8 {
        let base = 10 + 2 * u64::from(note);
        rig.send(FIRST, message(base, note_on(30 + note)));
        rig.send(SECOND, message(base + 1, note_on(60 + note)));
        rig.service();
    }
    // The last onset's pairing place is already redeemed when its key-up reaches the
    // stage. A later command-ring split must use that staged key-up's own cell.
    rig.send(SECOND, message(43, note_off(75)));
    rig.stage_all();
    rig.send(FIRST, frontier(100));
    // Each round serves and collects every outstanding command before the next pump,
    // so the ring is quiescent whenever the merger's places run out.
    let last = rig.packet_of(SECOND, 41);
    for _ in 0..8 {
        rig.service();
        rig.render(256).expect("callback");
        rig.collect();
        if !rig.settled_of(last).is_empty() {
            break;
        }
    }
    // While any command was outstanding the head waited; only a quiescent ring splits.
    assert!(rig.waits.contains(&MixedBridgeWait::Commands));
    assert_eq!(
        rig.settled_of(last),
        [Settled::Pump(MixedSplit::CommandsFull)]
    );
    assert_eq!(rig.forwarded.len(), 31);
    // Its already-staged key-up carries the refusal; every other key-up keeps its place.
    for note in 0..16_u8 {
        rig.send(FIRST, message(200 + u64::from(note), note_off(30 + note)));
        if note != 15 {
            rig.send(SECOND, message(200 + u64::from(note), note_off(60 + note)));
        }
    }
    rig.send(FIRST, frontier(1_000));
    rig.send(SECOND, frontier(1_000));
    for _ in 0..4 {
        rig.service();
        rig.render(256).expect("callback");
        rig.collect();
    }
    let last_up = rig.packet_of(SECOND, 43);
    assert_eq!(
        rig.settled_of(last_up),
        [Settled::Pump(MixedSplit::AfterRefusedOnset {
            onset: last,
            reason: MixedOnsetRefusal::CommandsFull,
        })]
    );
    assert!(rig.errors.is_empty(), "{:?}", rig.errors);
    let joined = rig.join();
    joined.assert_each_packet_once();
    assert!(joined.teardown.held().is_empty());
    assert!(joined.teardown.open().is_empty());
    assert!(joined.teardown.tombstones().is_empty());
}
