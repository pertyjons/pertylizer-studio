//! Crate-internal bridge fixtures: what the public API cannot reach or practically
//! exhaust. The audio boundary is set directly to place a head exactly at the window
//! edge or at the end of the clock, the merger's identity spaces are spent directly, and
//! the custody lists are prepared smaller than the merger's bounds.
//!
//! The reset fixtures run the old bridge's audio half in the public reset wrapper: the
//! old arm takes effect at 64, its compiled Stop applies at 192, and the successor is a
//! fresh bridge armed for `B = 448` over the same two sources.

use ringbuf::{
    HeapCons, HeapProd, HeapRb,
    traits::{Consumer, Observer, Producer, Split},
};

use super::super::{
    super::{
        CompiledPayload, MixedBridgeResetAudio, MixedBridgeResetRefusal,
        MixedBridgeResetRenderError, MixedBridgeResetState, MixedBridgeStopAccepted,
        MixedIngressCommandId, MixedOneShotArmError, history_tests,
    },
    MixedTransferCustody, MixedTransferOwnerRefusal, MixedTransferRenderError,
};
use super::*;
use crate::{
    host::{
        EndpointId,
        input::{InputCapacity, InputLimits, SimulatedNoteInput},
    },
    quantities::{ChannelLayout, EventCount, PreparedBytes},
    render::AudioBlockMut,
    schedule::PlanEvent,
    time::PlanPosition,
};

mod panics;
mod reset;
mod reset_faults;
mod reset_rig;
use reset_rig::*;
mod ring;
pub(super) use ring::*;

const ON: [u8; 3] = [0x90, 60, 100];
const OFF: [u8; 3] = [0x80, 60, 0];

/// One callback of the 512-frame harness profile, in whole quanta.
const WINDOW: u64 = 512;

#[test]
fn software_bridge_binds_arrival_provenance_and_settles_both_source_releases() {
    use crate::host::software_input::SoftwareInputPair;
    use crate::time::TimeSource;
    let profile = history_tests::mixed_profile();
    let sources = SoftwareInputPair::open().expect("software sources");
    let depth = MixedJoinedPrepared::transfer_capacity(&profile).get();
    let (prepared, candidate) = history_tests::one_shot_with_boundary_on(true);
    let armed = prepared
        .arm_software_bridge(
            candidate,
            &profile,
            &sources,
            MixedTransferFence {
                stage_cells: MixedTransferPlaces::new(8),
                held_onsets: MixedTransferPlaces::new(16),
                peer_wait: FrameCount::new(64),
            },
            Ring(HeapRb::new(depth + 1)),
            Ring(HeapRb::new(depth + 1)),
        )
        .expect("Arrival arm");
    let mut rig = Rig {
        armed,
        first: Source {
            generation: sources.sources().first(),
            serial: 0,
        },
        second: Source {
            generation: sources.sources().second(),
            serial: 0,
        },
    };
    assert_eq!(
        rig.armed
            .audio
            .inner
            .test_ingress
            .envelope(SampleTime::new(100))
            .source(),
        TimeSource::Arrival
    );
    for second in [false, true] {
        let on = if second {
            rig.second.handoff(100, ON)
        } else {
            rig.first.handoff(100, ON)
        };
        assert_eq!(rig.stage(on), Ok(MixedStaged::Staged));
    }
    for first in [true, false] {
        let (packet, at) = if first {
            rig.first.frontier(128)
        } else {
            rig.second.frontier(128)
        };
        rig.armed
            .control
            .advance_frontier(packet, at)
            .expect("source frontier");
    }
    while matches!(rig.pump().expect("pump"), MixedPumpStep::Forwarded { .. }) {}
    rig.render(128).expect("compiled and software notes render");
    let onsets = rig.collect();
    assert_eq!(onsets.len(), 2);
    assert!(
        onsets
            .iter()
            .all(|report| matches!(report.outcome(), MixedBridgeOutcome::NoteOn(Ok(_))))
    );
    for first in [true, false] {
        let off = if first {
            rig.first.handoff(140, OFF)
        } else {
            rig.second.handoff(140, OFF)
        };
        assert_eq!(rig.stage(off), Ok(MixedStaged::Staged));
        let (packet, at) = if first {
            rig.first.frontier(192)
        } else {
            rig.second.frontier(192)
        };
        rig.armed
            .control
            .advance_frontier(packet, at)
            .expect("release frontier");
    }
    while matches!(
        rig.pump().expect("release pump"),
        MixedPumpStep::Forwarded { .. }
    ) {}
    rig.render(128).expect("releases render");
    assert_eq!(rig.collect().len(), 2);
    let teardown = rig.join();
    assert_eq!(teardown.fault(), None);
    assert!(
        teardown.held().is_empty()
            && teardown.open().is_empty()
            && teardown.tombstones().is_empty()
    );
}

