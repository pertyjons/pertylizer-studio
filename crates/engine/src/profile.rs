//! The host profile: the single immutable preparation input.
//!
//! `HOST-INV-001` and `HOST-INV-002` are the two properties everything else
//! rests on. A profile is immutable for the life of one stream epoch, no field is
//! read from a global, and **the renderer never reads it**: admission copies every
//! capacity it needs into the prepared plan, so a capacity reaching the audio
//! thread without having passed admission is a defect rather than a fallback.
//!
//! The profile splits into two halves that differ in *who may set the value*:
//! [`HostCapabilities`] is what the host and device can do, queried rather than
//! chosen, and [`RenderLimits`] is what the operator budgets.

use thiserror::Error;

use crate::quantities::{
    BusCount, ChannelLayout, CostRatio, EdgeCount, EventCount, FanOut, HeldNoteCount,
    InstructionCount, MixChannelCount, NodeCount, PreparedBytes, QuantityError, QuantumCount,
    SampleRate, SampleRateRange, SendCount, SlotCount, TapCount, VoiceCount,
};
use crate::time::{FrameCount, QUANTUM_FRAMES};

/// Generate `const fn` accessors for `Copy` fields.
///
/// No `#[must_use]`: every type these return already carries it, and repeating the
/// attribute is what `clippy::double_must_use` objects to.
macro_rules! accessors {
    ($($field:ident: $ty:ty, $doc:expr;)+) => {
        $(
            #[doc = $doc]
            pub const fn $field(&self) -> $ty {
                self.$field
            }
        )+
    };
}

mod capture;
pub use capture::{CaptureLimits, CaptureLimitsInput};

/// Refuse a zero capacity, naming the field rather than the type.
///
/// The group constructors take already-built newtypes, so a caller can hand them a
/// `measured(0)` or a `NONE` and bypass the `limit` constructor's own check. This is where
/// that hole is closed: a capacity of zero admits nothing, so a profile carrying one is a
/// profile that can compile no plan, and the report would show a plan refused against a
/// budget of nothing.
fn nonzero(field: &'static str, value: u64) -> Result<(), ProfileError> {
    if value == 0 {
        Err(ProfileError::Quantity(QuantityError::ZeroCapacity {
            quantity: field,
        }))
    } else {
        Ok(())
    }
}

/// A profile that refused to be built.
///
/// `HOST-INV-016`: construction is fallible, there is no partially valid profile,
/// and there is no clamping constructor. A profile whose fields disagree names
/// *both* fields, because naming one leaves the reader guessing which to change.
#[derive(Debug, Clone, Copy, PartialEq, Error)]
pub enum ProfileError {
    #[error("publication backing: {0}")]
    PublicationStorage(#[from] crate::schedule::ScheduleStorageError),
    /// The tracker includes captured notes as well as pre-capture held state.
    #[error("max_tracked_input_notes {tracked} is below max_held_notes_per_take {held}")]
    CaptureTrackerBelowHeld {
        tracked: crate::quantities::TrackedInputNoteCount,
        held: HeldNoteCount,
    },
    /// A single field was outside its own domain.
    #[error("profile field out of range: {0}")]
    Quantity(#[from] QuantityError),

    /// The prepared rate is outside the range the profile accepts.
    ///
    /// This is `accepted_sample_rates`' enforcement point. It is a construction
    /// failure rather than a `CompileError` because no plan carries a rate, so no
    /// plan can exceed the limit — see `HOST-INV-007`'s narrowing.
    #[error("sample_rate {rate} is outside accepted_sample_rates {range}")]
    SampleRateOutsideAcceptedRange {
        /// The rate that was asked for.
        rate: SampleRate,
        /// The range the profile accepts.
        range: SampleRateRange,
    },

    /// The forward event horizon is below `maximum_block_size + Q`.
    ///
    /// `HOST-INV-013`'s floor. A horizon shorter than one callback plus one
    /// quantum would reject events the host is entitled to deliver.
    #[error(
        "forward_event_horizon {horizon} is below maximum_block_size {block} plus the quantum \
         ({quantum} frames)"
    )]
    ForwardHorizonBelowFloor {
        /// The horizon as given.
        horizon: FrameCount,
        /// The block size it must clear.
        block: FrameCount,
        /// `Q`, in frames.
        quantum: u32,
    },

    /// Script host slots are below Mod Matrix slots.
    ///
    /// `HOST-INV-017`: V1 keeps this as a compile-time assertion in a third crate,
    /// and the relation is an inequality rather than an equality — lowering the
    /// host slots below the matrix count breaks the build, raising them alone is
    /// legal. Declaring it once in this constructor is what stops the two from
    /// drifting.
    #[error("script_host_slots_per_voice {host} is below mod_matrix_slots_per_voice {matrix}")]
    ScriptHostSlotsBelowModMatrix {
        /// Script host slots as given.
        host: SlotCount,
        /// Mod Matrix slots as given.
        matrix: SlotCount,
    },

    /// A voice range whose endpoints are the wrong way round.
    #[error("voices_per_instrument range {minimum} to {maximum} is inverted")]
    InvertedVoiceRange {
        /// The lower endpoint.
        minimum: VoiceCount,
        /// The upper endpoint.
        maximum: VoiceCount,
    },

    /// The six producer shares do not fit the per-quantum cap.
    ///
    /// ADR-0046 clause 1. The shares partition `max_events_per_quantum`, and any
    /// difference between their sum and the cap is unusable slack rather than an
    /// unnamed seventh share. A sum *above* the cap is the failure: it would let
    /// conforming producers jointly overfill a quantum that each of them fit.
    #[error("producer shares sum to {sum}, above max_events_per_quantum {cap}")]
    ProducerSharesExceedQuantumCap {
        /// The checked sum of the six shares.
        sum: EventCount,
        /// The cap they must fit.
        cap: EventCount,
    },

    /// The live share cannot cover a complete ingress snapshot.
    ///
    /// ADR-0046 clause 3 says an accepted queue entry "waits only for its destination to
    /// enter the horizon" — never for publication capacity — and its failure-mode audit
    /// enumerates the case where every accepted entry is due at one boundary. The whole
    /// queue can therefore be eligible in one pass, so the live share must cover the
    /// queue's full depth rather than a typical occupancy.
    #[error("live_event_share {share} cannot cover ingress capacity {capacity}")]
    LiveShareBelowIngressCapacity {
        /// The live share as given.
        share: EventCount,
        /// The ingress capacity it must cover.
        capacity: EventCount,
    },

    /// A profile can hold more notes at once than an identity can name.
    ///
    /// `SOUND-INV-017`'s construction relation. `max_held_notes` bounds how many obligations
    /// exist at once, and an index space below it would let a profile hold two notes that
    /// resolve to one identity. Checked here rather than only where the table is built,
    /// because the invariant makes it a *profile* refusal — a profile that cannot name its
    /// own held notes should not exist, not merely fail later.
    #[error("max_held_notes {held} exceeds the {available} indices an identity can name")]
    HeldNotesExceedIdentitySpace {
        /// The profile's capacity.
        held: HeldNoteCount,
        /// What an index can address.
        available: u32,
    },

