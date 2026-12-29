//! The compiler IR: what a plan says about itself before it is admitted.
//!
//! The master plan's layer boundaries fix what belongs here: resolved stable node
//! and parameter IDs, explicit signal domain and scope, explicit source and
//! destination bindings — and **no GUI layout or transport protocol objects**. The
//! IR is also where a plan *declares* what it will need, because admission has to
//! be able to refuse a plan before anything is prepared.
//!
//! Phase 1's node vocabulary is deliberately tiny: the sources its exit gate names
//! plus an output. Graph validation, topological scheduling, the buffer arena, and
//! prepared/mutable state separation are Phase 2's, and nothing here should
//! anticipate them.

mod resources;
mod storage;
pub(crate) mod unison;
pub(crate) mod voice_groups;
pub use resources::IrResourceStorageQuote;
pub(crate) use resources::NoteIsland;
pub use unison::UnisonSettings;
pub use voice_groups::{VoiceGroup, VoiceGroupError, VoiceGroupGrant, VoiceGroupStorageQuote};
#[cfg(test)]
mod resource_tests;
pub use storage::{
    IrBuildStorageQuote, IrStorageEntries, IrStorageError, IrStorageQuote, IrStorageShape,
};
#[cfg(test)]
mod storage_tests;

use crate::quantities::{
    Amplitude, CostRatio, CutoffFrequency, DelayFeedback, DelayTime, EventCount, Gain,
    HeldNoteCount, Hertz, InstructionCount, NodeCount, NormalizedValue, PhaseOffset, PreparedBytes,
    RecordCount, Resonance, SampleRate, ScriptWorkPerQuantum, Seconds, SlotCount, VoiceCount,
    WritesPerNote,
};
use crate::sample::{PlayDirection, PlayMode, PreparedSample, SampleMap, SampleMapRef};
use crate::time::{FrameCount, PlanPosition};
use crate::tuning::PreparedTuning;
use thiserror::Error;

/// Define a stable typed identifier.
///
/// These are **identities, not positions**. A node's identifier does not change
/// when the node list is reordered, which is what keeps a persisted or reported
/// reference meaning the same thing.
macro_rules! typed_id {
    ($name:ident, $inner:ty, $label:literal, $doc:expr) => {
        #[doc = $doc]
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        #[must_use]
        pub struct $name($inner);

        impl $name {
            /// The first identifier of this kind.
            pub const FIRST: Self = Self(0);

            /// Name an identifier.
            pub const fn new(raw: $inner) -> Self {
                Self(raw)
            }

            /// The raw identifier.
            pub const fn as_raw(self) -> $inner {
                self.0
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                write!(f, "{} {}", $label, self.0)
            }
        }
    };
}

typed_id!(NodeId, u32, "node", "A node's stable identity.");
typed_id!(PortId, u16, "port", "A port's identity within its node.");
typed_id!(EdgeId, u32, "edge", "An edge's stable identity.");
typed_id!(
    ParameterId,
    u16,
    "parameter",
    "A parameter's identity within its node."
);
typed_id!(BufferId, u32, "buffer", "A buffer's identity in the plan.");
typed_id!(
    ModulationId,
    u32,
    "modulation",
    "A modulation edge's stable identity (`SOUND-INV-027`)."
);
typed_id!(
    ChannelTag,
    u16,
    "channel",
    "The builder's grouping key for one mix channel's nodes (`SOUND-INV-034`): its strip, \
     its clipper and its sends carry one tag, which is how a send declares the channel it \
     taps. A key, never an identity: the compiler mints the channel's `ChannelId` from the \
     strip's node identity."
);
typed_id!(
    BusTag,
    u16,
    "bus",
    "The builder's grouping key for one bus's nodes (`SOUND-INV-034`): its entry sum, its \
     inserts, its strip, its clipper and its sends carry one tag. A key, never an identity: \
     the compiler mints the bus's `BusId` from the strip's node identity."
);
typed_id!(ProgramId, u32, "program", "A script program's identity.");

/// What kind of signal crosses an edge.
///
/// The master plan's initial domains. Conversions between them are compiler
/// operations with documented latency and cost, and an invalid implicit conversion
/// is a compile error — Phase 2 inserts them; Phase 1 only carries the domain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SignalDomain {
    /// Sample streams with a declared channel layout and rate.
    Audio,
    /// Constant, ramp, or bounded control-rate stream.
    Control,
    /// Sample-timed transitions with conventional low/high semantics.
    Gate,
    /// Timed note, controller, or transport events.
    Event,
}

impl std::fmt::Display for SignalDomain {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Audio => f.write_str("audio"),
            Self::Control => f.write_str("control"),
            Self::Gate => f.write_str("gate"),
            Self::Event => f.write_str("event"),
        }
    }
}

/// Where in the scope hierarchy a node runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ExecutionScope {
    /// Once per plan.
    Global,
    /// Once, as part of the bus the tag names (`SOUND-INV-034`): the bus's entry sum, its
    /// inserts, its strip, its clipper and its sends all carry one tag, and the compiler
    /// reads the bus's shape from the tag rather than from a walk.
    Bus(BusTag),
    /// Once, as part of the channel the tag names: the channel's strip, its clipper and its
    /// sends all carry one tag, which is how a send declares whose send it is.
    Channel(ChannelTag),
    /// Once per instrument instance.
    InstrumentInstance,
    /// Once per voice.
    Voice,
    /// Once per physical voice, with an instrument's distinct tuning and note islands.
    /// This key does not grant producer capacity or define a voice allocation policy.
    InstrumentVoice(crate::logical::LogicalInstrumentIdentity),
}

impl ExecutionScope {
    /// Whether nodes in this scope are instantiated for each physical voice.
    /// This is a storage/execution category, not scope-key equality, a tuning
    /// fallback or authority to start a note.
    pub const fn is_voice(self) -> bool {
        matches!(self, Self::Voice | Self::InstrumentVoice(_))
    }
}

/// An object a diagnostic can point at.
///
/// `HOST-INV-007` requires a refusal to name "the authored object responsible",
/// and this is what that means in a phase whose IR is built directly: a stable
/// identity, never an index into a list and never a user-facing name, which the
/// hot path must not carry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IrObject {
    /// The plan as a whole, where no single object dominates the request.
    Plan,
    /// One canonical instrument, independent of its execution address.
    Instrument(crate::logical::LogicalInstrumentIdentity),
    /// One node.
    Node(NodeId),
    /// One output port of one node.
    Port(NodeId, PortId),
    /// One edge.
    Edge(EdgeId),
    /// One script program.
    Program(ProgramId),
    /// One modulation edge.
    Modulation(ModulationId),
}

impl std::fmt::Display for IrObject {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Plan => f.write_str("the plan"),
            Self::Instrument(id) => write!(f, "instrument {id:?}"),
            Self::Node(id) => write!(f, "{id}"),
            Self::Port(node, port) => write!(f, "{node} {port}"),
            Self::Edge(id) => write!(f, "{id}"),
            Self::Program(id) => write!(f, "{id}"),
            Self::Modulation(id) => write!(f, "{id}"),
        }
    }
}