#[test]
fn the_window_is_one_largest_callback_in_whole_quanta_inside_the_horizon() {
    let rig = Rig::new();
    let profile = history_tests::mixed_profile();
    assert_eq!(rig.armed.control.state.window, FrameCount::new(WINDOW));
    assert!(
        profile.limits().events().forward_event_horizon() > FrameCount::new(WINDOW),
        "the window gate is stricter than the horizon audio enforces"
    );
}

#[test]
fn a_head_at_the_window_end_waits_and_one_frame_earlier_forwards_at_its_own_stamp() {
    let mut rig = Rig::new();
    let stamp = 4 * WINDOW;
    let on = rig.first.handoff(stamp, ON);
    assert_eq!(rig.stage(on), Ok(MixedStaged::Staged));
    rig.release_peer(stamp + 1);

    // The window is `[boundary, boundary + window)`: a head at its end waits in its cell.
    rig.set_boundary(stamp - WINDOW);
    assert_eq!(
        rig.pump(),
        Ok(MixedPumpStep::Idle(MixedBridgeWait::Window {
            stamp: SampleTime::new(stamp),
            end: SampleTime::new(stamp),
        }))
    );
    assert_eq!(
        rig.armed.control.lane_charge(rig.first.generation),
        Some((MixedTransferPlaces::new(1), MixedTransferPlaces::new(1))),
        "the head and its protected key-up place stay staged"
    );
    assert_eq!(
        rig.armed.control.transfer.inner.ingress_outstanding,
        MixedIngressQueueCount::NONE,
        "nothing waits in the command ring or the ingress queue"
    );
    assert_eq!(rig.armed.control.fault(), None, "waiting is not a fault");

    // One frame later the head is inside and keeps its nominal stamp.
    rig.set_boundary(stamp - WINDOW + 1);
    assert!(matches!(
        rig.pump(),
        Ok(MixedPumpStep::Forwarded { stamp: forwarded, .. }) if forwarded == SampleTime::new(stamp)
    ));
}

#[test]
fn an_unrepresentable_window_is_terminal_clock_exhaustion_and_keeps_the_head() {
    let mut rig = Rig::new();
    let on = rig.first.handoff(100, ON);
    assert_eq!(rig.stage(on), Ok(MixedStaged::Staged));
    rig.release_peer(200);
    let boundary = u64::MAX - WINDOW + 1;
    rig.set_boundary(boundary);
    let fault = MixedBridgeFault::ClockExhausted {
        boundary: SampleTime::new(boundary),
    };
    assert_eq!(rig.pump(), Err(MixedBridgeError::Fault(fault)));
    assert_eq!(rig.pump(), Err(MixedBridgeError::Halted(fault)));
    assert_eq!(rig.armed.control.fault(), Some(fault));
    assert_eq!(
        rig.render(64),
        Err(MixedTransferRenderError::RemoteHalt),
        "the halt silences audio"
    );
    let teardown = rig.join();
    assert_eq!(teardown.fault(), Some(fault));
    assert_eq!(teardown.held(), [(on.packet, MixedSourceCustody::Staged)]);
}

#[test]
fn spent_command_ids_and_cell_generations_are_terminal_and_keep_the_head() {
    // The command-ID space.
    let mut rig = Rig::new();
    let on = rig.first.handoff(100, ON);
    assert_eq!(rig.stage(on), Ok(MixedStaged::Staged));
    rig.release_peer(200);
    rig.armed.control.transfer.inner.last_ingress_id = Some(MixedIngressCommandId(u64::MAX));
    let fault = MixedBridgeFault::Transfer(MixedTransferFault::CommandIdExhausted);
    assert_eq!(rig.pump(), Err(MixedBridgeError::Fault(fault)));
    let teardown = rig.join();
    assert_eq!(teardown.fault(), Some(fault));
    assert_eq!(teardown.held(), [(on.packet, MixedSourceCustody::Staged)]);

    // Every occurrence cell's generations.
    let mut rig = Rig::new();
    let on = rig.first.handoff(100, ON);
    assert_eq!(rig.stage(on), Ok(MixedStaged::Staged));
    rig.release_peer(200);
    rig.armed
        .control
        .transfer
        .inner
        .occurrence_ledger
        .exhaust_cells_after(0);
    let fault = MixedBridgeFault::Transfer(MixedTransferFault::OccurrenceCellsExhausted);
    assert_eq!(rig.pump(), Err(MixedBridgeError::Fault(fault)));
    let teardown = rig.join();
    assert_eq!(teardown.fault(), Some(fault));
    assert_eq!(teardown.held(), [(on.packet, MixedSourceCustody::Staged)]);
}