    /// The arbiter identity space is spent.
    ///
    /// Named separately rather than folded into an event-total overflow: they fail for
    /// unrelated reasons and send a reader to different places. Unreachable in any real
    /// process — it needs 2^64 prepared arbiters — but a refusal that reports the wrong
    /// cause is worse than one that never fires.
    #[error("the arbiter identity space is exhausted")]
    ArbiterIdentitySpaceExhausted,

    /// A checked event total that cannot be represented at all.
    ///
    /// ADR-0046 clause 1 requires every multiplication and conversion to be checked.
    /// Reaching this is not a load condition: the profile asks for more events than an
    /// `EventCount` can name, so no capacity could satisfy it. The total is named
    /// because three different ones can arrive here, and reporting one of them as
    /// another would send a reader to the wrong field.
    #[error("{total} overflows the largest representable EventCount")]
    EventTotalUnrepresentable {
        /// Which total overflowed.
        total: &'static str,
    },

    /// The release share cannot redeem every hold it admits.
    ///
    /// ADR-0046 clause 1's `release_event_share >= release_hold_capacity`. Every
    /// outstanding non-compiled hold must be able to redeem an individual release
    /// into one destination quantum, so a release share below the hold capacity
    /// admits an obligation it cannot discharge.
    #[error("release_event_share {share} is below release_hold_capacity {capacity}")]
    ReleaseShareBelowHoldCapacity {
        /// The release share as given.
        share: EventCount,
        /// The hold capacity it must cover.
        capacity: EventCount,
    },

    /// The scheduled-event window is below the compiled callback floor.
    ///
    /// ADR-0046 clause 1: `max_scheduled_events_in_flight` covers
    /// `compiled_event_share * max_quanta_per_callback`, so one callback's worth of
    /// compiled entitlement can always be published. Carry can reduce how many quanta
    /// a particular callback renders but cannot raise that maximum.
    #[error(
        "max_scheduled_events_in_flight {in_flight} is below the compiled floor {floor} \
         (compiled_event_share {share} over {quanta})"
    )]
    ScheduledWindowBelowCompiledFloor {
        /// The window as given.
        in_flight: EventCount,
        /// The product it must cover.
        floor: EventCount,
        /// The compiled share.
        share: EventCount,
        /// The derived quanta per callback.
        quanta: QuantumCount,
    },

    /// The largest callback covers more quanta than a `QuantumCount` can hold.
    #[error("maximum_block_size {block} needs more quanta than a QuantumCount can carry")]
    BlockSizeExceedsQuantumCount {
        /// The block size as given.
        block: FrameCount,
    },
}

/// Where the capability half came from.
///
/// An offline job has no device, so it declares its capabilities rather than
/// pretending to have queried them, and a report quoting a profile can say which
/// it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CapabilitySource {
    /// Queried from a live device through the audio backend.
    Device,
    /// Declared by an offline render or analysis job.
    Offline,
    /// Declared by a test harness constructing IR directly.
    Harness,
}

impl std::fmt::Display for CapabilitySource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Device => f.write_str("queried from a device"),
            Self::Offline => f.write_str("declared by an offline job"),
            Self::Harness => f.write_str("declared by a test harness"),
        }
    }
}

/// What the host and device can do. Queried, never chosen.
///
/// Four members: **three queried capabilities** — the set `HOST-INV-005` closes —
/// and [`CapabilitySource`], which nothing queries and which `HOST-INV-003`
/// admits instead.
///
/// # What the constructor split guarantees
///
/// `HOST-INV-003` forbids a hardcoded advertised range on the device path — the
/// `LIMIT-0057` anti-pattern, where V1 discards a queried buffer range in favour
/// of a constant. No runtime tag can prove that a query happened, so the rule is
/// enforced by API shape instead, and three narrower things hold: a capability
/// that was not queried must be **written at the call site**, where review sees a
/// literal; there is no `Default` and no `..Default::default()` tail; and a path
/// with no device need not mislabel itself, because [`Self::offline`] and
/// [`Self::harness`] exist. A caller determined to mislabel itself still can.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct HostCapabilities {
    sample_rate: SampleRate,
    maximum_block_size: FrameCount,
    channel_layout: ChannelLayout,
    source: CapabilitySource,
}

impl HostCapabilities {
    /// The device path. Every capability is an argument and none has a default.
    ///
    /// Sets [`CapabilitySource::Device`], which is not an argument, so no call can
    /// pass a tag that disagrees with the constructor it called.
    pub fn from_device(
        sample_rate: SampleRate,
        maximum_block_size: FrameCount,
        channel_layout: ChannelLayout,
    ) -> Result<Self, ProfileError> {
        Self::build(
            sample_rate,
            maximum_block_size,
            channel_layout,
            CapabilitySource::Device,
        )
    }

    /// An offline render or analysis job, which has no device to query.
    pub fn offline(
        sample_rate: SampleRate,
        maximum_block_size: FrameCount,
        channel_layout: ChannelLayout,
    ) -> Result<Self, ProfileError> {
        Self::build(
            sample_rate,
            maximum_block_size,
            channel_layout,
            CapabilitySource::Offline,
        )
    }

    /// A test harness constructing IR directly.
    pub fn harness(
        sample_rate: SampleRate,
        maximum_block_size: FrameCount,
        channel_layout: ChannelLayout,
    ) -> Result<Self, ProfileError> {
        Self::build(
            sample_rate,
            maximum_block_size,
            channel_layout,
            CapabilitySource::Harness,
        )
    }

    fn build(
        sample_rate: SampleRate,
        maximum_block_size: FrameCount,
        channel_layout: ChannelLayout,
        source: CapabilitySource,
    ) -> Result<Self, ProfileError> {
        // A device reporting a zero-frame maximum block can serve no callback.
        // There is deliberately **no upper bound and no lower bound in terms of
        // `Q`**: the queried value sizes the carries, and ADR-0001 clause 6 primes
        // the output carry so that a host whose largest block is smaller than one
        // quantum is supported unchanged.
        if maximum_block_size.as_u64() == 0 {
            return Err(ProfileError::Quantity(QuantityError::ZeroCapacity {
                quantity: "maximum_block_size",
            }));
        }
        Ok(Self {
            sample_rate,
            maximum_block_size,
            channel_layout,
            source,
        })
    }

