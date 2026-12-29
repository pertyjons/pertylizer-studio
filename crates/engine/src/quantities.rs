//! The typed quantities a host profile is made of.
//!
//! `HOST-INV-018` governs this module: every profile field carrying a
//! **quantity** is a newtype with a private field and a fallible constructor, no
//! such field is a bare `usize`, `u32`, or `f32`, and no two fields whose units
//! differ share a type. The two fields carrying a **kind** rather than a
//! quantity — [`ChannelLayout`] and the capability source — are closed enums
//! instead, because an enum admits no invalid value in the first place.
//!
//! # Two constructors, two invariants
//!
//! Each quantity has both:
//!
//! - `limit` builds a **capacity**. Zero is refused: a capacity of zero admits
//!   nothing, so a profile carrying one is a profile that can compile no plan.
//! - `measured` builds an **observed amount** for the resource report. Zero is
//!   ordinary — a plan may request no voices — but an invalid *representation* is
//!   still refused, which for a float means non-finite.
//!
//! Which constructor ran is itself part of the guarantee, in the same way
//! `HostCapabilities`' two constructors are.

pub use perty_core::{
    Cents as PitchCents, Decibels, DeviceSampleRate, Gain, Hertz, MidiChannel, MidiNote,
    Milliseconds, NormalizedValue, Ratio, SampleCount, SampleRate, Seconds, Semitones, UnitError,
    Velocity,
};
use thiserror::Error;