/// What a Phase 1 node does.
///
/// The four sources are the ones this phase's gate and risk controls need: an
/// empty plan and a constant or sine source have to render deterministically, and
/// the impulse is what makes ADR-0001's offline alignment control testable — a
/// render path that forgets the trim emits audio shifted by `Q` frames, which is
/// still valid audio and which no listening test would catch.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum IrNodeKind {
    /// An off-thread compiled control program with its own declared interface.
    Script { program: crate::script::ScriptRef },
    /// A per-sample program with an explicitly shaped audio output.
    AudioScript { program: crate::script::ScriptRef },
    /// Captures previous-quantum sources for the authored Note event producer.
    NoteScript { program: crate::script::ScriptRef },
    /// A controller held at quantum rate, available as a modulation source.
    Controller {
        /// Which controller the source represents.
        kind: crate::controller::ControllerKind,
    },
    /// An occurrence's source, sampled at the first boundary at or after its event.
    NoteSource {
        /// Which note attribute the source represents.
        kind: crate::controller::NoteSource,
    },
    /// Zeros.
    Silence,
    /// A constant level on every sample.
    Constant {
        /// The level.
        level: Amplitude,
    },
    /// A constant control-domain value (such as a Mod Grid macro) on every sample.
    ControlConstant {
        /// Normalized control level in `[0, 1]`.
        value: NormalizedValue,
    },
    /// A transport-derived control signal (`BeatPhase`, `BarPhase`, `Tempo`, or `PositionBeats`).
    TransportClock {
        /// Which transport signal to emit.
        source: TransportClockSource,
        /// Fallback tempo when no dynamic `TempoMap` is attached.
        tempo: crate::tempo::Bpm,
        /// Quarter-note beats per bar for `BarPhase` (for example `4.0` in 4/4, `3.0` in 3/4).
        bar_beats: BarBeats,
    },
    /// A sine, from a phase accumulator.
    ///
    /// Both controls are validated types rather than raw floats. A `NaN` reaching the
    /// phase accumulator is unrecoverable — every later sample is `NaN` and no later event
    /// fixes it — so it is refused where the value is built, which is the only place a
    /// diagnostic can be produced at all.
    Sine {
        /// Starting frequency.
        frequency: Hertz,
        /// Peak amplitude.
        amplitude: Amplitude,
    },
    /// A band-limited sawtooth, from the same phase accumulator a sine uses.
    ///
    /// Its own kind rather than a `waveform` field on [`Self::Sine`], because `SOUND-INV-013`
    /// forbids a kernel taking a parameter that selects between laws — and a shape selector is
    /// exactly that. Two kinds, two kernels, two sets of checks.
    ///
    /// **Band-limited by PolyBLEP**, a residual subtracted around the discontinuity rather
    /// than a filter over the result. A naive ramp folds every harmonic above Nyquist back
    /// into the audible band, and at the pitches a project authors that is not a subtle
    /// defect: it is a spray of inharmonic partials that move the wrong way as the pitch
    /// rises.
    Saw {
        /// Starting frequency.
        frequency: Hertz,
        /// Peak amplitude. The ramp runs between its negation and it.
        amplitude: Amplitude,
    },
    /// One sample of `1.0` at a declared plan position, zero elsewhere.
    Impulse {
        /// Where in the plan the click is.
        position: PlanPosition,
    },
    /// A constant gain applied to one mono input.
    ///
    /// The first kind with an **input** port, which is what makes Phase 2's
    /// validation rules testable at all: without one, no plan can have a fan-in, a
    /// cycle, a layout mismatch, or a path from a source to an output through
    /// anything. It stays inside the existing operation enum on purpose —
    /// ADR-0004 owns the node-representation question and is `Proposed`, so this
    /// phase's validation work may not pre-empt it.
    Gain {
        /// The factor applied to every sample.
        factor: Gain,
    },
    /// A four-segment envelope, gated by a note edge.
    ///
    /// It produces a **control** signal rather than audio, and it produces one value per
    /// *sample* rather than one per quantum. An envelope that only moved at quantum
    /// boundaries would step in 1.3 ms stairs at 48 kHz — audible on every note, and a
    /// difference from V1 that no record asks for.
    ///
    /// Its gate is the phase's one **sample-positioned** control: ADR-0001 clause 14, as
    /// ADR-0043 restated it, puts a note-on, note-off, gate or retrigger at the offset its
    /// render position names within the quantum that renders it — the declared sample
    /// unless the late clamp moved it — and since P02-T007 that is where it lands. The split is a property of the effect
    /// rather than of the message, so the gate behaves the same whether it is played as a
    /// note or addressed as a parameter; clause 13's causality still governs every
    /// *control-rate* change, which takes effect at the next boundary.
    Envelope {
        /// How long silence takes to reach full level.
        attack: Seconds,
        /// How long full level takes to reach the sustain level.
        decay: Seconds,
        /// The level a held gate settles at.
        sustain: NormalizedValue,
        /// How long the level takes to reach silence once the gate falls.
        release: Seconds,
        /// How much the note's velocity scales the emitted level — V1's `vel_sens`: the scale
        /// is `1 − s × (1 − v)`, so one is the full velocity and zero ignores it (ADR-0059).
        velocity_sensitivity: NormalizedValue,
        /// Segment curvature and duration multiplier (ADR-0105; `LINEAR` matches ADR-0042).
        shaping: crate::voice::EnvelopeShaping,
    },
    /// Secondary four-segment envelope driven by a voice scope's trigger and velocity note
    /// magnitudes without claiming a separate playable `NoteTarget` (`ADR-0104` Stage 8).
    AuxEnvelope {
        /// How long silence takes to reach full level.
        attack: Seconds,
        /// How long full level takes to reach the sustain level.
        decay: Seconds,
        /// The level a held gate settles at.
        sustain: NormalizedValue,
        /// How long the level takes to reach silence once the gate falls.
        release: Seconds,
        /// How much the note's velocity scales the emitted level (ADR-0059).
        velocity_sensitivity: NormalizedValue,
        /// Segment curvature and duration multiplier (ADR-0105; `LINEAR` matches ADR-0042).
        shaping: crate::voice::EnvelopeShaping,
    },
    /// A two-pole low-pass over one mono input.
    ///
    /// The first kind whose prepared data is *derived* rather than copied: its
    /// coefficients are a function of the corner frequency, the quality factor **and
    /// the stream's sample rate**, which is why admission is where they are computed and
    /// why a corner frequency above the stream's Nyquist frequency is refused there
    /// rather than clamped here.
    ///
    /// It has no controls, and that is a consequence of the split rather than an
    /// omission: a kernel is handed `&PreparedNode`, so a parameter that moves the
    /// coefficients would have to move data the kernel cannot write. Where recomputation
    /// belongs — the state, a ramp, a control-rate law — is Phase 5's, and inventing it
    /// here would be deciding it in an implementation task.
    Filter {
        /// The corner frequency.
        cutoff: CutoffFrequency,
        /// The quality factor.
        resonance: Resonance,
    },
    /// One audio input scaled, sample by sample, by one control input.
    ///
    /// Distinct from [`Self::Gain`], which multiplies by a constant the plan carries.
    /// This one has no value of its own: what it does is decided by whatever is patched
    /// into its control port, which is how an envelope becomes an amplitude.
    ///
    /// Either input unpatched makes it silent. That is the same rule as everywhere else
    /// in this crate — an unpatched input is silence — and the alternative would be to
    /// invent a level nobody asked for.
    Amplifier,
    /// Native voice amplifier with quantum-smoothed level (`P05-R001`), pan, and
    /// unipolar or bipolar CV (`cv_bipolar`). Unpatched CV is unity.
    VoiceAmplifier {
        /// Authored linear gain (`>= 0.0`), declared with `Smoothing::Quantum`.
        level: Amplitude,
        /// Constant-power pan, averaged back to the mono output V1 exposes.
        pan: crate::controller::BipolarValue,
        /// When `true`, negative CV passes through (ring modulation); when `false`,
        /// CV is clamped to `>= 0.0`.
        cv_bipolar: bool,
    },
    /// Terminating stereo output stage, before velocity and voice summation.
    VoiceOutput {
        /// Saved master level in zero through one.
        master: NormalizedValue,
        /// Constant-power pan.
        pan: crate::controller::BipolarValue,
        /// A muted voice emits silence.
        muted: bool,
        /// Explicit output limiting policy.
        limiting: crate::output::OutputLimiting,
        /// Enable per-voice 24-bit first-order error-feedback noise-shaped quantization
        /// after limiting (`H(z) = 1 - z^-1`, deterministic without additive RNG noise).
        dither: bool,
    },
    /// Stereo pass-through with one declared audio observation tap.
    StereoMonitor,
    /// Explicit stereo-to-mono half-sum; no narrowing is inserted implicitly.
    StereoToMono,
    /// ADR-0059's velocity law on a stereo voice output, with frame-positioned controls.
    StereoVelocityScaler {
        /// Independent voice-output sensitivity.
        sensitivity: NormalizedValue,
    },
    /// Passes a voice whose note belongs to `lane` and silences every other one.
    LaneGate { lane: crate::articulation::NoteLane },
    /// V1's voice-output velocity stage (ADR-0059): a pass-through scaled by
    /// `(1 − s) + s × v` from its own velocity destination and this sensitivity, which the
    /// lowerer places between a voice's terminating node and the output.
    VelocityScaler {
        /// V1's `velocity_amp_sensitivity`: one is the full velocity, zero ignores it.
        sensitivity: NormalizedValue,
    },
    /// A mix channel (`P08-S001`, `SOUND-INV-031`): one stereo signal scaled by a fader,
    /// placed by a constant-power pan and silenced by a mute, each a declared control.
    ///
    /// The fader is a linear amplitude under the decibel law, V1's `0..2` mixer range read
    /// from V1's own bound by the lowerer; the pan is V1's constant-power law, `cos` and
    /// `sin` of `(pan + 1) × π/4` per side; the mute is a thresholded boolean and
    /// sample-positioned, so it silences the channel from the sample it lands on. The
    /// compiler mints a [`crate::plan::ChannelId`] per node of this kind and admits the
    /// count against `max_mix_channels`.
    ///
    /// A mono source reaching its stereo input is widened by the compiler's scheduled
    /// conversion (`SOUND-INV-014`), which is what makes a centre pan on a mono voice sum
    /// V1's `cos(π/4)` per side rather than unity.
    Channel {
        /// The authored fader, a linear amplitude.
        fader: Amplitude,
        /// The authored pan, `−1` hard left through `0` centre to `1` hard right.
        pan: crate::controller::BipolarValue,
        /// Whether the channel starts muted.
        muted: bool,
    },
    /// An explicit stereo sum (`P08-S001`, `SOUND-INV-031`): its one input port declares
    /// fan-in, so every cable into it is a scheduled sum — linear, in float, unclamped —
    /// rather than the illegal fan-in `SOUND-INV-007` refuses on every other port.
    ///
    /// The kind has no control of its own: a level on a sum is a channel's fader. The node's
    /// step passes the summed region through unchanged, so the arena may hand it that region
    /// and the pass costs nothing.
    Mix,
    /// An explicit mono audio fan-in sum for patch inputs fed by multiple cables.
    MonoSum,
    /// An explicit mono control fan-in sum for patch CV inputs fed by multiple cables.
    ControlSum,
    /// A balance stage (`P08-S002`, `SOUND-INV-032`): V1's per-voice **track** control as
    /// one stage after the voice sum — one stereo signal scaled by a level and placed by a
    /// balance pan whose centre is **unity**, `sqrt(1 − pan)` on the left and `sqrt(1 + pan)`
    /// on the right, and silenced by a mute. The three controls have the mix channel's
    /// shape; the pan law is the difference, and it is why this is its own kind rather than a
    /// parameter of the channel (`SOUND-INV-013`).
    Balance {
        /// The authored level, a linear amplitude — V1's track volume, `0..1`.
        level: Amplitude,
        /// The authored balance, `−1` hard left through `0` centre to `1` hard right.
        pan: crate::controller::BipolarValue,
        /// Whether the stage starts muted.
        muted: bool,
    },
    /// A trim (`P08-S002`, `SOUND-INV-032`): one stereo signal scaled by one declared level,
    /// a linear amplitude under the decibel law, quantum-rate and unsmoothed — V1's master
    /// volume, which V1 applies as one gain per callback.
    Trim {
        /// The authored level.
        level: Amplitude,
    },
    /// A master gain stage with linear-additive modulation clamped to `[0, 2]`, matching the
    /// static Mod Grid master-volume law at runtime.
    MasterGain {
        /// The authored base level.
        level: Amplitude,
    },
    /// A send (`P08-S004`, `SOUND-INV-034`): one tapped stereo signal scaled by one declared
    /// level — a linear amplitude under the decibel law, quantum-rate and unsmoothed, V1's
    /// send level read once per block — and silenced by a mute, sample-positioned, which is
    /// V1 tapping nothing from a channel that is not audible.
    ///
    /// V1's **pre-fader** channel tap (`src × level`) and its **bus** tap (the return's
    /// clipped output times the level). Whose send it is, is its scope: a `Channel(tag)` send
    /// reads the signal its channel's strip reads, a `Bus(tag)` send reads its bus's strip or
    /// the clipper that strip feeds, and its one cable out enters a bus's entry sum — the
    /// compiler holds it to that shape and admits the count against `max_sends_per_channel`.
    Send {
        /// The authored level.
        level: Amplitude,
        /// Whether the send starts muted.
        muted: bool,
    },
    /// V1's **post-fader** channel tap (`P08-S004`, `SOUND-INV-034`): the channel's own gain —
    /// V1's constant-power pan coefficient times the fader — times the send level, formed in
    /// V1's order and applied to the signal the channel reads. Not a channel followed by a
    /// send: V1 forms `src × (gain × level)`, and `(src × gain) × level` differs in the last
    /// bit, which an independent consultation showed on a sample.
    ///
    /// Its fader, pan and mute are the channel's, carried again on this node so a writer
    /// that moves the channel's moves these; the lowerer fans a lane out to both. A
    /// `Channel(tag)` node, reading the signal its channel's strip reads.
    PostFaderSend {
        /// The channel's fader, a linear amplitude.
        fader: Amplitude,
        /// The channel's pan.
        pan: crate::controller::BipolarValue,
        /// Whether the channel starts muted.
        muted: bool,
        /// The authored send level.
        level: Amplitude,
    },
    /// V1's channel-stage soft clipper as an explicit node (`P08-S002`, `SOUND-INV-032`):
    /// every sample within `±0.8` passes unchanged and every sample beyond it approaches
    /// full scale exponentially, per side, with no control. The lowerer places one after each
    /// channel under its parity policy, because V1 clips each channel's post-fader signal
    /// before summing it; an offline caller that declines the policy gets the unclipped sum.
    SoftClip,
    /// V1's output clamp as an explicit sink policy node (`P08-S002`, `SOUND-INV-032`):
    /// every sample held to `[−1, 1]`, per side, with no control. Selected by the lowerer
    /// for parity and declinable, so float headroom is preserved offline unless asked for.
    HardClamp,
    /// V1's distortion insert in its soft-clip mode as an explicit node (`P08-S003`,
    /// `SOUND-INV-033`): each sample driven by `1 + drive² × 50`, shaped by V1's rational
    /// `tanh`, passed through a one-pole tone filter whose corner is `200 + tone² × 15000` Hz,
    /// and blended with the dry sample by the mix. Stereo in and out; the tone filter keeps
    /// one state per side. Three quantum-rate controls, none smoothed, because V1 applies a
    /// parameter change per block.
    ///
    /// V1's other modes — hard clip, tube, foldback, bitcrush, variable — are not carried:
    /// the lowerer refuses them by name, and a later corpus case that needs one adds it as
    /// its own law rather than as a mode this kernel selects between (`SOUND-INV-013`).
    Distortion {
        /// The drive, `0` clean through `1` at `51×` gain.
        drive: NormalizedValue,
        /// The tone, `0` darkest through `1` at a 15.2 kHz corner.
        tone: NormalizedValue,
        /// The dry/wet mix, `0` dry through `1` wet.
        mix: NormalizedValue,
    },
    /// Stereo Waveshaper effect.
    Waveshaper {
        /// Authored controls.
        settings: crate::inserts::WaveshaperSettings,
    },
    /// Stereo Phaser effect.
    Phaser {
        /// Authored controls.
        settings: crate::inserts::PhaserSettings,
    },
    /// Stereo Univibe effect.
    Univibe {
        /// Authored controls.
        settings: crate::inserts::UnivibeSettings,
    },
    /// Stereo Flanger effect.
    Flanger {
        /// Authored controls.
        settings: crate::inserts::FlangerSettings,
    },
    /// Stereo EnsembleChorus effect.
    EnsembleChorus {
        /// Authored controls.
        settings: crate::inserts::EnsembleChorusSettings,
    },
    /// Stereo TransientShaper insert.
    TransientShaper {
        /// Authored controls.
        settings: crate::inserts::TransientShaperSettings,
    },
    /// Stereo CrossoverSplitter insert.
    CrossoverSplitter {
        /// Authored controls.
        settings: crate::inserts::CrossoverSplitterSettings,
    },
    /// Stereo FrequencyShifter insert.
    FrequencyShifter {
        /// Authored controls.
        settings: crate::inserts::FrequencyShifterSettings,
    },
    /// Stereo ModalResonator insert.
    ModalResonator {
        /// Authored controls.
        settings: crate::inserts::ModalResonatorSettings,
    },
    /// Stereo BbdDelay insert.
    BbdDelay {
        /// Authored controls.
        settings: crate::inserts::BbdDelaySettings,
    },
    /// Stereo reverb insert.
    Reverb {
        /// Authored controls.
        settings: crate::inserts::ReverbSettings,
    },
    /// Stereo chorus insert.
    Chorus {
        /// Authored controls.
        settings: crate::inserts::ChorusSettings,
    },
    /// Stereo eq insert.
    Eq {
        /// Authored controls.
        settings: crate::inserts::EqSettings,
    },
    /// Stereo limiter insert.
    Limiter {
        /// Authored controls.
        settings: crate::inserts::LimiterSettings,
    },
    /// Stereo ReverseGateReverb insert.
    ReverseGateReverb {
        /// Authored controls.
        settings: crate::inserts::ReverseGateReverbSettings,
    },
    /// Stereo GranularFx insert.
    GranularFx {
        /// Authored controls.
        settings: crate::inserts::GranularFxSettings,
    },
    /// Stereo ShimmerReverb insert.
    ShimmerReverb {
        /// Authored controls.
        settings: crate::inserts::ShimmerReverbSettings,
    },
    /// Stereo partitioned convolution reverb.
    Convolver {
        /// Authored settings.
        settings: crate::inserts::ConvolverSettings,
    },
    /// Stereo PhaseVocoder insert.
    PhaseVocoder {
        /// Authored spectral controls.
        settings: crate::inserts::PhaseVocoderSettings,
    },
    /// Stereo SpectralBlur insert.
    SpectralBlur {
        /// Authored spectral controls.
        settings: crate::inserts::SpectralBlurSettings,
    },
    /// Stereo Vocoder insert.
    Vocoder {
        /// Authored controls.
        settings: crate::inserts::VocoderSettings,
    },
    /// Native BodyResonance voice module.
    BodyResonance {
        /// Authored controls.
        settings: crate::voice::BodyResonanceSettings,
    },
    /// Four-corner equal-power mixer with bipolar XY controls.
    VectorMixer {
        /// Horizontal position.
        x: crate::controller::BipolarValue,
        /// Vertical position.
        y: crate::controller::BipolarValue,
    },
    /// Native LadderFilter voice module.
    LadderFilter {
        /// Authored controls.
        settings: crate::voice::LadderFilterSettings,
    },
    /// Native FormantFilter voice module.
    FormantFilter {
        /// Authored controls.
        settings: crate::voice::FormantFilterSettings,
    },
    /// Native DriftGenerator voice module.
    DriftGenerator {
        /// Authored controls.
        settings: crate::voice::DriftGeneratorSettings,
    },
    /// Native SubOscillator voice module.
    SubOscillator {
        /// Authored controls.
        settings: crate::voice::SubOscillatorSettings,
    },
    /// Native AdditiveOsc voice module.
    AdditiveOsc {
        /// Authored controls.
        settings: crate::voice::AdditiveOscSettings,
    },
    /// Native AmFormant voice module.
    AmFormant {
        /// Authored controls.
        settings: crate::voice::AmFormantSettings,
    },
    /// Native RingMod voice module.
    RingMod {
        /// Authored controls.
        settings: crate::voice::RingModSettings,
    },
    /// Native Noise voice module.
    Noise {
        settings: crate::voice::NoiseSettings,
    },
    /// Native Mixer voice module (audio domain).
    Mixer {
        settings: crate::voice::MixerSettings,
    },
    /// Native Mixer voice module operating on control-domain modulation signals.
    ControlMixer {
        settings: crate::voice::MixerSettings,
    },
    /// Native Wavetable voice module.
    Wavetable {
        settings: crate::voice::WavetableSettings,
    },
    /// Native Mseg voice module.
    Mseg {
        settings: crate::voice::MsegSettings,
    },
    /// Native AudioInput voice module.
    AudioInput { settings: crate::quantities::Gain },
    /// Native MechanicalNoise voice module.
    MechanicalNoise {
        /// Authored controls.
        settings: crate::voice::MechanicalNoiseSettings,
    },
    /// Native KineticModulator voice module.
    KineticModulator {
        /// Authored voice controls.
        settings: crate::voice::KineticModulatorSettings,
    },
    /// Native Fooglers voice module.
    Fooglers {
        /// Authored voice controls.
        settings: crate::voice::FooglersSettings,
    },
    /// Native LaSynth voice module.
    LaSynth {
        /// Authored voice controls.
        settings: crate::voice::LaSynthSettings,
    },
    /// Native PadSynth voice module.
    PadSynth {
        /// Authored voice controls.
        settings: crate::voice::PadSynthSettings,
    },
    /// Native ChaoticOsc voice module.
    ChaoticOsc {
        /// Authored voice controls.
        settings: crate::voice::ChaoticOscSettings,
    },
    /// Native MathOscillator voice module.
    MathOscillator {
        /// Authored voice controls.
        settings: crate::voice::MathOscillatorSettings,
    },
    /// Native BeatDetector voice module.
    BeatDetector {
        /// Authored voice controls.
        settings: crate::voice::BeatDetectorSettings,
    },
    /// Native PitchTracker voice module.
    PitchTracker {
        /// Authored voice controls.
        settings: crate::voice::PitchTrackerSettings,
    },
    /// Native KeyboardPanner voice module.
    KeyboardPanner {
        /// Authored voice controls.
        settings: crate::voice::KeyboardPannerSettings,
    },
    /// Native FractalOsc voice module.
    FractalOsc {
        /// Authored voice controls.
        settings: crate::voice::FractalOscSettings,
    },
    /// Native Euclidean voice module.
    Euclidean {
        /// Authored voice controls.
        settings: crate::voice::EuclideanSettings,
    },
    /// Native RandomGates voice module.
    RandomGates {
        /// Authored voice controls.
        settings: crate::voice::RandomGatesSettings,
    },
    /// Native TuringMachine voice module.
    TuringMachine {
        /// Authored voice controls.
        settings: crate::voice::TuringMachineSettings,
    },
    /// Native GranularOsc voice module.
    GranularOsc {
        /// Authored voice controls.
        settings: crate::voice::GranularOscSettings,
    },
    /// Native VocalTract voice module.
    VocalTract {
        /// Authored voice controls.
        settings: crate::voice::VocalTractSettings,
    },
    /// Native SpatialPanner voice module.
    SpatialPanner {
        /// Authored voice controls.
        settings: crate::voice::SpatialPannerSettings,
    },
    /// Native Fof voice module.
    Fof {
        /// Authored voice controls.
        settings: crate::voice::FofSettings,
    },
    /// Native VoiceSynth voice module.
    VoiceSynth {
        /// Authored voice controls.
        settings: crate::voice::VoiceSynthSettings,
    },
    /// Native SidOscillator voice module.
    SidOscillator {
        /// Authored voice controls.
        settings: crate::voice::SidOscillatorSettings,
    },
    /// Native multi-waveform Oscillator voice module.
    Oscillator {
        /// Authored voice controls.
        settings: crate::voice::OscillatorSettings,
    },
    /// Native multimode and character Filter voice module.
    MultimodeFilter {
        /// Authored filter controls.
        settings: crate::voice::MultimodeFilterSettings,
    },
    /// Native EnvelopeFollower voice module.
    EnvelopeFollower {
        /// Authored controls.
        settings: crate::voice::EnvelopeFollowerSettings,
    },
    /// V1 mid/side stereo field processor with independent gains and rotation.
    MidSide {
        /// Normalized width, with one half corresponding to normal stereo.
        width: NormalizedValue,
        /// Linear mid gain.
        mid_gain: crate::quantities::Gain,
        /// Linear side gain.
        side_gain: crate::quantities::Gain,
        /// Signed fraction of a half turn.
        rotation: crate::controller::BipolarValue,
        /// Wet proportion.
        mix: NormalizedValue,
    },
    /// Stereo spectral tilt around the authored pivot frequency.
    TiltEq {
        /// Negative darkens and positive brightens the input.
        tilt: crate::controller::BipolarValue,
        /// Pivot of the one-pole split.
        center: CutoffFrequency,
        /// Dry/wet proportion.
        mix: NormalizedValue,
    },
    /// V1 HardClipDistortion with its own fixed processing law.
    HardClipDistortion {
        /// The drive, `0` clean through `1` at `51×` gain.
        drive: NormalizedValue,
        /// The tone, `0` darkest through `1` at a 15.2 kHz corner.
        tone: NormalizedValue,
        /// The dry/wet mix, `0` dry through `1` wet.
        mix: NormalizedValue,
    },
    /// V1 TubeDistortion with its own fixed processing law.
    TubeDistortion {
        /// The drive, `0` clean through `1` at `51×` gain.
        drive: NormalizedValue,
        /// The tone, `0` darkest through `1` at a 15.2 kHz corner.
        tone: NormalizedValue,
        /// The dry/wet mix, `0` dry through `1` wet.
        mix: NormalizedValue,
    },
    /// V1 FoldbackDistortion with its own fixed processing law.
    FoldbackDistortion {
        /// The drive, `0` clean through `1` at `51×` gain.
        drive: NormalizedValue,
        /// The tone, `0` darkest through `1` at a 15.2 kHz corner.
        tone: NormalizedValue,
        /// The dry/wet mix, `0` dry through `1` wet.
        mix: NormalizedValue,
    },
    /// V1 BitcrushDistortion with its own fixed processing law.
    BitcrushDistortion {
        /// The drive, `0` clean through `1` at `51×` gain.
        drive: NormalizedValue,
        /// The tone, `0` darkest through `1` at a 15.2 kHz corner.
        tone: NormalizedValue,
        /// The dry/wet mix, `0` dry through `1` wet.
        mix: NormalizedValue,
        /// Continuous, checked authored precision; changing it requires a new plan.
        bit_depth: crate::quantities::BitDepth,
    },
    /// V1 VariableDistortion with its own fixed processing law.
    VariableDistortion {
        /// The drive, `0` clean through `1` at `51×` gain.
        drive: NormalizedValue,
        /// The tone, `0` darkest through `1` at a 15.2 kHz corner.
        tone: NormalizedValue,
        /// The dry/wet mix, `0` dry through `1` wet.
        mix: NormalizedValue,
    },
    /// V1's delay insert in its mono mode as an explicit node (`P08-S003`, `SOUND-INV-033`):
    /// one line per side, `2 s` long at the stream's rate, read at each side's own time by
    /// V1's two-tap interpolation, fed back through a one-pole high cut at `200 + tone × 19800`
    /// Hz, the two sides' dry input and filtered feedback each averaged to mono and written
    /// through a `tanh` soft limit into both lines, and each side's output the dry sample
    /// blended with its own unfiltered read by the mix. The first declared kind with a
    /// **tail** and a **history**: its output outlasts its input by the frames the feedback
    /// path takes to attenuate the loudest repeat by 60 dB, and the renderer keeps two lines
    /// of frames for it between quanta.
    ///
    /// The two feedback lines can be linked, independent or crossed.
    Delay {
        /// Input and feedback routing between delay lines.
        mode: crate::inserts::DelayMode,
        /// Beat division read from the transport tempo map when synchronized.
        sync_division: Option<crate::quantities::BeatDivision>,
        /// The left side's delay time, in V1's own domain of `0.001..=2` s.
        time_left: DelayTime,
        /// The right side's delay time.
        time_right: DelayTime,
        /// The feedback, in V1's own domain of `0..=0.95`, so the repeats decay and the tail
        /// the kind declares exists.
        feedback: DelayFeedback,
        /// The dry/wet mix.
        mix: NormalizedValue,
        /// The feedback high cut, `0` at a 200 Hz corner through `1` at 20 kHz.
        tone: NormalizedValue,
    },
    /// Explicit shared stereo history boundary of one quantum (ADR-0033).
    FeedbackDelay,
    /// Stereo compressor with a separately routed detector.
    Compressor {
        /// Validated authored dynamics and detector configuration.
        settings: crate::dynamics::CompressorSettings,
    },
    /// A declared latency and nothing else (`P08-S005`, `SOUND-INV-035`): its output at frame
    /// `n` is its input at frame `n − frames`, and it declares exactly `frames` as the latency
    /// every path through it carries — the shape every lookahead kind has, reduced to the
    /// delay alone, and the kernel the compiler schedules to compensate a path. Audio in and
    /// out at the port's layout, a history of `frames` at the output's width, and a
    /// sample-positioned reset logically empties the line; zero frames is a pass-through. No cap of its
    /// own: the line is charged to `mutable_state_bytes`, which refuses what does not fit.
    Latency {
        /// The frames the output lags the input by, in plan time.
        frames: FrameCount,
    },
    /// A one-zone sampler on the prepared map/zone contract (ADR-0026).
    ///
    /// The map it consumes is one of the plan's, named by reference for the reason a node
    /// is named by id: this kind is `Copy` and a map is not. It starts on a **trigger**
    /// destination the note's expansion writes, resolves its rate from the pitch
    /// destination over the zone's root, and scales its output by the velocity destination
    /// under its own sensitivity — so it is never a note's address and one scope still
    /// holds one playable node.
    Sampler {
        pitch_tracking: crate::sample::PitchTracking,
        fine_tune: crate::quantities::Cents,
        /// Which of the plan's sample maps it plays.
        map: SampleMapRef,
        /// The level it emits at, V1's `level`; quantum-rate and authored.
        level: Amplitude,
        /// How much the velocity scales the output: `(1 − s) + s × v`, V1's own.
        velocity_sensitivity: NormalizedValue,
        /// Where in the zone's region a note starts, as a fraction of it; V1's
        /// `start_offset`.
        start_offset: NormalizedValue,
        /// How it plays once triggered.
        play_mode: PlayMode,
        /// Playback direction over the selected crop and loop.
        direction: PlayDirection,
    },
    /// An explicitly addressed sampler. Its trigger magnitudes deliver note
    /// edges; exactly one playable node is allowed in its connected island.
    NoteSampler {
        pitch_tracking: crate::sample::PitchTracking,
        fine_tune: crate::quantities::Cents,
        /// Which of the plan's sample maps it plays.
        map: SampleMapRef,
        /// The level it emits at, V1's `level`; quantum-rate and authored.
        level: Amplitude,
        /// How much the velocity scales the output: `(1 − s) + s × v`, V1's own.
        velocity_sensitivity: NormalizedValue,
        /// Where in the zone's region a note starts, as a fraction of it; V1's
        /// `start_offset`.
        start_offset: NormalizedValue,
        /// How it plays once triggered.
        play_mode: PlayMode,
        /// Playback direction over the selected crop and loop.
        direction: PlayDirection,
    },
    /// A pass-through that declares an observation tap on its output (`SOUND-INV-022`).
    ///
    /// The one authored way a plan carries a tap: a monitor placed where a project wants
    /// to observe a signal. It changes no sample — its output is its input — and its
    /// declaration is the single source of the tap's data type, rate and cost.
    Monitor,
    /// The plan's output. Takes one mono signal and writes every output channel.
    ///
    /// Writing a mono source to both channels is a **declared duplication** rather
    /// than a conversion the compiler inserted: inserting implicit conversions is
    /// Phase 2's work, and pretending to do it here would preempt it.
    Output,
    /// A low-frequency oscillator: a control-rate signal from a phase accumulator, the
    /// first native modulation source (`SOUND-INV-027`, `P07-S001`, ADR-0104 Stage 6).
    ///
    /// Its rate and depth are quantum-rate controls, so an LFO can itself be a modulation
    /// target — V1's `LfoRate` and `LfoDepth` destinations. The offset is applied where the
    /// shape is read rather than to the accumulator, so a reset restarts the authored cycle.
    Lfo {
        /// Restart the voice oscillator at each assignment sample.
        restart_on_assignment: bool,
        /// The shape it traces over one period.
        waveform: LfoWaveform,
        /// Cycles per second when free-running (`tempo_sync` is `None`). Zero holds
        /// stationary at `phase_offset`; negative runs the cycle backwards.
        rate: Hertz,
        /// The peak the shape is scaled to.
        depth: NormalizedValue,
        /// Where in the period it starts.
        phase_offset: PhaseOffset,
        /// Whether the shape spans `[-1, 1]` or `[0, 1]`.
        polarity: LfoPolarity,
        /// Optional tempo-synchronized cycle rate `(tempo / 60) / division` Hz.
        ///
        /// When `Some` and `restart_on_assignment` is `false`, phase locks to the active
        /// transport timeline while playing and falls back to accumulating at the synced
        /// rate while held. When `restart_on_assignment` is `true`, each voice assignment
        /// restarts at `phase_offset` and advances at the synced rate.
        tempo_sync: Option<LfoTempoSync>,
        /// Explicit deterministic seed for random shapes (`SampleAndHold`, `SmoothRandom`).
        ///
        /// Random shapes with `seed: None` fail closed at validation with
        /// `CompileError::SeedlessRandomWaveform` (`P06-R001`, ADR-0008).
        seed: Option<LfoSeed>,
    },
}