    /// The most quanta one callback can render, `ceil(maximum_block_size / Q)`.
    ///
    /// **Derived, never taken.** ADR-0046 clause 1 multiplies event capacities by this,
    /// and requires it to be a `QuantumCount` rather than a raw count so the
    /// multiplication cannot silently mix units. It is a maximum: the renderer's carry
    /// can leave a particular call rendering fewer quanta, but nothing can make a call
    /// render more than this, which is why a relation checked against it holds for
    /// every callback.
    ///
    /// Fallible only for the conversion. A block large enough to need more than
    /// `u32::MAX` quanta is not a device, but returning a wrapped count here would
    /// understate every relation built on it.
    pub fn max_quanta_per_callback(&self) -> Result<QuantumCount, ProfileError> {
        let quanta = self
            .maximum_block_size
            .as_u64()
            .div_ceil(u64::from(QUANTUM_FRAMES));
        let quanta =
            u32::try_from(quanta).map_err(|_| ProfileError::BlockSizeExceedsQuantumCount {
                block: self.maximum_block_size,
            })?;
        QuantumCount::limit(quanta).map_err(ProfileError::from)
    }

    accessors! {
        sample_rate: SampleRate, "The rate this stream is prepared at.";
        maximum_block_size: FrameCount, "The largest callback the host may deliver.";
        channel_layout: ChannelLayout, "What the stream's channels are.";
        source: CapabilitySource, "Which constructor produced these capabilities.";
    }
}

/// The range of rates a stream may be prepared at.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct StreamLimits {
    accepted_sample_rates: SampleRateRange,
}

impl StreamLimits {
    /// Limits over the rates a stream may take.
    pub const fn new(accepted_sample_rates: SampleRateRange) -> Self {
        Self {
            accepted_sample_rates,
        }
    }

    accessors! {
        accepted_sample_rates: SampleRateRange, "The inclusive range of admissible rates.";
    }
}

/// Graph extents after polyphony expansion.
///
/// `LIMIT-0060` is why this group exists: V1 holds connections in an uncapped
/// `Vec` with unbounded fan-out, so "unbounded because nobody decided" becomes
/// bounded, reported, and raisable.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct GraphLimits {
    max_nodes: NodeCount,
    max_edges: EdgeCount,
    max_fan_out_per_port: FanOut,
    max_mod_graph_nodes: NodeCount,
    max_note_graph_nodes: NodeCount,
}

impl GraphLimits {
    /// Graph limits. Every capacity must be above zero.
    pub fn new(
        max_nodes: NodeCount,
        max_edges: EdgeCount,
        max_fan_out_per_port: FanOut,
        max_mod_graph_nodes: NodeCount,
        max_note_graph_nodes: NodeCount,
    ) -> Result<Self, ProfileError> {
        nonzero("max_nodes", u64::from(max_nodes.get()))?;
        nonzero("max_edges", u64::from(max_edges.get()))?;
        nonzero(
            "max_fan_out_per_port",
            u64::from(max_fan_out_per_port.get()),
        )?;
        nonzero("max_mod_graph_nodes", u64::from(max_mod_graph_nodes.get()))?;
        nonzero(
            "max_note_graph_nodes",
            u64::from(max_note_graph_nodes.get()),
        )?;
        Ok(Self {
            max_nodes,
            max_edges,
            max_fan_out_per_port,
            max_mod_graph_nodes,
            max_note_graph_nodes,
        })
    }

    accessors! {
        max_nodes: NodeCount, "Nodes in one prepared plan.";
        max_edges: EdgeCount, "Edges in one prepared plan.";
        max_fan_out_per_port: FanOut, "Edges leaving one output port.";
        max_mod_graph_nodes: NodeCount, "Nodes in one modulation graph.";
        max_note_graph_nodes: NodeCount, "Nodes in one note graph.";
    }
}

/// Polyphony and retirement.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct VoiceLimits {
    minimum_voices_per_instrument: VoiceCount,
    maximum_voices_per_instrument: VoiceCount,
    max_active_voices: VoiceCount,
    max_held_notes: HeldNoteCount,
    retirement_crossfade: FrameCount,
    max_concurrent_retiring_voices: VoiceCount,
}

impl VoiceLimits {
    /// Voice limits.
    ///
    /// `max_concurrent_retiring_voices` is **derived** from `max_active_voices`
    /// rather than taken, so that it cannot bind. How many voices retire at once
    /// is a runtime quantity — a plan swap retires whatever is sounding — and a
    /// voice cannot be refused retirement, so a smaller budget would be a field
    /// enforced at runtime with no defined behaviour on reaching it. These fields
    /// remain compiler-reported profile values. The implemented whole-owner reset
    /// instead budgets both complete renderers and uses one secondary owner slot
    /// with ADR-0009's Q-frame fade. A new consumer of the per-voice fields must
    /// define its actual storage and behavior at the bound before using them.
    pub fn new(
        minimum_voices_per_instrument: VoiceCount,
        maximum_voices_per_instrument: VoiceCount,
        max_active_voices: VoiceCount,
        max_held_notes: HeldNoteCount,
        retirement_crossfade: FrameCount,
    ) -> Result<Self, ProfileError> {
        nonzero(
            "minimum_voices_per_instrument",
            u64::from(minimum_voices_per_instrument.get()),
        )?;
        nonzero(
            "maximum_voices_per_instrument",
            u64::from(maximum_voices_per_instrument.get()),
        )?;
        nonzero("max_active_voices", u64::from(max_active_voices.get()))?;
        nonzero("max_held_notes", u64::from(max_held_notes.get()))?;
        if max_held_notes.get() > crate::identity::INDEX_SPACE {
            return Err(ProfileError::HeldNotesExceedIdentitySpace {
                held: max_held_notes,
                available: crate::identity::INDEX_SPACE,
            });
        }
        nonzero("retirement_crossfade", retirement_crossfade.as_u64())?;
        if minimum_voices_per_instrument > maximum_voices_per_instrument {
            return Err(ProfileError::InvertedVoiceRange {
                minimum: minimum_voices_per_instrument,
                maximum: maximum_voices_per_instrument,
            });
        }
        Ok(Self {
            minimum_voices_per_instrument,
            maximum_voices_per_instrument,
            max_active_voices,
            max_held_notes,
            retirement_crossfade,
            max_concurrent_retiring_voices: max_active_voices,
        })
    }

    accessors! {
        minimum_voices_per_instrument: VoiceCount, "Fewest voices an instrument may declare.";
        maximum_voices_per_instrument: VoiceCount, "Most voices an instrument may declare.";
        max_active_voices: VoiceCount, "Voices sounding across the whole plan.";
        max_held_notes: HeldNoteCount, "Notes held across the whole plan.";
        retirement_crossfade: FrameCount, "Reported retirement frames; whole-owner reset uses its own Q-frame fade.";
        max_concurrent_retiring_voices: VoiceCount, "Reported retiring-voice count, derived from max_active_voices.";
    }
}