/// A quantity that refused to be built.
#[derive(Debug, Clone, Copy, PartialEq, Error)]
pub enum QuantityError {
    /// A shared `perty_core` unit or identity refused construction.
    #[error(transparent)]
    Unit(#[from] UnitError),
    /// A capacity of zero, which would admit nothing.
    #[error("{quantity} may not be zero: a capacity of zero admits nothing")]
    ZeroCapacity {
        /// The type that refused.
        quantity: &'static str,
    },
    /// A non-finite float.
    #[error("{quantity} must be finite, not {value}")]
    NotFinite {
        /// The type that refused.
        quantity: &'static str,
        /// The rejected value.
        value: f32,
    },
    /// A float at or below zero where the domain is positive.
    #[error("{quantity} must be greater than zero, not {value}")]
    NotPositive {
        /// The type that refused.
        quantity: &'static str,
        /// The rejected value.
        value: f32,
    },
    /// A float below zero where the domain is non-negative.
    #[error("{quantity} may not be negative, and {value} is")]
    Negative {
        /// The type that refused.
        quantity: &'static str,
        /// The rejected value.
        value: f32,
    },
    /// A float outside the closed range its domain admits.
    ///
    /// Distinct from [`Self::OutOfRange`], which is an *index* outside a set: this is a
    /// continuous value outside an interval, and the two carry different numbers.
    #[error("{quantity} must be within {minimum} to {maximum}, and {value} is not")]
    OutsideInterval {
        /// The type that refused.
        quantity: &'static str,
        /// The rejected value.
        value: f32,
        /// The lowest admissible value.
        minimum: f32,
        /// The highest admissible value.
        maximum: f32,
    },
    /// A range whose endpoints are the wrong way round.
    #[error("sample-rate range {minimum} Hz to {maximum} Hz is inverted")]
    InvertedRange {
        /// The lower endpoint as given.
        minimum: f32,
        /// The upper endpoint as given.
        maximum: f32,
    },
    /// A rate range reaching above the engine's own ceiling.
    ///
    /// `LIMIT-0004` is why this is refused rather than accepted as an operator's
    /// choice: real-time look-ahead and scratch buffers are sized from the engine
    /// ceiling, so a stream above it gets less DSP than its parameters advertise
    /// with no diagnostic. Moving the ceiling is an engine change.
    #[error("sample-rate maximum {maximum} Hz is above the engine ceiling of {ceiling} Hz")]
    AboveEngineCeiling {
        /// The rejected upper endpoint.
        maximum: f32,
        /// The engine-wide ceiling.
        ceiling: f32,
    },
    /// An index outside the set it indexes.
    #[error("{quantity} {value} is outside a set of {maximum}")]
    OutOfRange {
        /// The type that refused.
        quantity: &'static str,
        /// The rejected index.
        value: u64,
        /// How many elements the set has.
        maximum: u64,
    },
}

/// Define a counted quantity: private field, two constructors, one unit.
macro_rules! counted_quantity {
    ($name:ident, $inner:ty, $unit:literal, $doc:expr) => {
        #[doc = $doc]
        ///
        /// Built by `limit` as a capacity, where zero is refused, or by
        /// `measured` as an observed amount, where zero is ordinary.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        #[must_use]
        pub struct $name($inner);

        impl $name {
            /// No amount of this quantity. A measurement, never a capacity.
            pub const NONE: Self = Self(0);

            /// A capacity. Zero is refused.
            pub const fn limit(value: $inner) -> Result<Self, QuantityError> {
                if value == 0 {
                    Err(QuantityError::ZeroCapacity {
                        quantity: stringify!($name),
                    })
                } else {
                    Ok(Self(value))
                }
            }

            /// An observed amount. Zero is ordinary; there is no invalid integer.
            pub const fn measured(value: $inner) -> Self {
                Self(value)
            }

            /// The raw amount.
            pub const fn get(self) -> $inner {
                self.0
            }

            /// The amount as an index, or `None` where it does not fit one.
            pub const fn as_usize(self) -> Option<usize> {
                if self.0 as u128 <= usize::MAX as u128 {
                    Some(self.0 as usize)
                } else {
                    None
                }
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                write!(f, "{} {}", self.0, $unit)
            }
        }
    };
}

counted_quantity!(NodeCount, u32, "nodes", "A number of graph nodes.");
counted_quantity!(
    TrackedInputNoteCount,
    u32,
    "tracked input notes",
    "Captured and uncaptured key-down occurrences."
);
counted_quantity!(
    CaptureSourceCount,
    u32,
    "capture sources",
    "Source connections reserved by a capture."
);
counted_quantity!(
    CapturePassCount,
    u32,
    "capture passes",
    "Retained capture segments, including empty passes."
);
counted_quantity!(
    LoopPassCount,
    u32,
    "observed loop passes",
    "Loop passes retained by a finite journal, including an empty initial pass."
);
counted_quantity!(
    CaptureResultCount,
    u32,
    "capture results",
    "Active and sealed takes still owning result entitlement."
);
counted_quantity!(
    ProjectionTickCount,
    u64,
    "projection ticks",
    "Entries in a finite certified projection interval."
);
counted_quantity!(
    RecordCount,
    u32,
    "records",
    "How many node records a plan schedules.

Not the node count, and the difference is what makes it its own quantity: the output node
has no kernel and no prepared data, so it schedules no record, while every operation the
compiler inserts does. It is therefore the length of the prepared, state and
control-range tables, and the figure every *per scheduled record* row and allocation is
over."
);
counted_quantity!(EdgeCount, u32, "edges", "A number of graph edges.");
counted_quantity!(
    FanOut,
    u32,
    "edges per port",
    "How many edges leave one output port."
);
counted_quantity!(
    VoiceCount,
    u32,
    "voices",
    "A number of voices.\n\nThe V2 type: V1's clamping `synth_core::VoiceCount` is replaced, not reused, per ADR-0021 part 3."
);
counted_quantity!(
    HeldNoteCount,
    u32,
    "held notes",
    "A number of held notes.\n\nDistinct from [`VoiceCount`] and deliberately not convertible to it: a held note is a source obligation and a voice is a resource, and more notes can be held than sounded. A sustain pedal, a stealing allocator, and an MPE source all do it.\n\n```compile_fail,E0308\nuse perty_engine::quantities::{HeldNoteCount, VoiceCount};\nlet voices: VoiceCount = HeldNoteCount::measured(512);\n```\n\n```compile_fail,E0277\nuse perty_engine::quantities::{HeldNoteCount, VoiceCount};\nlet voices = VoiceCount::from(HeldNoteCount::measured(512));\n```\n\n```compile_fail,E0277\nuse perty_engine::quantities::{HeldNoteCount, VoiceCount};\nlet notes = HeldNoteCount::from(VoiceCount::measured(512));\n```"
);
counted_quantity!(
    EventCount,
    u32,
    "events",
    "A number of events — per quantum, per tick, or per queue."
);
counted_quantity!(TapCount, u32, "taps", "A number of observation taps.");

impl EventCount {
    /// The sum, or `None` where it cannot be represented.
    ///
    /// ADR-0046 clause 1 requires the producer-share sum to be checked. Six capacities
    /// can sum past what one can hold, and a wrapped sum would report a fitting
    /// partition for one that does not fit — the exact failure the partition exists to
    /// prevent.
    pub const fn checked_add(self, other: Self) -> Option<Self> {
        match self.0.checked_add(other.0) {
            Some(total) => Some(Self(total)),
            None => None,
        }
    }

