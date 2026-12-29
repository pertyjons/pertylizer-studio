//! The renderer: the host-driven boundary and the quantum splitting contract.
//!
//! ADR-0001 is what this module implements. The renderer never processes a partial
//! quantum, control is evaluated exactly once per quantum, and a caller block of any
//! size up to the profile's maximum is served from a carry that was primed with `Q`
//! frames of silence at stream start. Partition invariance follows by construction
//! rather than by test: the sequence of quanta does not depend on how the caller
//! chops its requests.
//!
//! # What the render loop may not do
//!
//! No heap allocation, no lock, no I/O, no logging. Every buffer is allocated at
//! preparation, the event scratch is preallocated to the capacity admission approved,
//! and the one sort the loop performs is in place. A caller precondition returns a
//! [`RenderError`]; a `debug_assert` cannot define release behaviour because it
//! compiles out of the build that runs.

#[cfg(feature = "simulated-ingress")]
pub(crate) mod migration;
#[cfg(feature = "simulated-ingress")]
pub use migration::GlobalMigrationError;
#[cfg(feature = "simulated-ingress")]
pub(crate) use migration::PreparedGlobalMigration;

pub mod storage;
#[cfg(test)]
mod storage_original;

use crate::diagnostics::{CompileError, DiagnosticsReport, RenderError};
use crate::node::kernels::{NodeState, TimedControl};
use crate::plan::{CompiledPlan, PlanOp};
use crate::quantities::{ChannelLayout, EventCount, ParameterValue, RecordCount};
use crate::time::{FrameCount, QUANTUM_FRAMES, SampleTime, StreamAnchor, StreamEpoch, TimeSource};

/// How many bytes preparing a renderer will allocate for one call's event
/// resolution, given a plan's capacities.
///
/// It lives next to the allocation it describes and is called by admission, so the two
/// cannot drift: an earlier revision computed the scratch budget from the audio buffers
/// alone, so a raised `max_events_per_quantum` or a large `maximum_block_size` could be
/// reported as fitting and then allocate far past the budget at preparation.
#[must_use]
pub fn event_scratch_bytes(
    max_events_per_quantum: EventCount,
    maximum_block_size: FrameCount,
) -> u64 {
    let quantum = u64::from(QUANTUM_FRAMES);
    let quanta_per_call = maximum_block_size
        .as_u64()
        .div_ceil(quantum)
        .saturating_add(1);
    let events = u64::from(max_events_per_quantum.get()).saturating_mul(quanta_per_call);
    events
        .saturating_mul(size_of::<DueEvent>() as u64)
        .saturating_add(quanta_per_call.saturating_mul(size_of::<u32>() as u64))
}

/// How many bytes preparing a renderer will allocate for the note-identity halves,
/// given a plan's admitted producer partition.
///
/// Both halves are sized by the same partition, and **both hold the ranges**: the minter has
/// one slot and the registry one entry per admitted index, and each keeps its own copy of the
/// per-producer spans. The registry needs them because ADR-0050 clause 5 scopes its mass
/// release by producer, and a budget that charged one copy would report a ceiling preparation
/// then allocates past. It lives next to the allocation it describes for the reason
/// [`event_scratch_bytes`] does — a budget computed anywhere else drifts from what
/// preparation takes.
#[must_use]
pub fn identity_bytes(
    producer_ranges: impl IntoIterator<Item = crate::quantities::HeldNoteCount>,
) -> u64 {
    let mut indices = 0_u64;
    let mut producers = 0_u64;
    for range in producer_ranges {
        indices = indices.saturating_add(u64::from(range.get()));
        producers = producers.saturating_add(1);
    }
    let per_index = (size_of::<crate::identity::Slot>()
        + size_of::<Option<crate::identity::LiveNote>>()) as u64;
    // Two range tables, one per half.
    let spans = producers
        .saturating_mul(size_of::<crate::identity::Range>() as u64)
        .saturating_mul(2);
    indices.saturating_mul(per_index).saturating_add(spans)
}

/// Bound a group of eight releases before taking the maximum with parameter fanout.
/// Multiplying the already fanned-out parameter width would charge that fanout twice.
pub fn release_group_writes(
    writes: crate::quantities::WritesPerNote,
) -> crate::quantities::WritesPerNote {
    crate::quantities::WritesPerNote::at_least(writes.get().saturating_mul(8))
}

/// How many bytes preparing a renderer will allocate for the sample-positioned
/// control scratch, given a plan's per-quantum event capacity and how many records it
/// schedules.
///
/// Beside the allocation for the same reason [`event_scratch_bytes`] is: admission has to
/// state what preparation takes, and two formulas for one allocation drift. One quantum's
/// events bound how many sample-positioned changes that quantum can carry, and the two
/// index tables are one entry per scheduled record plus a terminator.
/// `writes_per_note` is the widest source operation, including [`release_group_writes`],
/// parameter fanout and steal expansion. `boundary_writes_per_note` is the note's own
/// gate and magnitudes, which also bounds its gate and trigger writes at a mass release.
#[must_use]
pub fn timed_control_scratch_bytes(
    max_events_per_quantum: EventCount,
    scheduled_records: RecordCount,
    identity_indices: crate::quantities::HeldNoteCount,
    writes_per_note: crate::quantities::WritesPerNote,
    boundary_writes_per_note: crate::quantities::WritesPerNote,
    modulated_sample_positioned_rows: u32,
    voice_instances: crate::quantities::VoiceCount,
) -> u64 {
    // One quantum's events **times what one of them can expand to**, plus the notes an
    // activation can end at a boundary.
    //
    // `SOUND-INV-021` makes a note-on more than one control write — its gate and the
    // magnitudes describing the note that gate starts — and the invariant requires admission
    // to charge for the expansion. A budget of one write per event is overrun by the first
    // note whose scope declares a pitch and a velocity destination, so the worst case is
    // every event in the quantum being the plan's widest note-on.
    //
    // ADR-0050 clause 5's mass release lowers a gate and every trigger destination of
    // each ended note. These writes land beside the quantum's own event writes, but are
    // charged to no event share. Reserve the entire adoption queue's worst-case width in
    // this scratch too, or the queue can accept gates that the node runs then drop.
    // `SOUND-INV-027`: a modulated sample-positioned row receives its composed value as one
    // control at the quantum's first frame, every quantum, beside the quantum's own writes.
    let controls = u64::from(max_events_per_quantum.get())
        .saturating_mul(u64::from(writes_per_note.get()))
        .saturating_add(
            u64::from(identity_indices.get())
                .saturating_mul(u64::from(boundary_writes_per_note.get())),
        )
        .saturating_add(u64::from(modulated_sample_positioned_rows))
        .saturating_add(u64::from(scheduled_records.get()))
        .saturating_mul(size_of::<TimedControl>() as u64);
    // And the pre-pass's reset marks: one steal control and the quantum's assignment offsets and reset flag per voice instance, which is
    // how a steal's reset reaches a modulator evaluated ahead of the quantum's positioned
    // writes.
    let prepass_resets = u64::from(voice_instances.get())
        .saturating_mul((size_of::<TimedControl>() + size_of::<PrepassMarks>()) as u64);
    let articulation = u64::from(voice_instances.get())
        .saturating_mul(
            (size_of::<VoiceArticulationLane>()
                + (QUANTUM_FRAMES as usize) * size_of::<crate::articulation::VoicePitchSample>())
                as u64,
        )
        .saturating_add(
            u64::from(max_events_per_quantum.get())
                .saturating_mul(size_of::<TimedArticulation>() as u64),
        );
    // And the queue those gate-downs wait in between adoption and the boundary quantum: one
    // control and one node index per identity the partition holds. Preparation allocates
    // both, so a budget that charged only the scratch above would report a ceiling
    // preparation then allocates past — which is admission passing a plan it should refuse.
    // An independent review found the two vectors uncharged.
    // Since ADR-0026 a note's boundary release lowers its trigger destinations beside its
    // gate, so each ended note can owe up to a note's width of gate-downs rather than one.
    let adoption_gates = u64::from(identity_indices.get())
        .saturating_mul(u64::from(boundary_writes_per_note.get()))
        .saturating_add(u64::from(scheduled_records.get()))
        .saturating_mul((size_of::<TimedControl>() + size_of::<usize>()) as u64);
    let index = u64::from(scheduled_records.get())
        .saturating_mul(2)
        .saturating_add(1)
        .saturating_mul(size_of::<u32>() as u64)
        // And the per-record instance table the pre-pass resolves a reset's instance by.
        .saturating_add(u64::from(scheduled_records.get()).saturating_mul(size_of::<u16>() as u64));
    controls
        .saturating_add(prepass_resets)
        .saturating_add(articulation)
        .saturating_add(adoption_gates)
        .saturating_add(index)
}