/// ADR-0046 clause 1's six disjoint producer shares, and the release-hold capacity.
///
/// The shares **partition** `max_events_per_quantum`: every renderer event is charged
/// to exactly one of them, no producer borrows another's unused entitlement, and any
/// difference between their sum and the cap is unusable safety slack rather than an
/// unnamed seventh share. That is what makes the cap safe at the joint peak of every
/// class, which independently bounding each producer would not.
///
/// **These are inputs, not derivations.** Construction checks the plan-independent
/// relations here; plan admission checks the plan-dependent ones against these fixed
/// values, and preparation allocates the admitted extents without mutating a share.
/// Shares are fixed for the stream epoch and are never renegotiated on the audio thread.
///
/// Every share is a positive capacity, including in a profile that disables one of the
/// optional producer classes: such a class leaves its entitlement unused, and no other
/// producer may reclaim it while the stream runs. That is why these are `EventCount`
/// capacities rather than `EventCount::NONE` measurements.
///
/// The values themselves are **not** evidenced. ADR-0046 fixes the relations and ADR-0054
/// stages numeric selection: measure each first real authored or internal producer before
/// downstream use, then reselect the complete partition before production live ingress —
/// even if it fits inside the present cap.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct ProducerShares {
    compiled_event_share: EventCount,
    authored_runtime_event_share: EventCount,
    live_event_share: EventCount,
    session_event_share: EventCount,
    internal_event_share: EventCount,
    release_event_share: EventCount,
    release_hold_capacity: EventCount,
}

impl ProducerShares {
    /// The shares, checking the one relation that needs no other field.
    ///
    /// The sum is checked against the cap by [`EventLimits::new`], which owns the cap,
    /// and the compiled floor by [`HostProfile::new`], which owns the block size. Only
    /// `release_event_share >= release_hold_capacity` is decidable from these seven
    /// values alone, so only that one lives here.
    pub fn new(
        compiled_event_share: EventCount,
        authored_runtime_event_share: EventCount,
        live_event_share: EventCount,
        session_event_share: EventCount,
        internal_event_share: EventCount,
        release_event_share: EventCount,
        release_hold_capacity: EventCount,
    ) -> Result<Self, ProfileError> {
        nonzero(
            "compiled_event_share",
            u64::from(compiled_event_share.get()),
        )?;
        nonzero(
            "authored_runtime_event_share",
            u64::from(authored_runtime_event_share.get()),
        )?;
        nonzero("live_event_share", u64::from(live_event_share.get()))?;
        nonzero("session_event_share", u64::from(session_event_share.get()))?;
        nonzero(
            "internal_event_share",
            u64::from(internal_event_share.get()),
        )?;
        nonzero("release_event_share", u64::from(release_event_share.get()))?;
        nonzero(
            "release_hold_capacity",
            u64::from(release_hold_capacity.get()),
        )?;

        if release_event_share < release_hold_capacity {
            return Err(ProfileError::ReleaseShareBelowHoldCapacity {
                share: release_event_share,
                capacity: release_hold_capacity,
            });
        }

        Ok(Self {
            compiled_event_share,
            authored_runtime_event_share,
            live_event_share,
            session_event_share,
            internal_event_share,
            release_event_share,
            release_hold_capacity,
        })
    }

    /// The checked sum of the six shares, or `None` where it cannot be represented.
    ///
    /// Keeps its unit rather than widening to a bare integer: this is a number of
    /// events, and a `u64` here would be one call away from being compared with frames
    /// or bytes. `release_hold_capacity` is **not** a term — it bounds outstanding
    /// obligations, not events in a quantum, so adding it would overstate the partition
    /// by exactly the holds a stream can carry.
    pub const fn share_sum(&self) -> Option<EventCount> {
        let Some(sum) = self
            .compiled_event_share
            .checked_add(self.authored_runtime_event_share)
        else {
            return None;
        };
        let Some(sum) = sum.checked_add(self.live_event_share) else {
            return None;
        };
        let Some(sum) = sum.checked_add(self.session_event_share) else {
            return None;
        };
        let Some(sum) = sum.checked_add(self.internal_event_share) else {
            return None;
        };
        sum.checked_add(self.release_event_share)
    }

    accessors! {
        compiled_event_share: EventCount, "Compiled timeline and automation.";
        authored_runtime_event_share: EventCount, "Authored runtime expansion.";
        live_event_share: EventCount, "Live ingress.";
        session_event_share: EventCount, "Session and transport.";
        internal_event_share: EventCount, "Renderer-internal production.";
        release_event_share: EventCount, "Guaranteed releases.";
        release_hold_capacity: EventCount, "Outstanding non-compiled release obligations.";
    }
}

/// The fixed-capacity event queues, and what each one is allowed to do when full.
///
/// Grouped because they answer one question — how deep is each queue — and because
/// keeping them apart from the per-quantum capacities keeps `EventLimits`' constructor
/// honest about how many independent things it takes. They are **not** interchangeable:
/// each carries its own loss classification, and the registry rather than this struct is
/// where that classification lives.
///
/// - `performance_ingress_capacity` is the one live renderer-ingress store, marked
///   *Live bounded queue* in the closed registry, so `HOST-INV-009` licenses its
///   counted boundary drop. ADR-0046 clause 3 bounds it from above by the live share.
/// - `command_queue_capacity` is the legacy engine-command queue, also a *Live bounded
///   queue*, and deliberately **not** ADR-0046's Phase 3 session/transport store, whose
///   contract is non-dropping.
/// - `event_egress_capacity` is engine egress and is outside `HOST-INV-009` entirely;
///   ADR-0038 part 1 licenses its loss under three separate conditions.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct QueueCapacities {
    performance_ingress_capacity: EventCount,
    command_queue_capacity: EventCount,
    event_egress_capacity: EventCount,
}

impl QueueCapacities {
    /// The queue depths. Each is a capacity, so none may be zero.
    pub fn new(
        performance_ingress_capacity: EventCount,
        command_queue_capacity: EventCount,
        event_egress_capacity: EventCount,
    ) -> Result<Self, ProfileError> {
        nonzero(
            "performance_ingress_capacity",
            u64::from(performance_ingress_capacity.get()),
        )?;
        nonzero(
            "command_queue_capacity",
            u64::from(command_queue_capacity.get()),
        )?;
        nonzero(
            "event_egress_capacity",
            u64::from(event_egress_capacity.get()),
        )?;
        Ok(Self {
            performance_ingress_capacity,
            command_queue_capacity,
            event_egress_capacity,
        })
    }

    accessors! {
        performance_ingress_capacity: EventCount, "The live performance-event ingress queue's depth.";
        command_queue_capacity: EventCount, "The legacy live command queue's depth.";
        event_egress_capacity: EventCount, "The engine-to-GUI event ring's depth.";
    }
}

/// Event capacities.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct EventLimits {
    max_events_per_quantum: EventCount,
    max_note_expansion_per_tick: EventCount,
    max_scheduled_events_in_flight: EventCount,
    forward_event_horizon: FrameCount,
    queues: QueueCapacities,
    shares: ProducerShares,
}