    /// This many events in each of `quanta` quanta, or `None` where the product cannot
    /// be represented.
    ///
    /// Written as the unit equation rather than as a bare multiplication: a per-quantum
    /// count times a number of quanta is a number of events. That is the whole reason
    /// [`QuantumCount`] exists — ADR-0046 clause 1 multiplies event capacities by it and
    /// requires the operand to carry its unit rather than arrive as a raw count.
    pub const fn checked_over(self, quanta: QuantumCount) -> Option<Self> {
        match self.0.checked_mul(quanta.0) {
            Some(total) => Some(Self(total)),
            None => None,
        }
    }
}

counted_quantity!(
    QuantumCount,
    u32,
    "quanta",
    "A number of render quanta.\n\nADR-0046 clause 1 requires the derived `max_quanta_per_callback` to be one of these rather than a raw count: it multiplies event capacities, and a bare integer there is the unit confusion `HOST-INV-018` exists to prevent. Distinct from [`EventCount`] and from [`crate::time::FrameCount`], and deliberately not convertible to either — a quantum is neither an event nor a frame."
);
counted_quantity!(
    SlotCount,
    u32,
    "slots",
    "A number of slots: modulation, script host, script state, or script output."
);
counted_quantity!(
    InstructionCount,
    u32,
    "instructions",
    "A number of script instructions."
);
counted_quantity!(
    MixChannelCount,
    u32,
    "mix channels",
    "A number of mix channels.\n\nNot named `ChannelCount`: `synth_core::ChannelCount` already exists in this workspace and means a channel *layout*. Reusing the name is the hazard ADR-0032 clause 5 refused for `SampleOffset` — two unrelated meanings one import away."
);
counted_quantity!(BusCount, u32, "buses", "A number of mix buses.");
counted_quantity!(
    SendCount,
    u32,
    "sends",
    "A number of sends from one channel."
);
counted_quantity!(
    ScriptWorkPerQuantum,
    u64,
    "instructions per quantum",
    "Script instructions evaluated across a plan in one quantum.\n\nWider than [`InstructionCount`] because it is a **product**: instructions per program times evaluations per quantum overflows `u32` for values each of which is separately admissible, and saturating would make the report understate the work by orders of magnitude while looking precise."
);
counted_quantity!(
    SamplerZoneCount,
    u32,
    "zones",
    "A number of zones in a standalone sampler selection model, not a persistent identity."
);
counted_quantity!(
    SamplerSelectionWork,
    u64,
    "selection steps",
    "Logical preparation steps of the standalone sampler selector; not CPU cycles or renderer work."
);
counted_quantity!(
    PreparedBytes,
    u64,
    "bytes",
    "A number of bytes of prepared memory.\n\nThree separate profile fields use it: the type carries the unit and the field carries the kind."
);
counted_quantity!(
    QuantumBytes,
    u64,
    "bytes per quantum",
    "The bytes one quantum of a signal occupies — an observation tap's declared cost (`SOUND-INV-022`).\n\nA rate rather than a total, and its own type so that a subscription's admission cannot take it for one of the prepared or mutable byte totals."
);

/// A dimensionless ratio: predicted quantum cost over the quantum's real-time
/// budget.
///
/// The only non-count in the profile, and the only field the evidence genuinely
/// drives. It is **advisory**: it may warn and may never refuse, because the cost
/// model behind it is a prediction from measurements taken on V1, offline, on one
/// machine.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
#[must_use]
pub struct CostRatio(f32);

impl CostRatio {
    /// Zero predicted cost (empty plan).
    pub const ZERO: Self = Self(0.0);

    /// A budget. Must be finite and above zero.
    pub fn limit(value: f32) -> Result<Self, QuantityError> {
        if !value.is_finite() {
            return Err(QuantityError::NotFinite {
                quantity: "CostRatio",
                value,
            });
        }
        if value <= 0.0 {
            return Err(QuantityError::NotPositive {
                quantity: "CostRatio",
                value,
            });
        }
        Ok(Self(value))
    }

    /// A predicted ratio. Zero is ordinary — an empty plan costs nothing — but
    /// non-finite and negative are not, and a `NaN` must never reach the report.
    pub fn measured(value: f32) -> Result<Self, QuantityError> {
        if !value.is_finite() {
            return Err(QuantityError::NotFinite {
                quantity: "CostRatio",
                value,
            });
        }
        if value < 0.0 {
            return Err(QuantityError::Negative {
                quantity: "CostRatio",
                value,
            });
        }
        Ok(Self(value))
    }

    /// The raw ratio.
    pub const fn as_f32(self) -> f32 {
        self.0
    }
}

impl std::fmt::Display for CostRatio {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:.4} of budget", self.0)
    }
}

/// The inclusive range of rates a stream may be prepared at.
///
/// This is `accepted_sample_rates`, `LIMIT-0004`'s successor and a **render
/// limit** rather than a capability: its ledger entry is a configurable budget
/// owned by the profile, and admission — not preparation — is what refuses on it.
/// Both endpoints are inclusive, so a host supporting exactly one rate is a range
/// one rate wide.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct SampleRateRange {
    minimum: SampleRate,
    maximum: SampleRate,
}

impl SampleRateRange {
    const MINIMUM_RATE_HZ: u32 = 8_000;

    /// The lowest rate this engine accepts, below telephone quality.
    ///
    /// Chosen: no rule produces 8 000, and nothing this engine ships is usable
    /// below it.
    pub const MINIMUM_HZ: f32 = Self::MINIMUM_RATE_HZ as f32;