/// A caller's output block: interleaved samples the renderer writes.
#[derive(Debug)]
#[must_use]
pub struct AudioBlockMut<'a> {
    input: Option<&'a [f32]>,
    samples: &'a mut [f32],
    frames: usize,
    layout: ChannelLayout,
}

impl<'a> AudioBlockMut<'a> {
    /// Split the block at a frame, giving two blocks over the same buffer.
    ///
    /// ADR-0050 clause 4's mechanism. A host block whose quanta straddle an activation
    /// boundary is rendered as two calls, adopting between them, and this is what makes the
    /// two calls possible without copying: the same samples, described as two spans.
    ///
    /// That the audio is unchanged by the split is not an assumption — it is ADR-0001's
    /// partition invariance, which the four-partition test already asserts and which this
    /// only reuses.
    ///
    /// A split outside the block gives the block **back** rather than consuming it, because
    /// a zero-length half is not a call: the renderer would be asked to serve nothing while
    /// the caller still had its whole block to fill. Returning `Err(self)` is what lets the
    /// one caller fall through to rendering it whole without a second borrow.
    pub fn split_at_frame(self, frames: usize) -> Result<(Self, Self), Self> {
        if frames == 0 || frames >= self.frames {
            return Err(self);
        }
        let channels = self.layout.channels();
        let Some(cut) = frames.checked_mul(channels) else {
            return Err(self);
        };
        let rest = self.frames - frames;
        let layout = self.layout;
        let (head, tail) = self.samples.split_at_mut(cut);
        let (input_head, input_tail) = self.input.map_or((None, None), |input| {
            let (left, right) = input.split_at(cut);
            (Some(left), Some(right))
        });
        Ok((
            Self {
                input: input_head,
                samples: head,
                frames,
                layout,
            },
            Self {
                input: input_tail,
                samples: tail,
                frames: rest,
                layout,
            },
        ))
    }

    /// Borrow the same block again, for a caller that must keep it after lending it.
    ///
    /// ADR-0050 clause 4's split path needs both: it hands each half to a renderer call and
    /// must still be able to silence both if either call faults, because the terminal
    /// contract is silence over the **complete** callback rather than over the span the
    /// fault happened in.
    pub fn reborrow(&mut self) -> AudioBlockMut<'_> {
        AudioBlockMut {
            input: self.input,
            samples: self.samples,
            frames: self.frames,
            layout: self.layout,
        }
    }

    /// Write silence over the whole block.
    ///
    /// A fill rather than a loop, and no allocation: this is reachable from the audio
    /// thread's terminal path, where the alternative to silence is playing whatever the
    /// caller's buffer happened to hold.
    pub fn silence(&mut self) {
        self.samples.fill(0.0);
    }

    /// Wrap a caller's buffer, checking that its shape is what it claims.
    ///
    /// The check is here rather than in the render loop so that the loop can index
    /// without branching on shape, and so that a wrong shape is a caller error with a
    /// diagnostic rather than a panic on the audio thread.
    pub fn new(
        samples: &'a mut [f32],
        frames: usize,
        layout: ChannelLayout,
    ) -> Result<Self, RenderError> {
        let needed = frames.saturating_mul(layout.channels());
        if samples.len() != needed {
            return Err(RenderError::OutputBufferShape {
                samples: samples.len(),
                frames,
                layout,
                needed,
            });
        }
        Ok(Self {
            input: None,
            samples,
            frames,
            layout,
        })
    }

    /// Attach live input with the same frame count, layout and interleaving as the output.
    pub fn with_input(mut self, input: &'a [f32]) -> Result<Self, RenderError> {
        if input.len() != self.samples.len() {
            return Err(RenderError::InputBufferShape {
                samples: input.len(),
                needed: self.samples.len(),
            });
        }
        if let Some(sample) = input.iter().position(|sample| !sample.is_finite()) {
            return Err(RenderError::NonFiniteInput { sample });
        }
        self.input = Some(input);
        Ok(self)
    }

    /// The validated interleaved span, for a host mixing separately owned renderers.
    pub fn samples_mut(&mut self) -> &mut [f32] {
        self.samples
    }

    /// How many frames the caller asked for.
    pub const fn frames(&self) -> usize {
        self.frames
    }

    /// The block's channel layout.
    pub const fn layout(&self) -> ChannelLayout {
        self.layout
    }
}

/// What every event carries in addition to its payload.
///
/// ADR-0032 clause 17. It is `Copy` and fixed-size, so it crosses a lock-free queue
/// under the audio thread's rules, and the `epoch` is what makes an event from a dead
/// stream detectable rather than merely unlikely.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct EventEnvelope {
    epoch: StreamEpoch,
    time: SampleTime,
    source: TimeSource,
}

impl EventEnvelope {
    /// Stamp an event.
    pub const fn new(epoch: StreamEpoch, time: SampleTime, source: TimeSource) -> Self {
        Self {
            epoch,
            time,
            source,
        }
    }

    /// The epoch the event was stamped in.
    pub const fn epoch(&self) -> StreamEpoch {
        self.epoch
    }

    /// When the event says it happens.
    ///
    /// **Immutable.** Nothing the renderer does rewrites it: a clamp moves the
    /// *render position*, and the declared sample survives, so a report can say how
    /// far an event was displaced and a recorded performance is never quantized
    /// forward by an overload.
    pub const fn time(&self) -> SampleTime {
        self.time
    }

    /// Where the timestamp came from.
    pub const fn source(&self) -> TimeSource {
        self.source
    }
}

