//! Exhaustive ownership traversal; inline Copy values cannot own heap storage.
use super::*;
use crate::snapshot_storage::{HeapBacking, SnapshotStorageBytes, SnapshotStorageError};
crate::snapshot_storage::scalar!(
    ArpOctaveRequest,
    ChordSelection,
    NoteRandomSeed,
    StrumDirection,
    ArpMode,
    ArpVelocity,
    ArpRate,
    LfoShape,
    EnvelopeTrigger,
    NoteSignal
);
crate::snapshot_storage::fields!(Arpeggiator {
    mode,
    rate,
    octaves,
    gate,
    swing,
    velocity,
    latch,
    legato,
    continuous_phase,
    custom
});
impl HeapBacking for NoteGridConfig {
    fn heap_backing(&self) -> Result<SnapshotStorageBytes, SnapshotStorageError> {
        match self {
            Self::ScaleQuantize { root, mask } => root.heap_backing()?.add(mask.heap_backing()?),
            Self::Chord {
                intervals,
                selection,
                strum,
                direction,
            } => intervals
                .heap_backing()?
                .add(selection.heap_backing()?)?
                .add(strum.heap_backing()?)?
                .add(direction.heap_backing()?),
            Self::Arpeggiator(v0) => v0.heap_backing(),
            Self::Humanize {
                velocity,
                gate,
                seed,
            } => velocity
                .heap_backing()?
                .add(gate.heap_backing()?)?
                .add(seed.heap_backing()?),
            Self::Euclidean {
                steps,
                pulses,
                rotation,
                step_length,
                pitch,
                velocity,
            } => steps
                .heap_backing()?
                .add(pulses.heap_backing()?)?
                .add(rotation.heap_backing()?)?
                .add(step_length.heap_backing()?)?
                .add(pitch.heap_backing()?)?
                .add(velocity.heap_backing()?),
            Self::ProbabilityGate { probability, seed } => {
                probability.heap_backing()?.add(seed.heap_backing()?)
            }
            Self::NoteLfo {
                shape,
                period,
                phase,
                depth,
            } => shape
                .heap_backing()?
                .add(period.heap_backing()?)?
                .add(phase.heap_backing()?)?
                .add(depth.heap_backing()?),
            Self::StepLfo { steps, step_length } => {
                steps.heap_backing()?.add(step_length.heap_backing()?)
            }
            Self::Envelope {
                attack,
                decay,
                peak,
                trigger,
            } => attack
                .heap_backing()?
                .add(decay.heap_backing()?)?
                .add(peak.heap_backing()?)?
                .add(trigger.heap_backing()?),
            Self::Script { source } => source.heap_backing(),
            Self::Delay {
                version,
                delay,
                repeats,
                feedback,
            } => version
                .heap_backing()?
                .add(delay.heap_backing()?)?
                .add(repeats.heap_backing()?)?
                .add(feedback.heap_backing()?),
            Self::Ratchet {
                step_length,
                count,
                decay,
            } => step_length
                .heap_backing()?
                .add(count.heap_backing()?)?
                .add(decay.heap_backing()?),
        }
    }
}
crate::snapshot_storage::fields!(NoteGridNode {
    id,
    description,
    config
});
impl HeapBacking for NoteInput {
    fn heap_backing(&self) -> Result<SnapshotStorageBytes, SnapshotStorageError> {
        match self {
            Self::Notes => Ok(SnapshotStorageBytes::NONE),
            Self::Control(v0) => v0.heap_backing(),
        }
    }
}
crate::snapshot_storage::fields!(NoteGridEdge {
    id,
    from,
    to,
    signal,
    input
});
impl HeapBacking for NoteGridOutput {
    fn heap_backing(&self) -> Result<SnapshotStorageBytes, SnapshotStorageError> {
        match self {
            Self::Source => Ok(SnapshotStorageBytes::NONE),
            Self::Node(v0) => v0.heap_backing(),
        }
    }
}
crate::snapshot_storage::fields!(NoteGrid {
    id,
    name,
    description,
    color,
    nodes,
    edges,
    output
});