impl EventLimits {
    /// Event limits.
    ///
    /// `event_egress_capacity` is **one** capacity, not two: ADR-0038 part 4 split
    /// `LIMIT-0014`'s single constant, and the OSC ring it also sized became
    /// `LIMIT-0076`, owned by the protocol contract rather than by this profile.
    pub fn new(
        max_events_per_quantum: EventCount,
        max_note_expansion_per_tick: EventCount,
        max_scheduled_events_in_flight: EventCount,
        forward_event_horizon: FrameCount,
        queues: QueueCapacities,
        shares: ProducerShares,
    ) -> Result<Self, ProfileError> {
        nonzero(
            "max_events_per_quantum",
            u64::from(max_events_per_quantum.get()),
        )?;
        nonzero(
            "max_note_expansion_per_tick",
            u64::from(max_note_expansion_per_tick.get()),
        )?;
        nonzero(
            "max_scheduled_events_in_flight",
            u64::from(max_scheduled_events_in_flight.get()),
        )?;
        nonzero("forward_event_horizon", forward_event_horizon.as_u64())?;

        // ADR-0046 clause 1: the shares partition the cap. A sum above it would let
        // six individually conforming producers jointly overfill one quantum, which is
        // the joint peak the partition exists to make safe.
        let sum = shares
            .share_sum()
            .ok_or(ProfileError::EventTotalUnrepresentable {
                total: "the producer-share sum",
            })?;
        if sum > max_events_per_quantum {
            return Err(ProfileError::ProducerSharesExceedQuantumCap {
                sum,
                cap: max_events_per_quantum,
            });
        }

        // ADR-0046 clause 3's live-share lower bound. The bound is the queue's **whole
        // depth**, not a typical occupancy, and that is not conservatism: the record's
        // failure-mode audit enumerates "every accepted ingress event is late and
        // converges on one boundary", and its producer table says an accepted entry
        // "waits only for its destination to enter the horizon" — so it may not be held
        // back for publication capacity. A share that covered less would have to hold one
        // back.
        //
        // One consequence is worth stating where it bites: the live share is therefore a
        // ceiling on how deep any live queue can be, not merely a per-quantum budget.
        if shares.live_event_share() < queues.performance_ingress_capacity() {
            return Err(ProfileError::LiveShareBelowIngressCapacity {
                share: shares.live_event_share(),
                capacity: queues.performance_ingress_capacity(),
            });
        }

        Ok(Self {
            max_events_per_quantum,
            max_note_expansion_per_tick,
            max_scheduled_events_in_flight,
            forward_event_horizon,
            queues,
            shares,
        })
    }

    accessors! {
        max_events_per_quantum: EventCount, "Events one quantum may be presented with.";
        max_note_expansion_per_tick: EventCount, "Events one tick's note expansion may produce.";
        max_scheduled_events_in_flight: EventCount, "The scheduler's release window.";
        forward_event_horizon: FrameCount, "How far ahead an ingress event may be stamped.";
        queues: QueueCapacities, "The fixed queue depths and their loss classifications.";
        shares: ProducerShares, "ADR-0046's producer partition of the per-quantum cap.";
    }
}

/// Observation and analysis capacities.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct ObservationLimits {
    max_observation_taps: TapCount,
    telemetry_ring_frames: FrameCount,
    analyzer_fft_size: FrameCount,
}

impl ObservationLimits {
    /// Observation limits.
    pub fn new(
        max_observation_taps: TapCount,
        telemetry_ring_frames: FrameCount,
        analyzer_fft_size: FrameCount,
    ) -> Result<Self, ProfileError> {
        nonzero(
            "max_observation_taps",
            u64::from(max_observation_taps.get()),
        )?;
        nonzero("telemetry_ring_frames", telemetry_ring_frames.as_u64())?;
        nonzero("analyzer_fft_size", analyzer_fft_size.as_u64())?;
        Ok(Self {
            max_observation_taps,
            telemetry_ring_frames,
            analyzer_fft_size,
        })
    }

    accessors! {
        max_observation_taps: TapCount, "Taps one plan may register. V1 lost meters past 128 silently.";
        telemetry_ring_frames: FrameCount, "The telemetry window, in frames. Lossy by design.";
        analyzer_fft_size: FrameCount, "The analyzer's resolution budget.";
    }
}

/// Mixing extents.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct MixingLimits {
    max_mix_channels: MixChannelCount,
    max_buses: BusCount,
    max_sends_per_channel: SendCount,
}

impl MixingLimits {
    /// Mixing limits.
    pub fn new(
        max_mix_channels: MixChannelCount,
        max_buses: BusCount,
        max_sends_per_channel: SendCount,
    ) -> Result<Self, ProfileError> {
        nonzero("max_mix_channels", u64::from(max_mix_channels.get()))?;
        nonzero("max_buses", u64::from(max_buses.get()))?;
        nonzero(
            "max_sends_per_channel",
            u64::from(max_sends_per_channel.get()),
        )?;
        Ok(Self {
            max_mix_channels,
            max_buses,
            max_sends_per_channel,
        })
    }

    accessors! {
        max_mix_channels: MixChannelCount, "Mix channels in one plan.";
        max_buses: BusCount, "Buses in one plan.";
        max_sends_per_channel: SendCount, "Sends from one channel.";
    }
}

/// Prepared-memory budgets.
///
/// `HOST-INV-014`: these are checked against the compiler's computed aggregate
/// over prepared nodes, never against a process-level measurement. V1 computes no
/// such aggregate anywhere, which is `LIMIT-0073`'s finding; producing one is what
/// admission partly *is*.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct MemoryLimits {
    prepared_immutable_bytes: PreparedBytes,
    mutable_state_bytes: PreparedBytes,
    buffer_scratch_bytes: PreparedBytes,
}

impl MemoryLimits {
    /// Memory limits.
    pub fn new(
        prepared_immutable_bytes: PreparedBytes,
        mutable_state_bytes: PreparedBytes,
        buffer_scratch_bytes: PreparedBytes,
    ) -> Result<Self, ProfileError> {
        nonzero("prepared_immutable_bytes", prepared_immutable_bytes.get())?;
        nonzero("mutable_state_bytes", mutable_state_bytes.get())?;
        nonzero("buffer_scratch_bytes", buffer_scratch_bytes.get())?;
        Ok(Self {
            prepared_immutable_bytes,
            mutable_state_bytes,
            buffer_scratch_bytes,
        })
    }

    accessors! {
        prepared_immutable_bytes: PreparedBytes, "Immutable prepared data: coefficients and assets.";
        mutable_state_bytes: PreparedBytes, "Mutable node state, which scales with polyphony.";
        buffer_scratch_bytes: PreparedBytes, "Buffers and scratch, including both carries.";
    }
}

/// Per-program script capacities.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct ScriptLimits {
    max_instructions_per_program: InstructionCount,
    max_sources_per_program: SlotCount,
    max_state_slots_per_program: SlotCount,
    max_locals_per_program: SlotCount,
    max_eval_stack_depth: SlotCount,
    max_arrays_per_program: SlotCount,
    max_array_elements: SlotCount,
    max_emits_per_program: SlotCount,
    mod_matrix_slots_per_voice: SlotCount,
    script_host_slots_per_voice: SlotCount,
}