    /// A range, or a refusal.
    ///
    /// Rejects an inverted range, and rejects a maximum above the engine's own
    /// ceiling — which is not the operator's to raise, because buffers are sized
    /// from it.
    pub fn new(minimum: SampleRate, maximum: SampleRate) -> Result<Self, QuantityError> {
        if minimum.as_f32() > maximum.as_f32() {
            return Err(QuantityError::InvertedRange {
                minimum: minimum.as_f32(),
                maximum: maximum.as_f32(),
            });
        }
        let ceiling = DeviceSampleRate::MAX_SUPPORTED.as_f32();
        if maximum.as_f32() > ceiling {
            return Err(QuantityError::AboveEngineCeiling {
                maximum: maximum.as_f32(),
                ceiling,
            });
        }
        Ok(Self { minimum, maximum })
    }

    /// The range this engine supports: 8 000 Hz to the engine ceiling.
    ///
    /// The maximum is derived from `perty_core::DeviceSampleRate::MAX_SUPPORTED`
    /// (192 kHz, matching the `LIMIT-0004` engine ceiling).
    pub const fn engine_supported() -> Self {
        const MINIMUM: SampleRate = match DeviceSampleRate::new(SampleRateRange::MINIMUM_RATE_HZ) {
            Ok(rate) => rate.to_sample_rate(),
            Err(_) => panic!("MINIMUM_RATE_HZ must be positive"),
        };
        Self {
            minimum: MINIMUM,
            maximum: DeviceSampleRate::MAX_SUPPORTED.to_sample_rate(),
        }
    }

    /// The lower endpoint, inclusive.
    pub const fn minimum(self) -> SampleRate {
        self.minimum
    }

    /// The upper endpoint, inclusive.
    pub const fn maximum(self) -> SampleRate {
        self.maximum
    }

    /// Whether `rate` is inside the range, endpoints included.
    pub fn contains(self, rate: SampleRate) -> bool {
        rate.as_f32() >= self.minimum.as_f32() && rate.as_f32() <= self.maximum.as_f32()
    }
}

impl std::fmt::Display for SampleRateRange {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} Hz to {} Hz",
            self.minimum.as_f32(),
            self.maximum.as_f32()
        )
    }
}

/// A linear amplitude.
///
/// Separate from [`Gain`], which is what a signal is multiplied *by*: amplitude
/// is how loud a signal *is*. Non-finite is refused. Negative is legal and
/// means an inverted signal.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
#[must_use]
pub struct Amplitude(f32);

impl Amplitude {
    /// Silent.
    pub const SILENT: Self = Self(0.0);

    /// Unity.
    pub const UNITY: Self = Self(1.0);

    /// An amplitude. Must be finite.
    pub fn new(linear: f32) -> Result<Self, QuantityError> {
        if linear.is_finite() {
            Ok(Self(linear))
        } else {
            Err(QuantityError::NotFinite {
                quantity: "Amplitude",
                value: linear,
            })
        }
    }

    /// The raw amplitude.
    pub const fn as_f32(self) -> f32 {
        self.0
    }
}

impl std::fmt::Display for Amplitude {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// How many frames one envelope segment lasts.
///
/// A count of frames, not a position on the stream: [`crate::time::FrameCount`] is that,
/// and it is a `u64` because a stream outlives any segment. This is bounded at
/// `u32::MAX` — a little over a day at 48 kHz — and the bound is enforced where a
/// duration becomes a count, because that is the only place a diagnostic can be produced.
/// Zero is legal and means instantaneous.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[must_use]
pub struct SegmentFrames(u32);

impl SegmentFrames {
    /// Instantaneous.
    pub const NONE: Self = Self(0);

    /// A count of frames.
    pub const fn new(frames: u32) -> Self {
        Self(frames)
    }

    /// The count.
    pub const fn get(self) -> u32 {
        self.0
    }

    /// One frame fewer, stopping at zero.
    pub const fn spent(self) -> Self {
        Self(self.0.saturating_sub(1))
    }

    /// Whether the segment has no frames left.
    pub const fn is_finished(self) -> bool {
        self.0 == 0
    }
}

impl std::fmt::Display for SegmentFrames {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} frames", self.0)
    }
}

/// A delay's feedback, in `[0, 0.95]` (`SOUND-INV-033`).
///
/// V1's own domain for the quantity, held at V1's boundary on every write
/// (`Delay::set_param` clamps into `0.0..=0.95`), and adopted here as the type's rather than
/// stated once at preparation: the slot holds a composed value to it too, so no override,
/// modulation or lane can carry a delay's loop to unity, where its repeats would never
/// decay and the tail it declares would not exist. Separate from [`NormalizedValue`], which
/// admits `1`.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
#[must_use]
pub struct DelayFeedback(f32);

impl DelayFeedback {
    /// No feedback: one repeat.
    pub const ZERO: Self = Self(0.0);

    /// V1's ceiling.
    pub const MAX: Self = Self(0.95);