/// Deterministic base seed for [`IrNodeKind::Lfo`] random shapes (global or voice scope).
///
/// Voice-scoped LFOs decorrelate this seed per voice instance in `initialize_noise_instance`;
/// global-scoped LFOs use it directly.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[must_use]
pub struct LfoSeed(u32);

impl LfoSeed {
    /// Preserve an explicit 32-bit seed.
    pub const fn new(seed: u32) -> Self {
        Self(seed)
    }

    /// Derive a deterministic 32-bit seed from a stable 64-bit node identity.
    pub const fn from_identity(identity: u64) -> Self {
        let [a, b, c, d, e, f, g, h] = u64::to_le_bytes(identity);
        Self(
            u32::from_le_bytes([a, b, c, d])
                ^ u32::from_le_bytes([e, f, g, h]).wrapping_mul(0x9E37_79B1),
        )
    }

    /// Raw 32-bit base seed before per-voice decorrelation.
    #[must_use]
    pub const fn as_u32(self) -> u32 {
        self.0
    }
}

/// Tempo-synchronization parameters for [`IrNodeKind::Lfo`] (ADR-0104 Stage 6).
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct LfoTempoSync {
    tempo: crate::tempo::Bpm,
    division: crate::quantities::BeatDivision,
}

impl LfoTempoSync {
    /// Construct a validated tempo-synchronization pair.
    pub const fn new(tempo: crate::tempo::Bpm, division: crate::quantities::BeatDivision) -> Self {
        Self { tempo, division }
    }

    /// Transport tempo in beats per minute.
    pub const fn tempo(self) -> crate::tempo::Bpm {
        self.tempo
    }

    /// Beats per LFO cycle (for example `BeatDivision::QUARTER` for one beat).
    pub const fn division(self) -> crate::quantities::BeatDivision {
        self.division
    }
}

/// The shape an [`IrNodeKind::Lfo`] traces, V1's six by name.
///
/// The two random shapes (`SampleAndHold` and `SmoothRandom`) require an explicit
/// `seed: Some(...)` on [`IrNodeKind::Lfo`]; omitting the seed fails closed at validation
/// (`P06-R001`, ADR-0008).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LfoWaveform {
    /// `sin(2πp)`.
    Sine,
    /// Rising from `-1` at the period's start to `1` at its middle and back, V1's shape.
    Triangle,
    /// `2p − 1`: rising through the period and dropping at its end.
    Sawtooth,
    /// `1` through the first half, `-1` through the second.
    Square,
    /// A new deterministic random level in `[-1, 1)` at each period boundary (requires seed).
    SampleAndHold,
    /// A deterministic random target per period reached by C1 cosine interpolation (requires seed).
    SmoothRandom,
}

impl LfoWaveform {
    /// Whether the shape draws on a deterministic seeded random stream (ADR-0008).
    #[must_use]
    pub const fn needs_seed(self) -> bool {
        matches!(self, Self::SampleAndHold | Self::SmoothRandom)
    }
}

impl std::fmt::Display for LfoWaveform {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Sine => "sine",
            Self::Triangle => "triangle",
            Self::Sawtooth => "sawtooth",
            Self::Square => "square",
            Self::SampleAndHold => "sample-and-hold",
            Self::SmoothRandom => "smooth random",
        })
    }
}

/// Whether an LFO's shape spans both signs or is folded into `[0, 1]`, V1's two modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LfoPolarity {
    /// The shape as traced, in `[-1, 1]`.
    Bipolar,
    /// `(shape + 1) / 2`, in `[0, 1]`.
    Unipolar,
}

/// The unit a modulation edge's depth is stated in — one per law with a unit
/// (`SOUND-INV-023`), so that validation can hold an edge to its target's law by name
/// rather than by trusting a bare number (ADR-0007 clause 5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ModulationUnit {
    /// Normalized units, for a normalized-additive target.
    Normalized,
    /// Bipolar units, for a bipolar-additive target.
    Bipolar,
    /// Semitones, for a semitone-additive target: a pitch or a cutoff.
    Semitones,
    /// Decibels, for a decibel-additive target: a linear amplitude.
    Decibels,
    /// The target's own physical unit, for a physical-linear-additive target.
    Physical,
    /// A linear factor, for a multiplicative-gain target.
    Factor,
    /// Threshold units, for a thresholded-boolean target such as a gate.
    Boolean,
}

impl std::fmt::Display for ModulationUnit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Normalized => "normalized",
            Self::Bipolar => "bipolar",
            Self::Semitones => "semitones",
            Self::Decibels => "decibels",
            Self::Physical => "physical",
            Self::Factor => "factor",
            Self::Boolean => "boolean",
        })
    }
}

/// How much a modulation edge moves its target per unit of its source, in the target law's
/// units (ADR-0007 clause 3: the depth is the edge's, never a scale hidden in the target).
///
/// The unit and the amount are one value so a depth cannot be read in a unit it was not
/// stated in, and the amount is finite by construction.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct ModulationDepth {
    unit: ModulationUnit,
    amount: f32,
}

impl ModulationDepth {
    /// A depth. The amount must be finite.
    pub fn new(
        unit: ModulationUnit,
        amount: f32,
    ) -> Result<Self, crate::quantities::QuantityError> {
        if amount.is_finite() {
            Ok(Self { unit, amount })
        } else {
            Err(crate::quantities::QuantityError::NotFinite {
                quantity: "ModulationDepth",
                value: amount,
            })
        }
    }

    /// The unit the amount is in.
    pub const fn unit(self) -> ModulationUnit {
        self.unit
    }

    /// The amount, per unit of the source.
    pub const fn amount(self) -> f32 {
        self.amount
    }
}

/// When a signal modulation edge's source is sampled relative to its target (`SOUND-INV-027`,
/// ADR-0104 Stage 8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ModulationTiming {
    /// The source runs in the modulation pre-pass before timed controls are placed (`0Q`).
    #[default]
    CurrentQuantum,
    /// The source runs in the main walk; its last frame (`frame 63`) is captured at the end of
    /// each quantum and composed in the next quantum's pre-pass (`1Q` = 64 frames).
    PreviousQuantum,
}

/// What a modulation edge reads each quantum (`SOUND-INV-027`, ADR-0104 Stage 8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IrModulationSource {
    /// A control-domain output port on `node`, read under `timing`.
    Signal {
        node: NodeId,
        port: PortId,
        timing: ModulationTiming,
    },
    /// A declared parameter's scalar layer on `node`, read in the pre-pass.
    Parameter {
        node: NodeId,
        parameter: ParameterId,
        read: crate::script::ParameterRead,
    },
}

impl IrModulationSource {
    /// The source node identity.
    pub const fn node(self) -> NodeId {
        match self {
            Self::Signal { node, .. } | Self::Parameter { node, .. } => node,
        }
    }
}

/// One modulation edge: a control-domain output or parameter layer feeding a declared
/// parameter's modulation layer, at a depth (`SOUND-INV-027`).
///
/// Distinct from an [`IrEdge`]: that one connects two ports and carries a signal a kernel
/// reads; this one names a parameter, and what it carries is composed into the parameter's
/// slot under its law before the kernel runs. The source's scope may enclose the target's or
/// equal it; a source inside the target's scope is refused, since nothing reduces it.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct IrModulation {
    id: ModulationId,
    source: IrModulationSource,
    target: (NodeId, ParameterId),
    depth: ModulationDepth,
}

impl IrModulation {
    /// This edge's stable identity.
    pub const fn id(&self) -> ModulationId {
        self.id
    }

    /// The source node and output port for signal modulations, or `None` for parameter-layer
    /// modulations.
    #[must_use]
    pub const fn source_signal(&self) -> Option<(NodeId, PortId)> {
        match self.source {
            IrModulationSource::Signal { node, port, .. } => Some((node, port)),
            IrModulationSource::Parameter { .. } => None,
        }
    }

    /// The source node identity for either signal or parameter-layer modulations.
    pub const fn source_node(&self) -> NodeId {
        self.source.node()
    }

    /// The full typed modulation source (signal with timing, or parameter layer read).
    #[must_use]
    pub const fn source_kind(&self) -> IrModulationSource {
        self.source
    }

    /// Whether this edge pulls its source into the pre-pass (`CurrentQuantum` signal only).
    #[must_use]
    pub const fn runs_in_prepass(&self) -> bool {
        matches!(
            self.source,
            IrModulationSource::Signal {
                timing: ModulationTiming::CurrentQuantum,
                ..
            }
        )
    }

    /// The node and parameter modulated.
    pub const fn target(&self) -> (NodeId, ParameterId) {
        self.target
    }

    /// How far the target moves per unit of the source, in the law's units.
    pub const fn depth(&self) -> ModulationDepth {
        self.depth
    }
}

impl IrNodeKind {
    /// Whether this kind produces a signal.
    #[must_use]
    pub const fn is_source(self) -> bool {
        !matches!(self, Self::Output)
    }
}

/// Parameter identities a node kind exposes.
///
/// **When** moving one takes effect is the node kind's declaration rather than
/// this module's: ADR-0001 clause 13 makes control evaluation causal, so a
/// control-rate change inside a quantum takes effect at the next boundary, while
/// clause 14, as ADR-0043 restated it, puts a sample-positioned one — a gate — at
/// the offset its render position names.
/// [`crate::plan::ControlRate`] is where that is compiled, and the renderer reads
/// it there rather than inferring it from the payload a caller chose.
pub mod parameters {
    /// A controller or note source's value.
    pub const SOURCE_VALUE: ParameterId = ParameterId::new(0);
    use super::ParameterId;

    /// A sine's frequency in hertz.
    ///
    /// **Sample-positioned**, because `SOUND-INV-021` makes it a pitch destination: a note's
    /// key has to be in force at the sample that note's gate rises. A destination has one
    /// timing whichever payload addressed it, so automating a frequency and playing a note
    /// reach it under the same law.
    pub const SINE_FREQUENCY: ParameterId = ParameterId::new(0);
    /// A sine's peak amplitude. Control-rate.
    pub const SINE_AMPLITUDE: ParameterId = ParameterId::new(1);
    /// A sawtooth's frequency in hertz. Sample-positioned, as the sine's is and for the
    /// same reason.
    ///
    /// A `ParameterId` is scoped to its node, so sharing a number with the sine's is not a
    /// collision — it is the same statement about a different kind.
    pub const SAW_FREQUENCY: ParameterId = ParameterId::new(0);
    /// A sawtooth's peak amplitude. Control-rate.
    pub const SAW_AMPLITUDE: ParameterId = ParameterId::new(1);
    /// An envelope's gate: above zero is held, zero or below is released.
    ///
    /// **Sample-positioned.** It is the same control a note edge moves, so
    /// automating a gate and playing a note reach it under one timing law.
    pub const ENVELOPE_GATE: ParameterId = ParameterId::new(2);
    /// An envelope's velocity: the scale its emitted level is multiplied by.
    ///
    /// **Sample-positioned**, and `SOUND-INV-021`'s velocity destination. Addressable as a
    /// parameter for the reason the gate is: one destination, one timing, whichever payload
    /// moved it.
    pub const ENVELOPE_VELOCITY: ParameterId = ParameterId::new(3);
    /// The envelope's velocity sensitivity (ADR-0059).
    pub const ENVELOPE_VELOCITY_SENSITIVITY: ParameterId = ParameterId::new(4);
    /// The envelope's attack in seconds; quantum-rate (`P07-S002`).
    pub const ENVELOPE_ATTACK: ParameterId = ParameterId::new(5);
    /// The envelope's decay in seconds.
    pub const ENVELOPE_DECAY: ParameterId = ParameterId::new(6);
    /// The envelope's sustain level.
    pub const ENVELOPE_SUSTAIN: ParameterId = ParameterId::new(7);
    /// The envelope's release in seconds.
    pub const ENVELOPE_RELEASE: ParameterId = ParameterId::new(8);
    /// The low-pass filter's corner frequency in hertz; quantum-rate (`P07-S002`).
    pub const FILTER_CUTOFF: ParameterId = ParameterId::new(0);
    /// The low-pass filter's quality factor.
    pub const FILTER_RESONANCE: ParameterId = ParameterId::new(1);
    /// The velocity scaler's velocity destination (ADR-0059).
    pub const VELOCITY_SCALER_VELOCITY: ParameterId = ParameterId::new(0);
    /// The velocity scaler's sensitivity (ADR-0059).
    pub const VELOCITY_SCALER_SENSITIVITY: ParameterId = ParameterId::new(1);
    /// The lane of the note that a lane gate's voice plays.
    pub const LANE_GATE_LANE: ParameterId = ParameterId::new(0);
    /// The sampler's trigger destination (ADR-0026).
    pub const SAMPLER_TRIGGER: ParameterId = ParameterId::new(0);
    /// The sampler's pitch destination (ADR-0026).
    pub const SAMPLER_PITCH: ParameterId = ParameterId::new(1);
    /// MIDI key number normalized by 127 for keyboard panning.
    pub const KEYBOARD_KEY: ParameterId = ParameterId::new(3);
    /// The sampler's velocity destination (ADR-0026).
    pub const SAMPLER_VELOCITY: ParameterId = ParameterId::new(2);
    /// The sampler's level, V1's `level` (ADR-0026).
    pub const SAMPLER_LEVEL: ParameterId = ParameterId::new(3);
    /// The sampler's velocity sensitivity (ADR-0026).
    pub const SAMPLER_VELOCITY_SENSITIVITY: ParameterId = ParameterId::new(4);
    /// An LFO's rate in hertz. Quantum-rate, and a modulation target itself.
    pub const LFO_RATE: ParameterId = ParameterId::new(0);
    /// An LFO's depth, the peak its shape is scaled to. Quantum-rate.
    pub const LFO_DEPTH: ParameterId = ParameterId::new(1);
    /// A mix channel's fader, a linear amplitude under the decibel law (`SOUND-INV-031`).
    /// Quantum-rate.
    pub const CHANNEL_FADER: ParameterId = ParameterId::new(0);
    /// A mix channel's pan, bipolar. Quantum-rate.
    pub const CHANNEL_PAN: ParameterId = ParameterId::new(1);
    /// A mix channel's mute, a thresholded boolean. Sample-positioned.
    pub const CHANNEL_MUTE: ParameterId = ParameterId::new(2);
    /// A balance stage's level, a linear amplitude under the decibel law (`SOUND-INV-032`).
    /// Quantum-rate.
    pub const BALANCE_LEVEL: ParameterId = ParameterId::new(0);
    /// A balance stage's pan, bipolar. Quantum-rate.
    pub const BALANCE_PAN: ParameterId = ParameterId::new(1);
    /// A balance stage's mute, a thresholded boolean. Sample-positioned.
    pub const BALANCE_MUTE: ParameterId = ParameterId::new(2);
    /// A trim's level, a linear amplitude under the decibel law (`SOUND-INV-032`).
    /// Quantum-rate.
    pub const TRIM_LEVEL: ParameterId = ParameterId::new(0);
    /// A voice amplifier's level, a linear amplitude under the decibel law with
    /// `Smoothing::Quantum` (`P05-R001`). Quantum-rate.
    pub const VOICE_AMPLIFIER_LEVEL: ParameterId = ParameterId::new(0);
    /// A voice amplifier's stereo pan, bipolar in `[-1, 1]`. Quantum-rate.
    pub const VOICE_AMPLIFIER_PAN: ParameterId = ParameterId::new(1);
    /// An oscillator's signed linear output gain under `PhysicalLinearAdditive`. Quantum-rate.
    pub const OSCILLATOR_LEVEL: ParameterId = ParameterId::new(2);
    /// The cents between an oscillator's lowest and highest unison voice. Quantum-rate.
    pub const OSCILLATOR_UNISON_DETUNE: ParameterId = ParameterId::new(3);
    /// A SID oscillator's pulse width as a part of its 12-bit register. Quantum-rate.
    pub const SID_OSCILLATOR_PULSE_WIDTH: ParameterId = ParameterId::new(2);
    /// A reverb's wet part of the output. Quantum-rate.
    pub const REVERB_MIX: ParameterId = ParameterId::new(0);
    /// A send's level, a linear amplitude under the decibel law (`SOUND-INV-034`).
    /// Quantum-rate.
    pub const SEND_LEVEL: ParameterId = ParameterId::new(0);
    /// A send's mute, a thresholded boolean. Sample-positioned.
    pub const SEND_MUTE: ParameterId = ParameterId::new(1);
    /// A post-fader send's fader, the channel's (`SOUND-INV-034`). Quantum-rate.
    pub const POST_FADER_SEND_FADER: ParameterId = ParameterId::new(0);
    /// A post-fader send's pan, the channel's. Quantum-rate.
    pub const POST_FADER_SEND_PAN: ParameterId = ParameterId::new(1);
    /// A post-fader send's mute, the channel's. Sample-positioned.
    pub const POST_FADER_SEND_MUTE: ParameterId = ParameterId::new(2);
    /// A post-fader send's level, a linear amplitude under the decibel law. Quantum-rate.
    pub const POST_FADER_SEND_LEVEL: ParameterId = ParameterId::new(3);
    /// A distortion's drive, a level in `[0, 1]` (`SOUND-INV-033`). Quantum-rate.
    pub const DISTORTION_DRIVE: ParameterId = ParameterId::new(0);
    /// A distortion's tone, a level in `[0, 1]`. Quantum-rate.
    pub const DISTORTION_TONE: ParameterId = ParameterId::new(1);
    /// A distortion's dry/wet mix, a level in `[0, 1]`. Quantum-rate.
    pub const DISTORTION_MIX: ParameterId = ParameterId::new(2);
    /// A delay's left time, in seconds (`SOUND-INV-033`). Quantum-rate.
    pub const DELAY_TIME_LEFT: ParameterId = ParameterId::new(0);
    /// A delay's right time, in seconds. Quantum-rate.
    pub const DELAY_TIME_RIGHT: ParameterId = ParameterId::new(1);
    /// A delay's feedback, a level in `[0, 1]`. Quantum-rate.
    pub const DELAY_FEEDBACK: ParameterId = ParameterId::new(2);
    /// A delay's dry/wet mix, a level in `[0, 1]`. Quantum-rate.
    pub const DELAY_MIX: ParameterId = ParameterId::new(3);
    /// A delay's feedback high cut, a level in `[0, 1]`. Quantum-rate.
    pub const DELAY_TONE: ParameterId = ParameterId::new(4);
    /// A spectral blur's freeze toggle (`>= 0.5` locks spectrum under `ThresholdedBoolean`). Quantum-rate.
    pub const SPECTRAL_BLUR_FREEZE: ParameterId = ParameterId::new(0);
    /// A granular effect's freeze toggle (`>= 0.5` locks capture ring under `ThresholdedBoolean`). Quantum-rate.
    pub const GRANULAR_FX_FREEZE: ParameterId = ParameterId::new(0);
}