impl ScriptLimits {
    /// Script limits.
    ///
    /// The last two are **two fields with a floor relation**, not one. The ledger
    /// recorded them as coupled 1:1 by a compile-time assertion; the use-site
    /// audit found an inequality and a module-agnostic script host, so collapsing
    /// them would refuse one resource or overprovision the other. The floor is
    /// validated in [`RenderLimits::new`], which is where `HOST-INV-017` wants it:
    /// declared once, not maintained by an assertion in a third crate.
    #[allow(
        clippy::too_many_arguments,
        reason = "ten per-program script capacities, each a separate profile field with its own \
                  ledger antecedent; grouping them into sub-structs would invent a taxonomy the \
                  specification does not have"
    )]
    pub fn new(
        max_instructions_per_program: InstructionCount,
        max_sources_per_program: SlotCount,
        max_state_slots_per_program: SlotCount,
        max_locals_per_program: SlotCount,
        max_eval_stack_depth: SlotCount,
        max_arrays_per_program: SlotCount,
        max_array_elements: SlotCount,
        max_emits_per_program: SlotCount,
        mod_matrix_slots_per_voice: SlotCount,
        script_host_slots_per_voice: SlotCount,
    ) -> Result<Self, ProfileError> {
        nonzero(
            "max_instructions_per_program",
            u64::from(max_instructions_per_program.get()),
        )?;
        for (field, value) in [
            ("max_sources_per_program", max_sources_per_program),
            ("max_state_slots_per_program", max_state_slots_per_program),
            ("max_locals_per_program", max_locals_per_program),
            ("max_eval_stack_depth", max_eval_stack_depth),
            ("max_arrays_per_program", max_arrays_per_program),
            ("max_array_elements", max_array_elements),
            ("max_emits_per_program", max_emits_per_program),
            ("mod_matrix_slots_per_voice", mod_matrix_slots_per_voice),
            ("script_host_slots_per_voice", script_host_slots_per_voice),
        ] {
            nonzero(field, u64::from(value.get()))?;
        }
        Ok(Self {
            max_instructions_per_program,
            max_sources_per_program,
            max_state_slots_per_program,
            max_locals_per_program,
            max_eval_stack_depth,
            max_arrays_per_program,
            max_array_elements,
            max_emits_per_program,
            mod_matrix_slots_per_voice,
            script_host_slots_per_voice,
        })
    }

    accessors! {
        max_instructions_per_program: InstructionCount, "Instructions in one script program.";
        max_sources_per_program: SlotCount, "Sources one program may read.";
        max_state_slots_per_program: SlotCount, "State slots one program may keep, times polyphony.";
        max_locals_per_program: SlotCount, "Locals one program may declare.";
        max_eval_stack_depth: SlotCount, "How deep one program's evaluation stack may go.";
        max_arrays_per_program: SlotCount, "Arrays one program may declare.";
        max_array_elements: SlotCount, "Elements in one array.";
        max_emits_per_program: SlotCount, "Emit slots one program may drive.";
        mod_matrix_slots_per_voice: SlotCount, "Mod Matrix slots per voice.";
        script_host_slots_per_voice: SlotCount, "Script host slots per voice. Floored by the above.";
    }
}

/// Recording capacities.
///
/// The profile's only **session limits** (`HOST-INV-020`): how long a take runs is
/// not knowable when the plan is compiled, so reaching one stops the activity with
/// a counted diagnostic and keeps everything already recorded. It never drops or
/// overwrites a note, because a played note is authored data the moment it exists.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct RecordingLimits {
    max_held_notes_per_take: HeldNoteCount,
    max_recorded_events_per_take: EventCount,
    capture: Option<CaptureLimits>,
}

impl RecordingLimits {
    /// Recording limits.
    pub fn new(
        max_held_notes_per_take: HeldNoteCount,
        max_recorded_events_per_take: EventCount,
    ) -> Result<Self, ProfileError> {
        nonzero(
            "max_held_notes_per_take",
            u64::from(max_held_notes_per_take.get()),
        )?;
        nonzero(
            "max_recorded_events_per_take",
            u64::from(max_recorded_events_per_take.get()),
        )?;
        Ok(Self {
            max_held_notes_per_take,
            max_recorded_events_per_take,
            capture: None,
        })
    }

    /// Supply all eight required capture settings. The two-field constructor alone
    /// supports existing plan declarations but does not admit a recording reservation.
    pub fn with_capture(mut self, capture: CaptureLimits) -> Result<Self, ProfileError> {
        if capture.max_tracked_input_notes().get() < self.max_held_notes_per_take.get() {
            return Err(ProfileError::CaptureTrackerBelowHeld {
                tracked: capture.max_tracked_input_notes(),
                held: self.max_held_notes_per_take,
            });
        }
        self.capture = Some(capture);
        Ok(self)
    }

    /// Missing settings are explicit; no fixture values are production defaults.
    pub const fn capture(&self) -> Option<CaptureLimits> {
        self.capture
    }

    accessors! {
        max_held_notes_per_take: HeldNoteCount, "Notes one take may hold at once.";
        max_recorded_events_per_take: EventCount, "Events one take may record.";
    }
}

/// The advisory cost budget.
///
/// `HOST-INV-015`: it never refuses. Exceeding it is a `CompileWarning` carrying
/// the predicted and permitted values, and compilation continues — because the
/// cost model behind it is a prediction from V1 measurements taken offline on one
/// machine, and a prediction that weak may warn but may not decide.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct CostBudget {
    predicted_quantum_cost_ratio: CostRatio,
}

impl CostBudget {
    /// The advisory budget. Must be above zero.
    ///
    /// A budget of zero would warn on every plan, including an empty one, which is a
    /// warning that carries no information.
    pub fn new(predicted_quantum_cost_ratio: CostRatio) -> Result<Self, ProfileError> {
        if predicted_quantum_cost_ratio.as_f32() <= 0.0 {
            return Err(ProfileError::Quantity(QuantityError::NotPositive {
                quantity: "predicted_quantum_cost_ratio",
                value: predicted_quantum_cost_ratio.as_f32(),
            }));
        }
        Ok(Self {
            predicted_quantum_cost_ratio,
        })
    }

    accessors! {
        predicted_quantum_cost_ratio: CostRatio, "Predicted median quantum cost over its real-time budget.";
    }
}

/// What the operator budgets. Raisable, at a cost the resource report accounts
/// for — and only within a ceiling the engine owns, where one exists.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct RenderLimits {
    stream: StreamLimits,
    graph: GraphLimits,
    voices: VoiceLimits,
    events: EventLimits,
    observation: ObservationLimits,
    mixing: MixingLimits,
    memory: MemoryLimits,
    script: ScriptLimits,
    recording: RecordingLimits,
    cost: CostBudget,
    sampler_selection: Option<crate::sample::selection::SelectionLimits>,
}

impl RenderLimits {
    pub const fn sampler_selection(&self) -> Option<crate::sample::selection::SelectionLimits> {
        self.sampler_selection
    }