    /// A feedback. Must be finite and within `[0, 0.95]`.
    pub fn new(feedback: f32) -> Result<Self, QuantityError> {
        if !feedback.is_finite() {
            return Err(QuantityError::NotFinite {
                quantity: "DelayFeedback",
                value: feedback,
            });
        }
        if !(Self::ZERO.0..=Self::MAX.0).contains(&feedback) {
            return Err(QuantityError::OutsideInterval {
                quantity: "DelayFeedback",
                value: feedback,
                minimum: Self::ZERO.0,
                maximum: Self::MAX.0,
            });
        }
        Ok(Self(feedback))
    }

    /// The raw feedback.
    pub const fn as_f32(self) -> f32 {
        self.0
    }
}

impl std::fmt::Display for DelayFeedback {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Continuous bit depth for V1 bitcrushing, including fractional depths.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
#[must_use]
pub struct BitDepth(f32);

impl BitDepth {
    /// Lowest retained precision.
    pub const MIN: Self = Self(1.0);
    /// Highest retained precision.
    pub const MAX: Self = Self(16.0);
    /// Constructor precision used by V1.
    pub const DEFAULT: Self = Self(8.0);

    /// A finite precision in the closed interval one through sixteen bits.
    pub fn new(value: f32) -> Result<Self, QuantityError> {
        if !value.is_finite() {
            return Err(QuantityError::NotFinite {
                quantity: "BitDepth",
                value,
            });
        }
        if !(Self::MIN.0..=Self::MAX.0).contains(&value) {
            return Err(QuantityError::OutsideInterval {
                quantity: "BitDepth",
                value,
                minimum: Self::MIN.0,
                maximum: Self::MAX.0,
            });
        }
        Ok(Self(value))
    }

    /// The continuous precision in bits.
    pub const fn as_f32(self) -> f32 {
        self.0
    }
}

/// A delay's time in seconds, in `[0.001, 2]` (`SOUND-INV-033`).
///
/// V1's own domain, held at V1's boundary on every write and adopted as the type's for the
/// reason [`DelayFeedback`]'s is: the slot holds a composed value to it, so a lane cannot
/// carry a delay to zero, where V1's read-before-write line would return a sample a whole
/// line old rather than the current one, nor past the line's length. Separate from
/// [`Seconds`], which admits zero and has no ceiling.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
#[must_use]
pub struct DelayTime(f32);

impl DelayTime {
    /// V1's floor, one millisecond.
    pub const MIN: Self = Self(0.001);

    /// V1's ceiling, the line's length.
    pub const MAX: Self = Self(2.0);

    /// A delay time. Must be finite and within `[0.001, 2]`.
    pub fn new(seconds: f32) -> Result<Self, QuantityError> {
        if !seconds.is_finite() {
            return Err(QuantityError::NotFinite {
                quantity: "DelayTime",
                value: seconds,
            });
        }
        if !(Self::MIN.0..=Self::MAX.0).contains(&seconds) {
            return Err(QuantityError::OutsideInterval {
                quantity: "DelayTime",
                value: seconds,
                minimum: Self::MIN.0,
                maximum: Self::MAX.0,
            });
        }
        Ok(Self(seconds))
    }

    /// The raw time, in seconds.
    pub const fn as_f32(self) -> f32 {
        self.0
    }
}

impl std::fmt::Display for DelayTime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} s", self.0)
    }
}

/// A filter's corner frequency.
///
/// Separate from [`Hertz`], which a phase accumulator turns into a waveform and which
/// is legally negative — a sine running backwards is an ordinary thing. A corner
/// frequency is not: zero or negative has no filter, and the coefficient formula that
/// consumes it divides by a sine of it. The type refuses both, and the *upper* bound is
/// refused where the stream is known, because Nyquist is a property of the rate rather
/// than of the value.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
#[must_use]
pub struct CutoffFrequency(f32);

impl CutoffFrequency {
    /// A corner frequency. Must be finite and above zero.
    pub fn new(hz: f32) -> Result<Self, QuantityError> {
        if !hz.is_finite() {
            return Err(QuantityError::NotFinite {
                quantity: "CutoffFrequency",
                value: hz,
            });
        }
        if hz <= 0.0 {
            return Err(QuantityError::NotPositive {
                quantity: "CutoffFrequency",
                value: hz,
            });
        }
        Ok(Self(hz))
    }

    /// The raw frequency.
    pub const fn as_f32(self) -> f32 {
        self.0
    }
}

impl std::fmt::Display for CutoffFrequency {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} Hz", self.0)
    }
}

/// A filter's quality factor.
///
/// Must be finite and above zero: the coefficient formula divides by twice this value, so
/// zero is not a flat filter but a division. Values below `0.5` are overdamped and legal;
/// values well above it resonate, which is the point.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
#[must_use]
pub struct Resonance(f32);

impl Resonance {
    /// The neutral, maximally flat value.
    pub const BUTTERWORTH: Self = Self(std::f32::consts::FRAC_1_SQRT_2);

    /// A quality factor. Must be finite and above zero.
    pub fn new(q: f32) -> Result<Self, QuantityError> {
        if !q.is_finite() {
            return Err(QuantityError::NotFinite {
                quantity: "Resonance",
                value: q,
            });
        }
        if q <= 0.0 {
            return Err(QuantityError::NotPositive {
                quantity: "Resonance",
                value: q,
            });
        }
        Ok(Self(q))
    }

