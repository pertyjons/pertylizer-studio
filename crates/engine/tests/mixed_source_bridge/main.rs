//! Phase 9 Stage 6's concrete two-source bridge, through the public API only.
//!
//! Two real source rings (the example host's `SourceInbox` and `SourceProducer`, included
//! from `tests/support`) feed one real raw owner, an `InputCaptureControl` split from a
//! prepared capture session, and the bridge's bounded two-source stage. The host offers
//! each ring head to raw capture while it runs and hands the same packet, named by its
//! source ring's ID, to the bridge, which forwards commands through ADR-0078's host
//! queues to the mixed audio half. The raw owner's own packets travel through a second
//! pair of host rings to its `InputCaptureAudio`, which every host callback renders
//! beside the mixed audio half, and control collects the raw owner's `InputReceipt`s.
//!
//! Every test settles each source message handed to the bridge exactly once for sound:
//! by the stage call, by a pump split, by a collected report, or in joined teardown.
//! Joined teardown also returns exactly one raw receipt for every raw admission, whose
//! `matched_onset` is its admission-time link. Where raw linked a key-up, the bridge
//! paired it with the same onset on its own.
//!
//! The host has two halts. A terminal fault, mixed or source, stops the whole host: it
//! requests the sources' host halt, then the raw owner's, and a terminal mixed callback
//! does so before raw renders that callback, so capture ends with sound (rule 1.8). A
//! source refusal, and a raw admission refusal while raw capture runs, are reported to
//! the bridge. Raw capture that interrupts itself, as when its recorder refuses a late
//! packet, stops capture for both sources and nothing else: the host offers raw nothing
//! more and keeps handing both sources' packets to the bridge. It is not reported to the
//! bridge, which would charge the waiting source for its peer's silence.
#![cfg(feature = "mixed-transfer-rehearsal")]

#[path = "../common/mod.rs"]
mod common;

#[path = "../support/callback_probe.rs"]
mod callback_probe;

#[path = "../support/frozen_capacity.rs"]
mod frozen_capacity;

#[path = "../support/instrument_inserts.rs"]
mod instrument_inserts;

#[path = "../support/saved_project_host.rs"]
mod saved_project_host;

// The quality gate runs this binary with the rehearsal feature. Include the selector's
// arithmetic controls here too, so CI executes them rather than only type-checking them.
#[path = "../mixed_capacity_selection.rs"]
mod capacity_selection_controls;

#[allow(
    dead_code,
    reason = "the shared source ring is exercised here through its owned path"
)]
#[path = "../support/source_queue.rs"]
mod source_queue;

#[allow(
    dead_code,
    reason = "the shared source custody is exercised here through its owned path"
)]
#[path = "../support/source_custody.rs"]
mod source_custody;

use std::cell::RefCell;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};