#[test]
fn a_full_journal_makes_the_head_wait_until_collection_frees_an_entry() {
    let mut rig = Rig::new();
    rig.armed.control.state.forwarded.limit = 1;
    let first = rig.first.handoff(100, ON);
    let second = rig.first.handoff(110, [0x90, 61, 100]);
    assert_eq!(rig.stage(first), Ok(MixedStaged::Staged));
    assert_eq!(rig.stage(second), Ok(MixedStaged::Staged));
    rig.release_peer(200);
    assert!(matches!(rig.pump(), Ok(MixedPumpStep::Forwarded { .. })));
    assert_eq!(
        rig.pump(),
        Ok(MixedPumpStep::Idle(MixedBridgeWait::Commands)),
        "an outstanding command can still free the journal"
    );
    assert_eq!(rig.armed.control.state.forwarded.len(), 1);
    assert_eq!(
        rig.armed.control.lane_charge(rig.first.generation),
        Some((MixedTransferPlaces::new(1), MixedTransferPlaces::new(2))),
        "the waiting head kept its cell"
    );
    rig.render(128).expect("serving callback");
    assert_eq!(rig.collect().len(), 1);
    assert!(
        matches!(rig.pump(), Ok(MixedPumpStep::Forwarded { packet, .. }) if packet == second.packet)
    );
    assert_eq!(rig.armed.control.fault(), None);
}

#[test]
fn a_full_handle_table_with_nothing_outstanding_splits_the_onset_and_consumes_its_key_up() {
    let mut rig = Rig::new();
    rig.armed.control.state.handles.limit = 1;
    let held = rig.first.handoff(100, ON);
    assert_eq!(rig.stage(held), Ok(MixedStaged::Staged));
    rig.release_peer(1_000);
    assert!(matches!(rig.pump(), Ok(MixedPumpStep::Forwarded { .. })));
    rig.render(128).expect("serving callback");
    assert_eq!(rig.collect().len(), 1, "the held note's handle stays open");

    let refused = rig.first.handoff(110, [0x90, 61, 100]);
    assert_eq!(rig.stage(refused), Ok(MixedStaged::Staged));
    assert_eq!(
        rig.pump(),
        Ok(MixedPumpStep::Split {
            packet: refused.packet,
            split: MixedSplit::CommandsFull,
        })
    );
    assert_eq!(
        rig.armed.control.state.handles.len(),
        1,
        "never past its bound"
    );
    assert_eq!(
        rig.armed.control.tombstone_count(rig.first.generation),
        Some(MixedTransferPlaces::new(1))
    );
    let key_up = rig.first.handoff(120, [0x80, 61, 0]);
    assert_eq!(
        rig.stage(key_up),
        Ok(MixedStaged::Split(MixedSplit::AfterRefusedOnset {
            onset: refused.packet,
            reason: MixedOnsetRefusal::CommandsFull,
        }))
    );
    // The held note's own key-up still forwards into its reserved place.
    let held_up = rig.first.handoff(130, OFF);
    assert_eq!(rig.stage(held_up), Ok(MixedStaged::Staged));
    assert!(
        matches!(rig.pump(), Ok(MixedPumpStep::Forwarded { packet, .. }) if packet == held_up.packet)
    );
    rig.render(128).expect("serving callback");
    assert_eq!(rig.collect().len(), 1);
    let teardown = rig.join();
    assert_eq!(teardown.fault(), None);
    assert!(teardown.tombstones().is_empty() && teardown.open().is_empty());
}