    /// The raw quality factor.
    pub const fn as_f32(self) -> f32 {
        self.0
    }
}

impl std::fmt::Display for Resonance {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Q {}", self.0)
    }
}

/// A value an event carries to a parameter.
///
/// Validated at the boundary the event crosses, not where it lands: a non-finite value
/// must not reach the audio thread at all, because the render loop has no way to refuse
/// one — it cannot allocate a diagnostic, and clamping silently is what this contract
/// exists to remove. What a *particular* parameter does with a finite value is that
/// parameter's business.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
#[must_use]
pub struct ParameterValue(f32);

impl ParameterValue {
    /// A validated bipolar value is finite.
    pub const fn from_bipolar(value: crate::controller::BipolarValue) -> Self {
        Self(value.as_f32())
    }

    /// A validated delay feedback is finite (`SOUND-INV-033`).
    pub const fn from_delay_feedback(feedback: DelayFeedback) -> Self {
        Self(feedback.as_f32())
    }

    /// A validated pitch distance is finite.
    pub const fn from_cents(cents: PitchCents) -> Self {
        Self(cents.as_f32())
    }

    /// A validated delay time is finite (`SOUND-INV-033`).
    pub const fn from_delay_time(time: DelayTime) -> Self {
        Self(time.as_f32())
    }
    /// Zero.
    pub const ZERO: Self = Self(0.0);

    /// One.
    ///
    /// Named because a gate edge has to become a value somewhere, and a literal `1.0`
    /// built through the fallible constructor on the audio thread would need a fallback
    /// nobody could justify. A raised gate is any value above zero; this is the one the
    /// note payload chooses.
    pub const ONE: Self = Self(1.0);

    /// This value as a frequency.
    ///
    /// Validates through [`Hertz::new`]; because [`Self`] is finite by construction,
    /// the [`Hertz::ZERO`] fallback is unreachable.
    pub fn into_frequency(self) -> Hertz {
        Hertz::new(self.0).unwrap_or(Hertz::ZERO)
    }

    /// A resolved frequency as the value a control write carries.
    ///
    /// The inverse of [`Self::into_frequency`], and infallible for the same reason: a
    /// [`Hertz`] is finite by construction and this type admits exactly the finite
    /// floats. `SOUND-INV-021`'s pitch expansion needs it on the **audio thread**, where a
    /// fallible constructor would need a fallback nobody could justify — a substituted
    /// frequency is a substituted note.
    pub const fn from_frequency(frequency: Hertz) -> Self {
        Self(frequency.as_f32())
    }

    /// A note's velocity as the value a control write carries.
    ///
    /// Infallible on the same ground: `[0, 1]` is inside the finite floats, so widening
    /// cannot fail. The narrowing direction is not, which is why it is
    /// [`Velocity::saturating`] and lives on that type.
    pub const fn from_note_velocity(velocity: Velocity) -> Self {
        Self(velocity.as_f32())
    }

    /// A quality factor as the value a control write carries. Infallible: finite by
    /// construction (`P07-S002`).
    pub const fn from_resonance(resonance: Resonance) -> Self {
        Self(resonance.0)
    }

    /// A duration as the value a control write carries. Infallible: finite by construction.
    pub const fn from_seconds(seconds: Seconds) -> Self {
        Self(seconds.as_f32())
    }

    /// A corner frequency as the value a control write carries. Infallible: finite by
    /// construction. The filter's `cutoff` control is declared in hertz, and an automation
    /// lane's write reaches it as this rather than as a [`Hertz`], which is legally
    /// negative where a corner is not (`P07-S002b`).
    pub const fn from_cutoff(cutoff: CutoffFrequency) -> Self {
        Self(cutoff.0)
    }

    /// This value as an amplitude. Infallible, for the same reason.
    pub const fn into_amplitude(self) -> Amplitude {
        Amplitude(self.0)
    }