use perty_engine::quantities::MidiChannel;
use perty_engine::{
    compile::{RenderConfig, compile},
    host::{
        ConnectionGeneration, EndpointId,
        input::{
            InputCapacity, InputCaptureAudio, InputCaptureControl, InputCaptureError,
            InputCaptureHalt, InputCaptureSession, InputError, InputEventId, InputLimits,
            InputObservation, InputOutcome, InputRate, InputReceipt, InputReuniteError, InputTick,
            InputTickSpan, SimulatedInputClock, SimulatedNoteInput,
        },
        mixed_targets::MixedTargetAdmission,
        session::{
            LoopRecordingSession, LoopSessionError, SessionCommand, SessionCommandCapacity,
            SessionError, SessionLimits, SessionOutcome, SessionSourceCapacity,
            SessionSourceLimits, SessionSourceOutcome,
            loop_transfer::{
                LoopTransferCompletion, LoopTransferError, LoopTransferId, LoopTransferOutcome,
                LoopTransferPacket,
            },
        },
    },
    identity::NoteIdentity,
    ir::{
        ExecutionScope, GraphIr, IrNodeKind, NodeId, NoteProducerDeclaration, PlanDeclarations,
        PortId, SignalDomain,
    },
    looping::{CompiledLoopStream, LoopPassId, LoopSettings},
    plan::CompiledPlan,
    profile::{CaptureLimits, CaptureLimitsInput, HostProfile, RecordingLimits},
    quantities::{
        Amplitude, CapturePassCount, CaptureResultCount, CaptureSourceCount, ChannelLayout,
        EventCount, HeldNoteCount, Hertz, MidiNote, NormalizedValue, PreparedBytes,
        ProjectionTickCount, Seconds, TrackedInputNoteCount, Velocity,
    },
    recording::notes::{
        CaptureDisposition, CaptureMode, CaptureQuantization, ControllerSnapshot, FixtureRevision,
        FixtureTargetId, Midi1Event, Midi1Input, MusicalInterval, NoteCaptureError,
        loop_capture::{LoopCaptureSession, LoopNoteArmInput},
    },
    render::AudioBlockMut,
    schedule::{AdmittedCompiledStream, CompiledPayload, PlanEvent},
    stream::{
        MixedActivationAdopted, MixedActivationCollectError, MixedActivationKind,
        MixedActivationLoop, MixedActivationOffer, MixedActivationOutcome, MixedActivationReceipt,
        MixedActivationRefusal, MixedActivationRetired, MixedActivationSlot, MixedBridgeArmed,
        MixedBridgeControl, MixedBridgeError, MixedBridgeFault, MixedBridgeOutcome,
        MixedBridgePanicEnd, MixedBridgePanicRefusal, MixedBridgeReport, MixedBridgeResetAudio,
        MixedBridgeResetEnd, MixedBridgeResetOwner, MixedBridgeResetPhase, MixedBridgeResetRefusal,
        MixedBridgeResetRenderError, MixedBridgeResetRetired, MixedBridgeResetState,
        MixedBridgeRetiredControl, MixedBridgeRetiredTeardown, MixedBridgeStopAccepted,
        MixedBridgeTeardown, MixedBridgeWait, MixedCommandPlace, MixedJoinedPrepared,
        MixedJoinedStream, MixedKeyUpRetired, MixedOnsetRefusal, MixedPumpStep, MixedRetiredHandle,
        MixedSourceCustody, MixedSourceFault, MixedSourceHandoff, MixedSourcePacketId, MixedSplit,
        MixedStaged, MixedStampedCandidate, MixedTransferArmError, MixedTransferAudio,
        MixedTransferAudioPort, MixedTransferCommand, MixedTransferConsumer,
        MixedTransferControlPort, MixedTransferCustody, MixedTransferFault, MixedTransferFence,
        MixedTransferHandleState, MixedTransferPedalDown, MixedTransferPlaces,
        MixedTransferProducer, MixedTransferQueue, MixedTransferRenderError, MixedTransferResult,
        MixedTransferSources, MixedTransferSourcesError,
    },
    tempo::{Bpm, MusicalTick, TempoMap},
    time::{FrameCount, PlanPosition, QUANTUM_FRAMES, SampleTime, StreamAnchor},
    transport::{ActivationSequence, LoopInterval},
};
use ringbuf::{
    HeapCons, HeapProd, HeapRb,
    traits::{Consumer, Observer, Producer, Split},
};
use source_custody::{
    SourceHandoff, SourceHostHalt, SourceInbox, SourceOwnedSendError, SourceProducer,
    SourceRetryToken,
};

mod activations;
use activations::*;
mod capture;
mod host;
use host::*;
mod interruptions;
mod joined;
use joined::*;
mod loops;
mod messages;
use messages::*;
mod panic_resets;
use panic_resets::*;
mod panics;
use panics::*;
mod plans;
use plans::*;
mod queues;
use queues::*;
mod raw_limits;
use raw_limits::*;
mod raw_owner;
use raw_owner::*;
mod raw_ring;
mod repeated_resets;
use repeated_resets::*;
mod resets;
use resets::*;
mod rig;
use rig::*;
mod stops;
mod sustain;
mod terminals;
use terminals::*;
mod threads;

const SOURCE_NODE: NodeId = NodeId::new(1);
const ENVELOPE: NodeId = NodeId::new(2);
const AMPLIFIER: NodeId = NodeId::new(3);
const OUTPUT: NodeId = NodeId::new(4);
/// The largest callback any test renders.
const BLOCK: u64 = 1_024;
const Q: usize = QUANTUM_FRAMES as usize;
const FIRST: usize = 0;
const SECOND: usize = 1;

use perty_engine::host::mixed_input::{
    MixedInputRefusal, MixedRawHaltClass as RawHaltClass, MixedRawPolicy, MixedRawPublisher,
    MixedRawSendRefusal, MixedRoutedSound,
};

// ---------------------------------------------------------------------------------------
// Threads: each source thread owns only its producer, the audio thread only the audio
// half and its wrapper, and the control thread everything else.

fn source_script(source: usize) -> Vec<InputObservation> {
    let mut script = Vec::new();
    let offset = 7 * source as u64;
    for note in 0..12_u64 {
        let base = 100 + 50 * note + offset;
        let raw = 48 + 12 * source as u8 + note as u8;
        script.push(message(base, note_on(raw)));
        if note % 3 == 0 {
            script.push(message(base + 10, bend(8_192 + 512 * note as u16)));
        }
        script.push(message(base + 20, note_off(raw)));
        script.push(frontier(base + 40));
    }
    script.push(frontier(10_000));
    script
}