#[test]
fn a_split_onset_with_a_staged_key_up_leaves_no_tombstone() {
    let mut rig = Rig::new();
    rig.armed.control.state.handles.limit = 1;
    rig.armed.control.state.lanes[0].held.limit = 2;
    let held = rig.first.handoff(100, ON);
    assert_eq!(rig.stage(held), Ok(MixedStaged::Staged));
    rig.release_peer(1_000);
    assert!(matches!(rig.pump(), Ok(MixedPumpStep::Forwarded { .. })));
    rig.render(128).expect("serving callback");
    assert_eq!(rig.collect().len(), 1);

    let refused = rig.first.handoff(140, [0x90, 61, 100]);
    let refused_up = rig.first.handoff(150, [0x80, 61, 0]);
    assert_eq!(rig.stage(refused), Ok(MixedStaged::Staged));
    assert_eq!(rig.stage(refused_up), Ok(MixedStaged::Staged));
    assert_eq!(
        rig.pump(),
        Ok(MixedPumpStep::Split {
            packet: refused.packet,
            split: MixedSplit::CommandsFull,
        })
    );
    assert_eq!(
        rig.armed.control.tombstone_count(rig.first.generation),
        Some(MixedTransferPlaces::NONE),
        "the staged key-up already left the pairing table"
    );
    let next = rig.first.handoff(160, [0x90, 62, 100]);
    assert_eq!(rig.stage(next), Ok(MixedStaged::Staged));
    assert_eq!(rig.armed.control.fault(), None);
    assert_eq!(
        rig.pump(),
        Ok(MixedPumpStep::Split {
            packet: refused_up.packet,
            split: MixedSplit::AfterRefusedOnset {
                onset: refused.packet,
                reason: MixedOnsetRefusal::CommandsFull,
            },
        })
    );
    assert_eq!(rig.armed.control.fault(), None);
}

#[test]
fn a_source_beyond_the_declared_holds_is_terminal_before_any_table_grows() {
    let mut rig = Rig::new();
    // The bound counts every onset whose key-up has not arrived, whether staged,
    // forwarded or refused, so two staged onsets reach a declared bound of two.
    rig.armed.control.state.lanes[0].held.limit = 2;
    rig.release_peer(10_000);
    let first = rig.first.handoff(100, ON);
    let second = rig.first.handoff(110, [0x90, 61, 100]);
    assert_eq!(rig.stage(first), Ok(MixedStaged::Staged));
    assert_eq!(rig.stage(second), Ok(MixedStaged::Staged));
    let third = rig.first.handoff(120, [0x90, 62, 100]);
    let fault = MixedBridgeFault::SourceHolds {
        connection: rig.first.generation,
        onset: third.packet,
    };
    assert_eq!(rig.stage(third), Err(MixedBridgeError::Fault(fault)));
    assert_eq!(
        rig.armed.control.lane_charge(rig.first.generation),
        Some((MixedTransferPlaces::new(2), MixedTransferPlaces::new(2))),
        "the refused onset took no cell"
    );
    assert_eq!(
        rig.armed.control.held_onsets(rig.first.generation),
        Some(MixedTransferPlaces::new(2))
    );
    assert_eq!(
        rig.armed.control.tombstone_count(rig.first.generation),
        Some(MixedTransferPlaces::NONE)
    );
    let teardown = rig.join();
    assert_eq!(teardown.fault(), Some(fault));
    assert_eq!(teardown.held().len(), 2);
}

#[test]
fn same_key_onsets_pair_their_key_ups_first_in_first_out_on_their_own_channel() {
    let mut rig = Rig::new();
    let first_on = rig.first.handoff(100, ON);
    let second_on = rig.first.handoff(110, ON);
    let first_up = rig.first.handoff(120, OFF);
    let second_up = rig.first.handoff(130, OFF);
    for handoff in [first_on, second_on, first_up, second_up] {
        assert_eq!(rig.stage(handoff), Ok(MixedStaged::Staged));
    }
    // Key 60 on another channel, and a third key-up of key 60, find no onset.
    let other_channel = rig.first.handoff(140, [0x81, 60, 0]);
    let stray = rig.first.handoff(150, OFF);
    for unpaired in [other_channel, stray] {
        assert_eq!(
            rig.stage(unpaired),
            Ok(MixedStaged::Split(MixedSplit::Unpaired))
        );
    }
    assert_eq!(
        rig.armed.control.held_onsets(rig.first.generation),
        Some(MixedTransferPlaces::NONE)
    );
    rig.release_peer(1_000);
    let mut forwarded = Vec::new();
    while let Ok(MixedPumpStep::Forwarded { packet, .. }) = rig.pump() {
        forwarded.push(packet);
    }
    assert_eq!(forwarded.len(), 4);
    assert_eq!(forwarded[..2], [first_on.packet, second_on.packet]);
    assert_eq!(forwarded[2..], [first_up.packet, second_up.packet]);
    rig.render(512).expect("serving callback");
    let pairs: Vec<_> = rig
        .collect()
        .iter()
        .filter_map(|report| match report.outcome() {
            MixedBridgeOutcome::KeyUp { onset, .. } => {
                Some((report.packet().expect("a source report"), onset))
            }
            _ => None,
        })
        .collect();
    assert_eq!(pairs.len(), 2);
    assert_eq!(pairs[0], (first_up.packet, first_on.packet));
    assert_eq!(pairs[1], (second_up.packet, second_on.packet));
    let teardown = rig.join();
    assert_eq!(teardown.fault(), None);
    assert!(teardown.open().is_empty(), "both same-key notes retired");
}