/// Which way a note edge goes.
///
/// An **edge**, not a level: a note is played or let go, and ADR-0001 clause 14 names both
/// as sample-positioned effects. Carrying a float here instead would invite the question
/// of what a gate of `0.5` means, which no caller has ever needed to ask.
///
/// The on edge carries the two magnitudes `SOUND-INV-021` gives it and no others. A
/// release carries neither: what a note's key and velocity describe is the note the gate
/// starts, and release velocity is Phase 6's expression model.
///
/// **Not `Eq`**, because a velocity is a float. It is `PartialEq` like every other payload
/// in this module, and nothing compares note edges for identity — that is what the
/// occurrence is for.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub enum NoteEdge {
    /// The note is played, on this compiled node.
    ///
    /// The node rides on this edge and **only** this edge. `SOUND-INV-017` keeps it off the
    /// release rather than carrying it there and requiring agreement: an event whose
    /// identity names one occurrence and whose node names another has no safe reading, so
    /// the case is made unrepresentable instead of adjudicated.
    On {
        /// Which compiled node is played.
        slot: crate::plan::NoteSlot,
        /// Which keyboard position the note names.
        ///
        /// A **key**, not a frequency: ADR-0025 selects a pre-tuning event contract, so what
        /// frequency this is belongs to the prepared tuning the plan resolves it through.
        key: crate::quantities::MidiNote,
        /// How hard it was struck.
        velocity: crate::quantities::Velocity,
        /// Per-note pitch glide and vibrato coefficients resolved off-thread.
        articulation: crate::articulation::PreparedVoiceArticulation,
    },
    /// The note is let go. The occurrence knows its node; nothing here has to.
    Off,
}

/// One compiled-only restoration restricted to an admitted parameter-group span.
/// Construction needs an admitted group; the renderer independently checks its bound scope.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct ScopedParameterRestore(RestoreScope);

#[derive(Debug, Clone, Copy, PartialEq)]
enum RestoreScope {
    ExclusiveGate {
        slot: crate::plan::ParameterSlot,
        instances: crate::plan::ParameterInstanceSpan,
    },
    CrossingGate {
        note: crate::plan::NoteSlot,
        slot: crate::plan::ParameterSlot,
        instances: crate::plan::ParameterInstanceSpan,
    },
}
impl ScopedParameterRestore {
    pub(crate) const fn exclusive_gate(
        slot: crate::plan::ParameterSlot,
        instances: crate::plan::ParameterInstanceSpan,
    ) -> Self {
        Self(RestoreScope::ExclusiveGate { slot, instances })
    }
    pub(crate) fn crossing_gate(plan: &CompiledPlan, note: crate::plan::NoteSlot) -> Option<Self> {
        if note.plan() != plan.id() {
            return None;
        }
        let slot = plan.note_targets().get(note.index())?.parameter;
        let group = plan.parameter_targets().get(slot.index())?;
        let instances =
            crate::plan::ParameterInstanceSpan::checked(0, group.instances.get(), group.instances)?;
        Some(Self(RestoreScope::CrossingGate {
            note,
            slot,
            instances,
        }))
    }
    pub(crate) const fn crossing_note(self) -> Option<crate::plan::NoteSlot> {
        match self.0 {
            RestoreScope::CrossingGate { note, .. } => Some(note),
            _ => None,
        }
    }
    pub(crate) const fn is_exclusive_gate(self) -> bool {
        matches!(self.0, RestoreScope::ExclusiveGate { .. })
    }
    pub(crate) const fn slot(self) -> crate::plan::ParameterSlot {
        match self.0 {
            RestoreScope::ExclusiveGate { slot, .. } | RestoreScope::CrossingGate { slot, .. } => {
                slot
            }
        }
    }
    pub(crate) const fn instances(self) -> crate::plan::ParameterInstanceSpan {
        match self.0 {
            RestoreScope::ExclusiveGate { instances, .. }
            | RestoreScope::CrossingGate { instances, .. } => instances,
        }
    }
}

impl NoteEdge {
    /// The control value this edge sets.
    ///
    /// Any value above zero raises a gate and zero lowers it, so an edge is one of exactly
    /// two values. Named constants rather than a fallible conversion, because the audio
    /// thread has no way to report a failure and no fallback here would be honest.
    pub const fn value(self) -> ParameterValue {
        match self {
            Self::On { .. } => ParameterValue::ONE,
            Self::Off => ParameterValue::ZERO,
        }
    }
}

/// What an event does.
///
/// **When** it takes effect is not this enum's to say. ADR-0001 clause 14, as ADR-0043
/// restated it, splits on the *effect*: a sample-positioned one — note-on, note-off, gate,
/// retrigger — occurs at the sample its **render position** names, while a control-rate
/// response begins at the first quantum boundary at or after that position, under clause
/// 13's causality rule. The render position is the declared sample unless the preserving
/// late clamp moves a genuinely late event to the first not-yet-rendered boundary. The node
/// kind declares which of the two each of its controls is, admission compiles that into the
/// target, and the renderer reads it. So addressing a gate as a parameter and playing its
/// node as a note reach the same control under the same timing law, and neither payload can
/// be used to escape the other's.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EventPayload {
    /// One admitted source operation lowering all member gates and triggers.
    ReleaseGroup(crate::ingress::ReleaseGroup),
    /// Replace a declared controller source's base layer, preserving automation beneath it.
    Controller(crate::controller::ControllerChange),
    /// Restore both layers of a controller source at an activation boundary.
    RestoreController(crate::controller::ControllerRestore),
    /// Lower the gates of one admitted parameter group at a boundary of an exclusive loop.
    ScopedRestore(ScopedParameterRestore),
    /// Set one compiled parameter slot.
    ///
    /// The slot, not the `(node, parameter)` pair: [`CompiledPlan::resolve_parameter`]
    /// turns an address into one **off the audio thread**, so the render loop indexes
    /// instead of searching, and an address the plan does not have is caught where a
    /// caller can still be told about it.
    SetParameter {
        /// Which compiled parameter.
        slot: crate::plan::ParameterSlot,
        /// The new value, validated where it was built.
        value: ParameterValue,
    },
    /// Play or let go of one compiled node.
    ///
    /// The note-side twin of [`Self::SetParameter`], resolved by
    /// [`CompiledPlan::resolve_note`] under the same rule. It names the node rather than
    /// one of its controls: what being played *means* belongs to the node kind, which is
    /// what lets a caller play a voice without knowing the graph inside it.
    Note {
        /// Which occurrence this edge belongs to.
        ///
        /// `SOUND-INV-017`: the occurrence is the sole authority for which note an event
        /// resolves to. Both edges carry it; only the on edge also names a node.
        identity: crate::identity::NoteIdentity,
        /// Which way the edge goes.
        edge: NoteEdge,
    },
    /// ADR-0058: fade the voice this occurrence sounds on to silence over `frames`, from
    /// this event's position. The occurrence is ended as it is applied; the note that takes
    /// the voice follows as a [`Self::Reset`] and a [`Self::Note`] at the position the fade
    /// completes. Stamped by preparation, off the audio thread, never by a producer.
    Fade {
        /// The occurrence whose voice is taken.
        identity: crate::identity::NoteIdentity,
        /// How long the fade runs.
        frames: FrameCount,
    },
    /// ADR-0058: restore every step of the voice instance this occurrence's index names to
    /// its prepared state at this event's position, so the note that follows attacks from
    /// silence on a fresh instance. Stamped by preparation, as [`Self::Fade`] is.
    Reset {
        /// The occurrence about to start on the instance, whose index names it.
        identity: crate::identity::NoteIdentity,
    },
    /// A typed source update for one live occurrence, at control rate.
    Expression {
        /// The occurrence; no node or voice index can replace it.
        identity: crate::identity::NoteIdentity,
        /// The source and validated magnitude.
        expression: crate::controller::NoteExpression,
    },
    /// `SOUND-INV-021`'s bend: move one occurrence's pitch by an offset in cents, after its
    /// key has been resolved — the per-note expression event ADR-0047 clause 9 reserved. It
    /// lands as the modulation layer of the occurrence's pitch destinations, composed in the
    /// slot under the semitone law, at this event's position; a new occurrence on the voice
    /// starts with the layer at identity. An identity naming no live note is an orphan.
    Bend {
        /// The occurrence whose pitch moves.
        identity: crate::identity::NoteIdentity,
        /// How far, from the frequency its key resolves to.
        cents: crate::quantities::Cents,
    },
}