/// Quarter-note beats per bar for [`TransportClockSource::BarPhase`].
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct BarBeats(f64);
impl BarBeats {
    /// Standard 4/4 time (4 quarter-note beats per bar).
    pub const FOUR_FOUR: Self = Self(4.0);

    /// Construct a validated positive finite bar length in quarter-note beats.
    pub fn new(beats: f64) -> Result<Self, crate::quantities::QuantityError> {
        if !beats.is_finite() {
            return Err(crate::quantities::QuantityError::NotFinite {
                quantity: "BarBeats",
                value: beats as f32,
            });
        }
        if beats <= 0.0 {
            return Err(crate::quantities::QuantityError::NotPositive {
                quantity: "BarBeats",
                value: beats as f32,
            });
        }
        Ok(Self(beats))
    }

    /// Quarter-note beats per bar.
    #[must_use]
    pub const fn as_f64(self) -> f64 {
        self.0
    }
}

/// Transport-derived control signal emitted by [`IrNodeKind::TransportClock`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TransportClockSource {
    /// Fractional position within the current quarter-note beat in `[0, 1)`.
    BeatPhase,
    /// Fractional position within one authored bar in `[0, 1)`.
    BarPhase,
    /// Current tempo normalized over `20..=300` BPM into `[0, 1]`.
    Tempo,
    /// Continuous song position in quarter-note beats.
    PositionBeats,
}

/// One node in the IR.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct IrNode {
    id: NodeId,
    kind: IrNodeKind,
    scope: ExecutionScope,
    logical_identity: Option<crate::logical::LogicalNodeIdentity>,
    derived_identity: Option<crate::logical::DerivedNodeIdentity>,
}

impl IrNode {
    /// A node.
    pub const fn new(id: NodeId, kind: IrNodeKind, scope: ExecutionScope) -> Self {
        Self {
            id,
            kind,
            scope,
            logical_identity: None,
            derived_identity: None,
        }
    }

    /// The full authored identity, where this is an explicitly canonical node.
    pub const fn logical_identity(&self) -> Option<crate::logical::LogicalNodeIdentity> {
        self.logical_identity
    }

    /// Full compiler-created stage identity, separate from authored Node identity.
    pub const fn derived_identity(&self) -> Option<crate::logical::DerivedNodeIdentity> {
        self.derived_identity
    }

    /// This node's compact execution address.
    pub const fn id(&self) -> NodeId {
        self.id
    }

    /// What the node does.
    pub const fn kind(&self) -> IrNodeKind {
        self.kind
    }

    /// Where the node runs.
    pub const fn scope(&self) -> ExecutionScope {
        self.scope
    }
}

/// One edge in the IR: an explicit source and destination binding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct IrEdge {
    id: EdgeId,
    from: (NodeId, PortId),
    to: (NodeId, PortId),
    domain: SignalDomain,
}

impl IrEdge {
    /// An edge.
    pub const fn new(
        id: EdgeId,
        from: (NodeId, PortId),
        to: (NodeId, PortId),
        domain: SignalDomain,
    ) -> Self {
        Self {
            id,
            from,
            to,
            domain,
        }
    }

    /// This edge's stable identity.
    pub const fn id(&self) -> EdgeId {
        self.id
    }

    /// The source node and port.
    pub const fn from(&self) -> (NodeId, PortId) {
        self.from
    }

    /// The destination node and port.
    pub const fn to(&self) -> (NodeId, PortId) {
        self.to
    }

    /// What crosses the edge.
    pub const fn domain(&self) -> SignalDomain {
        self.domain
    }
}

/// One script program's declared work.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct IrProgram {
    id: ProgramId,
    instructions: InstructionCount,
    sources: SlotCount,
    state_slots: SlotCount,
    locals: SlotCount,
    eval_stack_depth: SlotCount,
    arrays: SlotCount,
    array_elements: SlotCount,
    emits: SlotCount,
    /// How many scopes evaluate this program each quantum.
    ///
    /// Instructions times scopes times polyphony is the quantity that actually
    /// costs CPU, and it is **reported without a threshold** until Phase 7 can
    /// measure a per-instruction cost that would justify one. A limit with no
    /// value is not a limit.
    evaluations_per_quantum: u32,
}

impl IrProgram {
    /// A program's declaration.
    #[allow(
        clippy::too_many_arguments,
        reason = "one argument per per-program script capacity the profile bounds"
    )]
    pub const fn new(
        id: ProgramId,
        instructions: InstructionCount,
        sources: SlotCount,
        state_slots: SlotCount,
        locals: SlotCount,
        eval_stack_depth: SlotCount,
        arrays: SlotCount,
        array_elements: SlotCount,
        emits: SlotCount,
        evaluations_per_quantum: u32,
    ) -> Self {
        Self {
            id,
            instructions,
            sources,
            state_slots,
            locals,
            eval_stack_depth,
            arrays,
            array_elements,
            emits,
            evaluations_per_quantum,
        }
    }

    /// This program's identity.
    pub const fn id(&self) -> ProgramId {
        self.id
    }
    pub(crate) const fn with_id(mut self, id: ProgramId) -> Self {
        self.id = id;
        self
    }

    /// Instructions in the program.
    pub const fn instructions(&self) -> InstructionCount {
        self.instructions
    }

    /// Sources the program reads.
    pub const fn sources(&self) -> SlotCount {
        self.sources
    }

    /// State slots the program keeps.
    pub const fn state_slots(&self) -> SlotCount {
        self.state_slots
    }

    /// Locals the program declares.
    pub const fn locals(&self) -> SlotCount {
        self.locals
    }

    /// The program's evaluation-stack depth.
    pub const fn eval_stack_depth(&self) -> SlotCount {
        self.eval_stack_depth
    }

    /// Arrays the program declares.
    pub const fn arrays(&self) -> SlotCount {
        self.arrays
    }

    /// Elements in the program's largest array.
    pub const fn array_elements(&self) -> SlotCount {
        self.array_elements
    }

    /// Emit slots the program drives.
    pub const fn emits(&self) -> SlotCount {
        self.emits
    }

    /// How many evaluations of this program happen per quantum.
    pub const fn evaluations_per_quantum(&self) -> u32 {
        self.evaluations_per_quantum
    }
}

/// What a plan declares it will need, beyond what its nodes and edges show.
///
/// Every field defaults to nothing, so a plan requests only what it says it
/// requests. Phase 1's IR is built directly in tests; the phases that lower a real
/// project compute these from its content.
///
/// What one note-on source may hold at once.
///
/// Two numbers rather than one, because they bound different resources and ADR-0046 gives
/// them different owners. `simultaneous_notes` sizes the source's **identity range**, which
/// every note-on consumes; `simultaneous_holds` sizes its **hold entitlement**, which only a
/// note-on whose release is not already in the same sealed batch consumes. Holds are
/// therefore at most notes, and a compiled source declares none at all — ADR-0046 clause 6:
/// "Compiled releases use plan entitlements and need no hold."
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct NoteProducerDeclaration {
    /// Whether this source's releases are already in the plan.
    pub compiled: bool,
    /// Notes it may have sounding at once. Sizes its identity range.
    pub simultaneous_notes: HeldNoteCount,
    /// Release obligations it may hold at once. Zero for a compiled source.
    pub simultaneous_holds: EventCount,
}

/// The `Default` is written out rather than derived, because deriving it would
/// require a `Default` on every quantity type — and a capacity type whose default
/// is zero is the shape the two-constructor rule exists to prevent. Here the zeros
/// are *measurements*, which is a different claim.
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub struct PlanDeclarations {
    /// Project tempo shared by tempo-following delay inserts.
    pub delay_clock: Option<std::sync::Arc<crate::tempo::TempoMap>>,
    /// Internal cable alignment policy; independent of host/offline presentation.
    pub compensation: crate::latency::CompensationPolicy,
    /// Every source that can start a note, and what each may hold at once.
    ///
    /// ADR-0046 partitions hold entitlements "at plan admission" across "every admitted
    /// non-compiled note-on producer", and ADR-0047 clause 3 partitions identity ranges
    /// across a **superset** of those — every note-on producer, compiled included, because
    /// every note-on needs an occurrence while only some need a hold. Neither partition can
    /// be computed from a plan that does not say who its producers are, which is what this
    /// field supplies.
    ///
    /// An empty list is a plan that starts no notes, which is ordinary: a plan can be pure
    /// automation.
    pub note_producers: Vec<NoteProducerDeclaration>,
    /// Optional named policies; public execution currently requires an exclusive compiled source.
    pub voice_groups: Vec<VoiceGroup>,
    /// Flat disjoint producer shares; no producer can borrow another group's capacity.
    pub voice_group_grants: Vec<VoiceGroupGrant>,
    /// Notes held at once across the plan.
    pub held_notes: HeldNoteCount,
    /// Events the plan is known to place in one quantum.
    ///
    /// **Compiled work, and admitted against `compiled_event_share`.** Statically knowable
    /// events are the compiled producer's; ADR-0046 clause 5 admits data-dependent
    /// expansion separately, against its own declared envelopes. When an authored runtime
    /// source arrives, this field does not become the aggregate — an aggregate without
    /// producer attribution could not be checked against any share.
    ///
    /// Statically knowable only. Phase 1 and Phase 2 reject an over-full caller span
    /// before mutation; Phase 3 admits data-dependent expansion against ADR-0046's
    /// destination, future-storage, and release-hold envelopes.
    pub events_per_quantum: EventCount,
    /// Events one tick's note expansion may produce.
    pub note_expansion_per_tick: EventCount,
    /// Events the scheduler holds in its release window.
    pub scheduled_events_in_flight: EventCount,
    /// Nodes in the largest modulation graph.
    pub mod_graph_nodes: NodeCount,
    /// Nodes in the largest note graph.
    pub note_graph_nodes: NodeCount,
    /// Notes one take may hold.
    pub held_notes_per_take: HeldNoteCount,
    /// Events one take may record.
    pub recorded_events_per_take: EventCount,
    /// Script programs.
    pub programs: Vec<IrProgram>,
    /// Voices any one instrument declares.
    pub voices_per_instrument: VoiceCount,
    /// Which voice a note-on takes when its producer holds every admitted index, and how
    /// that voice ends — ADR-0058. `None` is today's behaviour: the note-on is refused.
    pub stealing: StealingPolicy,
    /// Every authored runtime source this plan admits, with its ADR-0046 clause 5 envelopes.
    ///
    /// Empty is ordinary and is what every plan in this phase declares: no authored producer
    /// exists yet. The field is not speculation about one — it is what lets admission refuse
    /// a plan that declares more than its share allows, which `HOST-INV-007` requires of the
    /// `authored_runtime_event_share` row and which a share compared against itself can never
    /// do.
    pub authored_sources: Vec<AuthoredSourceDeclaration>,
}

/// One admitted authored runtime source's conservative envelopes.
///
/// ADR-0046 clause 5 admits data-dependent expansion against declarations rather than
/// against what a source turns out to emit: a runtime producer cannot be trusted to stay
/// inside a share it never stated. The three envelopes are the three ways such a source can
/// outgrow the partition — too many events at one destination, too much retained future, or
/// too many open release obligations — and each is checked separately because a source can
/// fit one and exceed another.
///
/// **The `producer` link is what makes the holds checkable**, and its absence was a contract
/// hole an independent review found in an earlier attempt at this type: without it nothing
/// tied a source to the `note_producers` entry carrying its `ProducerId` and its hold
/// entitlement, so the compiler could not verify that an authored note source had declared
/// one at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct AuthoredSourceDeclaration {
    /// The note producer this source expands through.
    ///
    /// It must name a declared **non-compiled** producer: ADR-0046 clause 6 gives compiled
    /// releases plan entitlements and no hold, so an authored source routed through a
    /// compiled producer would take holds against an entitlement of zero.
    pub producer: crate::identity::ProducerId,
    /// Most events it may place at any one destination quantum.
    pub destination_occupancy: EventCount,
    /// Most future events it may simultaneously retain.
    pub retained_future: EventCount,
    /// Most release obligations it may hold at once.
    ///
    /// Bounded by the named producer's own entitlement, which is where the disjointness
    /// ADR-0046 clause 6 requires is enforced.
    pub simultaneous_holds: EventCount,
}

impl Default for PlanDeclarations {
    fn default() -> Self {
        Self {
            delay_clock: None,
            compensation: crate::latency::CompensationPolicy::default(),
            // Empty rather than one nominal producer: a plan that declares nothing starts no
            // notes, and inventing a producer here would give admission something to
            // partition that the plan never asked for.
            note_producers: Vec::new(),
            voice_groups: Vec::new(),
            voice_group_grants: Vec::new(),
            held_notes: HeldNoteCount::NONE,
            events_per_quantum: EventCount::NONE,
            note_expansion_per_tick: EventCount::NONE,
            scheduled_events_in_flight: EventCount::NONE,
            mod_graph_nodes: NodeCount::NONE,
            note_graph_nodes: NodeCount::NONE,
            held_notes_per_take: HeldNoteCount::NONE,
            recorded_events_per_take: EventCount::NONE,
            programs: Vec::new(),
            voices_per_instrument: VoiceCount::NONE,
            stealing: StealingPolicy::None,
            // Empty for the same reason `note_producers` is: a plan that declares no
            // authored or internal producer has none, and inventing one here would give
            // admission an envelope to partition that the plan never asked for.
            authored_sources: Vec::new(),
        }
    }
}

/// An IR that could not be assembled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum IrError {
    #[error(transparent)]
    Storage(#[from] IrStorageError),
    #[error("{first} and {second} claim the same canonical Script node {identity:?}")]
    DuplicateLogicalScript {
        identity: crate::logical::LogicalNodeIdentity,
        first: NodeId,
        second: NodeId,
    },
    #[error("{first} and {second} claim the same canonical node {identity:?}")]
    DuplicateLogicalNode {
        identity: crate::logical::LogicalNodeIdentity,
        first: NodeId,
        second: NodeId,
    },
    #[error("{first} and {second} claim the same derived processing-stage identity")]
    DuplicateDerivedNode { first: NodeId, second: NodeId },
    #[error("{node} script resource does not belong to its authored node")]
    ScriptResource { node: NodeId },
    #[error("{node} script source at {span:?}: {reason}")]
    ScriptBinding {
        node: NodeId,
        span: perty_script::span::Span,
        reason: crate::script::ScriptBindingFault,
    },
    /// Two nodes claim one identity.
    #[error("{id} is declared twice")]
    DuplicateNode {
        /// The repeated identity.
        id: NodeId,
    },
    /// An edge names a node that is not in the plan.
    #[error("{edge} refers to {node}, which the plan does not declare")]
    UnknownNode {
        /// The edge holding the dangling reference.
        edge: EdgeId,
        /// The node it names.
        node: NodeId,
    },
    /// An edge leaves a node that produces nothing.
    #[error("{edge} leaves {node}, which is not a source")]
    NotASource {
        /// The offending edge.
        edge: EdgeId,
        /// The node it leaves.
        node: NodeId,
    },
    /// Two tunings claim one execution scope.
    ///
    /// `SOUND-INV-021` requires every node of one scope to reference the same prepared
    /// tuning, so two entries for one scope have no reading — and picking the last would
    /// let declaration order decide which scale the plan sounds in.
    #[error("{scope:?} is given a tuning twice")]
    DuplicateScopeTuning {
        /// The scope declared twice.
        scope: ExecutionScope,
    },
    /// A zone names a sample the plan does not hold (ADR-0026).
    #[error("zone {zone} of {map} plays {sample}, which the plan does not hold")]
    UnknownSample {
        /// The map holding the zone.
        map: SampleMapRef,
        /// Which zone of it.
        zone: usize,
        /// The dangling reference.
        sample: crate::sample::SampleRef,
    },
    /// A zone's region runs past the end of its sample (ADR-0026).
    #[error("zone {zone} of {map} plays to {end}, past its sample's {frames}")]
    RegionOutsideSample {
        /// The map holding the zone.
        map: SampleMapRef,
        /// Which zone of it.
        zone: usize,
        /// Where the region ends.
        end: crate::sample::SampleFrame,
        /// How many frames the sample holds.
        frames: crate::sample::SampleFrame,
    },
    /// A zone's loop leaves the zone's playback region (ADR-0026).
    #[error(
        "zone {zone} of {map} loops {start}..{end}, outside its playback region {region_start}..{region_end}"
    )]
    LoopOutsideRegion {
        /// The map holding the zone.
        map: SampleMapRef,
        /// Which zone of it.
        zone: usize,
        /// The loop's start.
        start: crate::sample::SampleFrame,
        /// The loop's end, exclusive.
        end: crate::sample::SampleFrame,
        /// The zone region's start.
        region_start: crate::sample::SampleFrame,
        /// The zone region's end, exclusive.
        region_end: crate::sample::SampleFrame,
    },
    /// A sampler names a map the plan does not hold (ADR-0026).
    #[error("{node} plays {map}, which the plan does not hold")]
    UnknownSampleMap {
        /// The sampler.
        node: NodeId,
        /// The dangling reference.
        map: SampleMapRef,
    },
    /// A modulation edge names a node that is not in the plan (`SOUND-INV-027`).
    #[error("{modulation} refers to {node}, which the plan does not declare")]
    UnknownModulationNode {
        /// The edge holding the dangling reference.
        modulation: ModulationId,
        /// The node it names.
        node: NodeId,
    },
    /// A modulation edge leaves a node that produces nothing.
    #[error("{modulation} leaves {node}, which is not a source")]
    ModulationNotFromASource {
        /// The offending edge.
        modulation: ModulationId,
        /// The node it leaves.
        node: NodeId,
    },
}