    /// A frame count carried as a control value, the inverse of [`Self::as_frames`].
    #[allow(
        clippy::cast_precision_loss,
        reason = "a fade length is far below 2^24 frames, where every count is exact in f32"
    )]
    pub fn from_frames(frames: crate::time::FrameCount) -> Self {
        Self(frames.as_u64().min(u64::from(u32::MAX)) as f32)
    }

    /// The value read as a count of frames, for a control that carries one (ADR-0058's
    /// fade length). Negative and fractional parts are dropped; a count above `2^24` is
    /// not exact in `f32` and no fade is that long.
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a frame count carried through a control value; clamped to the type's range \
                  first, so the conversion is saturating rather than truncating"
    )]
    pub fn as_frames(self) -> u32 {
        self.0.max(0.0).min(u32::MAX as f32) as u32
    }

    /// An amplitude as the value a control write carries. Infallible: an [`Amplitude`] is
    /// finite by construction.
    pub const fn from_amplitude(amplitude: Amplitude) -> Self {
        Self(amplitude.0)
    }

    /// A signed linear gain as the value a control write carries. Infallible: a [`Gain`]
    /// is finite by construction.
    pub const fn from_gain(gain: Gain) -> Self {
        Self(gain.as_f32())
    }

    /// A level as the value a control write carries. Infallible: `[0, 1]` is inside the
    /// finite floats.
    pub const fn from_level(level: NormalizedValue) -> Self {
        Self(level.as_f32())
    }

    /// A value from arithmetic that may have left the finite domain, by the documented
    /// saturating policy: an overflow becomes the widest finite value of its sign, and a
    /// `NaN` — which only `0 × ∞` produces where the arithmetic is a law's — becomes zero,
    /// because a zero base is zero under every law.
    ///
    /// The one place a parameter value is built from arithmetic rather than from a typed
    /// quantity: `SOUND-INV-023`'s composition runs on the audio thread, where nothing can
    /// refuse, and a law's exponential can overflow for a modulation sum nothing bounds
    /// yet. `SOUND-INV-024`'s segment then only ever interpolates between two of these,
    /// which cannot leave the domain.
    pub fn saturating(value: f32) -> Self {
        if value.is_nan() {
            Self(0.0)
        } else {
            Self(value.clamp(f32::MIN, f32::MAX))
        }
    }

    /// A value. Must be finite.
    pub fn new(value: f32) -> Result<Self, QuantityError> {
        if value.is_finite() {
            Ok(Self(value))
        } else {
            Err(QuantityError::NotFinite {
                quantity: "ParameterValue",
                value,
            })
        }
    }

    /// The raw value.
    pub const fn as_f32(self) -> f32 {
        self.0
    }
}

impl std::fmt::Display for ParameterValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// How many control writes one note-on expands to, its gate included.
///
/// `SOUND-INV-021` makes a note-on more than one write, and the sample-positioned control
/// scratch is sized on this: a budget stated over one write per event is overrun by the first
/// note whose scope declares a pitch and a velocity destination. It is a **capacity**, not a
/// count of anything observed, which is why it crosses the admission and preparation boundary
/// as its own type rather than as a `u32` interchangeable with an event count.
///
/// **Zero is unrepresentable rather than refused.** There is no fallible constructor to
/// unwrap on a derivation path: the conservative reservation includes one scalar gate cell
/// even for a trigger-addressed note that does not spend it. The type is built from
/// [`Self::GATE_ONLY`] upward and a count of zero cannot be spelled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[must_use]
pub struct WritesPerNote(u32);

impl WritesPerNote {
    /// A note that moves its gate and nothing else.
    ///
    /// Every plan's floor, and what a plan with no magnitude destination charges.
    pub const GATE_ONLY: Self = Self(1);

    /// The gate plus this many magnitude destinations.
    /// The wider of this and a write that fans out over `instances` voice rows: since
    /// `P06-S001` a sample-positioned `SetParameter` to a voice-scope parameter writes one
    /// control per instance, and the scratch a quantum's events need is sized by the widest
    /// write any one event can make.
    pub const fn fanned_out(self, instances: VoiceCount) -> Self {
        if instances.get() > self.0 {
            Self(instances.get())
        } else {
            self
        }
    }

    /// The wider of two figures.
    pub const fn widest(self, other: Self) -> Self {
        if other.0 > self.0 { other } else { self }
    }

    /// A count of writes, floored at one.
    pub const fn at_least(writes: u32) -> Self {
        Self(if writes == 0 { 1 } else { writes })
    }

    pub const fn with_magnitudes(magnitudes: u32) -> Self {
        Self(magnitudes.saturating_add(1))
    }

    /// The raw count.
    pub const fn get(self) -> u32 {
        self.0
    }
}

impl std::fmt::Display for WritesPerNote {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} writes per note", self.0)
    }
}

/// A per-note pitch offset in cents, `SOUND-INV-021`'s bend: how far a note has moved from
/// the frequency its key resolves to. Finite, and within ten octaves either way, so the
/// semitone law's `2^(m/12)` it feeds is always finite.
///
/// Separate from `perty_core::Cents`, which carries an unbounded finite interval; this
/// engine type enforces the `±12,000` cent rendering domain.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
#[must_use]
pub struct Cents(f32);

impl Cents {
    /// No offset.
    pub const ZERO: Self = Self(0.0);
    /// The widest bend either way, in cents: ten octaves.
    pub const LIMIT: f32 = 12_000.0;

    /// A bend, refused if not finite or beyond [`Self::LIMIT`].
    pub fn new(cents: f32) -> Result<Self, QuantityError> {
        if !cents.is_finite() {
            return Err(QuantityError::NotFinite {
                quantity: "Cents",
                value: cents,
            });
        }
        if cents.abs() > Self::LIMIT {
            return Err(QuantityError::OutsideInterval {
                quantity: "Cents",
                value: cents,
                minimum: -Self::LIMIT,
                maximum: Self::LIMIT,
            });
        }
        Ok(Self(cents))
    }