#[test]
fn a_repeated_source_serial_is_terminal_and_stages_nothing() {
    let mut rig = Rig::new();
    let on = rig.first.handoff(100, ON);
    assert_eq!(rig.stage(on), Ok(MixedStaged::Staged));
    let repeated = MixedSourceHandoff {
        at: SampleTime::new(110),
        input: Midi1Input::from_bytes([0x90, 61, 100]).expect("message"),
        ..on
    };
    let fault = MixedBridgeFault::SourceSerial {
        packet: on.packet,
        previous: Some(on.packet),
    };
    assert_eq!(rig.stage(repeated), Err(MixedBridgeError::Fault(fault)));
    assert_eq!(
        rig.armed.control.lane_charge(rig.first.generation),
        Some((MixedTransferPlaces::new(1), MixedTransferPlaces::new(1)))
    );
    let teardown = rig.join();
    assert_eq!(teardown.fault(), Some(fault));
    assert_eq!(teardown.held(), [(on.packet, MixedSourceCustody::Staged)]);
}

#[test]
fn a_missing_first_or_middle_source_packet_is_terminal() {
    let mut missing_first = Rig::new();
    let first_packet =
        MixedSourcePacketId::new(missing_first.first.generation, 2).expect("nonzero packet serial");
    let handoff = MixedSourceHandoff {
        packet: first_packet,
        at: SampleTime::new(100),
        input: Midi1Input::from_bytes(ON).expect("message"),
    };
    let fault = MixedBridgeFault::SourceSerial {
        packet: first_packet,
        previous: None,
    };
    assert_eq!(
        missing_first.stage(handoff),
        Err(MixedBridgeError::Fault(fault))
    );
    assert_eq!(missing_first.join().fault(), Some(fault));

    let mut missing_middle = Rig::new();
    let first = missing_middle.first.handoff(100, ON);
    assert_eq!(missing_middle.stage(first), Ok(MixedStaged::Staged));
    let skipped = MixedSourceHandoff {
        packet: MixedSourcePacketId::new(missing_middle.first.generation, 3)
            .expect("nonzero packet serial"),
        at: SampleTime::new(110),
        input: Midi1Input::from_bytes([0x90, 61, 100]).expect("message"),
    };
    let fault = MixedBridgeFault::SourceSerial {
        packet: skipped.packet,
        previous: Some(first.packet),
    };
    assert_eq!(
        missing_middle.stage(skipped),
        Err(MixedBridgeError::Fault(fault))
    );
    assert_eq!(missing_middle.join().fault(), Some(fault));
}

#[test]
fn source_packet_identity_refuses_zero_serial() {
    let source = Source::new("zero-serial");
    assert_eq!(
        MixedSourcePacketId::new(source.generation, 0),
        Err(MixedSourcePacketIdError::ZeroSerial)
    );
}

type ControlPort = MixedTransferControlPort<Prod<MixedTransferCommand>, Cons<MixedTransferResult>>;
type Owner = MixedBridgeResetOwner<Cons<MixedTransferCommand>, Prod<MixedTransferResult>>;
type Wrapper = MixedBridgeResetAudio<Cons<MixedTransferCommand>, Prod<MixedTransferResult>>;

/// The reset boundary, after the old program's Stop at 192.
const B_FRAMES: u64 = 448;
const B: SampleTime = SampleTime::new(B_FRAMES);
const STOP: SampleTime = SampleTime::new(192);
const Q: u64 = QUANTUM_FRAMES as u64;

mod continuation;

mod controller_tests;

mod group_tests;