/// What one execution scope declares, accumulated in one pass over a plan's nodes.
///
/// `SOUND-INV-021`'s two report figures are both per **island** — the nodes of one scope
/// connected to each other by the plan's edges, which is what a note's binding reaches
/// since `P08-S002` — and computing either by asking each node about its island is
/// quadratic in a plan the profile admits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ScopeSummary {
    /// The island's scope, through which its tuning is stated.
    scope: ExecutionScope,
    /// Whether any node of the island can be sent a note.
    playable: bool,
    /// How many pitch and velocity destinations its kinds declare, together.
    magnitudes: u32,
    /// How many of those are pitch destinations, which are what reference a tuning.
    pitch_destinations: u32,
}

/// ADR-0058: what a note-on does when its producer holds every admitted index.
///
/// Consulted only then — a free index is taken as `SOUND-INV-017` states, and a releasing
/// voice's index is free. The taken voice's output fades linearly to zero over `fade`
/// frames from the new note's render position, its instance is reset to its prepared
/// state, and the new note starts on it at that position plus `fade` exactly. `None` is the
/// default and today's behaviour: the note-on is refused and counted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[must_use]
pub enum StealingPolicy {
    /// Refuse the note-on, as before this record.
    #[default]
    None,
    /// Take the held voice whose note-on is earliest.
    Oldest {
        /// How long the taken voice fades before the new note starts on it.
        fade: FrameCount,
    },
    /// Retrigger a held voice on the same node and key at once, with no fade; failing one,
    /// take the oldest as [`Self::Oldest`] does.
    SameNote {
        /// The fade for the oldest-voice case.
        fade: FrameCount,
    },
}

impl StealingPolicy {
    /// Whether a full producer steals rather than refuses.
    pub const fn steals(self) -> bool {
        !matches!(self, Self::None)
    }

    /// The fade a stolen voice takes, where the policy steals.
    pub const fn fade(self) -> Option<FrameCount> {
        match self {
            Self::None => None,
            Self::Oldest { fade } | Self::SameNote { fade } => Some(fade),
        }
    }
}

/// A plan, as the compiler receives it.
#[derive(Clone, Default)]
#[must_use]
pub struct GraphIr {
    nodes: Vec<IrNode>,
    edges: Vec<IrEdge>,
    declarations: PlanDeclarations,
    tunings: Vec<ScopeTuning>,
    /// The prepared samples the plan's zones play, indexed by [`crate::sample::SampleRef`].
    ///
    /// Held here rather than on the node for the reason the tunings are: a node kind is
    /// `Copy` and PCM is not, so the kind names an entry and the plan carries the table.
    /// Admission deduplicates the entries by content and charges each distinct one once.
    samples: Vec<PreparedSample>,
    /// The sample maps the plan's samplers consume, indexed by [`SampleMapRef`].
    maps: Vec<SampleMap>,
    /// The modulation edges, in the order they were connected (`SOUND-INV-027`).
    modulations: Vec<IrModulation>,
    scripts: Vec<crate::script::ScriptProgram>,
    prepass_nodes: Vec<(NodeId, ModulationId)>,
    resources: resources::Resources,
}

impl PartialEq for GraphIr {
    fn eq(&self, other: &Self) -> bool {
        self.nodes == other.nodes
            && self.edges == other.edges
            && self.declarations == other.declarations
            && self.tunings == other.tunings
            && self.samples == other.samples
            && self.maps == other.maps
            && self.modulations == other.modulations
            && self.scripts == other.scripts
            && self.prepass_nodes == other.prepass_nodes
    }
}
impl std::fmt::Debug for GraphIr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GraphIr")
            .field("nodes", &self.nodes)
            .field("edges", &self.edges)
            .field("declarations", &self.declarations)
            .field("tunings", &self.tunings)
            .field("samples", &self.samples)
            .field("maps", &self.maps)
            .field("modulations", &self.modulations)
            .field("scripts", &self.scripts)
            .field("prepass_nodes", &self.prepass_nodes)
            .finish()
    }
}

/// The tuning one execution scope resolves its keys through.
///
/// `SOUND-INV-021` puts the reference on the node and requires every node of one scope to
/// share it, so the plan states it **per scope** and admission hands each pitch-producing
/// node the reference its scope names. That is what keeps a scope from resolving two keys
/// two ways while leaving two scopes free to use two scales.
///
/// A scope with no entry is not given a fallback. Admission refuses a plan whose note scope
/// declares a pitch destination and no tuning, because choosing one here would be this
/// crate deciding what a project sounds like — which is the authored model's job and Phase
/// 10A's.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[must_use]
pub enum VoiceAllocation {
    #[default]
    Polyphonic,
    Mono,
    Legato,
    Unison(UnisonSettings),
}

impl VoiceAllocation {
    pub const fn articulation(self) -> crate::schedule::exact::notes::Articulation {
        use crate::schedule::exact::notes::Articulation;
        match self {
            Self::Polyphonic => Articulation::Polyphonic,
            Self::Mono => Articulation::Mono,
            Self::Legato => Articulation::Legato,
            Self::Unison(_) => Articulation::Unison,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub struct ScopeTuning {
    scope: ExecutionScope,
    tuning: PreparedTuning,
    glide: crate::quantities::Seconds,
    rate: crate::oversampling::InstrumentRate,
    allocation: VoiceAllocation,
}

impl ScopeTuning {
    /// Bind a prepared tuning to a scope with zero instrument glide.
    pub const fn new(scope: ExecutionScope, tuning: PreparedTuning) -> Self {
        Self {
            scope,
            tuning,
            glide: crate::quantities::Seconds::ZERO,
            rate: crate::oversampling::InstrumentRate::Base,
            allocation: VoiceAllocation::Polyphonic,
        }
    }

    /// Attach an instrument-level default pitch glide duration to this scope.
    pub const fn with_glide(mut self, glide: crate::quantities::Seconds) -> Self {
        self.glide = glide;
        self
    }

    /// Which scope resolves through it.
    pub const fn scope(&self) -> ExecutionScope {
        self.scope
    }

    /// The prepared table.
    pub const fn tuning(&self) -> &PreparedTuning {
        &self.tuning
    }

    /// Instrument-level pitch glide duration for pitched nodes in this scope.
    pub const fn glide(&self) -> crate::quantities::Seconds {
        self.glide
    }
}

impl GraphIr {
    fn resource_shape(&self) -> IrStorageShape {
        let e = IrStorageEntries::new;
        IrStorageShape {
            nodes: e(self.nodes.len()),
            edges: e(self.edges.len()),
            tunings: e(self.tunings.len()),
            samples: e(self.samples.len()),
            maps: e(self.maps.len()),
            modulations: e(self.modulations.len()),
            scripts: e(self.scripts.len()),
            declared_programs: e(self.declarations.programs.len()),
        }
    }
    fn with_resource_analysis(mut self, shape: IrStorageShape) -> Result<Self, IrStorageError> {
        let actual = self.resource_shape();
        if actual.nodes.get() > shape.nodes.get()
            || actual.edges.get() > shape.edges.get()
            || actual.modulations.get() > shape.modulations.get()
            || actual.tunings.get() > shape.tunings.get()
            || actual.samples.get() > shape.samples.get()
        {
            return Err(IrStorageError::Capacity("resource input shape"));
        }
        self.resources = resources::Resources::build(&self, shape)?;
        Ok(self)
    }

    pub(crate) fn output_count(&self, id: NodeId) -> usize {
        self.node(id)
            .and_then(|n| self.descriptor(n.kind()))
            .map_or(0, |d| {
                d.ports
                    .iter()
                    .filter(|p| p.direction() == crate::validate::PortDirection::Output)
                    .count()
            })
    }
    pub(crate) fn voice_sum_port_count(&self) -> usize {
        self.voice_sum_sources()
            .iter()
            .map(|id| self.output_count(*id))
            .fold(0, usize::saturating_add)
    }
    pub(crate) fn decimator_ports(&self) -> usize {
        self.voice_sum_sources()
            .iter()
            .filter(|id| {
                self.scope_of(**id).is_some_and(|scope| {
                    self.scope_rate(scope) != crate::oversampling::InstrumentRate::Base
                })
            })
            .map(|id| self.output_count(*id))
            .fold(0, usize::saturating_add)
    }

    /// Output regions for an instance are reserved together in declaration order.
    pub(crate) fn routed_output(
        &self,
        node: NodeId,
        port: PortId,
        first: crate::plan::BufferSlot,
    ) -> Option<crate::plan::BufferSlot> {
        let descriptor = self.descriptor(self.node(node)?.kind())?;
        let index = descriptor
            .ports
            .iter()
            .filter(|p| p.direction() == crate::validate::PortDirection::Output)
            .position(|p| p.id() == port)?;
        Some(crate::plan::BufferSlot::new(
            first.index().checked_add(index)?,
        ))
    }
    pub(crate) fn voice_sum_sources(&self) -> &[NodeId] {
        &self.resources.voice_sources
    }
    pub(crate) fn inserted_records(&self, layout: crate::quantities::ChannelLayout) -> u64 {
        self.resources.inserted_records(self, layout)
    }
    pub(crate) const fn busiest_send_count(&self) -> crate::quantities::SendCount {
        self.resources.sends
    }
    /// A send of the channel that [`Self::busiest_send_count`] counts, or the plan
    /// without sends.
    pub(crate) fn busiest_send(&self) -> IrObject {
        self.resources
            .busiest_send
            .map_or(IrObject::Plan, IrObject::Node)
    }
    /// Backing retained by immutable resource/topology analysis alone.
    pub fn resource_backing_bytes(&self) -> Result<PreparedBytes, IrStorageError> {
        self.resources.backing_bytes()
    }
    fn slot_bytes(&self, kind: IrNodeKind) -> u64 {
        self.descriptor(kind).map_or(0, |descriptor| {
            let mut bytes = crate::node::control_slot_bytes(descriptor.controls);
            if !self.scripts.is_empty() {
                bytes = bytes.saturating_add(
                    (descriptor
                        .controls
                        .iter()
                        .filter(|c| c.law.admits_writes())
                        .count() as u64)
                        .saturating_mul(size_of::<crate::script::ParameterLayers>() as u64),
                );
            }
            bytes
        })
    }
    pub(crate) fn script_bytes(&self) -> u64 {
        self.scripts.iter().fold(0u64, |total, program| {
            total.saturating_add(program.prepared_bytes())
        })
    }
    pub(crate) fn voice_script_slots(&self) -> (SlotCount, IrObject) {
        let mut count = 0u32;
        let mut object = IrObject::Plan;
        for node in &self.nodes {
            if node.scope().is_voice()
                && matches!(
                    node.kind(),
                    IrNodeKind::Script { .. }
                        | IrNodeKind::AudioScript { .. }
                        | IrNodeKind::NoteScript { .. }
                )
            {
                count = count.saturating_add(1);
                object = IrObject::Node(node.id());
            }
        }
        (SlotCount::measured(count), object)
    }

    /// An empty plan.
    ///
    /// Not a degenerate case to be rejected: the Phase 1 exit gate requires an
    /// empty plan to render deterministically, which it does, as silence.
    pub fn empty() -> Self {
        Self::default()
    }

    /// Start building.
    pub fn builder() -> GraphIrBuilder {
        GraphIrBuilder {
            nodes: Vec::new(),
            edges: Vec::new(),
            declarations: PlanDeclarations::default(),
            tunings: Vec::new(),
            samples: Vec::new(),
            maps: Vec::new(),
            modulations: Vec::new(),
            scripts: Vec::new(),
            next_edge: 0,
            next_modulation: 0,
            storage: None,
            fault: None,
        }
    }
    /// Reserve fixed outer arrays. Nested input resources/declarations are separately owned.
    pub fn builder_with_storage(shape: IrStorageShape) -> Result<GraphIrBuilder, IrStorageError> {
        GraphIrBuilder::with_storage(shape)
    }
    /// Actual outer, normalized Script-work, modulation-index and resource-analysis backing.
    /// Nested input leases remain separate.
    pub fn storage_backing_bytes(&self) -> Result<PreparedBytes, IrStorageError> {
        let mut total = PreparedBytes::NONE;
        for term in [
            storage::bytes::<IrNode>(self.nodes.capacity())?,
            storage::bytes::<IrEdge>(self.edges.capacity())?,
            storage::bytes::<ScopeTuning>(self.tunings.capacity())?,
            storage::bytes::<PreparedSample>(self.samples.capacity())?,
            storage::bytes::<SampleMap>(self.maps.capacity())?,
            storage::bytes::<IrModulation>(self.modulations.capacity())?,
            storage::bytes::<crate::script::ScriptProgram>(self.scripts.capacity())?,
            self.build_backing_bytes()?,
        ] {
            total = storage::add(total, term)?;
        }
        Ok(total)
    }
    /// Backing built during validation/resource analysis; existing declarations remain separate.
    pub fn build_backing_bytes(&self) -> Result<PreparedBytes, IrStorageError> {
        let programs = if self.scripts.is_empty() {
            0
        } else {
            self.declarations.programs.capacity()
        };
        storage::add(
            storage::add(
                storage::bytes::<(NodeId, ModulationId)>(self.prepass_nodes.capacity())?,
                storage::bytes::<IrProgram>(programs)?,
            )?,
            self.resource_backing_bytes()?,
        )
    }

    /// Script resources referenced by this graph's script nodes.
    pub fn scripts(&self) -> &[crate::script::ScriptProgram] {
        &self.scripts
    }

    pub(crate) fn script_program(
        &self,
        reference: crate::script::ScriptRef,
    ) -> Option<&crate::script::ScriptProgram> {
        self.scripts.get(reference.index())
    }

    pub(crate) fn descriptor(&self, kind: IrNodeKind) -> Option<crate::node::NodeDescriptor<'_>> {
        match kind {
            IrNodeKind::Script { program }
            | IrNodeKind::AudioScript { program }
            | IrNodeKind::NoteScript { program } => self
                .script_program(program)
                .map(crate::script::ScriptProgram::descriptor),
            _ => crate::node::descriptor(kind),
        }
    }

    /// Original declaration plus a separate installed initial value for Script knobs.
    ///
    /// Native defaults describe their kind, not the authored IR base. Script
    /// declaration defaults remain distinct from their installed initial values.
    /// This is discovery, not proof that the parameter has an admitted plan slot.
    pub fn parameter_description(
        &self,
        node: NodeId,
        parameter: ParameterId,
    ) -> Option<crate::node::InstalledParameterDescription<'_>> {
        let kind = self.node(node)?.kind();
        let mut declaration = self
            .descriptor(kind)?
            .controls
            .iter()
            .find(|control| control.parameter == parameter)?
            .description();
        let script_initial = match kind {
            IrNodeKind::Script { program }
            | IrNodeKind::AudioScript { program }
            | IrNodeKind::NoteScript { program } => {
                let initial = declaration.default.as_parameter_value();
                let original = self
                    .script_program(program)?
                    .parameters()
                    .iter()
                    .find(|declared| declared.id == parameter)?;
                declaration.default = crate::node::ParameterDefault::ScriptScalar(original.default);
                Some(initial)
            }
            _ => None,
        };
        Some(crate::node::InstalledParameterDescription {
            declaration,
            script_initial,
        })
    }

    /// The interface of one installed node, including program-specific script parameters.
    pub fn ports_of(
        &self,
        kind: IrNodeKind,
        stream: crate::quantities::ChannelLayout,
    ) -> Vec<crate::validate::PortSpec> {
        self.port_specs(kind, stream).into_iter().collect()
    }

    pub(crate) fn port_specs(
        &self,
        kind: IrNodeKind,
        stream: crate::quantities::ChannelLayout,
    ) -> crate::node::metadata::DescriptorValues<'_, crate::validate::PortSpec> {
        if matches!(
            kind,
            IrNodeKind::Script { .. }
                | IrNodeKind::AudioScript { .. }
                | IrNodeKind::NoteScript { .. }
        ) {
            return self.descriptor(kind).map_or_else(
                || crate::node::metadata::DescriptorValues::borrowed(&[]),
                |d| d.ports,
            );
        }
        crate::node::port_specs(kind, stream)
    }

    /// The modulation edges, in the order they were connected.
    pub fn modulations(&self) -> &[IrModulation] {
        &self.modulations
    }

    /// A modulation edge whose dependency closure contains this node.
    #[must_use]
    pub(crate) fn prepass_modulation(&self, node: NodeId) -> Option<ModulationId> {
        self.prepass_nodes
            .binary_search_by_key(&node, |&(id, _)| id)
            .ok()
            .and_then(|i| self.prepass_nodes.get(i))
            .map(|&(_, modulation)| modulation)
    }

    /// Whether this node belongs to a modulation source's transitive cable dependencies.
    #[must_use]
    pub fn is_modulation_source(&self, node: NodeId) -> bool {
        self.prepass_modulation(node).is_some()
    }

    /// The scope a node runs in, where the plan declares the node.
    #[must_use]
    pub fn scope_of(&self, id: NodeId) -> Option<ExecutionScope> {
        self.node(id).map(IrNode::scope)
    }

    /// Exact full derived identity lookup in this immutable IR.
    pub fn derived_node(&self, identity: crate::logical::DerivedNodeIdentity) -> Option<&IrNode> {
        self.nodes
            .iter()
            .find(|node| node.derived_identity() == Some(identity))
    }

    /// How many modulation edges land on a voice-scope parameter: each is one Mod Matrix
    /// slot **per voice**, which is what the profile's `mod_matrix_slots_per_voice` bounds
    /// (`SOUND-INV-027`). Attributed to the target node of the last such edge.
    pub fn voice_modulation_slots(&self) -> (SlotCount, IrObject) {
        let mut count = 0_u32;
        let mut contributor = IrObject::Plan;
        for modulation in &self.modulations {
            let (target, _) = modulation.target();
            if self.scope_of(target).is_some_and(ExecutionScope::is_voice) {
                count = count.saturating_add(1);
                contributor = IrObject::Node(target);
            }
        }
        (SlotCount::measured(count), contributor)
    }

    /// How many parameter rows a modulation edge lands on whose control is
    /// sample-positioned: one per instance of the target's scope for each such edge's
    /// target, counted once per **row** however many edges reach it.
    ///
    /// What the timed-control scratch is charged for beside a note-on's expansion: such a row
    /// receives its composed value as one control at the quantum's first frame, every quantum
    /// (`SOUND-INV-027`). [`crate::plan::CompiledPlan::modulated_sample_positioned_rows`]
    /// derives the same figure from the compiled plan, and a test holds the two equal.
    pub fn modulated_sample_positioned_rows(&self) -> u32 {
        self.resources.modulated_rows.as_u32()
    }

    /// The tuning each scope resolves through, in declaration order.
    pub fn tunings(&self) -> &[ScopeTuning] {
        &self.tunings
    }

    /// The prepared samples, by [`crate::sample::SampleRef`] index.
    pub fn samples(&self) -> &[PreparedSample] {
        &self.samples
    }