    /// The offset in cents.
    pub const fn as_f32(self) -> f32 {
        self.0
    }

    /// The offset in semitones, the unit the semitone law composes in.
    pub const fn as_semitones(self) -> f32 {
        self.0 / 100.0
    }
}

/// Where in its cycle an oscillator starts, as a fraction of one period in `[0, 1)`.
///
/// An LFO's authored phase offset (`SOUND-INV-027`): applied where the shape is read, never
/// to the accumulator, so a reset restarts the cycle at the same place it was authored to
/// start. Finite and inside one period by construction; a full period is the same place as
/// none and is refused rather than silently wrapped, so a saved `1.0` cannot mean `0.0`
/// without the lowering saying so.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
#[must_use]
pub struct PhaseOffset(f32);

impl PhaseOffset {
    /// The cycle's start.
    pub const ZERO: Self = Self(0.0);

    /// An offset, refused if not finite or outside `[0, 1)`.
    pub fn new(fraction: f32) -> Result<Self, QuantityError> {
        if !fraction.is_finite() {
            return Err(QuantityError::NotFinite {
                quantity: "PhaseOffset",
                value: fraction,
            });
        }
        if !(0.0..1.0).contains(&fraction) {
            return Err(QuantityError::OutsideInterval {
                quantity: "PhaseOffset",
                value: fraction,
                minimum: 0.0,
                maximum: 1.0,
            });
        }
        Ok(Self(fraction))
    }

    /// The offset as a fraction of one period.
    pub const fn as_f32(self) -> f32 {
        self.0
    }
}

/// Musical cycle length in beats for tempo-synchronized nodes (for example an LFO's
/// `sync_division`, where `1.0` is one quarter-note beat).
///
/// Finite and strictly positive by construction.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
#[must_use]
pub struct BeatDivision(f32);

impl BeatDivision {
    /// One quarter-note beat per cycle.
    pub const QUARTER: Self = Self(1.0);

    /// A positive beat division, refused if non-finite or `<= 0.0`.
    pub fn new(beats: f32) -> Result<Self, QuantityError> {
        if !beats.is_finite() {
            return Err(QuantityError::NotFinite {
                quantity: "BeatDivision",
                value: beats,
            });
        }
        if beats <= 0.0 {
            return Err(QuantityError::NotPositive {
                quantity: "BeatDivision",
                value: beats,
            });
        }
        Ok(Self(beats))
    }

    /// The division in beats as `f32`.
    #[must_use]
    pub const fn as_f32(self) -> f32 {
        self.0
    }

    /// The division in beats widened losslessly to `f64`.
    #[must_use]
    pub fn as_f64(self) -> f64 {
        f64::from(self.0)
    }
}

impl TryFrom<f32> for BeatDivision {
    type Error = QuantityError;

    fn try_from(value: f32) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

/// What a stream's channels are — a **kind**, not a quantity.
///
/// ADR-0041 admits Mono and Stereo. Device adapters validate the actual channel
/// count before choosing one prepared layout; querying a wider device does not
/// authorize rendering it. A wider-layout consumer needs an explicit layout and
/// conversion law before extending this enum.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChannelLayout {
    /// One channel.
    Mono,
    /// Two channels, left then right, interleaved.
    Stereo,
}

impl ChannelLayout {
    /// How many channels the layout has.
    #[must_use]
    pub const fn channels(self) -> usize {
        match self {
            Self::Mono => 1,
            Self::Stereo => 2,
        }
    }
}

/// One channel's position within a layout.
///
/// Validated against the layout it indexes, so a channel a stream does not have is
/// unrepresentable rather than silently dropped by a bounds-checked write. ADR-0002
/// clause 4 makes ordering part of the layout — channel 0 of a stereo signal is the
/// left channel — which is why this is an index into an ordered set and not a count.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[must_use]
pub struct ChannelIndex(u16);

impl ChannelIndex {
    /// The first channel, which every layout has.
    pub const FIRST: Self = Self(0);

    /// A channel of `layout`.
    pub fn in_layout(index: usize, layout: ChannelLayout) -> Result<Self, QuantityError> {
        let raw = u16::try_from(index)
            .ok()
            .filter(|_| index < layout.channels());
        raw.map(Self).ok_or(QuantityError::OutOfRange {
            quantity: "ChannelIndex",
            value: index as u64,
            maximum: layout.channels() as u64,
        })
    }

    /// The index.
    pub const fn get(self) -> usize {
        self.0 as usize
    }
}

impl std::fmt::Display for ChannelIndex {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "channel {}", self.0)
    }
}

impl std::fmt::Display for ChannelLayout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Mono => f.write_str("mono"),
            Self::Stereo => f.write_str("stereo"),
        }
    }
}

#[cfg(test)]
mod tests;