/// One stamped event.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct TimedEvent {
    envelope: EventEnvelope,
    payload: EventPayload,
}

impl TimedEvent {
    /// An event.
    pub const fn new(envelope: EventEnvelope, payload: EventPayload) -> Self {
        Self { envelope, payload }
    }

    /// The stamp.
    pub const fn envelope(&self) -> EventEnvelope {
        self.envelope
    }

    /// The payload.
    pub const fn payload(&self) -> EventPayload {
        self.payload
    }
}

/// The events one render call is presented with.
///
/// A **prevalidated bounded span**, per the host-profile specification's Phase 1–2
/// presentation rule. The renderer groups these by the same absolute quantum boundaries
/// it renders on, independently of how the caller partitions blocks, and rejects the
/// call if any one quantum exceeds `max_events_per_quantum`. Phase 3 instead presents
/// only sealed, admitted batches for the imminent render call. The span's **total** is
/// not a limit — one call may cover several quanta.
#[derive(Debug, Clone, Copy)]
#[must_use]
pub struct TimedEvents<'a> {
    events: &'a [TimedEvent],
}

impl<'a> TimedEvents<'a> {
    /// No events.
    pub const EMPTY: Self = Self { events: &[] };

    /// A span.
    pub const fn new(events: &'a [TimedEvent]) -> Self {
        Self { events }
    }

    /// The events, in the order the caller presented them.
    pub const fn as_slice(&self) -> &'a [TimedEvent] {
        self.events
    }
}

/// The host-driven renderer boundary.
pub trait Renderer {
    /// Render one caller block.
    ///
    /// Fallible on purpose: an over-full quantum, an oversized callback, and an
    /// exhausted clock are all conditions a release build has to define, and a
    /// `debug_assert` defines none of them.
    fn render(
        &mut self,
        output: AudioBlockMut<'_>,
        events: TimedEvents<'_>,
    ) -> Result<(), RenderError>;
}

#[derive(Clone, Copy, Debug, Default)]
struct PrepassMarks {
    /// Voice group whose deferred reset follows an earlier fade.
    faded_note: Option<crate::plan::NoteSlot>,
    reset: bool,
    assignments: crate::time::VoiceAssignments,
}

/// One event, resolved to a render position.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct DueEvent {
    pub(crate) position: SampleTime,
    pub(crate) arrival: u32,
    pub(crate) payload: EventPayload,
    /// Cached once in render order, before the count/write passes mutate anything.
    /// A group needs only note-slot indices: identity and table stay in its payload.
    resolved: ResolvedEvent,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum ResolvedEvent {
    Ordinary {
        target: Option<ResolvedTarget>,
        note: Option<crate::plan::NoteSlot>,
    },
    Group([Option<std::num::NonZeroU32>; crate::ingress::RELEASE_GROUP_CAPACITY]),
}

/// Where a sample-positioned event's effect lands, resolved once per call.
///
/// The index of the **parameter slot** it writes, since `P05-S007a`: the node and the
/// control are the target table's row at that index, and the slot state the write is
/// composed through is the parallel table's. One index for both is what keeps a write from
/// reaching a kernel by a path the slot does not see.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ResolvedTarget {
    pub(crate) slot: usize,
    /// How many consecutive rows the write covers: a parameter's whole group for a
    /// `SetParameter`, one row — the note's own voice — for a note edge (`P06-S001`).
    pub(crate) rows: usize,
}

impl DueEvent {
    /// The value the scratch is filled with at preparation.
    ///
    /// Never read: `scratch_len` bounds every read, and the fill exists so the buffer can
    /// be allocated to its full length once. That is what makes growth *impossible* in
    /// the loop rather than merely unlikely — a `Vec::push` with spare capacity does not
    /// allocate, but a `Vec::push` is still a call that can.
    const FILL: Self = Self {
        position: SampleTime::ZERO,
        resolved: ResolvedEvent::Ordinary {
            target: None,
            note: None,
        },
        arrival: 0,
        payload: EventPayload::SetParameter {
            // Never read: `scratch_len` bounds every read of the scratch. The identity
            // is the first a process can issue, so even if it were read it would name a
            // plan this renderer does not hold.
            slot: crate::plan::ParameterSlot::new(crate::plan::PlanId::FILL, 0),
            value: ParameterValue::ZERO,
        },
    };
}