    /// The sample maps, by [`SampleMapRef`] index.
    pub fn maps(&self) -> &[SampleMap] {
        &self.maps
    }

    /// The map a sampler consumes, or `None` for a reference the plan does not hold —
    /// which `build` has already refused, so admission reads this as a fact.
    #[must_use]
    pub fn map_of(&self, map: SampleMapRef) -> Option<&SampleMap> {
        self.maps.get(map.index())
    }

    /// The tuning `scope` resolves through, if the plan states one.
    #[must_use]
    pub fn tuning_of(&self, scope: ExecutionScope) -> Option<&PreparedTuning> {
        self.tunings
            .iter()
            .find(|entry| entry.scope() == scope)
            .map(ScopeTuning::tuning)
    }

    /// The instrument-level pitch glide duration for `scope` (`Seconds::ZERO` if none).
    pub fn scope_glide(&self, scope: ExecutionScope) -> crate::quantities::Seconds {
        self.tunings
            .iter()
            .find(|entry| entry.scope() == scope)
            .map_or(crate::quantities::Seconds::ZERO, ScopeTuning::glide)
    }

    /// Relative voice processing rate. Scopes without an instrument declaration run at unity.
    pub fn scope_rate(&self, scope: ExecutionScope) -> crate::oversampling::InstrumentRate {
        self.tunings
            .iter()
            .find(|entry| entry.scope == scope)
            .map_or(crate::oversampling::InstrumentRate::Base, |entry| {
                entry.rate
            })
    }

    /// The plan's nodes, in declaration order.
    pub fn nodes(&self) -> &[IrNode] {
        &self.nodes
    }

    /// The plan's edges, in declaration order.
    pub fn edges(&self) -> &[IrEdge] {
        &self.edges
    }

    /// What the plan declares it needs.
    pub const fn declarations(&self) -> &PlanDeclarations {
        &self.declarations
    }

    /// The node with this identity, if the plan has it.
    pub fn node(&self, id: NodeId) -> Option<&IrNode> {
        self.resources
            .position(id)
            .and_then(|position| self.nodes.get(position))
    }

    /// The immutable prepared bytes this plan's nodes occupy, with the node responsible.
    ///
    /// Counted over the nodes that are **scheduled**, which is not every node: the output
    /// has no kernel and no prepared data — it is the renderer's boundary — so lowering
    /// builds no record for it and neither does this. Counting it would overstate both
    /// memory rows and could refuse a plan whose limit falls between the two figures.
    ///
    /// `inserted` is how many records the **compiler** adds beyond the authored nodes —
    /// a mono-to-stereo widening is a scheduled operation with prepared data of its own,
    /// and a report that counted only what the caller wrote would understate the table
    /// that is actually allocated. Admission passes the exact figure once lowering has
    /// produced it, and an upper bound before that, exactly as it does for the arena.
    ///
    /// The amount is measured from the representation ADR-0004 selected: every node gets
    /// one record of the widest variant. The **contributor** is therefore the node that
    /// sets that width, not one that carries more records than the others.
    pub fn prepared_bytes(&self, inserted: u64) -> (PreparedBytes, IrObject) {
        let (records, owner) = self.aggregate_bytes(
            crate::node::prepared_bytes_per_node(),
            crate::node::prepared_payload_bytes,
            inserted,
        );
        let inputs = u64::from(self.state_records(inserted).get())
            .saturating_mul(crate::plan::NodeStep::input_bytes());
        (
            PreparedBytes::measured(
                records.get().saturating_add(inputs).saturating_add(
                    self.declarations
                        .delay_clock
                        .as_ref()
                        .map_or(0, |map| map.shared_clock_bytes().unwrap_or(u64::MAX)),
                ),
            ),
            owner,
        )
    }

    /// The bytes this plan's prepared tunings add to its immutable prepared total.
    ///
    /// **Exact, and it has to be**: the preflight report is allowed to *refuse* on the
    /// prepared row — only the arena row and what follows it are exempt — so an upper bound
    /// here would reject a plan that fits. An independent review found exactly that.
    ///
    /// Exactness comes from computing it over the same set admission binds magnitudes over:
    /// **the islands holding a playable node**, which one linear pass over the nodes
    /// establishes. A tuning declared for a scope no note reaches is never prepared and is not
    /// charged, and a pitch destination outside those islands is not a reference.
    /// `the_reported_tuning_charge_is_what_the_plan_holds` ties this figure to the tables the
    /// compiled plan actually carries, so the two cannot drift.
    ///
    /// The split is `SOUND-INV-021`'s and it is the point of the row: one table per
    /// **distinct** tuning, plus one reference per pitch destination — so a second scale
    /// reads as a table and a second node as a reference.
    pub fn tuning_bytes(&self) -> u64 {
        self.resources.tuning_bytes.get()
    }

    /// The bytes this plan's prepared samples add to its immutable prepared total (ADR-0026).
    ///
    /// Exact, as [`Self::tuning_bytes`] is and for the same reason: the preflight may refuse
    /// on the prepared row. Computed over the set admission binds — the samples the plan's
    /// **sampler nodes** reach through their maps' zones — one entry per **distinct**
    /// sample, compared by content, plus one slot per sampler node. A sample no sampler
    /// reaches is never prepared into the plan and is not charged.
    /// `the_reported_sample_charge_is_what_the_plan_holds` ties this figure to the table the
    /// compiled plan carries. The per-node SampleSlot now resides in the prepared zone;
    /// sampler_map_bytes subtracts that existing attribution from its additional charge,
    /// so the combined figure counts the actual zone address exactly once.
    pub fn sample_bytes(&self) -> u64 {
        self.resources.sample_bytes.get()
    }

    /// Additional logical map/zone storage beyond the existing sample-address attribution.
    pub(crate) fn sampler_map_bytes(&self) -> PreparedBytes {
        let mut bytes = 0_u64;
        for node in &self.nodes {
            if let IrNodeKind::Sampler { map, .. } | IrNodeKind::NoteSampler { map, .. } =
                node.kind()
            {
                bytes = bytes.saturating_add(
                    crate::sample::prepared::PreparedSamplerMap::additional_bytes(
                        self.maps.get(map.index()),
                    )
                    .get(),
                );
            }
        }
        PreparedBytes::measured(bytes)
    }

    /// The most control writes one of this plan's note-ons can expand to, gate included.
    ///
    /// `SOUND-INV-021`'s cardinality change, as the resource report needs it: the control
    /// scratch is sized on it, so a budget of one write per event is overrun by the first
    /// note whose scope declares a pitch and a velocity destination.
    ///
    /// An **upper bound**, and one is enough here: the only row it reaches is the scratch
    /// row, which `RefuseUpTo::Arena` already exempts from preflight refusal for the same
    /// reason the arena's own estimate is. `CompiledPlan::max_writes_per_note` is the exact
    /// figure preparation allocates from, and
    /// `the_control_scratch_budget_covers_what_preparation_actually_allocates` holds the two
    /// together.
    ///
    /// Never below one: a plan with no playable node still writes a gate per note event it
    /// could never receive, and a scratch of zero would be a buffer nothing can be put in.
    pub(crate) fn sampler_requires_context(&self, node: NodeId) -> bool {
        self.node(node)
            .is_some_and(|node| resources::requires_context(self, node.kind()))
    }

    pub fn max_writes_per_note(&self) -> WritesPerNote {
        self.resources
            .summaries
            .iter()
            .filter(|summary| summary.playable)
            .map(|summary| {
                WritesPerNote::at_least(
                    WritesPerNote::with_magnitudes(summary.magnitudes)
                        .get()
                        .saturating_mul(self.stack_width(summary.scope)),
                )
            })
            .max()
            .unwrap_or(WritesPerNote::GATE_ONLY)
    }