    /// Assemble the ten groups, validating the one relation that spans two of
    /// them.
    #[allow(
        clippy::too_many_arguments,
        reason = "one argument per limit group; the groups are the specification's own partition"
    )]
    pub fn new(
        stream: StreamLimits,
        graph: GraphLimits,
        voices: VoiceLimits,
        events: EventLimits,
        observation: ObservationLimits,
        mixing: MixingLimits,
        memory: MemoryLimits,
        script: ScriptLimits,
        recording: RecordingLimits,
        cost: CostBudget,
    ) -> Result<Self, ProfileError> {
        if script.script_host_slots_per_voice() < script.mod_matrix_slots_per_voice() {
            return Err(ProfileError::ScriptHostSlotsBelowModMatrix {
                host: script.script_host_slots_per_voice(),
                matrix: script.mod_matrix_slots_per_voice(),
            });
        }
        Ok(Self {
            stream,
            graph,
            voices,
            events,
            observation,
            mixing,
            memory,
            script,
            recording,
            cost,
            sampler_selection: None,
        })
    }

    /// The specification's defaults, for a stream at these capabilities.
    ///
    /// Two fields depend on the capability half and are computed here rather than
    /// carried as constants:
    ///
    /// - `forward_event_horizon` takes `max(one second at the prepared rate,
    ///   maximum_block_size + Q)`. A flat second was a default that could fail its
    ///   own validation, because `maximum_block_size` is queried and has no
    ///   compiled-in ceiling: a device reporting a block above a second's worth of
    ///   frames would produce a profile refused at construction. Deriving the floor
    ///   removes the case instead of relying on nobody meeting it.
    /// - `max_concurrent_retiring_voices` is derived inside [`VoiceLimits::new`].
    ///
    /// Every other value is the specification's, and each carries its basis there
    /// — queried, derived, carried over from V1, or chosen. None may be tuned to
    /// before its revisit point.
    pub fn engine_defaults(capabilities: HostCapabilities) -> Result<Self, ProfileError> {
        let one_second = FrameCount::per_second(capabilities.sample_rate());
        let block_floor = capabilities
            .maximum_block_size()
            .checked_add(FrameCount::QUANTUM)
            .ok_or(ProfileError::ForwardHorizonBelowFloor {
                horizon: FrameCount::ZERO,
                block: capabilities.maximum_block_size(),
                quantum: QUANTUM_FRAMES,
            })?;
        let horizon = if one_second > block_floor {
            one_second
        } else {
            block_floor
        };

        // ADR-0046 clause 1's partition of `max_events_per_quantum`. **Every number here
        // is provisional.** ADR-0054 measures each first real authored or internal producer
        // before downstream use, then reselects the complete partition before production
        // live ingress. These values satisfy every checked relation and sum to the cap
        // exactly, so the default carries no unusable slack a later measurement would have
        // to explain away.
        //
        // The session share was reselected by EVD-0021 (`P08-S004`): ADR-0051's catch-up
        // charges one event per writable control per node, so the share is the plan's
        // addressable-parameter count plus one, and a whole project's mixer reached 64 on
        // the survey's largest fixture where the first provisional value was 24. The rule,
        // stated before the survey: the next multiple of 32 at or above twice the high
        // water, and the cap raised by the same amount so the other five shares keep their
        // provisional values. Still provisional until Phase 9's complete reselection.
        let shares = ProducerShares::new(
            EventCount::limit(96)?,
            EventCount::limit(48)?,
            EventCount::limit(32)?,
            EventCount::limit(128)?,
            EventCount::limit(16)?,
            EventCount::limit(40)?,
            EventCount::limit(40)?,
        )?;

        // ADR-0046 clause 1: the window is the compiled floor **plus** authored-future
        // headroom, using checked addition. Taking the larger of the two instead would
        // leave zero headroom exactly when the compiled product reached the headroom's
        // own size. The 4,096 is a provisional memory choice, not evidence.
        // The two failures here are different causes and are reported as such. A block
        // needing more quanta than a `QuantumCount` can name fails
        // `max_quanta_per_callback`; a block whose *window* overflows an `EventCount`
        // while its quanta fit fails here. The boundary between them is real rather than
        // theoretical — at a compiled share of 96, a maximum block of 2,863,308,737
        // frames needs 44,739,200 quanta, which fits, for a window of exactly 2^32,
        // which does not — and reporting the second as the first sends a reader to the
        // wrong field. The independent review found that conflation.
        let quanta = capabilities.max_quanta_per_callback()?;
        let headroom = EventCount::limit(4_096)?;
        let scheduled_window = shares
            .compiled_event_share()
            .checked_over(quanta)
            .and_then(|floor| floor.checked_add(headroom))
            .ok_or(ProfileError::EventTotalUnrepresentable {
                total: "the default max_scheduled_events_in_flight",
            })?;

        Self::new(
            StreamLimits::new(SampleRateRange::engine_supported()),
            GraphLimits::new(
                NodeCount::limit(16_384)?,
                EdgeCount::limit(65_536)?,
                FanOut::limit(64)?,
                NodeCount::limit(32)?,
                NodeCount::limit(32)?,
            )?,
            VoiceLimits::new(
                VoiceCount::limit(1)?,
                VoiceCount::limit(128)?,
                VoiceCount::limit(512)?,
                HeldNoteCount::limit(512)?,
                FrameCount::new(128),
            )?,
            EventLimits::new(
                // The six shares' sum: 256 before EVD-0021 raised the session share.
                EventCount::limit(360)?,
                EventCount::limit(128)?,
                scheduled_window,
                horizon,
                QueueCapacities::new(
                    // The largest depth the provisional live share admits, since ADR-0046
                    // clause 3 makes the share cover the queue's whole depth. Taking the
                    // maximum is a choice and not a forced value: the relation is
                    // one-sided, so a larger share stays legal while a deeper queue alone
                    // is refused. A 32-entry live queue is shallow for real MIDI, which is
                    // the tension ADR-0046 names when it says 256 "may be too small once
                    // live snapshots, release holds and internal production receive hard
                    // guarantees".
                    EventCount::limit(32)?,
                    EventCount::limit(16_384)?,
                    EventCount::limit(256)?,
                )?,
                shares,
            )?,
            ObservationLimits::new(
                TapCount::limit(128)?,
                FrameCount::new(4_096),
                FrameCount::new(2_048),
            )?,
            MixingLimits::new(
                MixChannelCount::limit(256)?,
                BusCount::limit(64)?,
                SendCount::limit(16)?,
            )?,
            MemoryLimits::new(
                PreparedBytes::limit(64 * 1024 * 1024)?,
                PreparedBytes::limit(32 * 1024 * 1024)?,
                PreparedBytes::limit(16 * 1024 * 1024)?,
            )?,
            ScriptLimits::new(
                InstructionCount::limit(256)?,
                SlotCount::limit(32)?,
                SlotCount::limit(16)?,
                SlotCount::limit(16)?,
                SlotCount::limit(64)?,
                SlotCount::limit(16)?,
                SlotCount::limit(256)?,
                SlotCount::limit(4)?,
                SlotCount::limit(16)?,
                SlotCount::limit(16)?,
            )?,
            RecordingLimits::new(HeldNoteCount::limit(32)?, EventCount::limit(4_096)?)?,
            CostBudget::new(CostRatio::limit(0.15)?)?,
        )
    }

    accessors! {
        stream: StreamLimits, "Which streams may be prepared.";
        graph: GraphLimits, "Graph extents.";
        voices: VoiceLimits, "Polyphony and retirement.";
        events: EventLimits, "Event capacities.";
        observation: ObservationLimits, "Observation and analysis.";
        mixing: MixingLimits, "Mixing extents.";
        memory: MemoryLimits, "Prepared-memory budgets.";
        script: ScriptLimits, "Per-program script capacities.";
        recording: RecordingLimits, "Recording session limits.";
        cost: CostBudget, "The advisory cost budget.";
    }
}