/// Counters a call accumulates before committing them.
///
/// Held locally so that a call which fails validation leaves the published counters
/// untouched: a rejected call must not move renderer state, and the diagnostics report
/// is renderer state.
#[derive(Debug, Clone, Copy, Default)]
struct PendingCounts {
    late: u32,
    stale_epoch: u32,
    foreign_slot: u32,
    arrival_stamped: u32,
    orphan_note: u32,
    /// The most recent orphan's occurrence, for the report's attribution.
    last_orphan_note: Option<crate::identity::NoteIdentity>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct VoiceArticulationLane {
    pub(crate) state: crate::articulation::VoiceArticulationState,
    pub(crate) active_in_quantum: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TimedArticulation {
    pub(crate) first_voice: u16,
    pub(crate) last_voice: u16,
    pub(crate) offset: crate::time::QuantumOffset,
    pub(crate) articulation: Option<crate::articulation::PreparedVoiceArticulation>,
}

impl TimedArticulation {
    pub(crate) const EMPTY: Self = Self {
        first_voice: 0,
        last_voice: 0,
        offset: crate::time::QuantumOffset::ZERO,
        articulation: None,
    };
}

/// An admitted plan, prepared for one stream epoch.
#[derive(Debug)]
#[must_use]
pub struct PreparedRenderer {
    /// Shared with [`crate::stream::StreamControl`] rather than copied.
    ///
    /// A compiled plan is immutable for the life of a stream (`SOUND-INV-003`), and both
    /// halves read it: the control to build and place a schedule, the renderer to run one.
    /// One allocation shared is what keeps the resource report honest — a second copy would
    /// be memory admission never accounted for — and the `Arc` is cloned once at
    /// preparation, never on the audio thread.
    plan: std::sync::Arc<CompiledPlan>,
    epoch: StreamEpoch,
    anchor: StreamAnchor,
    clock: SampleTime,
    channels: usize,
    /// Per-source buffers, `Q` frames each, back to back.
    buffers: Vec<f32>,
    /// Interleaved output frames waiting to be served.
    output_carry: Vec<f32>,
    /// How many frames of [`Self::output_carry`] are live.
    carry_frames: usize,
    /// Which occurrences are sounding right now, and on which node.
    ///
    /// **The audio thread's half**, and separate from the minter for the reason
    /// [`crate::identity::LiveNotes`] gives: stamping runs ahead of the render, so the
    /// minter's state is not what is sounding when an event is applied. The minter itself
    /// is [`crate::stream::StreamControl`]'s — ADR-0050 clause 9 gives the two halves
    /// different owners so that a schedule can be built while this one renders.
    live_notes: crate::identity::LiveNotes,
    /// Host input folded to mono at ingress. All voice instances share each input quantum.
    input_carry: Vec<f32>,
    input_frames: usize,
    input_offset: usize,
    node_states: Vec<NodeState>,
    /// `SOUND-INV-023`'s parameter slots, one per row of the plan's target table and
    /// parallel to it by construction. Every write the loop makes to a control — a
    /// `SetParameter`, a note's gate or magnitude, an adopted activation's gate-down — is
    /// composed through the slot at the same index before it reaches node state or a
    /// kernel's control run.
    parameter_slots: Vec<slot::SlotState>,
    script_values: Vec<crate::script::ParameterLayers>,
    /// `SOUND-INV-024`'s control buffers: one quantum of values per quantum-rate slot,
    /// written by the slot's advance before the schedule walk and read per frame by the
    /// kernel. Sample-positioned slots have none; their writes land as timed controls.
    ramp_buffers: Vec<f32>,
    /// Where each quantum-rate slot's buffer starts in [`Self::ramp_buffers`], by slot
    /// index; `usize::MAX` for a slot that has none.
    ramp_offsets: Vec<usize>,
    /// Where each node's run of buffers starts, plus a terminator — the slice a kernel is
    /// handed as its ramps, in its declaration's control order.
    ramp_starts: Vec<usize>,
    /// One owned history buffer per scheduled state record. Preparation allocates
    /// payloads off-thread; compatible readmission transfers each owner in O(1).
    history: Vec<Box<[f32]>>,
    /// Whether a modulation lands on each row (`SOUND-INV-027`). A marked row advances its
    /// segment in the pre-pass, once its last edge has been composed, rather than ahead of
    /// it; an unmarked row advances before the pre-pass as before.
    modulated: Vec<bool>,
    /// Captured last-frame scalars for `PreviousQuantum` modulation sources, read in the next
    /// quantum's pre-pass and zeroed per voice on steal reset (`SOUND-INV-027`, ADR-0104 Stage 8).
    delayed_modulations: Vec<f32>,
    /// The pre-pass's reset marks, one per voice instance: the quantum's steal reset for
    /// that instance, handed to each modulator step of the instance as its one positioned
    /// control where `prepass_marks` says one is (ADR-0058 clause 4, `SOUND-INV-027`).
    /// Two vectors rather than one of options so the slice a kernel is handed is a
    /// bounds-checked `get` over this one.
    prepass_resets: Vec<TimedControl>,
    prepass_marks: Vec<PrepassMarks>,
    voice_articulations: Vec<VoiceArticulationLane>,
    voice_pitch_buffers: Vec<crate::articulation::VoicePitchSample>,
    voice_art_events: Vec<TimedArticulation>,
    voice_art_event_len: usize,
    any_voice_articulation_active: bool,
    /// The voice instance each scheduled record belongs to, `u16::MAX` for a record the
    /// plan renders once; built from the plan's instance groups so the pre-pass resolves an
    /// instance by one indexed read rather than a walk over the groups.
    record_instance: Vec<u16>,
    /// Whether the plan writes the carry at all, decided once at preparation so the
    /// loop does not re-derive a topology fact per quantum.
    has_output: bool,
    /// Whether any sample-positioned parameter row receives modulation (`SOUND-INV-027`).
    /// When false, `collect_timed_controls` skips both full-row scans per quantum.
    has_modulated_sample_rows: bool,
    /// Fixed-length scratch for one call's resolved events.
    ///
    /// Allocated to `max_events_per_quantum` times the quanta a call can render, and
    /// written by index — never grown. [`Self::scratch_len`] is how much of it is live.
    event_scratch: Vec<DueEvent>,
    scratch_len: usize,
    quantum_counts: Vec<u32>,
    /// One quantum's sample-positioned control changes, grouped by the node they move.
    ///
    /// Rebuilt before each quantum renders and never grown. Its length is one quantum's
    /// declared event capacity **plus** the identity partition, because an activation's mass
    /// release adds a gate-down per note it ends and those are not events.
    timed_controls: Vec<TimedControl>,
    /// The gate-downs an adopted activation owes, waiting for the quantum at its boundary.
    ///
    /// ADR-0050 clause 5 applies the mass release as one bounded operation rather than as
    /// one event per voice, so these never reach the arbiter and are charged to no share.
    /// They are written here at adoption and merged into the next quantum's controls, which
    /// is the only place a kernel reads a gate.
    ///
    /// Preallocated to the identity partition — the most notes that can be sounding at once
    /// — and written by index. `adoption_gate_len` says how much is live.
    adoption_gates: Vec<TimedControl>,
    /// Which parameter slot each queued gate-down writes, in the same order.
    ///
    /// Beside the control rather than inside it because [`TimedControl`] is what a kernel is
    /// handed and a kernel already knows which node it is: adding a field there would put a
    /// value in the hot slice that nothing reads. The slot rather than the node, because the
    /// slot's target row names the node and the write is composed through the slot.
    adoption_gate_slots: Vec<usize>,
    adoption_gate_len: usize,
    /// Where each node's run of [`Self::timed_controls`] starts, plus a terminator.
    ///
    /// `control_starts[n] .. control_starts[n + 1]` reserves node `n`'s capacity.
    /// The kernel borrows only its current `control_fill[n]` records, so unwritten
    /// capacity never replays older edges. Both bounds are resolved by indexing rather
    /// than searching or relying on the order node slots appear in.
    control_starts: Vec<u32>,
    /// How far each node's run has been filled, while it is being built.
    control_fill: Vec<u32>,
    diagnostics: DiagnosticsReport,
}

impl PreparedRenderer {
    /// Prepare an admitted plan for one already-issued stream epoch.
    ///
    /// Everything the render loop touches is allocated here. The output carry is
    /// primed with `Q` frames of silence, which is ADR-0001 clause 6 and the reason
    /// clause 5's loop can serve any `N` — including `N < Q` and any irregular
    /// sequence — without rendering a quantum whose input has not arrived.
    ///
    /// **Crate-private, and it takes the epoch and the table identity rather than issuing
    /// them.** [`crate::stream::StreamControl::open`] is the public door, and it is what
    /// keeps the two halves of one stream from being mismatched: the registry built here
    /// must answer to the minter the control holds, because the renderer's foreign filter
    /// compares an occurrence's table against this registry's.
    pub(crate) fn prepare(
        plan: std::sync::Arc<CompiledPlan>,
        anchor: StreamAnchor,
        epoch: StreamEpoch,
        minter: crate::identity::TableId,
    ) -> Result<Self, CompileError> {
        #[cfg(test)]
        if storage_original::enabled() {
            return Self::prepare_original(plan, anchor, epoch, minter);
        }
        let quote = storage::RendererStorageQuote::for_plan(&plan)?;
        let shape = quote.shape;
        let storage = storage::STORAGE;
        let quantum = QUANTUM_FRAMES as usize;
        let channels = plan.channel_layout().channels();

        let carry_samples = shape.carry_samples.get();

        // One state per prepared node, built from the prepared record so the two tables
        // are parallel by construction rather than by two counters agreeing.
        // One state per **scheduled step**, from the prepared record the step names: since
        // `P06-S001` a voice-scope node has one prepared record and one state per instance,
        // so the two tables are no longer parallel — the step is what pairs them.
        let steps = shape.records.get();
        let mut node_states: Vec<NodeState> =
            storage.filled(steps, NodeState::Stateless, "renderer node states")?;
        for op in plan.ops() {
            if let PlanOp::Node(step) = op
                && let (Some(prepared), Some(state)) = (
                    plan.prepared_nodes().get(step.prepared().index()),
                    node_states.get_mut(step.node().index()),
                )
            {
                *state = NodeState::initial(prepared);
                if let crate::plan::NodeRole::Local(instance) = step.role() {
                    state.initialize_noise_instance(prepared, instance);
                }
                if let (
                    crate::node::kernels::PreparedNode::Script {
                        program,
                        seed: initial,
                        ..
                    },
                    NodeState::Script {
                        registers,
                        seed,
                        voice,
                        ..
                    },
                ) = (prepared, state)
                {
                    let (local_ordinal, logical_ordinal) = match step.role() {
                        crate::plan::NodeRole::Local(index) => {
                            let logical = index.as_usize();
                            let local = if plan.has_local_voice_layout() {
                                plan.voice_identity_entry(logical)
                                    .map_or(0, |entry| entry.local().as_usize())
                            } else {
                                logical
                            };
                            (local, logical)
                        }
                        _ => (0, 0),
                    };
                    *voice = crate::script::ScriptVoiceId::new(
                        u32::try_from(local_ordinal).unwrap_or(u32::MAX),
                    );
                    *seed = initial.for_voice(crate::script::ScriptVoiceId::new(
                        u32::try_from(logical_ordinal).unwrap_or(u32::MAX),
                    ));
                    if let Some(script) = plan.prepared_scripts().get(program.index()) {
                        registers.reset_for(&script.code, 0, seed.as_u64());
                    } else {
                        registers.reset(0, seed.as_u64());
                    }
                }
            }
        }
        // One slot per target row, from the row itself, for the same reason.
        let mut parameter_slots =
            storage.reserve(shape.parameters.get(), "renderer parameter slots")?;
        for target in plan.parameter_targets() {
            storage.push(
                &mut parameter_slots,
                slot::SlotState::prepared(target.law, target.unit, target.smoothing, target.base)
                    .at_rate(target.processing_rate),
                "renderer parameter slots",
            )?;
        }
        // One quantum of values per quantum-rate slot, laid out **node by node**, each
        // node's buffers in the order its rows appear in the target table — which is its
        // declaration's control order, since the compiler pushes a node's controls in that
        // order — so a node's ramps are one slice a kernel indexes by control.
        //
        // Grouped by node rather than taken in table order: since `P06-S001` a voice-scope
        // node's rows are pushed control by control across its instances, so in table order
        // the second instance's first control follows the first instance's, and a layout
        // that assumed a node's rows contiguous handed an instance with two quantum-rate
        // controls another instance's buffer. `P07-S001`'s LFO — two such controls, two
        // voices — is what found it: one instance read the other's depth as its rate.
        let records = node_states.len();
        let mut per_node = storage.filled(records, 0_usize, "renderer ramp counts")?;
        for target in plan.parameter_targets() {
            if matches!(target.rate, crate::plan::ControlRate::Quantum)
                && let Some(count) = per_node.get_mut(target.node.index())
            {
                *count = storage::add(*count, target.processing_rate.factor())?;
            }
        }
        let mut ramp_starts =
            storage.filled(shape.record_ends.get(), 0_usize, "renderer ramp starts")?;
        let mut running = 0_usize;
        for (node, count) in per_node.iter().enumerate() {
            running = storage::add(running, storage::mul(*count, quantum)?)?;
            if let Some(next) = ramp_starts.get_mut(storage::add(node, 1)?) {
                *next = running;
            }
        }
        let mut placed = storage.filled(records, 0_usize, "renderer ramp placed")?;
        let mut ramp_offsets = storage.reserve(parameter_slots.len(), "renderer ramp offsets")?;
        for target in plan.parameter_targets() {
            match target.rate {
                crate::plan::ControlRate::Quantum => {
                    let node = target.node.index();
                    let start = ramp_starts.get(node).copied().unwrap_or(0);
                    let already = placed.get(node).copied().unwrap_or(0);
                    storage.push(
                        &mut ramp_offsets,
                        storage::add(start, storage::mul(already, quantum)?)?,
                        "renderer ramp offsets",
                    )?;
                    if let Some(count) = placed.get_mut(node) {
                        *count = storage::add(*count, target.processing_rate.factor())?;
                    }
                }
                crate::plan::ControlRate::Sample => {
                    storage.push(&mut ramp_offsets, usize::MAX, "renderer ramp offsets")?
                }
            }
        }
        let ramp_buffers = storage.filled(running, 0.0_f32, "renderer ramp samples")?;
        // One owner per scheduled step, including empty buffers for stateless
        // nodes. Unlike an offset table, an owner table needs no terminator.
        let mut history = storage.reserve(records, "renderer history owners")?;
        for _ in 0..records {
            storage.push(
                &mut history,
                Box::<[f32]>::default(),
                "renderer history owners",
            )?;
        }
        for op in plan.ops() {
            if let PlanOp::Node(step) = op
                && let Some(prepared) = plan.prepared_nodes().get(step.prepared().index())
                && let Some(buffer) = history.get_mut(step.node().index())
            {
                let frames = crate::node::kernels::history_frames(prepared);
                let samples = storage::mul(frames, step.out_layout().channels())?;
                *buffer = storage
                    .filled(samples, 0.0_f32, "renderer history samples")?
                    .into_boxed_slice();
                if !crate::node::initialize_history(prepared, buffer) {
                    return Err(CompileError::InvalidHistoryStorage {
                        record: step.prepared(),
                    });
                }
            }
        }
        // `SOUND-INV-027`: which rows the pre-pass composes, from the steps the lowering
        // built, so the two advance sites cannot both advance one row.
        let mut modulated =
            storage.filled(parameter_slots.len(), false, "renderer modulation marks")?;
        for op in plan.ops() {
            if let PlanOp::Modulate(step) = op
                && let Some(mark) = modulated.get_mut(step.row())
            {
                *mark = true;
            }
        }
        let voices = shape.voices.get();
        let prepass_resets =
            storage.filled(voices, TimedControl::FILL, "renderer prepass resets")?;
        let prepass_marks = storage.filled(
            voices,
            PrepassMarks::default(),
            "renderer prepass reset marks",
        )?;
        let voice_articulations = storage.filled(
            voices,
            VoiceArticulationLane::default(),
            "renderer voice articulations",
        )?;
        let voice_pitch_buffers = storage.filled(
            shape.voice_pitch_samples.get(),
            crate::articulation::VoicePitchSample::IDENTITY,
            "renderer voice pitch buffers",
        )?;
        let voice_art_events = storage.filled(
            shape.quantum_events.get(),
            TimedArticulation::EMPTY,
            "renderer voice articulation events",
        )?;
        let mut record_instance =
            storage.filled(node_states.len(), u16::MAX, "renderer record instances")?;
        if plan.has_local_voice_layout() {
            let owners = plan.instance_group_owners();
            let groups = plan.instance_groups();
            let group_count = groups.len().min(owners.len());
            if let Some(ordered) = per_node.get_mut(..group_count) {
                for (slot, index) in ordered.iter_mut().enumerate() {
                    *index = slot;
                }
                ordered.sort_unstable_by_key(|&index| owners.get(index).copied());
                for (logical, entry) in plan.voice_identity_map().iter().enumerate() {
                    let logical_tag = u16::try_from(logical).unwrap_or(u16::MAX);
                    let local = entry.local().as_usize();
                    let target_owner = Some(entry.group());
                    let start =
                        ordered.partition_point(|&index| owners.get(index).copied() < target_owner);
                    for &index in &ordered[start..] {
                        if owners.get(index).copied() != target_owner {
                            break;
                        }
                        if let Some(first) = groups.get(index)
                            && let Some(slot) =
                                record_instance.get_mut(storage::add(first.index(), local)?)
                        {
                            *slot = logical_tag;
                        }
                    }
                }
            }
        } else {
            for first in plan.instance_groups() {
                for instance in 0..voices {
                    if let Some(entry) =
                        record_instance.get_mut(storage::add(first.index(), instance)?)
                    {
                        *entry = u16::try_from(instance).unwrap_or(u16::MAX);
                    }
                }
            }
        }

        let mut output_carry = storage.filled(carry_samples, 0.0, "renderer output carry")?;
        output_carry.fill(0.0);

        // ADR-0047 clause 3's identity partition, from what admission copied in. A plan with
        // no note-on producers gets an empty partition, which is right: nothing can start a
        // note, so nothing can name an occurrence. The minting half is the control's; this
        // is the registry that answers to it.
        let live_notes =
            crate::identity::LiveNotes::for_ranges(minter, plan.note_producer_ranges())?;

        let has_output = plan
            .ops()
            .iter()
            .any(|op| matches!(op, PlanOp::Output { .. }));
        let has_modulated_sample_rows =
            modulated
                .iter()
                .zip(plan.parameter_targets())
                .any(|(&is_mod, target)| {
                    is_mod && matches!(target.rate, crate::plan::ControlRate::Sample)
                });

        Ok(Self {
            // ADR-0041 clause 13: the arena is one allocation of variable-width regions,
            // sized by the extent the assignment reached rather than by a count of
            // uniform slots.
            buffers: storage.filled(shape.arena.get(), 0.0, "renderer arena samples")?,
            output_carry,
            // Primed: `Q` frames of silence are already available to serve.
            carry_frames: quantum,
            live_notes,
            input_frames: 0,
            input_offset: 0,
            input_carry: storage.filled(carry_samples, 0.0, "renderer input carry")?,
            node_states,
            script_values: {
                let mut values =
                    storage.reserve(shape.script_values.get(), "renderer script values")?;
                for slot in parameter_slots.iter().take(shape.script_values.get()) {
                    storage.push(
                        &mut values,
                        crate::script::ParameterLayers {
                            base: slot.base(),
                            automated: slot.automated(),
                            previous: slot.resolved(),
                        },
                        "renderer script values",
                    )?;
                }
                values
            },
            parameter_slots,
            ramp_buffers,
            ramp_offsets,
            history,
            ramp_starts,
            modulated,
            delayed_modulations: storage.filled(
                shape.delayed_modulations.get(),
                0.0,
                "renderer delayed modulations",
            )?,
            prepass_resets,
            prepass_marks,
            voice_articulations,
            voice_pitch_buffers,
            voice_art_events,
            voice_art_event_len: 0,
            any_voice_articulation_active: false,
            record_instance,
            has_output,
            has_modulated_sample_rows,
            event_scratch: storage.filled(
                shape.events.get(),
                DueEvent::FILL,
                "renderer event scratch",
            )?,
            scratch_len: 0,
            quantum_counts: storage.filled(shape.quanta.get(), 0, "renderer quantum counts")?,
            // ADR-0001 clause 14's storage. One quantum at a time, because an edge is
            // applied inside the quantum it falls in and nothing outlives that. Sized on
            // what a note-on **expands** to since `SOUND-INV-021`, from the plan's own
            // figure, so preparation takes exactly what admission charged.
            timed_controls: storage.filled(
                shape.timed.get(),
                TimedControl::FILL,
                "renderer timed controls",
            )?,
            adoption_gates: storage.filled(
                shape.adoption.get(),
                TimedControl::FILL,
                "renderer adoption gates",
            )?,
            adoption_gate_slots: storage.filled(
                shape.adoption.get(),
                0,
                "renderer adoption slots",
            )?,
            adoption_gate_len: 0,
            control_starts: storage.filled(
                shape.record_ends.get(),
                0,
                "renderer control starts",
            )?,
            control_fill: storage.filled(records, 0, "renderer control fill")?,
            plan,
            epoch,
            anchor,
            clock: SampleTime::ZERO,
            channels,
            diagnostics: DiagnosticsReport::default(),
        })
    }

    /// This stream's epoch.
    pub const fn epoch(&self) -> StreamEpoch {
        self.epoch
    }

    /// Identity table owned by this prepared renderer.
    pub(crate) const fn table_id(&self) -> crate::identity::TableId {
        self.live_notes.id()
    }

    /// Write one parameter slot's modulation sum, in its law's units.
    ///
    /// **`P05-S007a`'s seam, off the audio thread.** The production writer of the layer is
    /// the pre-pass's modulation step since `P07-S001` (`SOUND-INV-027`); this remains for
    /// the render tests that hold the layer's composition apart from any source: a
    /// modulation in force survives an override write and an activation's catch-up, and
    /// reaches the kernel composed. A quantum-rate target retargets its segment now, as an
    /// `apply` of a write would, and the kernel reads the result per frame from the slot's
    /// buffer; a sample-positioned target takes it at its next positioned write, which is
    /// the only path a value has to such a kernel from here. A slot index the plan has no
    /// row for writes nothing.
    #[cfg(test)]
    pub(crate) fn modulate(
        &mut self,
        slot: crate::plan::ParameterSlot,
        sum: crate::node::ModulationSum,
    ) {
        if let Some(state) = self.parameter_slots.get_mut(slot.index()) {
            let _ = state.modulate(sum);
        }
    }

    /// Override one slot's declared smoothing policy with a segment length in frames.
    ///
    /// Test-only, beside [`Self::modulate`] and for the same reason: no declaration smooths
    /// yet, and `SOUND-INV-024`'s facts are tested through this rather than claimed.
    #[cfg(test)]
    pub(crate) fn smooth_over(&mut self, slot: crate::plan::ParameterSlot, frames: u32) {
        if let Some(state) = self.parameter_slots.get_mut(slot.index()) {
            state.smooth_over(frames);
        }
    }

    /// The bytes preparation holds for the parameter slots and their control buffers, for
    /// the test that compares the charge with what is held.
    #[cfg(test)]
    pub(crate) fn slot_bytes_held(&self) -> usize {
        self.parameter_slots
            .len()
            .saturating_mul(size_of::<slot::SlotState>())
            .saturating_add(self.ramp_buffers.len().saturating_mul(size_of::<f32>()))
            .saturating_add(self.ramp_offsets.len().saturating_mul(size_of::<usize>()))
            .saturating_add(self.modulated.len().saturating_mul(size_of::<bool>()))
            .saturating_add(
                self.script_values
                    .len()
                    .saturating_mul(size_of::<crate::script::ParameterLayers>()),
            )
    }

    /// One tap's samples as the last rendered quantum left them: the region the tapped
    /// node wrote, which ADR-0005 clause 6 kept live to the end of the quantum.
    ///
    /// Test-only until `HOST-INV-023`'s subscription reads it; that consumer is Phase 9's
    /// live host or Phase 10E's facade, and this is the read it will make.
    #[cfg(test)]
    pub(crate) fn tap_block(&self, slot: crate::plan::TapSlot) -> &[f32] {
        if slot.plan() != self.plan.id() {
            return &[];
        }
        self.plan
            .taps()
            .get(slot.index())
            .and_then(|tap| self.plan.region(tap.region))
            .and_then(|region| self.buffers.get(region.offset()..region.end()))
            .unwrap_or(&[])
    }

    #[cfg(feature = "simulated-ingress")]
    pub(crate) fn sampler_position(
        &self,
        node: crate::plan::NodeSlot,
    ) -> Option<(
        crate::sample::prepared::SamplerCursor,
        crate::sample::SampleFrame,
    )> {
        let NodeState::Sampler {
            cursor,
            position,
            playback:
                crate::node::kernels::Playback::Playing | crate::node::kernels::Playback::Fading,
            ..
        } = self.node_states.get(node.index())?
        else {
            return None;
        };
        // A live PCM position is bounded by the prepared u32 frame count.
        Some((*cursor, crate::sample::SampleFrame::new(*position as u32)))
    }

    /// Every state record, by node slot — for a test reading what an instance's kernel kept.
    #[cfg(test)]
    pub(crate) fn node_states(&self) -> &[NodeState] {
        &self.node_states
    }

    /// The bytes preparation holds for the per-node run table of those buffers.
    #[cfg(test)]
    pub(crate) fn ramp_table_bytes_held(&self) -> usize {
        self.ramp_starts.len().saturating_mul(size_of::<usize>())
    }

    /// History payload and owner-cell bytes; allocator-internal headers are not payload.
    #[cfg(test)]
    pub(crate) fn history_bytes_held(&self) -> usize {
        self.history.iter().fold(
            self.history
                .capacity()
                .saturating_mul(size_of::<Box<[f32]>>()),
            |bytes, buffer| bytes.saturating_add(buffer.len().saturating_mul(size_of::<f32>())),
        )
    }

    /// The render clock: input frames consumed so far.
    pub const fn clock(&self) -> SampleTime {
        self.clock
    }

    /// How many rendered frames are waiting to be served.
    ///
    /// Crate-private, and its one caller is ADR-0050 clause 4's split: the frame a crossing
    /// host block is cut at is `carry + kQ`, which is the largest request that renders
    /// exactly `k` quanta. Between calls this is at most `Q` — a call renders the fewest
    /// quanta that cover its request, so the remainder is under one quantum, and the stream
    /// starts with exactly `Q`. The `maximum_block_size + Q` the buffer is sized to is the
    /// peak reached *inside* a call, which is why adoption belongs between them.
    pub(crate) const fn carry_frames(&self) -> usize {
        self.carry_frames
    }

    /// Count an activation the scheduler refused at its offer.
    ///
    /// The refusal itself belongs to the scheduler, which owns the exchange; the counters
    /// belong to the renderer, which owns the report. Exposing the increment rather than the
    /// report keeps that split intact.
    pub(crate) fn count_refused_activation(&mut self) {
        self.diagnostics.count_refused_activation();
    }

    /// How many scheduled records preparation sized its index tables for.
    ///
    /// The other input to [`timed_control_scratch_bytes`], read back so a budget check has
    /// both of them from the object rather than one from the object and one from a guess.
    pub fn prepared_record_count(&self) -> RecordCount {
        RecordCount::measured(u32::try_from(self.control_fill.len()).unwrap_or(u32::MAX))
    }

    /// What the sample-positioned control scratch actually holds, in bytes.
    ///
    /// The symmetric reader of [`timed_control_scratch_bytes`], which is what admission
    /// charges a plan for it. The two are written apart on purpose: a test that compared the
    /// budget with a restatement of its own formula would pass however wrong the formula was,
    /// and both terms this covers were once missing from it — the identity extension, and
    /// then the two buffers an adopted activation's gate-downs wait in.
    #[must_use]
    pub fn control_scratch_bytes(&self) -> usize {
        self.timed_controls
            .len()
            .saturating_add(self.adoption_gates.len())
            .saturating_mul(size_of::<TimedControl>())
            .saturating_add(
                self.prepass_resets
                    .len()
                    .saturating_mul(size_of::<TimedControl>()),
            )
            .saturating_add(
                self.prepass_marks
                    .len()
                    .saturating_mul(size_of::<PrepassMarks>()),
            )
            .saturating_add(
                self.voice_articulations
                    .len()
                    .saturating_mul(size_of::<VoiceArticulationLane>()),
            )
            .saturating_add(
                self.voice_pitch_buffers
                    .len()
                    .saturating_mul(size_of::<crate::articulation::VoicePitchSample>()),
            )
            .saturating_add(
                self.voice_art_events
                    .len()
                    .saturating_mul(size_of::<TimedArticulation>()),
            )
            .saturating_add(self.record_instance.len().saturating_mul(size_of::<u16>()))
            .saturating_add(self.adoption_gate_slots.len() * size_of::<usize>())
            .saturating_add(
                self.control_starts
                    .len()
                    .saturating_add(self.control_fill.len())
                    * size_of::<u32>(),
            )
    }

    /// The final node-run scratch and its pending boundary-release queue, for the
    /// storage invariant checked by the in-crate budget tests.
    #[cfg(test)]
    pub(crate) fn boundary_control_storage(&self) -> (usize, usize) {
        (self.timed_controls.len(), self.adoption_gates.len())
    }

    /// The counters this stream has accumulated.
    /// The report, for the one producer that writes counts this renderer cannot observe.
    ///
    /// The live boundary drops **before acceptance**, on the producing half, so those counts
    /// exist only on the ingress store. `HOST-INV-009` requires them to reach this report,
    /// and there is no other path from one to the other.
    pub(crate) const fn diagnostics_mut(&mut self) -> &mut DiagnosticsReport {
        &mut self.diagnostics
    }

    pub const fn diagnostics(&self) -> &DiagnosticsReport {
        &self.diagnostics
    }

    /// The latency this stream adds: the fixed quantum carry plus the plan's audio path.
    pub fn added_latency(&self) -> FrameCount {
        self.plan.added_latency()
    }

    /// The plan being rendered.
    pub fn plan(&self) -> &CompiledPlan {
        &self.plan
    }
}

/// The hot path: everything that runs on the audio thread.
///
/// It is a separate file so that the real-time rules have an unambiguous region to be
/// checked against. `tests/render_loop_purity.rs` reads it and fails on a lock, an I/O
/// call, a logging macro, a panicking accessor, or an allocating construct — none of
/// which the counting-allocator test can see for the three that do not allocate.
#[cfg(feature = "simulated-ingress")]
mod continuation;
mod hot;

/// The parameter slot, inside the scanned region for the reason its header gives.
pub(crate) mod slot;

#[cfg(test)]
mod scratch_tests;

#[cfg(test)]
mod parameter_slot_tests;

#[cfg(test)]
mod tap_tests;

#[cfg(test)]
mod idle_tests;