    /// Which island each node belongs to (`SOUND-INV-021`, `P08-S002`): the nodes of one
    /// execution scope connected to one another by the plan's edges and modulation edges,
    /// numbered by the position of the island's first node. An edge whose ends are in two
    /// scopes joins nothing — a global modulator read by two voices leaves them two islands.
    ///
    /// A note's binding reaches its island: a whole project lowers every instrument's voice
    /// chain into the one voice scope, and two instruments never share a cable inside it, so
    /// each is its own island and a note for one moves nothing of the other's. Before this,
    /// the binding reached the whole scope and a second instrument was refused there.
    ///
    /// Prepared once by union-find during cold construction; this view borrows the
    /// immutable identity index without allocating.
    pub(crate) fn note_islands(&self) -> resources::NoteIslands<'_> {
        self.resources.islands()
    }

    /// Cold classification shared by all sampler triggers in the played island.
    /// Runtime cuts read the prepared policy instead of searching the graph.
    pub(crate) fn sampler_in_direct_note_island(&self, node: NodeId) -> bool {
        if !self.node(node).is_some_and(|node| {
            matches!(
                node.kind(),
                IrNodeKind::Sampler { .. } | IrNodeKind::NoteSampler { .. }
            )
        }) {
            return false;
        }
        let islands = self.note_islands();
        let Some(island) = islands.get(&node) else {
            return false;
        };
        self.nodes().iter().any(|candidate| {
            matches!(candidate.kind(), IrNodeKind::NoteSampler { .. })
                && islands.get(&candidate.id()) == Some(island)
        })
    }

    /// Total node, script-delay, and voice-to-global decimator history bytes for `voices`
    /// voice instances at base `rate`. Shared by admission budgeting (`mutable_bytes`) and
    /// `latency::analyze`'s storage-extent guard so both account for oversampled scopes and
    /// conversion filters identically.
    pub(crate) fn history_bytes(&self, rate: SampleRate, voices: u64) -> u64 {
        let grouped = self.has_local_voice_groups();
        let history = self.nodes.iter().fold(0_u64, |total, node| {
            let processing = self.scope_rate(node.scope());
            let script_delay = match node.kind() {
                IrNodeKind::Script { program }
                | IrNodeKind::AudioScript { program }
                | IrNodeKind::NoteScript { program } => self
                    .script_program(program)
                    .map_or(0, crate::script::ScriptProgram::delay_history_bytes),
                _ => 0,
            };
            let per_instance =
                crate::node::history_bytes(node.kind(), processing.effective(rate).unwrap_or(rate))
                    .saturating_add(script_delay);
            let instances = if grouped {
                u64::from(self.scope_voice_instances(node.scope()).get())
            } else if node.scope().is_voice() {
                voices
            } else {
                1
            };
            total.saturating_add(per_instance.saturating_mul(instances))
        });
        self.voice_sum_sources().iter().fold(history, |total, id| {
            let Some(node) = self.node(*id) else {
                return total;
            };
            let frames = self.scope_rate(node.scope()).history() as u64;
            let channels = self.descriptor(node.kind()).map_or(0, |descriptor| {
                descriptor
                    .ports
                    .iter()
                    .filter(|port| port.direction() == crate::validate::PortDirection::Output)
                    .map(|port| port.layout().channels() as u64)
                    .sum::<u64>()
            });
            total.saturating_add(
                frames
                    .saturating_mul(channels)
                    .saturating_mul(size_of::<f32>() as u64),
            )
        })
    }

    /// The mutable state bytes this plan's nodes occupy, with the node responsible.
    ///
    /// One state record per scheduled record, plus the parameter slots (`SOUND-INV-023`)
    /// each node's writable controls need — slot, buffer offset and per-frame buffer — and
    /// the per-node run table of those buffers (`SOUND-INV-024`): `HOST` admits slots
    /// through this row rather than as a count of their own, and the renderer allocates
    /// exactly this much. The attribution stays the node whose state payload is widest; a
    /// slot belongs to its node and is charged with it.
    pub fn mutable_bytes(&self, inserted: u64, rate: SampleRate) -> (PreparedBytes, IrObject) {
        // The attribution walks the payloads; the total is over **state** records, which is
        // what the renderer allocates one of per voice instance (`P06-S001`).
        let (_, dominant) = self.aggregate_bytes(
            crate::node::state_bytes_per_node(),
            |kind| crate::node::state_payload_bytes(kind).saturating_add(self.slot_bytes(kind)),
            inserted,
        );
        let records = u64::from(self.state_records(inserted).get());
        let voices = u64::from(self.voice_instances().get());
        // The slots and buffers of a voice-scope node exist once per instance: voice-local
        // parameter state, one row per instance of each control.
        let slots = self.nodes.iter().fold(0_u64, |total, node| {
            let rate = self.scope_rate(node.scope());
            let extra = (u64::from(rate.multiplier()) - 1) * crate::render::slot::RAMP_BUFFER_BYTES;
            let quantum_rows = self.descriptor(node.kind()).map_or(0, |descriptor| {
                descriptor
                    .controls
                    .iter()
                    .filter(|control| {
                        control.law.admits_writes()
                            && matches!(control.rate, crate::plan::ControlRate::Quantum)
                    })
                    .count() as u64
            });
            let per_instance = self
                .slot_bytes(node.kind())
                .saturating_add(quantum_rows.saturating_mul(extra));
            let instances = u64::from(self.scope_voice_instances(node.scope()).get());
            total.saturating_add(per_instance.saturating_mul(instances))
        });
        // The per-node run table of `SOUND-INV-024`'s buffers: one entry per state record
        // and a terminator, sized exactly as preparation sizes it.
        let table = records
            .saturating_add(1)
            .saturating_mul(crate::node::ramp_table_bytes_per_record())
            .saturating_add(records.saturating_mul(crate::node::history_table_bytes_per_record()));
        // The history a kind declares (`SOUND-INV-033`): the frames of signal it keeps between
        // quanta, which the renderer allocates once per scheduled step of it — per instance
        // where the node is in the voice scope — at its output port's width. A function of
        // the kind and the rate, so the row can be stated before anything is prepared and
        // the renderer's slab is sized by the same figure; `a_delays_history_is_charged_as_the_
        // renderer_allocates_it` holds the two equal.
        let history = self.history_bytes(rate, voices);
        (
            PreparedBytes::measured(
                records
                    .saturating_mul(crate::node::state_bytes_per_node())
                    .saturating_add(slots)
                    .saturating_add(table)
                    .saturating_add(history),
            ),
            dominant,
        )
    }

    pub(crate) fn timing(&self, node: &IrNode, base: SampleRate) -> crate::node::NodeTiming {
        let factor = self.scope_rate(node.scope());
        let mut timing =
            crate::node::timing_of(node.kind(), factor.effective(base).unwrap_or(base));
        let divisor = u64::from(factor.multiplier());
        timing.latency = crate::time::FrameCount::new(timing.latency.as_u64() / divisor);
        timing.tail = timing.tail.and_then(|tail| {
            let base_tail = crate::time::FrameCount::new(tail.as_u64().div_ceil(divisor));
            // Upstream nodes can keep producing input to the exit filter after
            // excitation stops. Include its history even with intervening voice nodes.
            base_tail.checked_add(factor.tail())
        });
        timing
    }

    /// The longest tail any node of this plan declares at `rate` (`SOUND-INV-033`): `Some`
    /// of the maximum where every kernel-bearing node states one, `None` where any keeps
    /// signal without a stated rule — a plan with a filter or an envelope today — so a
    /// reader gets "unknown" rather than a bound that omits a kind.
    #[must_use]
    pub fn declared_tail(&self, rate: SampleRate) -> Option<crate::time::FrameCount> {
        self.nodes
            .iter()
            .filter(|node| node.kind().is_source())
            .try_fold(crate::time::FrameCount::ZERO, |longest, node| {
                self.timing(node, rate).tail.map(|tail| longest.max(tail))
            })
    }

    /// How many voice instances the plan renders: one per identity index of its note
    /// producers — the sum of their `simultaneous_notes` — and at least one, so a voice scope
    /// nothing plays still renders once (`P06-S001`).
    ///
    /// Derived rather than declared: an `active_voices` declaration used to sit beside the
    /// producers and could disagree with them; the renderer instantiates exactly this many,
    /// and the report admits exactly this many against `max_active_voices`.
    /// How many rows one sample-positioned write can fan out over: the instance count where
    /// a voice-scope node declares a writable `ControlRate::Sample` control, and one where
    /// none does.
    ///
    /// What the timed-control scratch is sized on beside a note-on's expansion
    /// (`P06-S001`). A quantum-rate write reaches its rows through the slots and takes no
    /// scratch, and a note's magnitudes land on one row — so a plan whose voice scope has
    /// no sample-positioned control fans nothing out, whatever its polyphony, and charging
    /// it `N` writes per event would refuse it for scratch no event can fill. An independent
    /// review found the charge stated over every plan. [`crate::plan::CompiledPlan`] derives
    /// the same figure from its target table, and a test holds the two equal.
    pub fn sample_positioned_fan_out(&self) -> VoiceCount {
        let mut widest = 1_u32;
        for node in &self.nodes {
            if node.scope().is_voice()
                && self.descriptor(node.kind()).is_some_and(|descriptor| {
                    descriptor.controls.iter().any(|spec| {
                        spec.rate == crate::plan::ControlRate::Sample && spec.law.admits_writes()
                    })
                })
            {
                widest = widest.max(self.scope_voice_instances(node.scope()).get());
            }
        }
        VoiceCount::measured(widest)
    }

    /// How many controls a steal's widest expansion writes at one render position: a reset
    /// of every instance step of the taken voice — one per voice-scope node and one per
    /// voice sum — where the plan steals, and one where it does not (ADR-0058).
    ///
    /// Charged beside a note-on's expansion and a write's fan-out; the plan derives the same
    /// figure from its instance groups, and a test holds the two equal.
    pub fn steal_expansion(&self) -> WritesPerNote {
        self.steal_expansion_with_paths(None)
    }

    pub(crate) fn steal_expansion_with_paths(
        &self,
        paths: Option<&crate::latency::PathLatencies>,
    ) -> WritesPerNote {
        if !self.declarations.stealing.steals() {
            return WritesPerNote::GATE_ONLY;
        }
        if self.has_local_voice_groups() {
            let mut widest = 0_u32;
            for group in &self.declarations.voice_groups {
                let scope = ExecutionScope::InstrumentVoice(group.instrument());
                let voice_nodes = self
                    .nodes
                    .iter()
                    .filter(|node| node.scope() == scope && self.descriptor(node.kind()).is_some())
                    .count();
                let sums = self
                    .voice_sum_sources()
                    .iter()
                    .filter_map(|id| self.node(*id))
                    .filter(|node| node.scope() == scope)
                    .fold(0_usize, |total, node| {
                        total.saturating_add(self.output_count(node.id()))
                    });
                let compensated = paths.map_or(0_usize, |latencies| {
                    let latency_edges = latencies.edges();
                    self.edges
                        .iter()
                        .filter(|edge| self.scope_of(edge.to().0) == Some(scope))
                        .filter(|edge| {
                            latency_edges
                                .binary_search_by_key(&edge.id(), |row| row.edge())
                                .ok()
                                .and_then(|at| latency_edges.get(at))
                                .is_some_and(|row| {
                                    row.compensation() != crate::time::FrameCount::ZERO
                                })
                        })
                        .count()
                });
                let stack = self.stack_width(scope);
                let per_group =
                    u32::try_from(voice_nodes.saturating_add(sums).saturating_add(compensated))
                        .unwrap_or(u32::MAX)
                        .saturating_mul(stack);
                widest = widest.max(per_group);
            }
            return WritesPerNote::at_least(widest);
        }
        let voice_nodes = self
            .nodes
            .iter()
            .filter(|node| node.scope().is_voice() && self.descriptor(node.kind()).is_some())
            .count();
        let sums = self.voice_sum_port_count();
        let compensated = paths.map_or(0_usize, |latencies| {
            usize::try_from(latencies.voice_groups()).unwrap_or(usize::MAX)
        });
        let stack = self
            .tunings()
            .iter()
            .map(|t| self.stack_width(t.scope()))
            .max()
            .unwrap_or(1);
        WritesPerNote::at_least(
            u32::try_from(voice_nodes.saturating_add(sums).saturating_add(compensated))
                .unwrap_or(u32::MAX)
                .saturating_mul(stack),
        )
    }

    pub fn voice_instances(&self) -> VoiceCount {
        VoiceCount::measured(self.identity_indices().max(1))
    }

    /// Whether this IR qualifies for instrument-local physical voice expansion (`SOUND-INV-025`).
    #[must_use]
    pub fn has_local_voice_groups(&self) -> bool {
        voice_groups::has_local_voice_groups(self)
    }

    /// Physical instance count for `scope` (`1` for non-voice scopes, the instrument's
    /// granted voice count in grouped plans, and `voice_instances()` otherwise).
    pub fn scope_voice_instances(&self, scope: ExecutionScope) -> VoiceCount {
        voice_groups::scope_instances(self, scope)
    }

    /// The identity partition's size: the sum of every producer's `simultaneous_notes`, and
    /// zero for a plan nothing plays. What the cost model prices — a plan with no producer
    /// prices no voice, though it still renders its voice scope once.
    #[must_use]
    pub fn identity_indices(&self) -> u32 {
        self.declarations
            .note_producers
            .iter()
            .fold(0_u32, |total, producer| {
                total.saturating_add(producer.simultaneous_notes.get())
            })
    }

    /// Whether any node renders in the voice scope, and so is instantiated per voice.
    #[must_use]
    pub fn has_voice_scope(&self) -> bool {
        self.nodes
            .iter()
            .any(|node| node.scope().is_voice() && node.kind().is_source())
    }

    /// How many **state** records the plan schedules: a node with a kernel once per instance
    /// of its scope — `scope_voice_instances` for voice scopes, one otherwise — plus what the
    /// compiler inserted. This is what the renderer keeps one state, one control run and one
    /// buffer run per.
    pub fn state_records(&self, inserted: u64) -> RecordCount {
        let scheduled = self
            .nodes
            .iter()
            .filter(|node| node.kind().is_source())
            .fold(0_u64, |total, node| {
                total.saturating_add(u64::from(self.scope_voice_instances(node.scope()).get()))
            });
        RecordCount::measured(u32::try_from(scheduled.saturating_add(inserted)).unwrap_or(u32::MAX))
    }

    /// How many **prepared** records the plan holds: a node with a kernel once, whatever
    /// its scope — prepared data is shared by every instance and cloned by none — plus what
    /// the compiler inserted.
    ///
    /// Every row and allocation that is *per scheduled record* is over this one figure,
    /// so a caller that counted nodes instead would over-report by exactly the outputs.
    pub fn scheduled_records(&self, inserted: u64) -> RecordCount {
        let scheduled = self
            .nodes
            .iter()
            .filter(|node| node.kind().is_source())
            .count() as u64;
        // Saturating rather than checked: a plan with more than four billion records is
        // refused by `max_nodes` long before this, and the report's job at that point is
        // to state an amount that is certainly over the limit rather than to fail.
        RecordCount::measured(u32::try_from(scheduled.saturating_add(inserted)).unwrap_or(u32::MAX))
    }

    fn aggregate_bytes(
        &self,
        per_node: u64,
        payload: impl Fn(IrNodeKind) -> u64,
        inserted: u64,
    ) -> (PreparedBytes, IrObject) {
        let records = u64::from(self.scheduled_records(inserted).get());
        let total = records.saturating_mul(per_node);
        let mut dominant = (0_u64, IrObject::Plan);
        for node in &self.nodes {
            let bytes = payload(node.kind());
            if bytes > dominant.0 {
                dominant = (bytes, IrObject::Node(node.id()));
            }
        }
        (PreparedBytes::measured(total), dominant.1)
    }

    /// The largest number of edges leaving one output port, and that port.
    ///
    /// Sorted and counted in runs rather than compared pairwise. The naive form is
    /// quadratic in the edge count, and `max_edges` defaults to 65 536 — a compiler
    /// that takes four billion comparisons to reject a plan is not a compiler that
    /// gets used.
    pub fn peak_fan_out(&self) -> (crate::quantities::FanOut, IrObject) {
        self.resources.peak_fan_out()
    }

    /// The script work this plan performs per quantum, and the program that
    /// contributes most.
    ///
    /// Reported, never budgeted: no threshold is attached until Phase 7 measures a
    /// per-instruction cost.
    pub fn script_instructions_per_quantum(&self) -> (ScriptWorkPerQuantum, IrObject) {
        let mut total = 0_u64;
        let mut dominant = (0_u64, IrObject::Plan);
        for program in &self.declarations.programs {
            // In `u64`, because this is a product of two separately admissible `u32`s: a
            // 256-instruction program evaluated `u32::MAX` times is over a trillion
            // instructions, and saturating at `u32::MAX` would understate it by three
            // orders of magnitude while looking exact.
            let work = u64::from(program.instructions().get())
                .saturating_mul(u64::from(program.evaluations_per_quantum()));
            total = total.saturating_add(work);
            if work > dominant.0 {
                dominant = (work, IrObject::Program(program.id()));
            }
        }
        (ScriptWorkPerQuantum::measured(total), dominant.1)
    }

    /// The predicted median cost of one quantum, as a fraction of its real-time
    /// budget.
    ///
    /// For declaration-only plans (`nodes.is_empty()`), this preserves EVD-0003's
    /// voice-only slope (1.173 ms/s/voice + 0.428 ms/s at 44.1 kHz). For executable
    /// graphs, it prices every scheduled node by its effective physical instance count
    /// (`scope_voice_instances`, reflecting local voice layouts when qualified), its
    /// oversampling factor (`scope_rate`), its DSP kernel characteristics (oscillator
    /// unison lanes and anti-aliasing mode, filter model, drive and key tracking,
    /// sampler playback, and channel/bus/master effects), plus modulation edges and
    /// script instruction work, calibrated against V2 release measurements at 48 kHz.
    ///
    /// Scales linearly with `sample_rate` as `HOST-INV-011` requires. Remains strictly
    /// advisory (`HOST-INV-015`): it may warn; it may not refuse admission.
    pub fn predicted_quantum_cost_ratio(
        &self,
        sample_rate: crate::quantities::SampleRate,
    ) -> Option<CostRatio> {
        /// Milliseconds of CPU per second of rendered audio, per voice (EVD-0003).
        const MS_PER_SECOND_PER_VOICE: f32 = 1.173;
        /// Fixed milliseconds of CPU per second of rendered audio (EVD-0003).
        const MS_PER_SECOND_FIXED: f32 = 0.428;
        /// Reference sample rate for EVD-0003 declaration-only scaling.
        const EVD_0003_HZ: f32 = 44_100.0;
        /// Reference sample rate for calibrated V2 node-graph weights.
        const V2_CALIBRATED_HZ: f64 = 48_000.0;
        /// Fixed per-plan scheduling/carry overhead at 48 kHz (ms CPU per second of audio).
        const V2_FIXED_MS_PER_SECOND: f64 = 0.5;
        /// Per-modulation-edge prepass overhead per physical target instance at 48 kHz
        /// (ms CPU per second of audio).
        const MODULATION_EDGE_MS_PER_SECOND: f64 = 0.04;
        /// Per-delayed-modulation capture overhead per physical source instance at 48 kHz
        /// (ms CPU per second of audio).
        const DELAYED_CAPTURE_MS_PER_SECOND: f64 = 0.02;
        /// Per-script-instruction-per-quantum overhead at 48 kHz (ms CPU per second of audio).
        const SCRIPT_INSN_MS_PER_SECOND: f64 = 0.002;

        let voices = self.identity_indices();
        if voices == 0 && self.nodes.is_empty() {
            return CostRatio::measured(0.0).ok();
        }
        let has_dsp_nodes = self.nodes.iter().any(|node| node.kind().is_source());
        if !has_dsp_nodes {
            let cost_ms = MS_PER_SECOND_PER_VOICE.mul_add(voices as f32, MS_PER_SECOND_FIXED);
            let ratio = cost_ms / 1_000.0 * (sample_rate.as_f32() / EVD_0003_HZ);
            return CostRatio::measured(ratio).ok();
        }

        let mut total_ms = V2_FIXED_MS_PER_SECOND;
        for node in &self.nodes {
            if !node.kind().is_source() {
                continue;
            }
            let instances = f64::from(self.scope_voice_instances(node.scope()).get());
            let oversample = f64::from(self.scope_rate(node.scope()).multiplier());
            total_ms += Self::node_cpu_ms_per_second(node.kind()) * instances * oversample;
        }
        for modulation in &self.modulations {
            let target_instances = self
                .scope_of(modulation.target().0)
                .map_or(1_u32, |scope| self.scope_voice_instances(scope).get());
            total_ms += f64::from(target_instances) * MODULATION_EDGE_MS_PER_SECOND;
            if let IrModulationSource::Signal {
                node,
                timing: ModulationTiming::PreviousQuantum,
                ..
            } = modulation.source_kind()
            {
                let source_instances = self
                    .scope_of(node)
                    .map_or(1_u32, |scope| self.scope_voice_instances(scope).get());
                total_ms += f64::from(source_instances) * DELAYED_CAPTURE_MS_PER_SECOND;
            }
        }
        let (script_work, _) = self.script_instructions_per_quantum();
        total_ms += (script_work.get() as f64) * SCRIPT_INSN_MS_PER_SECOND;

        let ratio = (total_ms / 1_000.0) * (f64::from(sample_rate.as_f32()) / V2_CALIBRATED_HZ);
        if !ratio.is_finite() || ratio > f64::from(f32::MAX) {
            return None;
        }
        #[allow(clippy::cast_possible_truncation)]
        CostRatio::measured(ratio as f32).ok()
    }

    /// Calibrated V2 release CPU cost per physical node instance at 1× 48 kHz, in
    /// milliseconds of CPU per second of rendered audio (advisory model, `HOST-INV-015`).
    fn node_cpu_ms_per_second(kind: IrNodeKind) -> f64 {
        match kind {
            IrNodeKind::Oscillator { settings } => {
                let lanes = f64::from(settings.unison_voices.as_u8());
                let per_lane = match settings.waveform {
                    crate::voice::OscillatorWaveform::DsfSaw => 0.95,
                    crate::voice::OscillatorWaveform::Sine => 0.65,
                    _ => match settings.anti_alias {
                        crate::voice::OscillatorAntiAlias::MinBlep => 0.75,
                        crate::voice::OscillatorAntiAlias::PolyBlep => 0.45,
                        crate::voice::OscillatorAntiAlias::Raw => 0.30,
                    },
                };
                0.25 + lanes * per_lane
            }
            IrNodeKind::MultimodeFilter { settings } => {
                let base = match settings.model {
                    crate::voice::FilterModel::Standard => 0.35,
                    crate::voice::FilterModel::Fluid => 0.75,
                    crate::voice::FilterModel::Screamer => 0.85,
                    crate::voice::FilterModel::Acid => 0.90,
                    crate::voice::FilterModel::Karlsen => 0.95,
                };
                let drive = if settings.drive.as_f32() > 1.0 {
                    0.80
                } else {
                    0.0
                };
                let key_track = if settings.key_tracking.as_f32() > 0.0 {
                    0.08
                } else {
                    0.0
                };
                base + drive + key_track
            }
            IrNodeKind::Sampler { .. } | IrNodeKind::NoteSampler { .. } => 0.55,
            IrNodeKind::Sine { .. } | IrNodeKind::Saw { .. } | IrNodeKind::SubOscillator { .. } => {
                0.30
            }
            IrNodeKind::Filter { .. } => 0.35,
            IrNodeKind::Wavetable { .. }
            | IrNodeKind::MathOscillator { .. }
            | IrNodeKind::SidOscillator { .. }
            | IrNodeKind::ChaoticOsc { .. }
            | IrNodeKind::FractalOsc { .. }
            | IrNodeKind::LadderFilter { .. }
            | IrNodeKind::FormantFilter { .. }
            | IrNodeKind::BodyResonance { .. }
            | IrNodeKind::AmFormant { .. } => 0.85,
            IrNodeKind::VocalTract { .. }
            | IrNodeKind::VoiceSynth { .. }
            | IrNodeKind::Fof { .. }
            | IrNodeKind::AdditiveOsc { .. }
            | IrNodeKind::GranularOsc { .. }
            | IrNodeKind::PadSynth { .. }
            | IrNodeKind::LaSynth { .. }
            | IrNodeKind::Fooglers { .. }
            | IrNodeKind::ModalResonator { .. } => 1.50,
            other => Self::effect_or_utility_cpu_ms_per_second(other),
        }
    }

    fn effect_or_utility_cpu_ms_per_second(kind: IrNodeKind) -> f64 {
        match kind {
            IrNodeKind::Convolver { .. } => 6.0,
            IrNodeKind::Reverb { .. }
            | IrNodeKind::EnsembleChorus { .. }
            | IrNodeKind::Chorus { .. }
            | IrNodeKind::ShimmerReverb { .. }
            | IrNodeKind::ReverseGateReverb { .. }
            | IrNodeKind::GranularFx { .. }
            | IrNodeKind::PhaseVocoder { .. }
            | IrNodeKind::SpectralBlur { .. }
            | IrNodeKind::Vocoder { .. } => 2.5,
            IrNodeKind::Distortion { .. }
            | IrNodeKind::HardClipDistortion { .. }
            | IrNodeKind::TubeDistortion { .. }
            | IrNodeKind::FoldbackDistortion { .. }
            | IrNodeKind::BitcrushDistortion { .. }
            | IrNodeKind::VariableDistortion { .. }
            | IrNodeKind::Waveshaper { .. }
            | IrNodeKind::Phaser { .. }
            | IrNodeKind::Univibe { .. }
            | IrNodeKind::Flanger { .. }
            | IrNodeKind::TransientShaper { .. }
            | IrNodeKind::CrossoverSplitter { .. }
            | IrNodeKind::FrequencyShifter { .. }
            | IrNodeKind::BbdDelay { .. }
            | IrNodeKind::Delay { .. }
            | IrNodeKind::Eq { .. }
            | IrNodeKind::TiltEq { .. }
            | IrNodeKind::Limiter { .. }
            | IrNodeKind::Compressor { .. }
            | IrNodeKind::MidSide { .. } => 1.5,
            IrNodeKind::Script { .. }
            | IrNodeKind::AudioScript { .. }
            | IrNodeKind::NoteScript { .. } => 0.35,
            IrNodeKind::Noise { .. }
            | IrNodeKind::MechanicalNoise { .. }
            | IrNodeKind::Lfo { .. }
            | IrNodeKind::Mseg { .. }
            | IrNodeKind::DriftGenerator { .. }
            | IrNodeKind::RingMod { .. }
            | IrNodeKind::KineticModulator { .. }
            | IrNodeKind::BeatDetector { .. }
            | IrNodeKind::PitchTracker { .. }
            | IrNodeKind::EnvelopeFollower { .. }
            | IrNodeKind::Euclidean { .. }
            | IrNodeKind::RandomGates { .. }
            | IrNodeKind::TuringMachine { .. }
            | IrNodeKind::SpatialPanner { .. }
            | IrNodeKind::KeyboardPanner { .. }
            | IrNodeKind::VectorMixer { .. } => 0.25,
            IrNodeKind::Envelope { .. }
            | IrNodeKind::AuxEnvelope { .. }
            | IrNodeKind::VoiceAmplifier { .. }
            | IrNodeKind::Amplifier
            | IrNodeKind::VoiceOutput { .. }
            | IrNodeKind::Mixer { .. }
            | IrNodeKind::ControlMixer { .. } => 0.14,
            IrNodeKind::Balance { .. }
            | IrNodeKind::Trim { .. }
            | IrNodeKind::MasterGain { .. }
            | IrNodeKind::Channel { .. }
            | IrNodeKind::Send { .. }
            | IrNodeKind::PostFaderSend { .. }
            | IrNodeKind::VelocityScaler { .. }
            | IrNodeKind::StereoVelocityScaler { .. }
            | IrNodeKind::LaneGate { .. }
            | IrNodeKind::Gain { .. }
            | IrNodeKind::SoftClip
            | IrNodeKind::HardClamp
            | IrNodeKind::Mix
            | IrNodeKind::MonoSum
            | IrNodeKind::ControlSum
            | IrNodeKind::StereoToMono
            | IrNodeKind::Latency { .. }
            | IrNodeKind::FeedbackDelay
            | IrNodeKind::Monitor
            | IrNodeKind::StereoMonitor
            | IrNodeKind::AudioInput { .. }
            | IrNodeKind::Silence
            | IrNodeKind::Constant { .. }
            | IrNodeKind::ControlConstant { .. }
            | IrNodeKind::TransportClock { .. }
            | IrNodeKind::Impulse { .. }
            | IrNodeKind::Controller { .. }
            | IrNodeKind::NoteSource { .. }
            | IrNodeKind::Output
            | IrNodeKind::Oscillator { .. }
            | IrNodeKind::MultimodeFilter { .. }
            | IrNodeKind::Sampler { .. }
            | IrNodeKind::NoteSampler { .. }
            | IrNodeKind::Sine { .. }
            | IrNodeKind::Saw { .. }
            | IrNodeKind::SubOscillator { .. }
            | IrNodeKind::Filter { .. }
            | IrNodeKind::Wavetable { .. }
            | IrNodeKind::MathOscillator { .. }
            | IrNodeKind::SidOscillator { .. }
            | IrNodeKind::ChaoticOsc { .. }
            | IrNodeKind::FractalOsc { .. }
            | IrNodeKind::LadderFilter { .. }
            | IrNodeKind::FormantFilter { .. }
            | IrNodeKind::BodyResonance { .. }
            | IrNodeKind::AmFormant { .. }
            | IrNodeKind::VocalTract { .. }
            | IrNodeKind::VoiceSynth { .. }
            | IrNodeKind::Fof { .. }
            | IrNodeKind::AdditiveOsc { .. }
            | IrNodeKind::GranularOsc { .. }
            | IrNodeKind::PadSynth { .. }
            | IrNodeKind::LaSynth { .. }
            | IrNodeKind::Fooglers { .. }
            | IrNodeKind::ModalResonator { .. } => 0.08,
        }
    }
}

/// Assembles a [`GraphIr`], refusing a plan that cannot be read.
#[must_use]
pub struct GraphIrBuilder {
    nodes: Vec<IrNode>,
    edges: Vec<IrEdge>,
    declarations: PlanDeclarations,
    tunings: Vec<ScopeTuning>,
    samples: Vec<PreparedSample>,
    maps: Vec<SampleMap>,
    modulations: Vec<IrModulation>,
    scripts: Vec<crate::script::ScriptProgram>,
    next_edge: u32,
    next_modulation: u32,
    storage: Option<IrStorageShape>,
    fault: Option<IrStorageError>,
}