/// The single immutable preparation input.
///
/// Constructed off the audio thread, validated once, and fixed for the life of one
/// stream epoch. It is **never persisted** (`HOST-INV-010`): it describes the
/// machine and the operator's budgets, not the work, and a project that rendered
/// on one profile must load on another.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct HostProfile {
    capabilities: HostCapabilities,
    limits: RenderLimits,
}

impl HostProfile {
    /// Opt into first-match preparation under explicit, typed aggregate limits.
    #[must_use = "the returned profile carries the explicit selector admission limits"]
    pub const fn with_sampler_selection(
        mut self,
        limits: crate::sample::selection::SelectionLimits,
    ) -> Self {
        self.limits.sampler_selection = Some(limits);
        self
    }

    /// Raise `release_event_share` (and `max_events_per_quantum` by the same delta) when a
    /// stealing live preview needs more than `release_event_share - performance_ingress_capacity`
    /// voices, re-validating every profile invariant.
    pub fn with_stealing_release_headroom(
        mut self,
        voice_range: VoiceCount,
    ) -> Result<Self, ProfileError> {
        let events = self.limits.events();
        let shares = events.shares();
        let current_release = shares.release_event_share().get();
        let needed = events
            .queues()
            .performance_ingress_capacity()
            .get()
            .checked_add(voice_range.get())
            .ok_or(ProfileError::EventTotalUnrepresentable {
                total: "stealing release_event_share",
            })?;
        if needed <= current_release {
            return Ok(self);
        }
        let delta = needed - current_release;
        let new_cap = events
            .max_events_per_quantum()
            .get()
            .checked_add(delta)
            .ok_or(ProfileError::EventTotalUnrepresentable {
                total: "max_events_per_quantum",
            })?;
        let new_hold = shares.release_hold_capacity.get().max(voice_range.get());
        let new_shares = ProducerShares::new(
            shares.compiled_event_share,
            shares.authored_runtime_event_share,
            shares.live_event_share,
            shares.session_event_share,
            shares.internal_event_share,
            EventCount::limit(needed)?,
            EventCount::limit(new_hold)?,
        )?;
        let new_events = EventLimits::new(
            EventCount::limit(new_cap)?,
            events.max_note_expansion_per_tick,
            events.max_scheduled_events_in_flight,
            events.forward_event_horizon,
            events.queues,
            new_shares,
        )?;
        self.limits.events = new_events;
        Self::new(self.capabilities, self.limits)
    }

    /// Validate the two halves against each other.
    ///
    /// `HOST-INV-016`: a profile whose fields are mutually inconsistent fails here,
    /// before any plan is compiled, naming the two fields that disagree. There is
    /// no partially valid profile and no clamping constructor.
    pub fn new(capabilities: HostCapabilities, limits: RenderLimits) -> Result<Self, ProfileError> {
        let range = limits.stream().accepted_sample_rates();
        if !range.contains(capabilities.sample_rate()) {
            return Err(ProfileError::SampleRateOutsideAcceptedRange {
                rate: capabilities.sample_rate(),
                range,
            });
        }

        let floor = capabilities
            .maximum_block_size()
            .checked_add(FrameCount::QUANTUM)
            .ok_or(ProfileError::ForwardHorizonBelowFloor {
                horizon: limits.events().forward_event_horizon(),
                block: capabilities.maximum_block_size(),
                quantum: QUANTUM_FRAMES,
            })?;
        if limits.events().forward_event_horizon() < floor {
            return Err(ProfileError::ForwardHorizonBelowFloor {
                horizon: limits.events().forward_event_horizon(),
                block: capabilities.maximum_block_size(),
                quantum: QUANTUM_FRAMES,
            });
        }

        // ADR-0046 clause 1's compiled floor. It spans both halves — the share is a
        // limit and the block size is a capability — so it belongs here rather than in
        // either group, for the same reason the horizon floor does.
        let quanta = capabilities.max_quanta_per_callback()?;
        let share = limits.events().shares().compiled_event_share();
        let compiled_floor =
            share
                .checked_over(quanta)
                .ok_or(ProfileError::EventTotalUnrepresentable {
                    total: "compiled_event_share over one callback",
                })?;
        if limits.events().max_scheduled_events_in_flight() < compiled_floor {
            return Err(ProfileError::ScheduledWindowBelowCompiledFloor {
                in_flight: limits.events().max_scheduled_events_in_flight(),
                floor: compiled_floor,
                share,
                quanta,
            });
        }

        // ADR-0046 clause 1 requires every product and conversion to be checked, and this
        // is the sealed batch's. It is **not** the relation requiring a store to cover
        // this extent: that store is the publication arbiter's, and its preparation is where
        // the coverage is asserted. The two stay separate because construction can only
        // decide whether an extent is nameable — a profile that passed this check could
        // still meet an arbiter that allocated something else.
        // What construction can decide today is whether the extent is nameable at all —
        // a profile whose `max_events_per_quantum * max_quanta_per_callback` overflows an
        // `EventCount` describes a batch no allocation could satisfy, and admitting it
        // would defer a certain failure to the phase that tries to allocate it.
        let _sealed_batch_extent = limits
            .events()
            .max_events_per_quantum()
            .checked_over(quanta)
            .ok_or(ProfileError::EventTotalUnrepresentable {
                total: "the sealed-batch extent for one callback",
            })?;

        Ok(Self {
            capabilities,
            limits,
        })
    }

    /// A harness profile at the given rate, block size, and layout, with the
    /// specification's default limits.
    ///
    /// The offline and harness paths are why [`CapabilitySource`] exists: there is
    /// no device to query, and the tag records that the capability half was
    /// declared rather than discovered.
    pub fn harness(
        sample_rate: SampleRate,
        maximum_block_size: FrameCount,
        channel_layout: ChannelLayout,
    ) -> Result<Self, ProfileError> {
        let capabilities =
            HostCapabilities::harness(sample_rate, maximum_block_size, channel_layout)?;
        let limits = RenderLimits::engine_defaults(capabilities)?;
        Self::new(capabilities, limits)
    }

    accessors! {
        capabilities: HostCapabilities, "What the host and device can do.";
        limits: RenderLimits, "What the operator budgets.";
    }
}

#[cfg(test)]
mod tests;