impl GraphIrBuilder {
    fn with_storage(shape: IrStorageShape) -> Result<Self, IrStorageError> {
        let _quote = IrStorageQuote::for_shape(shape)?;
        Ok(Self {
            nodes: storage::reserve(shape.nodes.get(), "builder nodes")?,
            edges: storage::reserve(shape.edges.get(), "builder edges")?,
            declarations: PlanDeclarations::default(),
            tunings: storage::reserve(shape.tunings.get(), "builder tunings")?,
            samples: storage::reserve(shape.samples.get(), "builder samples")?,
            maps: storage::reserve(shape.maps.get(), "builder maps")?,
            modulations: storage::reserve(shape.modulations.get(), "builder modulations")?,
            scripts: storage::reserve(shape.scripts.get(), "builder Scripts")?,
            next_edge: 0,
            next_modulation: 0,
            storage: Some(shape),
            fault: None,
        })
    }
    /// Whether the lowered graph needs the project tempo at render time.
    pub fn needs_delay_clock(&self) -> bool {
        self.nodes.iter().any(|node| {
            matches!(
                node.kind(),
                IrNodeKind::Delay {
                    sync_division: Some(_),
                    ..
                } | IrNodeKind::Lfo {
                    tempo_sync: Some(_),
                    ..
                } | IrNodeKind::TransportClock { .. }
                    | IrNodeKind::Euclidean { .. }
                    | IrNodeKind::RandomGates { .. }
                    | IrNodeKind::TuringMachine { .. }
            )
        })
    }
    fn actual_shape(&self) -> IrStorageShape {
        let entries = IrStorageEntries::new;
        IrStorageShape {
            nodes: entries(self.nodes.len()),
            edges: entries(self.edges.len()),
            tunings: entries(self.tunings.len()),
            samples: entries(self.samples.len()),
            maps: entries(self.maps.len()),
            modulations: entries(self.modulations.len()),
            scripts: entries(self.scripts.len()),
            declared_programs: entries(self.declarations.programs.len()),
        }
    }

    /// Install an immutable script and its signal dependency edges.
    pub fn script(mut self, program: crate::script::ScriptProgram, scope: ExecutionScope) -> Self {
        let reference = crate::script::ScriptRef::new(self.scripts.len());
        let id = program.node();
        let mut node = IrNode::new(
            id,
            match program.domain() {
                crate::script::ScriptDomain::Control => IrNodeKind::Script { program: reference },
                crate::script::ScriptDomain::Note => IrNodeKind::NoteScript { program: reference },
                crate::script::ScriptDomain::Audio(_) => {
                    IrNodeKind::AudioScript { program: reference }
                }
            },
            scope,
        );
        node.logical_identity = program
            .canonical_identity()
            .map(crate::script::CanonicalScriptIdentity::node);
        storage::record(
            &mut self.nodes,
            node,
            "builder nodes",
            self.storage.is_some(),
            &mut self.fault,
        );
        for (port, (source, source_port, domain, _)) in program.signals().enumerate() {
            self = self.connect(
                (source, source_port),
                (id, PortId::new(u16::try_from(port).unwrap_or(u16::MAX))),
                domain,
            );
        }
        storage::record(
            &mut self.scripts,
            program,
            "builder Scripts",
            self.storage.is_some(),
            &mut self.fault,
        );
        self
    }

    /// Add a node.
    pub fn node(mut self, id: NodeId, kind: IrNodeKind, scope: ExecutionScope) -> Self {
        storage::record(
            &mut self.nodes,
            IrNode::new(id, kind, scope),
            "builder nodes",
            self.storage.is_some(),
            &mut self.fault,
        );
        self
    }

    /// Install an authored node with its full identity, independently of its IR address.
    pub fn logical_node(
        mut self,
        id: NodeId,
        identity: crate::logical::LogicalNodeIdentity,
        kind: IrNodeKind,
        scope: ExecutionScope,
    ) -> Self {
        let mut node = IrNode::new(id, kind, scope);
        node.logical_identity = Some(identity);
        storage::record(
            &mut self.nodes,
            node,
            "builder nodes",
            self.storage.is_some(),
            &mut self.fault,
        );
        self
    }

    /// Install a compiler-created stage with explicit full owner/role identity.
    /// This label does not qualify its kernel, scope, owner role or parameter law.
    pub fn derived_node(
        mut self,
        id: NodeId,
        identity: crate::logical::DerivedNodeIdentity,
        kind: IrNodeKind,
        scope: ExecutionScope,
    ) -> Self {
        let mut node = IrNode::new(id, kind, scope);
        node.derived_identity = Some(identity);
        storage::record(
            &mut self.nodes,
            node,
            "builder nodes",
            self.storage.is_some(),
            &mut self.fault,
        );
        self
    }

    /// State the tuning one execution scope resolves its keys through.
    ///
    /// Declaring a second one for the same scope refuses at [`Self::build`] rather than
    /// overwriting: `SOUND-INV-021` requires one prepared value per scope, and silently
    /// keeping the last of two would decide by declaration order which scale a plan sounds
    /// in.
    pub fn tuning(mut self, scope: ExecutionScope, tuning: PreparedTuning) -> Self {
        storage::record(
            &mut self.tunings,
            ScopeTuning::new(scope, tuning),
            "builder tunings",
            self.storage.is_some(),
            &mut self.fault,
        );
        self
    }

    /// State the tuning and instrument-level pitch glide duration for one execution scope
    /// (ADR-0104 Stage 7).
    pub fn tuning_with_glide(
        self,
        scope: ExecutionScope,
        tuning: PreparedTuning,
        glide: crate::quantities::Seconds,
    ) -> Self {
        self.instrument_scope(
            scope,
            tuning,
            glide,
            crate::oversampling::InstrumentRate::Base,
        )
    }

    /// Declare the tuning, glide and processing rate of one instrument's voice graph.
    pub fn instrument_scope(
        self,
        scope: ExecutionScope,
        tuning: PreparedTuning,
        glide: crate::quantities::Seconds,
        rate: crate::oversampling::InstrumentRate,
    ) -> Self {
        self.instrument_performance(scope, tuning, glide, rate, VoiceAllocation::Polyphonic)
    }

    pub fn instrument_performance(
        mut self,
        scope: ExecutionScope,
        tuning: PreparedTuning,
        glide: crate::quantities::Seconds,
        rate: crate::oversampling::InstrumentRate,
        allocation: VoiceAllocation,
    ) -> Self {
        storage::record(
            &mut self.tunings,
            ScopeTuning {
                scope,
                tuning,
                glide,
                rate,
                allocation,
            },
            "builder tunings",
            self.storage.is_some(),
            &mut self.fault,
        );
        self
    }

    /// Add a prepared sample. Its [`crate::sample::SampleRef`] is its position: the first
    /// sample added is `SampleRef::new(0)`, as an edge's id is its position in the order
    /// the edges were connected.
    pub fn sample(mut self, sample: PreparedSample) -> Self {
        storage::record(
            &mut self.samples,
            sample,
            "builder samples",
            self.storage.is_some(),
            &mut self.fault,
        );
        self
    }

    /// Add a sample map. Its [`SampleMapRef`] is its position, as a sample's is.
    pub fn sample_map(mut self, map: SampleMap) -> Self {
        storage::record(
            &mut self.maps,
            map,
            "builder maps",
            self.storage.is_some(),
            &mut self.fault,
        );
        self
    }

    /// Connect one node's output port to another's input port.
    pub fn connect(
        mut self,
        from: (NodeId, PortId),
        to: (NodeId, PortId),
        domain: SignalDomain,
    ) -> Self {
        storage::record(
            &mut self.edges,
            IrEdge::new(EdgeId::new(self.next_edge), from, to, domain),
            "builder edges",
            self.storage.is_some(),
            &mut self.fault,
        );
        self.next_edge = self.next_edge.saturating_add(1);
        self
    }

    /// Feed one node's control-domain output into another node's parameter at a depth
    /// (`SOUND-INV-027`). Its [`ModulationId`] is its position in the order the edges were
    /// connected, as an edge's is.
    pub fn modulate(
        self,
        source: (NodeId, PortId),
        target: (NodeId, ParameterId),
        depth: ModulationDepth,
    ) -> Self {
        self.modulate_with_timing(source, target, depth, ModulationTiming::CurrentQuantum)
    }

    /// Feed one node's control-domain output into another node's parameter under an explicit
    /// timing rule (`CurrentQuantum` pre-pass vs `PreviousQuantum` 1Q capture).
    pub fn modulate_with_timing(
        mut self,
        source: (NodeId, PortId),
        target: (NodeId, ParameterId),
        depth: ModulationDepth,
        timing: ModulationTiming,
    ) -> Self {
        storage::record(
            &mut self.modulations,
            IrModulation {
                id: ModulationId::new(self.next_modulation),
                source: IrModulationSource::Signal {
                    node: source.0,
                    port: source.1,
                    timing,
                },
                target,
                depth,
            },
            "builder modulations",
            self.storage.is_some(),
            &mut self.fault,
        );
        self.next_modulation = self.next_modulation.saturating_add(1);
        self
    }

    /// Feed a declared parameter's scalar layer (`Base`, `Automated`, `PreviousResolved`)
    /// into another node's parameter at a depth (`SOUND-INV-027`, ADR-0104 Stage 8).
    pub fn modulate_from_parameter(
        mut self,
        source: (NodeId, ParameterId),
        read: crate::script::ParameterRead,
        target: (NodeId, ParameterId),
        depth: ModulationDepth,
    ) -> Self {
        storage::record(
            &mut self.modulations,
            IrModulation {
                id: ModulationId::new(self.next_modulation),
                source: IrModulationSource::Parameter {
                    node: source.0,
                    parameter: source.1,
                    read,
                },
                target,
                depth,
            },
            "builder modulations",
            self.storage.is_some(),
            &mut self.fault,
        );
        self.next_modulation = self.next_modulation.saturating_add(1);
        self
    }

    /// Replace what the plan declares it needs.
    pub fn declaring(mut self, declarations: PlanDeclarations) -> Self {
        if self.fault.is_some() {
            return self;
        }
        if self
            .storage
            .is_some_and(|shape| declarations.programs.len() > shape.declared_programs.get())
        {
            self.fault = Some(IrStorageError::Capacity("declared Script work"));
            return self;
        }
        self.declarations = declarations;
        self
    }

    /// Finish, or say why the plan cannot be read.
    ///
    /// Sorted fixed indexes preserve the original insertion-error order. Cold validation
    /// scratch is quoted independently of nested caller-owned resources. A fixed builder
    /// returns its first sticky storage failure before constructing any graph.
    pub fn build(mut self) -> Result<GraphIr, IrError> {
        if let Some(error) = self.fault {
            return Err(error.into());
        }
        let shape = self.storage.unwrap_or_else(|| self.actual_shape());
        let mut workspace = storage::Workspace::new(shape)?;
        if !self.scripts.is_empty() {
            for program in std::mem::take(&mut self.declarations.programs) {
                storage::push(&mut workspace.programs, program, "normalized Script work")?;
            }
            self.declarations.programs = std::mem::take(&mut workspace.programs);
        }
        let voices = self
            .declarations
            .note_producers
            .iter()
            .fold(0u32, |count, producer| {
                count.saturating_add(producer.simultaneous_notes.get())
            })
            .max(1);
        let grouped = !self.declarations.voice_groups.is_empty()
            && !self.declarations.voice_group_grants.is_empty();
        for program in &self.scripts {
            let scope = self
                .nodes
                .iter()
                .find(|node| node.id() == program.node())
                .map_or(ExecutionScope::Global, |node| node.scope());
            let instances = if !scope.is_voice() {
                1
            } else if let ExecutionScope::InstrumentVoice(instrument) = scope
                && grouped
            {
                self.declarations
                    .voice_group_grants
                    .iter()
                    .filter(|grant| grant.instrument() == instrument)
                    .fold(0_u32, |total, grant| {
                        total.saturating_add(grant.notes().get())
                    })
                    .max(1)
            } else {
                voices
            };
            let rate = self
                .tunings
                .iter()
                .find(|entry| entry.scope() == scope)
                .map_or(crate::oversampling::InstrumentRate::Base, |entry| {
                    entry.rate
                });
            self.declarations
                .programs
                .retain(|declared| declared.id() != program.work().id());
            let instances = if program.domain() == crate::script::ScriptDomain::Note {
                self.declarations
                    .authored_sources
                    .iter()
                    .fold(0_u32, |total, source| {
                        total.saturating_add(source.destination_occupancy.get() / 2)
                    })
            } else {
                instances
            };
            storage::push(
                &mut self.declarations.programs,
                program.work_for(instances, rate),
                "normalized Script work",
            )?;
        }
        workspace.prepare_kinds(&self.nodes)?;
        for (position, program) in self.scripts.iter().enumerate() {
            if let Some(identity) = program.canonical_identity() {
                storage::push(
                    &mut workspace.logical_scripts,
                    storage::IdentityEntry {
                        key: identity.node(),
                        node: program.node(),
                        position,
                    },
                    "logical Scripts",
                )?;
            }
        }
        if let Some((identity, first, second)) =
            storage::first_duplicate(&mut workspace.logical_scripts)
        {
            return Err(IrError::DuplicateLogicalScript {
                identity,
                first,
                second,
            });
        }
        for (position, node) in self.nodes.iter().enumerate() {
            if let Some(identity) = node.derived_identity() {
                storage::push(
                    &mut workspace.derived,
                    storage::IdentityEntry {
                        key: identity,
                        node: node.id(),
                        position,
                    },
                    "derived identities",
                )?;
            }
        }
        if let Some((_, first, second)) = storage::first_duplicate(&mut workspace.derived) {
            return Err(IrError::DuplicateDerivedNode { first, second });
        }
        for (position, node) in self.nodes.iter().enumerate() {
            if let Some(identity) = node.logical_identity() {
                storage::push(
                    &mut workspace.logical_nodes,
                    storage::IdentityEntry {
                        key: identity,
                        node: node.id(),
                        position,
                    },
                    "logical identities",
                )?;
            }
        }
        if let Some((identity, first, second)) =
            storage::first_duplicate(&mut workspace.logical_nodes)
        {
            return Err(IrError::DuplicateLogicalNode {
                identity,
                first,
                second,
            });
        }
        for node in &self.nodes {
            if let IrNodeKind::Script { program }
            | IrNodeKind::AudioScript { program }
            | IrNodeKind::NoteScript { program } = node.kind()
                && !self.scripts.get(program.index()).is_some_and(|program| {
                    program.node() == node.id()
                        && program
                            .canonical_identity()
                            .map(crate::script::CanonicalScriptIdentity::node)
                            == node.logical_identity()
                        && matches!(
                            (node.kind(), program.domain()),
                            (
                                IrNodeKind::Script { .. },
                                crate::script::ScriptDomain::Control
                            ) | (
                                IrNodeKind::AudioScript { .. },
                                crate::script::ScriptDomain::Audio(_)
                            ) | (
                                IrNodeKind::NoteScript { .. },
                                crate::script::ScriptDomain::Note
                            )
                        )
                })
            {
                return Err(IrError::ScriptResource { node: node.id() });
            }
        }
        for program in &self.scripts {
            for (input, span) in program.inputs.iter().zip(&program.spans) {
                if let crate::script::ProgramInput::External(
                    crate::script::ScriptSource::Signal { node, .. }
                    | crate::script::ScriptSource::AudioSignal { node, .. }
                    | crate::script::ScriptSource::Parameter { node, .. },
                ) = input
                    && workspace.kind(*node).is_none()
                {
                    return Err(IrError::ScriptBinding {
                        node: program.node(),
                        span: *span,
                        reason: crate::script::ScriptBindingFault::MissingNode {
                            source_node: *node,
                        },
                    });
                }
            }
        }
        for edge in &self.edges {
            let (source_id, _) = edge.from();
            let (target_id, _) = edge.to();
            let source = workspace.kind(source_id).ok_or(IrError::UnknownNode {
                edge: edge.id(),
                node: source_id,
            })?;
            if workspace.kind(target_id).is_none() {
                return Err(IrError::UnknownNode {
                    edge: edge.id(),
                    node: target_id,
                });
            }
            if !source.is_source() {
                return Err(IrError::NotASource {
                    edge: edge.id(),
                    node: source_id,
                });
            }
        }
        for modulation in &self.modulations {
            let source_id = modulation.source_kind().node();
            let (target_id, _) = modulation.target();
            let source = workspace
                .kind(source_id)
                .ok_or(IrError::UnknownModulationNode {
                    modulation: modulation.id(),
                    node: source_id,
                })?;
            if workspace.kind(target_id).is_none() {
                return Err(IrError::UnknownModulationNode {
                    modulation: modulation.id(),
                    node: target_id,
                });
            }
            if matches!(modulation.source_kind(), IrModulationSource::Signal { .. })
                && !source.is_source()
            {
                return Err(IrError::ModulationNotFromASource {
                    modulation: modulation.id(),
                    node: source_id,
                });
            }
        }
        for (index, entry) in self.tunings.iter().enumerate() {
            if self.tunings[..index]
                .iter()
                .any(|earlier| earlier.scope() == entry.scope())
            {
                return Err(IrError::DuplicateScopeTuning {
                    scope: entry.scope(),
                });
            }
        }
        // ADR-0026: every zone names a sample the plan holds and plays a region inside it,
        // and every sampler names a map the plan holds. Checked here, where the tables
        // are, so a prepared record never carries a region the sample cannot serve.
        for (map_index, map) in self.maps.iter().enumerate() {
            let map_ref = SampleMapRef::new(u32::try_from(map_index).unwrap_or(u32::MAX));
            for (zone_index, zone) in map.zones().iter().enumerate() {
                let Some(sample) = self.samples.get(zone.sample().index()) else {
                    return Err(IrError::UnknownSample {
                        map: map_ref,
                        zone: zone_index,
                        sample: zone.sample(),
                    });
                };
                if zone.region().end() > sample.frame_count() {
                    return Err(IrError::RegionOutsideSample {
                        map: map_ref,
                        zone: zone_index,
                        end: zone.region().end(),
                        frames: sample.frame_count(),
                    });
                }
                if let Some(loop_region) = zone.loop_region()
                    && (loop_region.start() < zone.region().start()
                        || loop_region.end() > zone.region().end())
                {
                    return Err(IrError::LoopOutsideRegion {
                        map: map_ref,
                        zone: zone_index,
                        start: loop_region.start(),
                        end: loop_region.end(),
                        region_start: zone.region().start(),
                        region_end: zone.region().end(),
                    });
                }
            }
        }
        for node in &self.nodes {
            if let IrNodeKind::Sampler { map, .. } | IrNodeKind::NoteSampler { map, .. } =
                node.kind()
                && self.maps.get(map.index()).is_none()
            {
                return Err(IrError::UnknownSampleMap {
                    node: node.id(),
                    map,
                });
            }
        }
        let prepass_nodes = workspace.prepass(&self.edges, &self.modulations)?;
        let graph = GraphIr {
            resources: resources::Resources::default(),
            prepass_nodes,
            nodes: self.nodes,
            edges: self.edges,
            declarations: self.declarations,
            tunings: self.tunings,
            samples: self.samples,
            maps: self.maps,
            modulations: self.modulations,
            scripts: self.scripts,
        };
        graph.with_resource_analysis(shape).map_err(IrError::from)
    }
}

#[cfg(test)]
mod tests;
