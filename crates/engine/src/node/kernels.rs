//! The node kernels: the per-quantum work, and everything the render loop calls out to.
//!
//! ADR-0004 is what
//! this file implements. A node kind contributes one free function with a single
//! signature — prepared data, mutable state, and the arena slots it was assigned — and
//! the compiler resolves it to a function pointer once, at admission. The render loop
//! walks a schedule and calls through that pointer, so **adding a node adds no control
//! flow**: it adds a kernel here and a registry entry in [`super`].
//!
//! # Why this file is part of the checked region
//!
//! `tests/render_loop_purity.rs` scans `src/render/hot.rs` *and this file*, under the
//! same rules. ADR-0004 requires that every callee reachable from the loop be
//! enumerable from source, and a dispatch that reached code the scan could not see would
//! cost the phase its real-time guarantee rather than merely some inlining. The callee
//! set is the registry, the registry names functions defined here, and a test asserts
//! both halves.
//!
//! Nothing here may allocate, lock, perform I/O, log, or panic. A kernel handed prepared
//! data or state of the wrong variant returns without writing rather than asserting:
//! admission pairs the two, so a mismatch is a compiler defect, and the audio thread is
//! the one place that cannot report it.

use crate::controller::BipolarValue;
use crate::dsp_math;
use crate::plan::{BufferRegion, InputBinding, NodeStep};
use crate::quantities::{
    Amplitude, ChannelLayout, CutoffFrequency, DelayFeedback, DelayTime, Gain, Hertz,
    NormalizedValue, ParameterValue, Resonance, SampleRate, Seconds, SegmentFrames, Velocity,
};
use crate::sample::{PreparedSample, SUSTAIN_FADE_FRAMES, SamplerPlayMode};
use crate::time::{PlanPosition, QuantumOffset};

/// How many inputs one kernel may be handed.
///
/// A bound rather than a guess: the binding below hands out one mutable and up to this
/// many shared borrows of one arena, and doing that without aliasing needs a fixed
/// number of them. Raising it is a deliberate change to the kernel signature.
pub const MAX_INPUTS: usize = perty_script::MAX_SOURCES;

/// Maximum number of secondary independently routed output buffers per node.
pub const MAX_AUXILIARY_OUTPUTS: usize = 3;

/// Fill the first two input bindings for native nodes.
pub(crate) const fn pair_inputs(
    first: Option<crate::plan::BufferSlot>,
    second: Option<crate::plan::BufferSlot>,
) -> [Option<crate::plan::BufferSlot>; MAX_INPUTS] {
    let mut inputs = [None; MAX_INPUTS];
    inputs[0] = first;
    inputs[1] = second;
    inputs
}

/// The one kernel signature.
///
/// ADR-0004: prepared data, mutable state, and the slots the arena assigned —
/// **never `&self`**, so rendering a node cannot mutate its configuration and one
/// prepared node can serve several states without copying.
type KernelFn = fn(&PreparedNode, &mut NodeState, &mut NodeIo<'_>);

/// A node's render entry, and the only thing a descriptor can hold.
///
/// # Why this is a newtype and not the function pointer
///
/// `SOUND-INV-013` says every kernel reachable from the render loop lives in this crate,
/// and audio is not routed through a function whose behaviour V1's corpus digests pin.
/// While this was a bare `fn` alias, that invariant had a hole its own conformance row
/// admitted: `render_loop_purity` could check that every *registered* kernel is defined
/// in the checked region, but not that a descriptor's pointer resolves inside it. A
/// descriptor written against any other path was simply invisible to a scan keyed on the
/// path it expected.
///
/// The wrapper closes the **cross-module** half of that by construction, and only that
/// half. Its field is private to this module, so a `Kernel` can only be built **here**:
/// **a descriptor elsewhere naming any function is not caught by a test; it does not
/// compile.**
///
/// The type system says nothing about what is built here. An in-module
/// `Kernel(foreign)` is well typed, and what rejects it is `render_loop_purity`'s scan of
/// this file's construction sites — which recognises source forms and is bounded as
/// such. The specification's *Unresolved questions* records that boundary.
///
/// The kernel functions stay public beside the constants, because EVD-0009's and
/// EVD-0010's harnesses call them directly and a comparison that reimplemented them would
/// be measuring a model. The function is the arithmetic; the constant is the registrable
/// form.
/// No derived `PartialEq`: comparing two kernels is `is_same`'s job — it is crate-internal
/// and records what function-pointer equality can promise — and having two ways to do it
/// invites the wrong one.
#[derive(Debug, Clone, Copy)]
#[must_use]
pub struct Kernel(KernelFn);

impl Kernel {
    /// Render one node's quantum.
    ///
    /// Real-time: this is a call through a function pointer and nothing else. The
    /// wrapper is a newtype over that pointer, so it costs what the bare call cost.
    ///
    /// **Public, and that does not weaken the provenance guarantee.** The guarantee is
    /// about *construction*: nothing outside this module can make a `Kernel`. Invoking
    /// one obtained from a compiled plan is what EVD-0009's and EVD-0010's harnesses do,
    /// and it is the surface P02-T005's deviation 5 already records — a harness that
    /// reimplemented the dispatch would be measuring a model of it.
    #[inline]
    pub fn run(self, prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
        (self.0)(prepared, state, io);
    }

    /// Whether two kernels are the same function.
    ///
    /// Function-pointer equality is what it is: two identical functions may be merged to
    /// one address, and one function may have two addresses across codegen units. It is
    /// used to compare *schedules*, where both directions are acceptable — a schedule
    /// that differs in its slots is what a test is really asking about.
    ///
    /// It lives here rather than at the call site because the pointer is private to this
    /// module, which is the point of the wrapper.
    pub(crate) fn is_same(self, other: Self) -> bool {
        std::ptr::fn_addr_eq(self.0, other.0)
    }
}

/// The registrable form of each kernel.
///
/// One per function with the kernel signature. `render_loop_purity` checks that the two
/// sets agree, so a kernel with no constant or a constant with no kernel fails — a scan
/// over this file's source, with the reach that implies.
pub const SILENCE: Kernel = Kernel(silence);
/// See [`SILENCE`].
pub const CONSTANT: Kernel = Kernel(constant);
/// Constant control-domain level on every sample.
pub const CONTROL_CONSTANT: Kernel = Kernel(control_constant);
/// Transport-derived control signal.
pub const TRANSPORT_CLOCK: Kernel = Kernel(transport_clock);
/// See [`SILENCE`].
pub const IMPULSE: Kernel = Kernel(impulse);
/// See [`SILENCE`].
pub const SINE: Kernel = Kernel(sine);

/// The band-limited sawtooth.
pub const SAW: Kernel = Kernel(saw);
/// See [`SILENCE`].
pub const GAIN: Kernel = Kernel(gain);
/// See [`SILENCE`].
pub const ENVELOPE: Kernel = Kernel(envelope);
/// See [`SILENCE`].
pub const FILTER: Kernel = Kernel(filter);
/// See [`SILENCE`].
pub const AMPLIFIER: Kernel = Kernel(amplifier);
/// V1's mono amplifier output, with its CV default and pan law.
pub const VOICE_AMPLIFIER: Kernel = Kernel(voice_amplifier);
/// V1's terminating stereo stage.
pub const VOICE_OUTPUT: Kernel = Kernel(voice_output);
/// See [`SILENCE`].
pub const COPY: Kernel = Kernel(copy);
/// The voice sum's kernel: one instance's output added into the shared mix.
pub const ACCUMULATE: Kernel = Kernel(accumulate);
/// [`velocity_scaler`].
pub const VELOCITY_SCALER: Kernel = Kernel(velocity_scaler);
/// [`lane_gate`].
pub const LANE_GATE: Kernel = Kernel(lane_gate);
/// The sampler's kernel (ADR-0026).
pub const SAMPLER: Kernel = Kernel(sampler);
/// The monitor's kernel: its input, unchanged.
pub const MONITOR: Kernel = Kernel(monitor);
/// The explicit stereo-to-mono half-sum.
pub const STEREO_TO_MONO: Kernel = Kernel(stereo_to_mono);
/// The mix channel's kernel (`SOUND-INV-031`).
pub const CHANNEL: Kernel = Kernel(channel);
/// The explicit sum's kernel: the summed region, unchanged (`SOUND-INV-031`).
pub const MIX: Kernel = Kernel(mix);
/// The balance stage's kernel (`SOUND-INV-032`).
pub const BALANCE: Kernel = Kernel(balance);
/// The trim's kernel (`SOUND-INV-032`).
pub const TRIM: Kernel = Kernel(trim);
/// Linear-additive master gain clamped to `[0, 2]`.
pub const MASTER_GAIN: Kernel = Kernel(master_gain);
/// The send's kernel (`SOUND-INV-034`).
pub const SEND: Kernel = Kernel(send);
/// V1's post-fader channel send's kernel (`SOUND-INV-034`).
pub const POST_FADER_SEND: Kernel = Kernel(post_fader_send);
/// V1's channel-stage soft clipper's kernel (`SOUND-INV-032`).
pub const SOFT_CLIP: Kernel = Kernel(soft_clip);
/// V1's output clamp's kernel (`SOUND-INV-032`).
pub const HARD_CLAMP: Kernel = Kernel(hard_clamp);
/// Stereo Waveshaper processing.
pub const WAVESHAPER: Kernel = Kernel(waveshaper);
/// Stereo Phaser processing.
pub const PHASER: Kernel = Kernel(phaser);
/// Stereo Univibe processing.
pub const UNIVIBE: Kernel = Kernel(univibe);
/// Stereo Flanger processing.
pub const FLANGER: Kernel = Kernel(flanger);
/// Stereo EnsembleChorus processing.
pub const ENSEMBLE_CHORUS: Kernel = Kernel(ensemble_chorus);
/// Stereo TransientShaper kernel.
pub const TRANSIENT_SHAPER: Kernel = Kernel(transient_shaper);
/// Stereo CrossoverSplitter kernel.
pub const CROSSOVER_SPLITTER: Kernel = Kernel(crossover_splitter);
/// Stereo FrequencyShifter kernel.
pub const FREQUENCY_SHIFTER: Kernel = Kernel(frequency_shifter);
/// Stereo ModalResonator kernel.
pub const MODAL_RESONATOR: Kernel = Kernel(modal_resonator);
/// Stereo BbdDelay kernel.
pub const BBD_DELAY: Kernel = Kernel(bbd_delay);
/// Stereo reverb kernel.
pub const REVERB: Kernel = Kernel(reverb);
/// Stereo chorus kernel.
pub const CHORUS: Kernel = Kernel(chorus);
/// Stereo eq kernel.
pub const EQ: Kernel = Kernel(eq);
/// Stereo limiter kernel.
pub const LIMITER: Kernel = Kernel(limiter);
/// Stereo ReverseGateReverb kernel.
pub const REVERSE_GATE_REVERB: Kernel = Kernel(reverse_gate_reverb);
/// Stereo GranularFx kernel.
pub const GRANULAR_FX: Kernel = Kernel(granular_fx);
/// Stereo ShimmerReverb kernel.
pub const SHIMMER_REVERB: Kernel = Kernel(shimmer_reverb);
/// Stereo convolution with off-thread impulse preparation.
pub const CONVOLVER: Kernel = Kernel(convolver);
pub fn convolver(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let (
        PreparedNode::Convolver {
            settings,
            rate,
            layout,
        },
        NodeState::Convolver(memory),
    ) = (prepared, state)
    else {
        return;
    };
    for i in 0..io.out.len() {
        io.out[i] = stage_input(io.inputs[0], io.out, i);
    }
    let mut start = 0;
    for event in io.controls {
        if event
            .scalar()
            .is_some_and(|v| v.control == ControlIndex::RESET)
        {
            let end = event.frame() * 2;
            if let Some(span) = io.out.get_mut(start..end) {
                crate::convolution::process(*settings, *rate, *layout, memory, io.history, span);
                *memory = Default::default();
                start = end;
            }
        }
    }
    if let Some(span) = io.out.get_mut(start..) {
        crate::convolution::process(*settings, *rate, *layout, memory, io.history, span);
    }
}
/// Stereo PhaseVocoder processing.
pub const PHASE_VOCODER: Kernel = Kernel(phase_vocoder);
/// Stereo SpectralBlur processing.
pub const SPECTRAL_BLUR: Kernel = Kernel(spectral_blur);
/// Stereo Vocoder kernel.
pub const VOCODER: Kernel = Kernel(vocoder);
/// Native BodyResonance signal processor.
pub const BODY_RESONANCE: Kernel = Kernel(body_resonance);
/// Four-corner equal-power audio crossfade.
pub const VECTOR_MIXER: Kernel = Kernel(vector_mixer);
/// Native LadderFilter signal processor.
pub const LADDER_FILTER: Kernel = Kernel(ladder_filter);
/// Native FormantFilter signal processor.
pub const FORMANT_FILTER: Kernel = Kernel(formant_filter);
/// Native DriftGenerator signal processor.
pub const DRIFT_GENERATOR: Kernel = Kernel(drift_generator);
/// Native SubOscillator signal processor.
pub const SUB_OSCILLATOR: Kernel = Kernel(sub_oscillator);
/// Native AdditiveOsc signal processor.
pub const ADDITIVE_OSC: Kernel = Kernel(additive_osc);
/// Native AmFormant signal processor.
pub const AM_FORMANT: Kernel = Kernel(am_formant);
/// Native RingMod signal processor.
pub const RING_MOD: Kernel = Kernel(ring_mod);
/// Native Noise kernel.
pub const NOISE: Kernel = Kernel(noise);
/// Native Mixer kernel.
pub const MIXER: Kernel = Kernel(mixer);
/// Native Wavetable kernel.
pub const WAVETABLE: Kernel = Kernel(wavetable);
/// Native Mseg kernel.
pub const MSEG: Kernel = Kernel(mseg);
/// Native AudioInput kernel.
pub const AUDIO_INPUT: Kernel = Kernel(audio_input);
/// Native MechanicalNoise signal processor.
pub const MECHANICAL_NOISE: Kernel = Kernel(mechanical_noise);
/// Native KineticModulator voice processing.
pub const KINETIC_MODULATOR: Kernel = Kernel(kinetic_modulator);
/// Native Fooglers voice processing.
pub const FOOGLERS: Kernel = Kernel(fooglers);
/// Native LaSynth voice processing.
pub const LA_SYNTH: Kernel = Kernel(la_synth);
/// Native PadSynth voice processing.
pub const PAD_SYNTH: Kernel = Kernel(pad_synth);
/// Native ChaoticOsc voice processing.
pub const CHAOTIC_OSC: Kernel = Kernel(chaotic_osc);
/// Native MathOscillator voice processing.
pub const MATH_OSCILLATOR: Kernel = Kernel(math_oscillator);
/// Native BeatDetector voice processing.
pub const BEAT_DETECTOR: Kernel = Kernel(beat_detector);
/// Native PitchTracker voice processing.
pub const PITCH_TRACKER: Kernel = Kernel(pitch_tracker);
/// Native KeyboardPanner voice processing.
pub const KEYBOARD_PANNER: Kernel = Kernel(keyboard_panner);
/// Native FractalOsc voice processing.
pub const FRACTAL_OSC: Kernel = Kernel(fractal_osc);
/// Native Euclidean voice processing.
pub const EUCLIDEAN: Kernel = Kernel(euclidean);
/// Native RandomGates voice processing.
pub const RANDOM_GATES: Kernel = Kernel(random_gates);
/// Native TuringMachine voice processing.
pub const TURING_MACHINE: Kernel = Kernel(turing_machine);
/// Native GranularOsc voice processing.
pub const GRANULAR_OSC: Kernel = Kernel(granular_osc);
/// Native VocalTract voice processing.
pub const VOCAL_TRACT: Kernel = Kernel(vocal_tract);
/// Native SpatialPanner voice processing.
pub const SPATIAL_PANNER: Kernel = Kernel(spatial_panner);
/// Native Fof voice processing.
pub const FOF: Kernel = Kernel(fof);
/// Native VoiceSynth voice processing.
pub const VOICE_SYNTH: Kernel = Kernel(voice_synth);
/// Native SidOscillator voice processing.
pub const SID_OSCILLATOR: Kernel = Kernel(sid_oscillator);
/// Native multi-waveform Oscillator voice processing.
pub const OSCILLATOR: Kernel = Kernel(oscillator);
/// Native multimode and character Filter voice processing.
pub const MULTIMODE_FILTER: Kernel = Kernel(multimode_filter);
/// Native EnvelopeFollower signal processor.
pub const ENVELOPE_FOLLOWER: Kernel = Kernel(envelope_follower);
/// Windowed spectral pitch transposition or held-spectrum playback.
pub fn phase_vocoder(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    spectral_effect(prepared, state, io);
}
/// Temporal and frequency-domain magnitude smoothing.
pub fn spectral_blur(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    spectral_effect(prepared, state, io);
}
fn spectral_effect(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let freeze_ramp = io.timeline.rate.ramp(io.ramps, 0);
    let (size, mix, processing) = match prepared {
        PreparedNode::PhaseVocoder { settings } => {
            (settings.fft_size, settings.mix, settings.processing())
        }
        PreparedNode::SpectralBlur { settings } => {
            let authored = if settings.freeze { 1.0 } else { 0.0 };
            let freeze = control_at(freeze_ramp, 0, authored) > 0.5;
            (
                settings.fft_size,
                settings.mix,
                settings.processing_with_freeze(freeze),
            )
        }
        _ => return,
    };
    let NodeState::Spectral(streams) = state else {
        return;
    };
    let channel_len = processing.history(size);
    if io.history.len() != channel_len * 2 {
        io.out.fill(0.0);
        return;
    }
    for index in 0..io.out.len() {
        io.out[index] = stage_input(io.inputs[0], io.out, index);
    }
    let mut remaining = &mut *io.out;
    let mut start = 0;
    for event in io.controls {
        if !event
            .scalar()
            .is_some_and(|value| value.control == ControlIndex::RESET)
        {
            continue;
        }
        let offset = event.frame();
        let samples = offset.saturating_sub(start) * 2;
        if samples > remaining.len() {
            break;
        }
        let (before, after) = remaining.split_at_mut(samples);
        for (index, history) in io.history.chunks_exact_mut(channel_len).enumerate() {
            crate::spectral::channel(
                size,
                processing,
                mix,
                &mut streams[index],
                history,
                before,
                index,
            );
        }
        io.history.fill(0.0);
        *streams = Default::default();
        remaining = after;
        start = offset;
    }
    for (index, history) in io.history.chunks_exact_mut(channel_len).enumerate() {
        crate::spectral::channel(
            size,
            processing,
            mix,
            &mut streams[index],
            history,
            remaining,
            index,
        );
    }
}

/// Mix four audio corners at the authored position plus sample-rate XY modulation.
pub fn vector_mixer(prepared: &PreparedNode, _: &mut NodeState, io: &mut NodeIo<'_>) {
    let PreparedNode::VectorMixer { x, y } = prepared else {
        return;
    };
    for index in 0..io.out.len() {
        let position = |base: BipolarValue, input| {
            let cv = stage_input(input, io.out, index);
            let cv = if cv.is_finite() { cv } else { 0.0 };
            ((base.as_f32() + cv).clamp(-1.0, 1.0) + 1.0) * 0.5
        };
        let x = position(*x, io.inputs[4]);
        let y = position(*y, io.inputs[5]);
        let weights = [
            ((1.0 - x) * y).sqrt(),
            (x * y).sqrt(),
            ((1.0 - x) * (1.0 - y)).sqrt(),
            (x * (1.0 - y)).sqrt(),
        ];
        let mut mixed = 0.0;
        for (port, weight) in weights.iter().copied().enumerate() {
            mixed += stage_input(io.inputs[port], io.out, index) * weight;
        }
        io.out[index] = mixed;
    }
}

/// Mid/side stereo field processing.
pub const MID_SIDE: Kernel = Kernel(mid_side);
/// Stereo tilt equalizer.
pub const TILT_EQ: Kernel = Kernel(tilt_eq);
/// V1's distortion insert, soft-clip mode (`SOUND-INV-033`).
pub const DISTORTION: Kernel = Kernel(distortion);
/// Fixed V1 HardClipDistortion kernel.
pub const HARD_CLIP_DISTORTION: Kernel = Kernel(hard_clip_distortion);
/// Fixed V1 TubeDistortion kernel.
pub const TUBE_DISTORTION: Kernel = Kernel(tube_distortion);
/// Fixed V1 FoldbackDistortion kernel.
pub const FOLDBACK_DISTORTION: Kernel = Kernel(foldback_distortion);
/// Fixed V1 BitcrushDistortion kernel.
pub const BITCRUSH_DISTORTION: Kernel = Kernel(bitcrush_distortion);
/// Fixed V1 VariableDistortion kernel.
pub const VARIABLE_CLIP_DISTORTION: Kernel = Kernel(variable_clip_distortion);

/// Stereo delay insert (`SOUND-INV-033`).
pub const DELAY: Kernel = Kernel(delay);
/// A declared latency, and the compiler's compensation step (`SOUND-INV-035`).
pub const LATENCY: Kernel = Kernel(latency);
pub const DECIMATOR: Kernel = Kernel(decimator);

pub fn decimator(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    if let (
        PreparedNode::Decimator(rate),
        NodeState::Decimator(position),
        InputBuffer::Patched(input),
    ) = (prepared, state, io.inputs[0])
    {
        crate::oversampling::hot::render(
            *rate,
            position,
            io.history,
            io.channels.channels(),
            input,
            io.out,
        );
    }
}
/// Stereo compressor with explicit detector routing.
pub const COMPRESSOR: Kernel = Kernel(compressor);
/// The low-frequency oscillator's kernel (`SOUND-INV-027`).
pub const LFO: Kernel = Kernel(lfo);
/// The bounded, prepared YAMS VM.
pub const SCRIPT: Kernel = Kernel(script);
/// The per-sample YAMS domain.
pub const AUDIO_SCRIPT: Kernel = Kernel(audio_script);
pub fn audio_script(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    crate::script::hot::audio(prepared, state, io);
}

pub fn script(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    crate::script::hot::run(prepared, state, io);
}

/// A node's immutable prepared data.
///
/// Prepared once, off the audio thread, and shared by every state that runs it. What is
/// *derived* from the stream — a sine's per-frame phase step, a filter's coefficients —
/// is computed here rather than per quantum, which is the whole point of the split.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PreparedNode {
    /// Native voice amplifier with quantum-smoothed level, pan, and bipolar/unipolar CV.
    VoiceAmplifier {
        level: Amplitude,
        pan: crate::controller::BipolarValue,
        left: f32,
        right: f32,
        cv_bipolar: bool,
    },
    /// Terminating stereo voice output, prepared off thread.
    VoiceOutput {
        left: f32,
        right: f32,
        threshold: f32,
        muted: bool,
        limiting: crate::output::OutputLimiting,
        dither: bool,
    },

    /// Immutable VM code, identity seed and evaluation rate.
    Script {
        program: crate::script::ScriptSlot,
        seed: crate::script::ScriptSeed,
        rate: f32,
        delay_frames: usize,
    },
    /// A declared controller source.
    Controller {
        kind: crate::controller::ControllerKind,
    },
    /// A declared per-occurrence source.
    NoteSource,
    /// Zeros.
    Silence,
    /// One level on every sample.
    Constant {
        /// The level.
        level: Amplitude,
    },
    /// One control-domain level on every sample.
    ControlConstant {
        /// Normalized control value in `[0, 1]`.
        value: NormalizedValue,
    },
    /// Transport-derived control signal.
    TransportClock {
        /// Which transport signal to emit.
        source: crate::ir::TransportClockSource,
        /// Fallback tempo in BPM when no `TempoMap` is attached.
        fallback_bpm: f64,
        /// Prepared stream sample rate in Hz.
        sample_rate: f32,
        /// Quarter-note beats per bar for `BarPhase`.
        bar_beats: f64,
    },
    /// One sample of `1.0` at a plan position.
    Impulse {
        /// Where in the plan the click is.
        position: PlanPosition,
    },
    /// A sine from a phase accumulator.
    Sine {
        /// One frame as a fraction of a second, so a frequency becomes a phase step
        /// by one multiply instead of a divide per quantum.
        seconds_per_frame: f64,
        /// The frequency the state starts at.
        frequency: Hertz,
        /// The peak amplitude the state starts at.
        amplitude: Amplitude,
    },
    /// A sawtooth from a phase accumulator, band-limited at its discontinuity.
    Saw {
        /// One frame as a fraction of a second, as a sine's is and for the same reason.
        seconds_per_frame: f64,
        /// The frequency the state starts at.
        frequency: Hertz,
        /// The peak amplitude the state starts at.
        amplitude: Amplitude,
    },
    /// A constant factor applied to one input.
    Gain {
        /// The factor.
        factor: Gain,
    },
    /// A four-segment envelope, as the frames each of its segments lasts.
    ///
    /// The authored durations are gone: what a quantum needs is a **frame count**, which
    /// is a function of the duration and the rate. Frames rather than a per-sample
    /// increment, because an increment is not enough to end a segment on the frame it was
    /// asked to end on — accumulating a rounded `f32` step reaches its threshold tens of
    /// samples early or late over a one-second attack, and the error grows with the
    /// duration. A counter ends it exactly, and the level is derived from the counter
    /// rather than accumulated, so it lands on its target rather than near it.
    ///
    /// It is also what makes a *starting level* free: a note retriggered while it is
    /// still releasing ramps from where it is, over its authored attack, with no click
    /// and no shortened segment.
    Envelope {
        /// The authored attack, the base its slot starts from (`P07-S002`).
        ///
        /// Seconds rather than frames since the times became controls: the kernel reads a
        /// duration per frame from its slot and converts it where a segment starts, by
        /// the arithmetic preparation used to refuse an authored duration no counter holds.
        attack: Seconds,
        /// The authored decay.
        decay: Seconds,
        /// The authored release.
        release: Seconds,
        /// The level a held gate settles at, the base its slot starts from.
        ///
        /// Still the validated type: a raw `f32` here would let a prepared record carry a
        /// sustain the IR would have refused.
        sustain: NormalizedValue,
        /// The authored velocity sensitivity, the base its slot starts from (ADR-0059).
        velocity_sensitivity: NormalizedValue,
        /// Authored curve shaping and time-scale controls (ADR-0105).
        shaping: crate::voice::EnvelopeShaping,
        /// The stream's rate, as the frame conversion multiplies by it.
        rate: f64,
    },
    /// Secondary voice envelope driven by `NoteMagnitude::Trigger` and `Velocity` rather than
    /// owning a separate `NoteTarget` (`ADR-0104` Stage 8).
    AuxEnvelope {
        attack: Seconds,
        decay: Seconds,
        release: Seconds,
        sustain: NormalizedValue,
        velocity_sensitivity: NormalizedValue,
        shaping: crate::voice::EnvelopeShaping,
        rate: f64,
    },
    /// A sampler's common controls and plan-owned ordered map.
    Sampler {
        pitch_tracking: crate::sample::PitchTracking,
        /// The map shared by this node's voice instances.
        map: crate::sample::prepared::SamplerMapSlot,
        /// The authored level, the base its quantum-rate slot starts from.
        level: Amplitude,
        /// The authored velocity sensitivity, the base its slot starts from.
        velocity_sensitivity: NormalizedValue,
        /// Where in the region a note starts, as a fraction of it.
        start_offset: NormalizedValue,
        /// How it plays once triggered.
        play_mode: SamplerPlayMode,
        /// The authored playback orientation.
        direction: crate::sample::PlayDirection,
        /// Prepared scope pitch glide coefficient.
        glide: crate::voice::PreparedPitchGlide,
    },
    /// A sampler whose note slot is delivered through its trigger magnitudes.
    NoteSampler {
        pitch_tracking: crate::sample::PitchTracking,
        /// The map shared by this node's voice instances.
        map: crate::sample::prepared::SamplerMapSlot,
        /// The authored level, the base its quantum-rate slot starts from.
        level: Amplitude,
        /// The authored velocity sensitivity, the base its slot starts from.
        velocity_sensitivity: NormalizedValue,
        /// Where in the region a note starts, as a fraction of it.
        start_offset: NormalizedValue,
        /// How it plays once triggered.
        play_mode: SamplerPlayMode,
        /// The authored playback orientation.
        direction: crate::sample::PlayDirection,
        /// Prepared scope pitch glide coefficient.
        glide: crate::voice::PreparedPitchGlide,
    },
    /// A velocity scaler's authored sensitivity (ADR-0059).
    VelocityScaler {
        /// The base its sensitivity slot starts from.
        sensitivity: NormalizedValue,
    },
    /// The lane that a lane gate lets through.
    LaneGate {
        lane: crate::articulation::NoteLane,
    },
    /// A mix channel's authored fader, pan and mute (`SOUND-INV-031`): the bases its three
    /// slots start from.
    Channel {
        /// The base the fader slot starts from.
        fader: Amplitude,
        /// The base the pan slot starts from.
        pan: crate::controller::BipolarValue,
        /// Whether the mute starts held.
        muted: bool,
    },
    /// An explicit sum: nothing is prepared, the summed region is its input.
    Mix,
    /// A balance stage's authored level, pan and mute (`SOUND-INV-032`): the bases its three
    /// slots start from.
    Balance {
        /// The base the level slot starts from.
        level: Amplitude,
        /// The base the pan slot starts from.
        pan: crate::controller::BipolarValue,
        /// Whether the mute starts held.
        muted: bool,
    },
    /// A trim's authored level (`SOUND-INV-032`): the base its one slot starts from.
    Trim {
        /// The base the level slot starts from.
        level: Amplitude,
    },
    /// A master gain stage's authored level under linear-additive modulation clamped to `[0, 2]`.
    MasterGain {
        /// The base the level slot starts from.
        level: Amplitude,
    },
    /// A send's authored level and mute (`SOUND-INV-034`).
    Send {
        /// The base the level slot starts from.
        level: Amplitude,
        /// Whether the mute starts held.
        muted: bool,
    },
    /// A post-fader send's authored bases (`SOUND-INV-034`): the channel's fader, pan and
    /// mute, and the send's level.
    PostFaderSend {
        /// The base the fader slot starts from.
        fader: Amplitude,
        /// The base the pan slot starts from.
        pan: crate::controller::BipolarValue,
        /// Whether the mute starts held.
        muted: bool,
        /// The base the level slot starts from.
        level: Amplitude,
    },
    /// V1's soft clipper: nothing is prepared, the law has no parameter.
    SoftClip,
    /// V1's output clamp: nothing is prepared, the bounds are full scale.
    HardClamp,
    /// V1's distortion in its soft-clip mode: the three authored levels and the rate its
    /// tone corner is derived at (`SOUND-INV-033`).
    Distortion {
        /// The authored drive, the base its slot starts from.
        drive: NormalizedValue,
        /// The authored tone.
        tone: NormalizedValue,
        /// The authored mix.
        mix: NormalizedValue,
        /// The stream's rate, for the tone filter's coefficient.
        rate: f32,
    },
    /// Immutable Waveshaper configuration.
    Waveshaper {
        /// Authored settings.
        settings: crate::inserts::WaveshaperSettings,
    },
    /// Immutable Phaser configuration.
    Phaser {
        /// Authored settings.
        settings: crate::inserts::PhaserSettings,
        /// Prepared stream rate.
        rate: SampleRate,
    },
    /// Immutable Univibe configuration.
    Univibe {
        /// Authored settings.
        settings: crate::inserts::UnivibeSettings,
        /// Prepared stream rate.
        rate: SampleRate,
    },
    /// Immutable Flanger configuration.
    Flanger {
        /// Authored settings.
        settings: crate::inserts::FlangerSettings,
        /// Prepared stream rate.
        rate: SampleRate,
        /// History frames per channel.
        line: usize,
    },
    /// Immutable EnsembleChorus configuration.
    EnsembleChorus {
        /// Authored settings.
        settings: crate::inserts::EnsembleChorusSettings,
        /// Prepared stream rate.
        rate: SampleRate,
        /// History frames per channel.
        line: usize,
    },
    /// Prepared TransientShaper insert.
    TransientShaper {
        /// Authored settings.
        settings: crate::inserts::TransientShaperSettings,
        /// Prepared stream rate.
        rate: SampleRate,
    },
    /// Prepared CrossoverSplitter insert.
    CrossoverSplitter {
        /// Authored settings.
        settings: crate::inserts::CrossoverSplitterSettings,
        /// Prepared stream rate.
        rate: SampleRate,
    },
    /// Prepared FrequencyShifter insert.
    FrequencyShifter {
        /// Authored settings.
        settings: crate::inserts::FrequencyShifterSettings,
        /// Prepared stream rate.
        rate: SampleRate,
    },
    /// Prepared ModalResonator insert.
    ModalResonator {
        /// Authored settings.
        settings: crate::inserts::ModalResonatorSettings,
        /// Prepared stream rate.
        rate: SampleRate,
        /// Reserved history frames, per side.
        line: usize,
        /// Resolved fundamental frequency from the scope's [`crate::tuning::PreparedTuning`]
        /// (or 12-TET fallback when the scope declares no tuning).
        root: Hertz,
        /// `true` when `root` differs from the 12-TET reference frequency for `settings.base_note`.
        /// Custom-tuned instances use a passive Cytomic TPT SVF bandpass so arbitrary low or
        /// microtonal frequencies avoid f32 RBJ denominator cancellation, while 12-TET keeps the
        /// pre-existing RBJ TDF-II path bit-for-bit intact.
        custom_tuned: bool,
    },
    /// Prepared BbdDelay insert.
    BbdDelay {
        /// Authored settings.
        settings: crate::inserts::BbdDelaySettings,
        /// Tone-controlled feedback filter cutoff.
        feedback_cutoff: Hertz,
        /// Prepared stream rate.
        rate: SampleRate,
        /// Reserved history frames, per side.
        line: usize,
    },
    /// Prepared reverb insert.
    Reverb {
        /// Authored controls.
        settings: crate::inserts::ReverbSettings,
        /// Stream rate.
        rate: SampleRate,
        /// Per-channel history frames.
        line: usize,
    },
    /// Prepared chorus insert.
    Chorus {
        /// Authored controls.
        settings: crate::inserts::ChorusSettings,
        /// Stream rate.
        rate: SampleRate,
        /// Per-channel history frames.
        line: usize,
    },
    /// Prepared equalizer mix and normalized filter coefficients.
    Eq {
        /// Authored controls.
        settings: crate::inserts::EqSettings,
        /// The rate that the coefficients are for.
        rate: SampleRate,
        /// Low shelf, mid peak and high shelf.
        sections: crate::inserts::EqSections,
    },
    /// Prepared limiter insert.
    Limiter {
        /// Authored controls.
        settings: crate::inserts::LimiterSettings,
        /// Stream rate.
        rate: SampleRate,
        /// Per-channel history frames.
        line: usize,
    },
    /// Prepared ReverseGateReverb insert.
    ReverseGateReverb {
        /// Authored settings.
        settings: crate::inserts::ReverseGateReverbSettings,
        /// Prepared stream rate.
        rate: SampleRate,
        /// Reserved history frames, per side.
        line: usize,
    },
    /// Prepared GranularFx insert.
    GranularFx {
        /// Authored settings.
        settings: crate::inserts::GranularFxSettings,
        /// Prepared stream rate.
        rate: SampleRate,
        /// Reserved history frames, per side.
        line: usize,
    },
    /// Prepared ShimmerReverb insert.
    ShimmerReverb {
        /// Authored settings.
        settings: crate::inserts::ShimmerReverbSettings,
        /// Prepared stream rate.
        rate: SampleRate,
        /// Reserved history frames, per side.
        line: usize,
    },
    /// Prepared convolution shape.
    Convolver {
        /// Authored settings.
        settings: crate::inserts::ConvolverSettings,
        /// Prepared stream rate.
        rate: SampleRate,
        /// Sized and admitted partition bank.
        layout: crate::convolution::Layout,
    },
    /// Prepared PhaseVocoder spectral operation.
    PhaseVocoder {
        /// Authored spectral controls.
        settings: crate::inserts::PhaseVocoderSettings,
    },
    /// Prepared SpectralBlur spectral operation.
    SpectralBlur {
        /// Authored spectral controls.
        settings: crate::inserts::SpectralBlurSettings,
    },
    /// Prepared Vocoder insert.
    Vocoder {
        /// Authored settings.
        settings: crate::inserts::VocoderSettings,
        /// Prepared stream rate.
        rate: SampleRate,
        /// Reserved history frames, per side.
        line: usize,
    },
    /// Prepared BodyResonance controls and stream rate.
    BodyResonance {
        /// Authored settings.
        settings: crate::voice::BodyResonanceSettings,
        /// Stream rate.
        rate: SampleRate,
    },
    /// Four-corner equal-power mixer with bipolar XY controls.
    VectorMixer {
        /// Horizontal position.
        x: BipolarValue,
        /// Vertical position.
        y: BipolarValue,
    },
    /// Prepared LadderFilter controls and stream rate.
    LadderFilter {
        /// Authored settings.
        settings: crate::voice::LadderFilterSettings,
        /// Stream rate.
        rate: SampleRate,
    },
    /// Prepared FormantFilter controls and stream rate.
    FormantFilter {
        /// Authored settings.
        settings: crate::voice::FormantFilterSettings,
        /// Stream rate.
        rate: SampleRate,
    },
    /// Prepared DriftGenerator controls and stream rate.
    DriftGenerator {
        /// Authored settings.
        settings: crate::voice::DriftGeneratorSettings,
        /// Stream rate.
        rate: SampleRate,
    },
    /// Prepared SubOscillator controls and stream rate.
    SubOscillator {
        /// Authored settings.
        settings: crate::voice::SubOscillatorSettings,
        /// Stream rate.
        rate: SampleRate,
        /// Prepared pitch glide coefficient.
        glide: crate::voice::PreparedPitchGlide,
    },
    /// Prepared AdditiveOsc controls and stream rate.
    AdditiveOsc {
        /// Authored settings.
        settings: crate::voice::AdditiveOscSettings,
        /// Stream rate.
        rate: SampleRate,
        /// Prepared pitch glide coefficient.
        glide: crate::voice::PreparedPitchGlide,
    },
    /// Prepared AmFormant controls and stream rate.
    AmFormant {
        /// Authored settings.
        settings: crate::voice::AmFormantSettings,
        /// Stream rate.
        rate: SampleRate,
        /// Prepared scope pitch glide coefficient.
        glide: crate::voice::PreparedPitchGlide,
    },
    /// Prepared RingMod controls and stream rate.
    RingMod {
        /// Authored settings.
        settings: crate::voice::RingModSettings,
        /// Stream rate.
        rate: SampleRate,
        /// Prepared scope pitch glide coefficient.
        glide: crate::voice::PreparedPitchGlide,
    },
    /// Prepared Noise controls.
    Noise {
        settings: crate::voice::NoiseSettings,
        rate: SampleRate,
        brown_pole: f32,
        brown_gain: f32,
    },
    /// Prepared Mixer controls.
    Mixer {
        settings: crate::voice::MixerSettings,
    },
    /// Prepared Wavetable controls.
    Wavetable {
        settings: crate::voice::WavetableSettings,
        rate: SampleRate,
        glide: crate::voice::PreparedPitchGlide,
        transpose: crate::quantities::Ratio,
    },
    /// Prepared Mseg controls.
    Mseg {
        settings: crate::voice::PreparedMseg,
    },
    /// Prepared AudioInput controls.
    AudioInput {
        level: crate::quantities::Gain,
    },
    /// Prepared MechanicalNoise controls and stream rate.
    MechanicalNoise {
        /// Authored settings.
        settings: crate::voice::MechanicalNoiseSettings,
        /// Stream rate.
        rate: SampleRate,
    },
    /// Prepared KineticModulator voice controls.
    KineticModulator {
        /// Authored settings.
        settings: crate::voice::KineticModulatorSettings,
        /// Stream sample rate.
        rate: SampleRate,
    },
    /// Prepared Fooglers voice controls.
    Fooglers {
        /// Authored settings.
        settings: crate::voice::FooglersSettings,
        /// Stream sample rate.
        rate: SampleRate,
    },
    /// Prepared LaSynth voice controls.
    LaSynth {
        /// Authored settings.
        settings: crate::voice::LaSynthSettings,
        /// Stream sample rate.
        rate: SampleRate,
    },
    /// Prepared PadSynth voice controls.
    PadSynth {
        /// Authored settings.
        settings: crate::voice::PadSynthSettings,
        /// Stream sample rate.
        rate: SampleRate,
        /// Quantized fundamental cycle count inside the prepared periodic table.
        base_bin: f64,
        /// Prepared scope pitch glide coefficient.
        glide: crate::voice::PreparedPitchGlide,
    },
    /// Prepared ChaoticOsc voice controls.
    ChaoticOsc {
        /// Authored settings.
        settings: crate::voice::ChaoticOscSettings,
        /// Stream sample rate.
        rate: SampleRate,
    },
    /// Prepared MathOscillator voice controls.
    MathOscillator {
        /// Authored settings.
        settings: crate::voice::MathOscillatorSettings,
        /// Stream sample rate.
        rate: SampleRate,
        /// Prepared pitch glide coefficient.
        glide: crate::voice::PreparedPitchGlide,
    },
    /// Prepared BeatDetector voice controls.
    BeatDetector {
        /// Authored settings.
        settings: crate::voice::BeatDetectorSettings,
        /// Stream sample rate.
        rate: SampleRate,
    },
    /// Prepared PitchTracker voice controls.
    PitchTracker {
        /// Authored settings.
        settings: crate::voice::PitchTrackerSettings,
        /// Stream sample rate.
        rate: SampleRate,
    },
    /// Prepared KeyboardPanner voice controls.
    KeyboardPanner {
        /// Authored settings.
        settings: crate::voice::KeyboardPannerSettings,
        /// Stream sample rate.
        rate: SampleRate,
    },
    /// Prepared FractalOsc voice controls.
    FractalOsc {
        /// Authored settings.
        settings: crate::voice::FractalOscSettings,
        /// Stream sample rate.
        rate: SampleRate,
        /// Prepared pitch glide coefficient.
        glide: crate::voice::PreparedPitchGlide,
    },
    /// Prepared Euclidean voice controls.
    Euclidean {
        /// Cold-prepared Euclidean pattern.
        pattern: [bool; 32],
        /// Authored settings.
        settings: crate::voice::EuclideanSettings,
        /// Stream sample rate.
        rate: SampleRate,
    },
    /// Prepared RandomGates voice controls.
    RandomGates {
        /// Authored settings.
        settings: crate::voice::RandomGatesSettings,
        /// Stream sample rate.
        rate: SampleRate,
    },
    /// Prepared TuringMachine voice controls.
    TuringMachine {
        /// Authored settings.
        settings: crate::voice::TuringMachineSettings,
        /// Stream sample rate.
        rate: SampleRate,
    },
    /// Prepared GranularOsc voice controls.
    GranularOsc {
        /// Authored settings.
        settings: crate::voice::GranularOscSettings,
        /// Stream sample rate.
        rate: SampleRate,
        /// Prepared pitch glide coefficient.
        glide: crate::voice::PreparedPitchGlide,
    },
    /// Prepared VocalTract voice controls.
    VocalTract {
        /// Authored settings.
        settings: crate::voice::VocalTractSettings,
        /// Stream sample rate.
        rate: SampleRate,
        /// Prepared scope pitch glide coefficient.
        glide: crate::voice::PreparedPitchGlide,
        /// Precomputed 4th-order Butterworth TPT SVF stages (`[a1, a2, a3]` × 2)
        /// when downsampling from the 96 kHz tube clock (`rate < 96 kHz`).
        aa_stages: Option<[[f32; 3]; 2]>,
    },
    /// Prepared SpatialPanner voice controls.
    SpatialPanner {
        /// Authored settings.
        settings: crate::voice::SpatialPannerSettings,
        /// Stream sample rate.
        rate: SampleRate,
    },
    /// Prepared Fof voice controls.
    Fof {
        /// Authored settings.
        settings: crate::voice::FofSettings,
        /// Stream sample rate.
        rate: SampleRate,
        /// Prepared scope pitch glide coefficient.
        glide: crate::voice::PreparedPitchGlide,
    },
    /// Prepared VoiceSynth voice controls.
    VoiceSynth {
        /// Authored settings.
        settings: crate::voice::VoiceSynthSettings,
        /// Stream sample rate.
        rate: SampleRate,
        /// Prepared scope pitch glide coefficient.
        glide: crate::voice::PreparedPitchGlide,
    },
    /// Prepared SidOscillator voice controls.
    SidOscillator {
        /// Authored settings.
        settings: crate::voice::SidOscillatorSettings,
        /// Stream sample rate.
        rate: SampleRate,
        /// Prepared pitch glide coefficient.
        glide: crate::voice::PreparedPitchGlide,
    },
    /// Prepared multi-waveform Oscillator voice controls and unison tables.
    Oscillator(crate::voice::PreparedOscillator),
    /// Prepared multimode and character Filter controls.
    MultimodeFilter(crate::voice::PreparedMultimodeFilter),
    /// Prepared EnvelopeFollower controls and stream rate.
    EnvelopeFollower {
        /// Authored settings.
        settings: crate::voice::EnvelopeFollowerSettings,
        /// Stream rate.
        rate: SampleRate,
    },
    /// Mid/side gains and rotation computed at preparation.
    MidSide {
        /// Physical side width.
        width: f32,
        /// Mid gain.
        mid_gain: crate::quantities::Gain,
        /// Side gain.
        side_gain: crate::quantities::Gain,
        /// Rotation cosine.
        cos: f32,
        /// Rotation sine.
        sin: f32,
        /// Wet proportion.
        mix: NormalizedValue,
    },
    /// Stereo Tilt EQ coefficients at the admitted sample rate.
    TiltEq {
        /// Gain below the pivot.
        low_gain: f32,
        /// Gain above the pivot.
        high_gain: f32,
        /// One-pole update coefficient.
        coefficient: f32,
        /// Dry/wet mix.
        mix: NormalizedValue,
    },
    /// Prepared fixed V1 HardClipDistortion law.
    HardClipDistortion {
        /// The authored drive, the base its slot starts from.
        drive: NormalizedValue,
        /// The authored tone.
        tone: NormalizedValue,
        /// The authored mix.
        mix: NormalizedValue,
        /// The stream's rate, for the tone filter's coefficient.
        rate: f32,
    },
    /// Prepared fixed V1 TubeDistortion law.
    TubeDistortion {
        /// The authored drive, the base its slot starts from.
        drive: NormalizedValue,
        /// The authored tone.
        tone: NormalizedValue,
        /// The authored mix.
        mix: NormalizedValue,
        /// The stream's rate, for the tone filter's coefficient.
        rate: f32,
    },
    /// Prepared fixed V1 FoldbackDistortion law.
    FoldbackDistortion {
        /// The authored drive, the base its slot starts from.
        drive: NormalizedValue,
        /// The authored tone.
        tone: NormalizedValue,
        /// The authored mix.
        mix: NormalizedValue,
        /// The stream's rate, for the tone filter's coefficient.
        rate: f32,
    },
    /// Prepared fixed V1 BitcrushDistortion law.
    BitcrushDistortion {
        /// The authored drive, the base its slot starts from.
        drive: NormalizedValue,
        /// The authored tone.
        tone: NormalizedValue,
        /// The authored mix.
        mix: NormalizedValue,
        /// The stream's rate, for the tone filter's coefficient.
        rate: f32,
        /// Authored fractional bit depth; immutable for this plan.
        bit_depth: crate::quantities::BitDepth,
        /// Prepared quantization coefficient, computed once off the render thread.
        levels: f32,
    },
    /// Prepared fixed V1 VariableDistortion law.
    VariableDistortion {
        /// The authored drive, the base its slot starts from.
        drive: NormalizedValue,
        /// The authored tone.
        tone: NormalizedValue,
        /// The authored mix.
        mix: NormalizedValue,
        /// The stream's rate, for the tone filter's coefficient.
        rate: f32,
    },
    /// Stereo delay with selectable feedback routing and optional beat-synchronized taps.
    Delay {
        /// Input and feedback routing between delay lines.
        mode: crate::inserts::DelayMode,
        /// Beat division read from the transport tempo map when synchronized.
        sync_division: Option<crate::quantities::BeatDivision>,
        /// The authored left time.
        time_left: DelayTime,
        /// The authored right time.
        time_right: DelayTime,
        /// The authored feedback.
        feedback: DelayFeedback,
        /// The authored mix.
        mix: NormalizedValue,
        /// The authored tone, the feedback high cut.
        tone: NormalizedValue,
        /// The stream's rate, for the times and the high cut's coefficient.
        rate: f32,
        /// The frames per side, V1's `2 s` at the rate truncated as V1 truncates it — the
        /// history the renderer hands the kernel holds two of these.
        line: usize,
    },
    /// Coefficients prepared once for authored compressor settings.
    Compressor {
        settings: crate::dynamics::CompressorSettings,
        attack: f32,
        release: f32,
        high_pass: f32,
    },
    /// Downsample the instrument voice sum into the base-rate graph.
    Decimator(crate::oversampling::InstrumentRate),
    /// A declared latency (`SOUND-INV-035`): the frames its line holds, which is what its
    /// output lags its input by. Also the compiler's compensation step, prepared with the
    /// cable's skew.
    Latency {
        /// The line's length in frames; zero is a pass-through.
        frames: usize,
    },
    /// A two-pole low-pass, as the four coefficients its integrators read.
    ///
    /// The corner frequency and the quality factor are **gone** by this point: they were
    /// the authored values, and what a quantum needs is the arithmetic they imply. That
    /// is what "prepared" means, and computing it here rather than per quantum is the
    /// whole reason the split exists.
    ///
    /// The form is the topology-preserving state-variable filter, not a direct-form
    /// biquad, and that is a numerical decision rather than a taste one: a direct form
    /// stores a coefficient that approaches `1` as the corner frequency falls, so in
    /// `f32` a low-pass below roughly a thousandth of the sample rate quantizes into
    /// something that is no longer the filter that was asked for — measured, not
    /// assumed. This form's coefficients stay well scaled there.
    ///
    /// It is also the form `synth_dsp` already has, which is a **coincidence of two
    /// independent choices** rather than sharing: ADR-0040 gives V2 its own DSP, and
    /// P02-T006's extraction is closed as not happening. The two engines run the same
    /// recurrence because it is the right one, and EVD-0013 measured their magnitude
    /// responses agreeing to 0.068 dB across six octave bands. Nothing is shared, and a
    /// fix to one does not reach the other.
    Filter {
        /// The three derived integrator coefficients for the authored corner and quality,
        /// what the state starts with and what an unmodulated filter reads throughout.
        ///
        /// The damping the quality factor implies is *inside* them; a low-pass output
        /// never reads it separately.
        integrator: [f32; 3],
        /// The authored corner frequency, the base its slot starts from (`P07-S002`).
        cutoff: CutoffFrequency,
        /// The authored quality factor, the base its slot starts from.
        resonance: Resonance,
        /// The stream's rate, for the coefficients a moved corner or quality needs.
        rate: f64,
    },
    /// One audio input scaled by one control input. It carries nothing of its own.
    Amplifier,
    /// One buffer copied into another.
    ///
    /// The compiler's own operation rather than an authored node: ADR-0002
    /// makes a mono-to-stereo widening a scheduled operation with an identity, and this
    /// is the kernel that performs it.
    Copy,
    UnisonSum {
        pan: [f32; 2],
    },
    /// A low-frequency oscillator's shape, polarity, offset, optional tempo sync, and
    /// optional deterministic seed, with its phase step and the bases its two slots start
    /// from (`SOUND-INV-027`, ADR-0104 Stage 6).
    Lfo {
        /// Restart the voice oscillator at each assignment sample.
        assignment_scope: Option<crate::ir::ExecutionScope>,
        /// Whether rising edges on the external `retrigger` gate input restart the cycle.
        retrigger_enabled: bool,
        /// One frame as a fraction of a second, as a sine's is.
        seconds_per_frame: f64,
        /// Prepared stream rate in Hz (effective voice rate when oversampled).
        sample_rate: f32,
        /// Precomputed cycles per frame when `tempo_sync` is active (fallback without `TempoMap`).
        synced_cycles_per_frame: Option<f64>,
        /// Beats per LFO cycle when `tempo_sync` is active (for dynamic `TempoMap` tracking).
        sync_division: Option<f64>,
        /// The shape traced over one period.
        waveform: crate::ir::LfoWaveform,
        /// Whether the shape is folded into `[0, 1]`.
        polarity: crate::ir::LfoPolarity,
        /// Where in the period the cycle starts, added where the shape is read.
        phase_offset: f64,
        /// The rate the slot starts from.
        rate: Hertz,
        /// The depth the slot starts from.
        depth: NormalizedValue,
        /// Explicit seed for random shapes (`SampleAndHold`, `SmoothRandom`).
        seed: Option<crate::ir::LfoSeed>,
    },
}

/// Per-instance runtime state for [`PreparedNode::Lfo`] (`SOUND-INV-027`, ADR-0104 Stage 6).
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct LfoState {
    /// The accumulator in `[0, 1)`, before the authored offset.
    pub(crate) phase: f64,
    /// Stable per-instance seed restored on `ControlIndex::RESET`.
    pub(crate) initial_seed: u64,
    /// Current SplitMix64 state for seeded random shapes.
    pub(crate) rng_state: u64,
    /// Held value in `[-1, 1)` for `SampleAndHold`.
    pub(crate) sh_value: f64,
    /// Segment start in `[-1, 1)` for `SmoothRandom`.
    pub(crate) smooth_start: f64,
    /// Segment target in `[-1, 1)` for `SmoothRandom`.
    pub(crate) smooth_target: f64,
    /// Last transport beat-locked cycle floor observed under `tempo_sync`.
    pub(crate) last_sync_cycle: Option<f64>,
    /// Transport cycle offset latched by an external retrigger edge while beat-locked.
    pub(crate) sync_origin: f64,
    /// Whether at least one frame has been rendered since init or `ControlIndex::RESET`.
    pub(crate) started: bool,
    /// Previous sample read on the external `retrigger` gate input for rising-edge detection.
    pub(crate) prev_retrigger: f32,
}

impl LfoState {
    #[inline]
    pub(crate) fn for_seed(initial_seed: u64) -> Self {
        let mut rng_state = initial_seed;
        let sh_value = lfo_next_bipolar(&mut rng_state);
        let smooth_start = lfo_next_bipolar(&mut rng_state);
        let smooth_target = lfo_next_bipolar(&mut rng_state);
        Self {
            phase: 0.0,
            initial_seed,
            rng_state,
            sh_value,
            smooth_start,
            smooth_target,
            last_sync_cycle: None,
            sync_origin: 0.0,
            started: false,
            prev_retrigger: 0.0,
        }
    }

    #[inline]
    fn advance_random(&mut self) {
        self.sh_value = lfo_next_bipolar(&mut self.rng_state);
        self.smooth_start = self.smooth_target;
        self.smooth_target = lfo_next_bipolar(&mut self.rng_state);
    }

    #[inline]
    fn advance_random_backward(&mut self) {
        self.sh_value = lfo_next_bipolar(&mut self.rng_state);
        self.smooth_target = self.smooth_start;
        self.smooth_start = lfo_next_bipolar(&mut self.rng_state);
    }

    #[inline]
    fn retrigger_random(&mut self, current_position: f64) {
        self.sh_value = lfo_next_bipolar(&mut self.rng_state);
        let interp = 0.5 * (1.0 - (std::f64::consts::PI * current_position).cos());
        self.smooth_start += (self.smooth_target - self.smooth_start) * interp;
        self.smooth_target = lfo_next_bipolar(&mut self.rng_state);
    }
}

#[inline]
fn lfo_splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

#[inline]
fn lfo_next_bipolar(state: &mut u64) -> f64 {
    let hi = u32::try_from(lfo_splitmix64(state) >> 32).unwrap_or(0);
    f64::from(hi) * (1.0 / 4_294_967_296.0) * 2.0 - 1.0
}

#[inline]
fn lfo_wrap_unit(value: f64) -> f64 {
    if !value.is_finite() {
        return 0.0;
    }
    let mut wrapped = value - value.floor();
    if !(0.0..1.0).contains(&wrapped) {
        wrapped = 0.0;
    }
    wrapped
}

#[inline]
fn lfo_u64_to_f64(value: u64) -> f64 {
    let hi = u32::try_from(value >> 32).unwrap_or(0);
    let lo = u32::try_from(value & 0xFFFF_FFFF).unwrap_or(0);
    f64::from(hi) * 4_294_967_296.0 + f64::from(lo)
}

/// A node's mutable state.
///
/// One record per node instance, owned by the renderer and never by the plan. A plan can
/// therefore be rendered by two streams at once, and Phase 6's voice pool gets many
/// states over one prepared node.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum NodeState {
    /// Each instance owns its VM registers and deterministic reset seed.
    Script {
        registers: perty_script::RegisterFile,
        seed: crate::script::ScriptSeed,
        reset_pending: bool,
        voice: crate::script::ScriptVoiceId,
        first_sample: bool,
    },
    /// A node that keeps nothing between quanta.
    Stateless,
    /// A velocity scaler's note velocity, held between quanta (ADR-0059).
    Scaled {
        /// The velocity last written, applied to every sample.
        velocity: Velocity,
    },
    /// The lane of the note a lane gate's voice plays, as the note wrote it.
    LaneGate { lane: f32 },
    /// A send's mute, held between quanta (`SOUND-INV-034`); its level is a quantum-rate
    /// slot read from the ramp.
    Send {
        /// Whether the mute was held at the end of the last quantum.
        muted: bool,
    },
    /// A post-fader send's mute, held between quanta (`SOUND-INV-034`); its fader, pan and
    /// level are quantum-rate slots read from the ramps.
    PostFaderSend {
        /// Whether the mute was held at the end of the last quantum.
        muted: bool,
    },
    /// A mix channel's mute, held between quanta (`SOUND-INV-031`). Its fader and pan are
    /// quantum-rate slots read from the ramps, so nothing else is kept.
    Channel {
        /// Whether the mute was held at the end of the last quantum.
        muted: bool,
    },
    /// A balance stage's mute, held between quanta (`SOUND-INV-032`), as the channel's is.
    Balance {
        /// Whether the mute was held at the end of the last quantum.
        muted: bool,
    },
    /// Running Phaser state.
    Phaser {
        /// All-pass stage memory.
        stages: [[crate::dsp::AllpassState; 2]; 6],
        /// Modulator phase.
        phase: crate::dsp::Phase,
        /// Previous feedback samples.
        feedback: [f32; 2],
    },
    /// Running Univibe state.
    Univibe {
        /// All-pass stage memory.
        stages: [[f32; 2]; 4],
        /// Modulator phase.
        phase: crate::dsp::Phase,
        /// Previous feedback samples.
        feedback: [f32; 2],
    },
    /// Running Flanger state.
    Flanger {
        /// Circular history cursor.
        write: crate::dsp::BufferIndex,
        /// Modulator phase.
        phase: crate::dsp::Phase,
        /// Previous feedback samples.
        feedback: [f32; 2],
    },
    /// Running EnsembleChorus state.
    EnsembleChorus {
        /// Circular history cursor.
        write: crate::dsp::BufferIndex,
        /// Per-voice modulator phases.
        phases: [crate::dsp::Phase; 3],
        /// Per-voice stereo filter memory.
        tone: [[f32; 2]; 3],
        /// Deterministic noise stream.
        noise: crate::dsp::NoiseState,
    },
    /// Mutable TransientShaper state.
    TransientShaper { envelopes: [f32; 2] },
    /// Mutable CrossoverSplitter state.
    CrossoverSplitter { stages: [[[f32; 4]; 4]; 2] },
    /// Mutable FrequencyShifter state.
    FrequencyShifter {
        /// Per-channel, per-branch, four cascaded 2nd-order allpass memories `[x1, x2, y1, y2]`.
        stages: [[[[f32; 4]; 4]; 2]; 2],
        /// One-sample `z^-1` delay on branch 0 per channel for 90° Hilbert quadrature.
        delay: [f32; 2],
        phase: crate::dsp::Phase,
    },
    /// Mutable ModalResonator state.
    ModalResonator {
        seed: crate::dsp::NoiseState,
        /// The seed before the detuning set that sounds, so that new settings keep the set.
        drawn: crate::dsp::NoiseState,
        dirty: bool,
    },
    /// Mutable BbdDelay state.
    BbdDelay {
        cursor: usize,
        phase: f32,
        noise: u32,
        input_filter: [f32; 2],
        feedback_filter: [f32; 2],
    },
    /// Mutable reverb history.
    Reverb {
        cursor: usize,
        low: [f32; 2],
        input_low: [f32; 2],
    },
    /// Mutable chorus history.
    Chorus { cursor: usize, phase: f32 },
    /// Mutable eq history.
    Eq {
        /// For each channel: the low shelf, the two of the mid peak, and the high shelf.
        memory: [[f64; 4]; 2],
    },
    /// Mutable limiter history.
    Limiter {
        cursor: usize,
        gain: f32,
        goal: f32,
        attack_step: f32,
    },
    /// Mutable ReverseGateReverb state.
    ReverseGateReverb {
        capture: usize,
        snapshot: usize,
        play: usize,
        playing: bool,
        rms: f32,
        count: usize,
        period: usize,
    },
    /// Mutable GranularFx state.
    GranularFx {
        cursor: usize,
        spawn: f32,
        noise: crate::dsp::NoiseState,
        captured: usize,
        was_unfrozen: bool,
    },
    /// Mutable ShimmerReverb state.
    ShimmerReverb {
        cursors: [usize; 8],
        phases: [crate::dsp::Phase; 8],
        low: [f32; 8],
        high: [f32; 8],
        pre: usize,
        shift: usize,
        read: f32,
        feedback: f32,
    },
    /// Mutable Vocoder state (includes incremental autocorrelation lags so
    /// analysis work stays O(order) per sample even at 192 kHz / 50 ms windows).
    Vocoder {
        pos: usize,
        gain: f32,
        dry_env: f32,
        wet_env: f32,
        corr: [f32; 33],
    },
    /// BodyResonance signal history.
    BodyResonance(crate::voice::BodyResonanceState),
    /// LadderFilter signal history.
    LadderFilter(crate::voice::LadderFilterState),
    /// FormantFilter signal history.
    FormantFilter(crate::voice::FormantFilterState),
    /// DriftGenerator signal history.
    DriftGenerator(crate::voice::DriftGeneratorState),
    /// SubOscillator signal history.
    SubOscillator(crate::voice::SubOscillatorState),
    /// AdditiveOsc signal history.
    AdditiveOsc(crate::voice::AdditiveOscState),
    /// AmFormant signal history.
    AmFormant(crate::voice::AmFormantState),
    /// RingMod signal history.
    RingMod(crate::voice::RingModState),
    /// Per-instance noise generator and filter history.
    Noise(crate::voice::ColorNoiseState),
    /// Per-instance Wavetable state.
    Wavetable(crate::voice::WavetableState),
    /// Per-instance Mseg state.
    Mseg(crate::voice::MsegState),
    /// MechanicalNoise signal history.
    MechanicalNoise(crate::voice::MechanicalNoiseState),
    /// Per-voice KineticModulator history.
    KineticModulator(crate::voice::KineticModulatorState),
    /// Per-voice Fooglers history.
    Fooglers(crate::voice::FooglersState),
    /// Per-voice LaSynth history.
    LaSynth(crate::voice::LaSynthState),
    /// Per-voice PadSynth history.
    PadSynth(crate::voice::PadSynthState),
    /// Per-voice ChaoticOsc history.
    ChaoticOsc(crate::voice::ChaoticOscState),
    /// Per-voice MathOscillator history.
    MathOscillator(crate::voice::MathOscillatorState),
    /// Per-voice BeatDetector history.
    BeatDetector(crate::voice::BeatDetectorState),
    /// Per-voice PitchTracker history.
    PitchTracker(crate::voice::PitchTrackerState),
    /// Per-voice KeyboardPanner history.
    KeyboardPanner(crate::voice::KeyboardPannerState),
    /// Per-voice FractalOsc history.
    FractalOsc(crate::voice::FractalOscState),
    /// Per-voice Euclidean history.
    Euclidean(crate::voice::EuclideanState),
    /// Per-voice RandomGates history.
    RandomGates(crate::voice::RandomGatesState),
    /// Per-voice TuringMachine history.
    TuringMachine(crate::voice::TuringMachineState),
    /// Per-voice GranularOsc history.
    GranularOsc(crate::voice::GranularOscState),
    /// Per-voice VocalTract history.
    VocalTract(crate::voice::VocalTractState),
    /// Per-voice SpatialPanner history.
    SpatialPanner(crate::voice::SpatialPannerState),
    /// Per-voice Fof history.
    Fof(crate::voice::FofState),
    /// Per-voice VoiceSynth history.
    VoiceSynth(crate::voice::VoiceSynthState),
    /// Per-voice SidOscillator history.
    SidOscillator(crate::voice::SidOscillatorState),
    /// Per-voice native Oscillator state.
    Oscillator(crate::voice::OscillatorState),
    /// Per-voice native MultimodeFilter integrator state.
    MultimodeFilter(crate::voice::MultimodeFilterState),
    /// EnvelopeFollower signal history.
    EnvelopeFollower(crate::voice::EnvelopeFollowerState),
    /// VoiceOutput 24-bit noise-shaped dither error-feedback state.
    VoiceOutput(crate::output::VoiceOutputState),
    /// Convolution filter and partition cursors.
    Convolver(crate::convolution::State),
    /// Independent stereo spectral stream positions.
    Spectral([crate::spectral::StreamState; 2]),
    /// Tilt EQ low-pass memory, independently for each side.
    TiltEq([f32; 2]),
    /// A distortion's tone filter, one state per side, and the tone and coefficient last
    /// read, so the coefficient is re-derived only where the tone moves (`SOUND-INV-033`).
    Distortion {
        /// The one-pole state per side.
        filters: [f32; 2],
        /// The tone last read from its slot.
        tone: f32,
        /// The coefficient in force, that tone's.
        coef: f32,
    },
    /// A delay's write index into its history, its feedback filter per side, and the tone
    /// and coefficient last read (`SOUND-INV-033`). The lines themselves are the history the
    /// renderer keeps and hands the kernel per quantum.
    Delay {
        /// The frame the next input is written at, in both lines.
        write: usize,
        /// The feedback high cut's one-pole state per side.
        filters: [f32; 2],
        /// The tone last read from its slot.
        tone: f32,
        /// The coefficient in force, that tone's.
        coef: f32,
    },
    /// Detector envelope and high-pass history; signal processing internals.
    Compressor {
        envelope: f32,
        filtered: f32,
        previous: f32,
    },
    /// Current positions in the converter history.
    Decimator(crate::oversampling::DecimatorPosition),
    /// A declared latency's write index (`SOUND-INV-035`); the line is the history.
    Latency {
        /// The frame the next input is written at, and the oldest frame is read from.
        write: usize,
        /// Frames written since the last logical reset, bounded by the line length.
        valid: usize,
    },
    /// An LFO's phase and deterministic random state (`SOUND-INV-027`, ADR-0104 Stage 6).
    /// Its rate and depth are quantum-rate slots and are read from the ramps.
    Lfo(LfoState),
    /// A sampler's playback, held between quanta (ADR-0026).
    ///
    /// One record per voice instance, sized at preparation and reset by the on edge: what
    /// V1 allocated as a player per note retains effective pitch, position and rate here.
    Sampler {
        /// The fixed map/zone address; production construction selects zone zero.
        cursor: crate::sample::prepared::SamplerCursor,
        /// The last effective pitch applied through the composed sample control.
        pitch: Hertz,
        /// Per-voice pitch glide state.
        glide: crate::voice::PitchGlideState,
        /// Where in the sample the next frame is read, in frames; fractional.
        position: f64,
        /// Current leg of a reflected loop.
        descending: bool,
        /// Outgoing stereo sample and remaining loop-frame runway for smoothing an unblended
        /// boundary wrap (such as signed-pitch reversal out of a crossfaded loop's initial
        /// head/tail). Zero when inactive.
        seam_l: f32,
        seam_r: f32,
        seam_remaining: f64,
        /// Frames advanced per output frame: the resolved frequency over the root's, times
        /// the fine-tune factor.
        rate: f64,
        /// The velocity last written, applied to every sample.
        velocity: Velocity,
        /// Whether it is idle, playing, or fading after the off edge.
        playback: Playback,
        /// Frames left in the fade, when fading.
        fade_remaining: u32,
        /// Whether the trigger is currently held, so an on edge is a transition rather
        /// than any positive value — as the envelope's gate is.
        held: bool,
    },
    /// An envelope's segment, the ramp it is on, and its gate.
    Envelope {
        /// Which segment it is in.
        segment: Segment,
        /// The level it is at, in `[0, 1]`.
        level: f32,
        /// The level the current segment started from (ADR-0105).
        start: f32,
        /// The level the current segment is heading for.
        target: f32,
        /// How far the level moves per remaining frame, signed.
        ///
        /// Derived where the segment **starts**, from the level that is actually there:
        /// a note let go during its attack releases from where it had reached, over its
        /// authored release time. A step prepared from the sustain level would make that
        /// duration wrong for every short note, and with a sustain of zero it would be a
        /// step of zero, which never arrives.
        step: f32,
        /// Frames left in the current segment.
        remaining: SegmentFrames,
        /// Total frames of the current segment when it started (ADR-0105).
        total: SegmentFrames,
        /// Curvature latched when the current segment started (ADR-0105).
        ///
        /// Latching the active segment's curve in state keeps live plan migration
        /// (`render/migration.rs`) click-free when a curve parameter is edited mid-segment;
        /// the new curve takes effect on the next segment transition or gate edge.
        curve: f32,
        /// Whether the gate is currently held.
        ///
        /// Kept so that Attack begins on a low-to-high **transition** rather than on any
        /// positive value: automation that emits the same held gate every quantum would
        /// otherwise restart the note continuously and never let it settle.
        held: bool,
        /// The scale [`ENVELOPE_VELOCITY`] last set, applied to every emitted sample.
        ///
        /// Starts at [`Velocity::FULL`], so a plan rendered before its first note emits
        /// the envelope it was authored with. That is not a fallback for a missing
        /// magnitude: `SOUND-INV-021` refuses a plan whose note scope declares no velocity
        /// destination, so the only way to observe the initial value is to render before
        /// the first note-on.
        ///
        /// **Typed, not a raw `f32`**, because the domain is `[0, 1]` and the parameter path
        /// can present any finite value. [`Velocity::saturating`] is the documented
        /// policy that owns it; an independent review found this field holding a bare float
        /// with the clamp written at the assignment instead.
        velocity: Velocity,
    },
    /// A voice sum step's fade (ADR-0058): frames of the fade remaining and its whole
    /// length, both zero when no fade is in force.
    Sum {
        /// Frames left before the step's contribution reaches zero.
        fade_remaining: u32,
        /// The fade's length; zero is no fade, and unity gain.
        fade_total: u32,
    },
    /// The two integrator states of a state-variable filter.
    Filter {
        /// The band-pass integrator.
        band: f32,
        /// The low-pass integrator.
        low: f32,
        /// The corner frequency last read from its slot (`P07-S002`): a pair equal to the
        /// last one read re-derives nothing.
        cutoff: f32,
        /// The quality factor last read from its slot.
        resonance: f32,
        /// The coefficients in force: those of the last **usable** pair read, which is the
        /// pair above except where that pair had no usable filter and these were held.
        integrator: [f32; 3],
    },
    /// A phase accumulator and the sample-positioned frequency.
    ///
    /// No amplitude: it is a quantum-rate control, and since `SOUND-INV-024` a kernel reads
    /// such a control per frame from its slot's buffer rather than from a state field the
    /// renderer wrote once per quantum — the segment lives in the slot, not here.
    Sine {
        /// Normalized phase in `[0, 1)`.
        phase: f64,
        /// The current frequency.
        frequency: Hertz,
    },
    /// The same two values a sine keeps, for the sawtooth.
    ///
    /// A separate variant rather than a shared one, so that no control write can reach the
    /// wrong kernel's state through a shape the type system would have accepted.
    Saw {
        /// Normalized phase in `[0, 1)`.
        phase: f64,
        /// The current frequency.
        frequency: Hertz,
    },
}

/// Which segment of an envelope is running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Segment {
    /// The gate is low and the level is zero.
    Idle,
    /// Rising towards one.
    Attack,
    /// Falling towards the sustain level.
    Decay,
    /// Held at the sustain level.
    Sustain,
    /// Falling towards zero.
    Release,
}

/// Where a sampler is in a note (ADR-0026).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Playback {
    /// Nothing sounds.
    Idle,
    /// The region, or its loop, is being read.
    Playing,
    /// The off edge arrived in `Sustain` or `Loop` mode: the read continues under a
    /// linear fade of [`SUSTAIN_FADE_FRAMES`] frames.
    Fading,
}

impl NodeState {
    /// Whether every setting in the state is read again from the slots each quantum, so
    /// that a state begun under other settings follows new ones.
    pub(crate) const fn follows_slots(&self) -> bool {
        matches!(
            self,
            Self::Filter { .. } | Self::Distortion { .. } | Self::Delay { .. }
        )
    }

    /// Whether a state begun under `old` means the same under `new`, where neither the
    /// first state nor the size of the memory tells.
    pub(crate) fn serves(old: &PreparedNode, new: &PreparedNode) -> bool {
        match (old, new) {
            // The origin of a synchronized cycle is counted in cycles of its division.
            (
                PreparedNode::Lfo {
                    sync_division: old,
                    synced_cycles_per_frame: old_step,
                    ..
                },
                PreparedNode::Lfo {
                    sync_division: new,
                    synced_cycles_per_frame: new_step,
                    ..
                },
            ) => old == new && old_step == new_step,
            // The sums of the window that runs hold one lag for each coefficient.
            (
                PreparedNode::Vocoder { settings: old, .. },
                PreparedNode::Vocoder { settings: new, .. },
            ) => old.order == new.order,
            // A note keeps its pitch as a register of the clock that it started with.
            (
                PreparedNode::SidOscillator { settings: old, .. },
                PreparedNode::SidOscillator { settings: new, .. },
            ) => old.clock == new.clock,
            _ => true,
        }
    }

    /// Forget what was derived from the settings and kept, after they have changed.
    pub(crate) fn settings_changed(&mut self) {
        match self {
            // A state that is dirty already has not drawn the set that will sound.
            Self::ModalResonator { seed, drawn, dirty } if !*dirty => {
                *seed = *drawn;
                *dirty = true;
            }
            Self::SpatialPanner(state) => state.settings_changed(),
            Self::MultimodeFilter(state) => state.settings_changed(),
            Self::VocalTract(state) => state.settings_changed(),
            _ => {}
        }
    }

    /// The state a prepared node starts in.
    #[must_use]
    pub fn initial(prepared: &PreparedNode) -> Self {
        match prepared {
            PreparedNode::Script { seed, .. } => Self::Script {
                registers: perty_script::RegisterFile::new(
                    0,
                    seed.for_voice(crate::script::ScriptVoiceId::ZERO).as_u64(),
                ),
                seed: seed.for_voice(crate::script::ScriptVoiceId::ZERO),
                reset_pending: false,
                voice: crate::script::ScriptVoiceId::ZERO,
                first_sample: true,
            },
            PreparedNode::Sine { frequency, .. } => Self::Sine {
                phase: 0.0,
                frequency: *frequency,
            },
            PreparedNode::Saw { frequency, .. } => Self::Saw {
                phase: 0.0,
                frequency: *frequency,
            },
            PreparedNode::Filter {
                integrator,
                cutoff,
                resonance,
                ..
            } => Self::Filter {
                band: 0.0,
                low: 0.0,
                cutoff: cutoff.as_f32(),
                resonance: resonance.as_f32(),
                integrator: *integrator,
            },
            PreparedNode::Envelope { .. } | PreparedNode::AuxEnvelope { .. } => Self::Envelope {
                segment: Segment::Idle,
                level: 0.0,
                start: 0.0,
                target: 0.0,
                step: 0.0,
                remaining: SegmentFrames::NONE,
                total: SegmentFrames::NONE,
                curve: 0.0,
                held: false,
                velocity: Velocity::FULL,
            },
            PreparedNode::Copy | PreparedNode::UnisonSum { .. } => Self::Sum {
                fade_remaining: 0,
                fade_total: 0,
            },
            PreparedNode::VelocityScaler { .. } => Self::Scaled {
                velocity: Velocity::FULL,
            },
            PreparedNode::LaneGate { .. } => Self::LaneGate { lane: 0.0 },
            PreparedNode::Channel { muted, .. } => Self::Channel { muted: *muted },
            PreparedNode::VectorMixer { .. } => Self::Stateless,
            PreparedNode::Mix => Self::Stateless,
            PreparedNode::Balance { muted, .. } => Self::Balance { muted: *muted },
            PreparedNode::Phaser { .. } => Self::Phaser {
                stages: [[crate::dsp::AllpassState::ZERO; 2]; 6],
                phase: crate::dsp::Phase::ZERO,
                feedback: [0.0; 2],
            },
            PreparedNode::Univibe { .. } => Self::Univibe {
                stages: [[0.0; 2]; 4],
                phase: crate::dsp::Phase::ZERO,
                feedback: [0.0; 2],
            },
            PreparedNode::Flanger { .. } => Self::Flanger {
                write: crate::dsp::BufferIndex::ZERO,
                phase: crate::dsp::Phase::ZERO,
                feedback: [0.0; 2],
            },
            PreparedNode::EnsembleChorus { .. } => Self::EnsembleChorus {
                write: crate::dsp::BufferIndex::ZERO,
                phases: [
                    crate::dsp::Phase::ZERO,
                    crate::dsp::Phase::new(0.333),
                    crate::dsp::Phase::new(0.667),
                ],
                tone: [[0.0; 2]; 3],
                noise: crate::dsp::NoiseState::DEFAULT,
            },
            PreparedNode::Waveshaper { .. } => Self::Stateless,
            PreparedNode::TransientShaper { .. } => Self::TransientShaper {
                envelopes: [0.0; 2],
            },
            PreparedNode::CrossoverSplitter { .. } => Self::CrossoverSplitter {
                stages: [[[0.0; 4]; 4]; 2],
            },
            PreparedNode::FrequencyShifter { .. } => Self::FrequencyShifter {
                stages: [[[[0.0; 4]; 4]; 2]; 2],
                delay: [0.0; 2],
                phase: crate::dsp::Phase::ZERO,
            },
            PreparedNode::ModalResonator { .. } => Self::ModalResonator {
                seed: crate::dsp::NoiseState::DEFAULT,
                drawn: crate::dsp::NoiseState::DEFAULT,
                dirty: true,
            },
            PreparedNode::BbdDelay { .. } => Self::BbdDelay {
                cursor: 0,
                phase: 0.0,
                noise: 0x5EED_CAFE,
                input_filter: [0.0; 2],
                feedback_filter: [0.0; 2],
            },
            PreparedNode::Reverb { .. } => Self::Reverb {
                cursor: 0,
                low: [0.0; 2],
                input_low: [0.0; 2],
            },
            PreparedNode::Chorus { .. } => Self::Chorus {
                cursor: 0,
                phase: 0.0,
            },
            PreparedNode::Eq { .. } => Self::Eq {
                memory: [[0.0; 4]; 2],
            },
            PreparedNode::Limiter { .. } => Self::Limiter {
                cursor: 0,
                gain: 1.0,
                goal: 1.0,
                attack_step: 0.0,
            },
            PreparedNode::ReverseGateReverb { .. } => Self::ReverseGateReverb {
                capture: 0,
                snapshot: 0,
                play: 0,
                playing: false,
                rms: 0.0,
                count: 0,
                period: 0,
            },
            PreparedNode::GranularFx { .. } => Self::GranularFx {
                cursor: 0,
                spawn: 0.0,
                noise: crate::dsp::NoiseState::DEFAULT,
                captured: 0,
                was_unfrozen: false,
            },
            PreparedNode::ShimmerReverb { .. } => Self::ShimmerReverb {
                cursors: [0; 8],
                phases: [crate::dsp::Phase::ZERO; 8],
                low: [0.0; 8],
                high: [0.0; 8],
                pre: 0,
                shift: 0,
                read: 0.0,
                feedback: 0.0,
            },
            PreparedNode::Convolver { .. } => Self::Convolver(Default::default()),
            PreparedNode::PhaseVocoder { .. } => Self::Spectral(Default::default()),
            PreparedNode::SpectralBlur { .. } => Self::Spectral(Default::default()),
            PreparedNode::Vocoder { .. } => Self::Vocoder {
                pos: 0,
                gain: 1.0,
                dry_env: 0.0,
                wet_env: 0.0,
                corr: [0.0; 33],
            },
            PreparedNode::KineticModulator { .. } => Self::KineticModulator(Default::default()),
            PreparedNode::Fooglers { .. } => Self::Fooglers(Default::default()),
            PreparedNode::LaSynth { .. } => Self::LaSynth(Default::default()),
            PreparedNode::PadSynth { .. } => Self::PadSynth(Default::default()),
            PreparedNode::ChaoticOsc { .. } => Self::ChaoticOsc(Default::default()),
            PreparedNode::MathOscillator { settings, rate, .. } => {
                Self::MathOscillator(crate::voice::MathOscillatorState::new(*settings, *rate))
            }
            PreparedNode::BeatDetector { .. } => Self::BeatDetector(Default::default()),
            PreparedNode::PitchTracker { .. } => Self::PitchTracker(Default::default()),
            PreparedNode::KeyboardPanner { .. } => Self::KeyboardPanner(Default::default()),
            PreparedNode::FractalOsc { .. } => Self::FractalOsc(Default::default()),
            PreparedNode::Euclidean { .. } => Self::Euclidean(Default::default()),
            PreparedNode::RandomGates { settings, .. } => {
                Self::RandomGates(crate::voice::RandomGatesState {
                    initial_seed: settings.seed.as_u32().max(1),
                    rng_state: settings.seed.as_u32().max(1),
                    ..Default::default()
                })
            }
            PreparedNode::TuringMachine { .. } => Self::TuringMachine(Default::default()),
            PreparedNode::GranularOsc { .. } => Self::GranularOsc(Default::default()),
            PreparedNode::VocalTract { .. } => Self::VocalTract(Default::default()),
            PreparedNode::SpatialPanner { .. } => Self::SpatialPanner(Default::default()),
            PreparedNode::Fof { .. } => Self::Fof(Default::default()),
            PreparedNode::VoiceSynth { .. } => Self::VoiceSynth(Default::default()),
            PreparedNode::SidOscillator { settings, .. } => {
                Self::SidOscillator(crate::voice::SidOscillatorState::initial(*settings))
            }
            PreparedNode::Oscillator(prepared) => {
                Self::Oscillator(crate::voice::OscillatorState::initial(prepared.settings))
            }
            PreparedNode::MultimodeFilter(_) => {
                Self::MultimodeFilter(crate::voice::MultimodeFilterState::initial())
            }
            PreparedNode::BodyResonance { .. } => Self::BodyResonance(Default::default()),
            PreparedNode::LadderFilter { .. } => Self::LadderFilter(Default::default()),
            PreparedNode::FormantFilter { .. } => Self::FormantFilter(Default::default()),
            PreparedNode::DriftGenerator { settings, .. } => Self::DriftGenerator(
                crate::voice::DriftGeneratorState::for_seed(settings.seed.as_u32()),
            ),
            PreparedNode::SubOscillator { .. } => Self::SubOscillator(Default::default()),
            PreparedNode::AdditiveOsc { .. } => Self::AdditiveOsc(Default::default()),
            PreparedNode::AmFormant { .. } => Self::AmFormant(Default::default()),
            PreparedNode::RingMod { .. } => Self::RingMod(Default::default()),
            PreparedNode::Noise { settings, .. } => {
                Self::Noise(crate::voice::ColorNoiseState::new(settings.seed))
            }
            PreparedNode::Mixer { .. } => Self::Stateless,
            PreparedNode::Wavetable { .. } => Self::Wavetable(Default::default()),
            PreparedNode::Mseg { .. } => Self::Mseg(Default::default()),
            PreparedNode::AudioInput { .. } => Self::Stateless,
            PreparedNode::MechanicalNoise { settings, .. } => Self::MechanicalNoise(
                crate::voice::MechanicalNoiseState::for_seed(settings.seed.as_u32()),
            ),
            PreparedNode::EnvelopeFollower { .. } => Self::EnvelopeFollower(Default::default()),
            PreparedNode::TiltEq { .. } => Self::TiltEq([0.0; 2]),
            PreparedNode::Distortion { tone, rate, .. }
            | PreparedNode::HardClipDistortion { tone, rate, .. }
            | PreparedNode::TubeDistortion { tone, rate, .. }
            | PreparedNode::FoldbackDistortion { tone, rate, .. }
            | PreparedNode::BitcrushDistortion { tone, rate, .. }
            | PreparedNode::VariableDistortion { tone, rate, .. } => Self::Distortion {
                filters: [0.0; 2],
                tone: tone.as_f32(),
                coef: distortion_tone_coefficient(tone.as_f32(), *rate),
            },
            PreparedNode::Delay { tone, rate, .. } => Self::Delay {
                write: 0,
                filters: [0.0; 2],
                tone: tone.as_f32(),
                coef: delay_high_cut_coefficient(tone.as_f32(), *rate),
            },
            PreparedNode::Decimator(_) => Self::Decimator(Default::default()),
            PreparedNode::Latency { .. } => Self::Latency { write: 0, valid: 0 },
            PreparedNode::Compressor { .. } => Self::Compressor {
                envelope: COMPRESSOR_SILENCE_DB,
                filtered: 0.0,
                previous: 0.0,
            },
            PreparedNode::MidSide { .. }
            | PreparedNode::Trim { .. }
            | PreparedNode::MasterGain { .. }
            | PreparedNode::SoftClip
            | PreparedNode::HardClamp => Self::Stateless,
            PreparedNode::Send { muted, .. } => Self::Send { muted: *muted },
            PreparedNode::PostFaderSend { muted, .. } => Self::PostFaderSend { muted: *muted },
            PreparedNode::Controller { .. } | PreparedNode::NoteSource => Self::Stateless,
            PreparedNode::Lfo { seed, .. } => Self::Lfo(LfoState::for_seed(
                seed.map_or(0, |s| u64::from(s.as_u32())),
            )),
            PreparedNode::Sampler { map, .. } | PreparedNode::NoteSampler { map, .. } => {
                Self::Sampler {
                    cursor: crate::sample::prepared::SamplerCursor::initial(*map),
                    pitch: Hertz::ZERO,
                    glide: crate::voice::PitchGlideState::default(),
                    position: 0.0,
                    descending: false,
                    seam_l: 0.0,
                    seam_r: 0.0,
                    seam_remaining: 0.0,
                    rate: 0.0,
                    velocity: Velocity::FULL,
                    playback: Playback::Idle,
                    fade_remaining: 0,
                    held: false,
                }
            }
            PreparedNode::VoiceAmplifier { .. } => Self::Stateless,
            PreparedNode::VoiceOutput { .. } => Self::VoiceOutput(Default::default()),
            PreparedNode::Silence
            | PreparedNode::Amplifier
            | PreparedNode::Constant { .. }
            | PreparedNode::ControlConstant { .. }
            | PreparedNode::TransportClock { .. }
            | PreparedNode::Impulse { .. }
            | PreparedNode::Gain { .. } => Self::Stateless,
        }
    }

    /// Decorrelate native stochastic nodes by stable node identity and local voice instance.
    pub(crate) fn initialize_noise_instance(
        &mut self,
        prepared: &PreparedNode,
        instance: crate::plan::VoiceInstanceIndex,
    ) {
        // Instance indices are bounded by the plan's u16 voice count.
        let ordinal = u32::try_from(instance.as_usize()).unwrap_or(u32::MAX);
        let offset = ordinal.wrapping_mul(0x9E37_79B1);
        match (self, prepared) {
            (Self::RandomGates(state), PreparedNode::RandomGates { settings, .. }) => {
                state.initial_seed = settings
                    .seed
                    .as_u32()
                    .wrapping_add(ordinal.wrapping_mul(0x9E37_79B9))
                    .max(1);
                state.rng_state = state.initial_seed;
            }
            (Self::Noise(state), PreparedNode::Noise { settings, .. }) => {
                *state = crate::voice::ColorNoiseState::new(crate::voice::VoiceNoiseSeed::new(
                    settings.seed.as_u32().wrapping_add(offset),
                ));
            }
            (Self::MechanicalNoise(state), PreparedNode::MechanicalNoise { settings, .. }) => {
                *state = crate::voice::MechanicalNoiseState::for_seed(
                    settings.seed.as_u32().wrapping_add(offset),
                )
            }
            (Self::DriftGenerator(state), PreparedNode::DriftGenerator { settings, .. }) => {
                *state = crate::voice::DriftGeneratorState::for_seed(
                    settings.seed.as_u32().wrapping_add(offset),
                )
            }
            (
                Self::Lfo(state),
                PreparedNode::Lfo {
                    seed: Some(seed), ..
                },
            ) => {
                let voice_seed = u64::from(seed.as_u32())
                    ^ u64::from(ordinal).wrapping_mul(0x9E37_79B9_7F4A_7C15);
                *state = LfoState::for_seed(voice_seed);
            }
            _ => {}
        }
    }
    /// What this state holds for one of its sample-positioned controls, for a test that
    /// reads the kernel's own record of the last write it applied.
    ///
    /// `None` where the kind keeps no such control. Test-only since `P05-S007b`: the
    /// stored base a slot starts from is [`authored_value`]'s, and no production path reads
    /// state back.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn control_value(&self, control: ControlIndex) -> Option<ParameterValue> {
        match self {
            Self::Sine { frequency, .. } => match control {
                SINE_FREQUENCY => ParameterValue::new(frequency.as_f32()).ok(),
                _ => None,
            },
            Self::Saw { frequency, .. } => match control {
                SAW_FREQUENCY => ParameterValue::new(frequency.as_f32()).ok(),
                _ => None,
            },
            Self::Envelope { held, velocity, .. } => match control {
                ENVELOPE_GATE => Some(if *held {
                    ParameterValue::ONE
                } else {
                    ParameterValue::ZERO
                }),
                ENVELOPE_VELOCITY => ParameterValue::new(velocity.as_f32()).ok(),
                _ => None,
            },
            Self::Scaled { velocity } => match control {
                VELOCITY_SCALER_VELOCITY => ParameterValue::new(velocity.as_f32()).ok(),
                _ => None,
            },
            Self::LaneGate { lane } => match control {
                LANE_GATE_LANE => ParameterValue::new(*lane).ok(),
                _ => None,
            },
            Self::Channel { muted } => match control {
                CHANNEL_MUTE => Some(if *muted {
                    ParameterValue::ONE
                } else {
                    ParameterValue::ZERO
                }),
                _ => None,
            },
            Self::Send { muted } => match control {
                SEND_MUTE => Some(if *muted {
                    ParameterValue::ONE
                } else {
                    ParameterValue::ZERO
                }),
                _ => None,
            },
            Self::PostFaderSend { muted } => match control {
                POST_FADER_SEND_MUTE => Some(if *muted {
                    ParameterValue::ONE
                } else {
                    ParameterValue::ZERO
                }),
                _ => None,
            },
            Self::Balance { muted } => match control {
                BALANCE_MUTE => Some(if *muted {
                    ParameterValue::ONE
                } else {
                    ParameterValue::ZERO
                }),
                _ => None,
            },
            Self::Sampler {
                pitch,
                velocity,
                held,
                ..
            } => match control {
                SAMPLER_PITCH => Some(ParameterValue::from_frequency(*pitch)),
                SAMPLER_TRIGGER => Some(if *held {
                    ParameterValue::ONE
                } else {
                    ParameterValue::ZERO
                }),
                SAMPLER_VELOCITY => ParameterValue::new(velocity.as_f32()).ok(),
                _ => None,
            },
            Self::PadSynth(value) => match control {
                SAMPLER_TRIGGER => Some(if value.held {
                    ParameterValue::ONE
                } else {
                    ParameterValue::ZERO
                }),
                SAMPLER_PITCH => ParameterValue::new(value.pitch.as_f32()).ok(),
                _ => None,
            },
            Self::MathOscillator(value) => match control {
                SAMPLER_TRIGGER => Some(if value.held {
                    ParameterValue::ONE
                } else {
                    ParameterValue::ZERO
                }),
                SAMPLER_PITCH => ParameterValue::new(value.pitch.as_f32()).ok(),
                _ => None,
            },
            Self::SubOscillator(value) => match control {
                SAMPLER_TRIGGER => Some(if value.held {
                    ParameterValue::ONE
                } else {
                    ParameterValue::ZERO
                }),
                SAMPLER_PITCH => ParameterValue::new(value.pitch.as_f32()).ok(),
                _ => None,
            },
            Self::RingMod(value) => match control {
                SAMPLER_TRIGGER => Some(if value.held {
                    ParameterValue::ONE
                } else {
                    ParameterValue::ZERO
                }),
                SAMPLER_PITCH => ParameterValue::new(value.pitch.as_f32()).ok(),
                _ => None,
            },
            Self::AdditiveOsc(value) => match control {
                SAMPLER_TRIGGER => Some(if value.held {
                    ParameterValue::ONE
                } else {
                    ParameterValue::ZERO
                }),
                SAMPLER_PITCH => ParameterValue::new(value.pitch.as_f32()).ok(),
                _ => None,
            },
            Self::AmFormant(value) => match control {
                SAMPLER_TRIGGER => Some(if value.held {
                    ParameterValue::ONE
                } else {
                    ParameterValue::ZERO
                }),
                SAMPLER_PITCH => ParameterValue::new(value.pitch.as_f32()).ok(),
                _ => None,
            },
            Self::MechanicalNoise(value) => match control {
                SAMPLER_TRIGGER => Some(if value.held {
                    ParameterValue::ONE
                } else {
                    ParameterValue::ZERO
                }),
                SAMPLER_VELOCITY => ParameterValue::new(value.velocity.as_f32()).ok(),
                _ => None,
            },
            Self::EnvelopeFollower(value) => match control {
                SAMPLER_TRIGGER => Some(if value.held {
                    ParameterValue::ONE
                } else {
                    ParameterValue::ZERO
                }),
                _ => None,
            },
            Self::Oscillator(value) => match control {
                SAMPLER_PITCH => ParameterValue::new(value.pitch.as_f32()).ok(),
                _ => None,
            },
            Self::Filter { .. }
            | Self::Sum { .. }
            | Self::Lfo { .. }
            | Self::Script { .. }
            | Self::Phaser { .. }
            | Self::Univibe { .. }
            | Self::Flanger { .. }
            | Self::EnsembleChorus { .. }
            | Self::TransientShaper { .. }
            | Self::CrossoverSplitter { .. }
            | Self::FrequencyShifter { .. }
            | Self::ModalResonator { .. }
            | Self::BbdDelay { .. }
            | Self::Reverb { .. }
            | Self::Chorus { .. }
            | Self::Eq { .. }
            | Self::Limiter { .. }
            | Self::ReverseGateReverb { .. }
            | Self::GranularFx { .. }
            | Self::ShimmerReverb { .. }
            | Self::Vocoder { .. }
            | Self::BodyResonance(_)
            | Self::KineticModulator(_)
            | Self::Fooglers(_)
            | Self::LaSynth(_)
            | Self::ChaoticOsc(_)
            | Self::BeatDetector(_)
            | Self::PitchTracker(_)
            | Self::KeyboardPanner(_)
            | Self::FractalOsc(_)
            | Self::Euclidean(_)
            | Self::RandomGates(_)
            | Self::TuringMachine(_)
            | Self::Noise(_)
            | Self::Wavetable(_)
            | Self::Mseg(_)
            | Self::GranularOsc(_)
            | Self::VocalTract(_)
            | Self::SpatialPanner(_)
            | Self::Fof(_)
            | Self::VoiceSynth(_)
            | Self::SidOscillator(_)
            | Self::MultimodeFilter(_)
            | Self::LadderFilter(_)
            | Self::FormantFilter(_)
            | Self::DriftGenerator(_)
            | Self::Convolver(_)
            | Self::Spectral(_)
            | Self::TiltEq(_)
            | Self::VoiceOutput(_)
            | Self::Distortion { .. }
            | Self::Delay { .. }
            | Self::Decimator(_)
            | Self::Latency { .. }
            | Self::Compressor { .. }
            | Self::Stateless => None,
        }
    }
}

/// The frames of history a prepared record's kernel keeps between quanta, at its output
/// width (`SOUND-INV-033`): the delay's line, and nothing for every other record. Read
/// once, at preparation, to size the renderer's history slab; the declaration's timing
/// states the same figure through the same line length, and
/// `a_delays_history_is_charged_as_the_renderer_allocates_it` holds the two equal.
#[must_use]
pub fn history_frames(prepared: &PreparedNode) -> usize {
    match prepared {
        PreparedNode::PhaseVocoder { settings } => settings.processing().history(settings.fft_size),
        PreparedNode::SpectralBlur { settings } => settings.processing().history(settings.fft_size),
        PreparedNode::Fooglers { .. } => 256,
        PreparedNode::Convolver { layout, .. } => layout.frames(),
        PreparedNode::MathOscillator { settings, .. }
            if settings.algorithm == crate::voice::MathAlgo::KarplusStrong =>
        {
            crate::voice::math_oscillator::DELAY_SIZE
        }
        PreparedNode::Wavetable { .. } => crate::voice::wavetable::SAMPLES,
        PreparedNode::GranularOsc { rate, .. } => {
            crate::voice::grain_table_samples(rate.as_f32()) + crate::voice::GRAIN_POOL_SAMPLES
        }
        PreparedNode::VocalTract { .. } => crate::voice::tract::HISTORY,
        PreparedNode::SpatialPanner { .. } => crate::voice::spatial::HISTORY,
        PreparedNode::Fof { settings, .. } => {
            crate::voice::choir::history(settings.unison_voices, true)
        }
        PreparedNode::VoiceSynth { settings, .. } => {
            crate::voice::choir::history(settings.unison_voices, false)
        }
        PreparedNode::FractalOsc { .. } => 128,
        PreparedNode::PitchTracker { .. } => crate::spectral::TRACKER_HISTORY,
        PreparedNode::PadSynth { .. } => crate::spectral::PAD_HISTORY,
        PreparedNode::AdditiveOsc { .. } => 64,
        PreparedNode::Limiter { line, .. } => limiter_history_frames(*line),
        PreparedNode::ModalResonator { line, .. }
        | PreparedNode::BbdDelay { line, .. }
        | PreparedNode::Reverb { line, .. }
        | PreparedNode::Chorus { line, .. }
        | PreparedNode::ReverseGateReverb { line, .. }
        | PreparedNode::GranularFx { line, .. }
        | PreparedNode::ShimmerReverb { line, .. }
        | PreparedNode::Vocoder { line, .. }
        | PreparedNode::Flanger { line, .. }
        | PreparedNode::EnsembleChorus { line, .. }
        | PreparedNode::Delay { line, .. } => *line,
        PreparedNode::Decimator(rate) => rate.history(),
        PreparedNode::Latency { frames } => *frames,
        PreparedNode::Script { delay_frames, .. } => *delay_frames,
        _ => 0,
    }
}

/// The value a prepared record carries for one of its controls, where it carries one.
///
/// `SOUND-INV-023`'s **stored base**: what the node was prepared with, which is the
/// authored value. Read once, at admission, to seed the parameter slot; the compiler takes
/// the declaration's resting value where the record carries none, which is the envelope's
/// gate and velocity. Off the audio thread.
#[must_use]
pub(crate) fn authored_value(
    prepared: &PreparedNode,
    control: ControlIndex,
) -> Option<ParameterValue> {
    if control.as_driven().is_some() {
        return crate::node::driven::hot::base(prepared, control);
    }
    match prepared {
        PreparedNode::Sine {
            frequency,
            amplitude,
            ..
        } => match control {
            SINE_FREQUENCY => Some(ParameterValue::from_frequency(*frequency)),
            SINE_AMPLITUDE => Some(ParameterValue::from_amplitude(*amplitude)),
            _ => None,
        },
        PreparedNode::Saw {
            frequency,
            amplitude,
            ..
        } => match control {
            SAW_FREQUENCY => Some(ParameterValue::from_frequency(*frequency)),
            SAW_AMPLITUDE => Some(ParameterValue::from_amplitude(*amplitude)),
            _ => None,
        },
        PreparedNode::Envelope {
            attack,
            decay,
            release,
            sustain,
            velocity_sensitivity,
            ..
        }
        | PreparedNode::AuxEnvelope {
            attack,
            decay,
            release,
            sustain,
            velocity_sensitivity,
            ..
        } => match control {
            ENVELOPE_VELOCITY_SENSITIVITY => {
                Some(ParameterValue::from_level(*velocity_sensitivity))
            }
            ENVELOPE_ATTACK => Some(ParameterValue::saturating(attack.as_f32())),
            ENVELOPE_DECAY => Some(ParameterValue::saturating(decay.as_f32())),
            ENVELOPE_SUSTAIN => Some(ParameterValue::from_level(*sustain)),
            ENVELOPE_RELEASE => Some(ParameterValue::saturating(release.as_f32())),
            _ => None,
        },
        PreparedNode::Filter {
            cutoff, resonance, ..
        } => match control {
            FILTER_CUTOFF => Some(ParameterValue::saturating(cutoff.as_f32())),
            FILTER_RESONANCE => Some(ParameterValue::saturating(resonance.as_f32())),
            _ => None,
        },
        PreparedNode::MultimodeFilter(prepared) => match control {
            FILTER_CUTOFF => Some(ParameterValue::saturating(
                prepared.settings().cutoff.as_f32(),
            )),
            FILTER_RESONANCE => Some(ParameterValue::from_level(prepared.settings().resonance)),
            _ => None,
        },
        PreparedNode::VelocityScaler { sensitivity } => match control {
            VELOCITY_SCALER_SENSITIVITY => Some(ParameterValue::from_level(*sensitivity)),
            _ => None,
        },
        PreparedNode::Channel { fader, pan, muted } => match control {
            CHANNEL_FADER => Some(ParameterValue::from_amplitude(*fader)),
            CHANNEL_PAN => Some(ParameterValue::from_bipolar(*pan)),
            CHANNEL_MUTE => Some(if *muted {
                ParameterValue::ONE
            } else {
                ParameterValue::ZERO
            }),
            _ => None,
        },
        PreparedNode::Mix => None,
        PreparedNode::LaneGate { .. } => match control {
            LANE_GATE_LANE => Some(ParameterValue::ZERO),
            _ => None,
        },
        PreparedNode::Balance { level, pan, muted } => match control {
            BALANCE_LEVEL => Some(ParameterValue::from_amplitude(*level)),
            BALANCE_PAN => Some(ParameterValue::from_bipolar(*pan)),
            BALANCE_MUTE => Some(if *muted {
                ParameterValue::ONE
            } else {
                ParameterValue::ZERO
            }),
            _ => None,
        },
        PreparedNode::Trim { level } | PreparedNode::MasterGain { level } => match control {
            TRIM_LEVEL => Some(ParameterValue::from_amplitude(*level)),
            _ => None,
        },
        PreparedNode::Send { level, muted } => match control {
            SEND_LEVEL => Some(ParameterValue::from_amplitude(*level)),
            SEND_MUTE => Some(if *muted {
                ParameterValue::ONE
            } else {
                ParameterValue::ZERO
            }),
            _ => None,
        },
        PreparedNode::PostFaderSend {
            fader,
            pan,
            muted,
            level,
        } => match control {
            POST_FADER_SEND_FADER => Some(ParameterValue::from_amplitude(*fader)),
            POST_FADER_SEND_PAN => Some(ParameterValue::from_bipolar(*pan)),
            POST_FADER_SEND_MUTE => Some(if *muted {
                ParameterValue::ONE
            } else {
                ParameterValue::ZERO
            }),
            POST_FADER_SEND_LEVEL => Some(ParameterValue::from_amplitude(*level)),
            _ => None,
        },
        PreparedNode::Distortion {
            drive, tone, mix, ..
        }
        | PreparedNode::HardClipDistortion {
            drive, tone, mix, ..
        }
        | PreparedNode::TubeDistortion {
            drive, tone, mix, ..
        }
        | PreparedNode::FoldbackDistortion {
            drive, tone, mix, ..
        }
        | PreparedNode::BitcrushDistortion {
            drive, tone, mix, ..
        }
        | PreparedNode::VariableDistortion {
            drive, tone, mix, ..
        } => match control {
            DISTORTION_DRIVE => Some(ParameterValue::from_level(*drive)),
            DISTORTION_TONE => Some(ParameterValue::from_level(*tone)),
            DISTORTION_MIX => Some(ParameterValue::from_level(*mix)),
            _ => None,
        },
        PreparedNode::Delay {
            time_left,
            time_right,
            feedback,
            mix,
            tone,
            ..
        } => match control {
            DELAY_TIME_LEFT => Some(ParameterValue::saturating(time_left.as_f32())),
            DELAY_TIME_RIGHT => Some(ParameterValue::saturating(time_right.as_f32())),
            DELAY_FEEDBACK => Some(ParameterValue::saturating(feedback.as_f32())),
            DELAY_MIX => Some(ParameterValue::from_level(*mix)),
            DELAY_TONE => Some(ParameterValue::from_level(*tone)),
            _ => None,
        },
        PreparedNode::Reverb { settings, .. } => {
            (control == REVERB_MIX).then_some(ParameterValue::from_level(settings.mix))
        }
        PreparedNode::SidOscillator { settings, .. } => match control {
            SAMPLER_PITCH => Some(ParameterValue::from_frequency(Hertz::A4)),
            SID_OSCILLATOR_PULSE_WIDTH => {
                Some(ParameterValue::from_level(settings.pw_reg.as_normalized()))
            }
            _ => None,
        },
        PreparedNode::VoiceSynth { .. }
        | PreparedNode::Fof { .. }
        | PreparedNode::VocalTract { .. }
        | PreparedNode::Wavetable { .. }
        | PreparedNode::GranularOsc { .. }
        | PreparedNode::MathOscillator { .. }
        | PreparedNode::PadSynth { .. }
        | PreparedNode::SubOscillator { .. }
        | PreparedNode::RingMod { .. }
        | PreparedNode::AdditiveOsc { .. } => {
            (control == SAMPLER_PITCH).then_some(ParameterValue::from_frequency(Hertz::A4))
        }
        PreparedNode::GranularFx { settings, .. } => {
            (control == GRANULAR_FX_FREEZE).then_some(if settings.freeze {
                ParameterValue::ONE
            } else {
                ParameterValue::ZERO
            })
        }
        PreparedNode::SpectralBlur { settings } => {
            (control == SPECTRAL_BLUR_FREEZE).then_some(if settings.freeze {
                ParameterValue::ONE
            } else {
                ParameterValue::ZERO
            })
        }
        PreparedNode::TransientShaper { .. }
        | PreparedNode::Eq { .. }
        | PreparedNode::FormantFilter { .. }
        | PreparedNode::CrossoverSplitter { .. }
        | PreparedNode::FrequencyShifter { .. }
        | PreparedNode::ModalResonator { .. }
        | PreparedNode::BbdDelay { .. }
        | PreparedNode::Chorus { .. }
        | PreparedNode::Limiter { .. }
        | PreparedNode::ReverseGateReverb { .. }
        | PreparedNode::ShimmerReverb { .. }
        | PreparedNode::Convolver { .. }
        | PreparedNode::PhaseVocoder { .. }
        | PreparedNode::Vocoder { .. }
        | PreparedNode::Waveshaper { .. }
        | PreparedNode::Phaser { .. }
        | PreparedNode::Univibe { .. }
        | PreparedNode::Flanger { .. }
        | PreparedNode::EnsembleChorus { .. }
        | PreparedNode::BodyResonance { .. }
        | PreparedNode::VectorMixer { .. }
        | PreparedNode::LadderFilter { .. }
        | PreparedNode::DriftGenerator { .. }
        | PreparedNode::AmFormant { .. }
        | PreparedNode::Noise { .. }
        | PreparedNode::Mixer { .. }
        | PreparedNode::Mseg { .. }
        | PreparedNode::AudioInput { .. }
        | PreparedNode::MechanicalNoise { .. }
        | PreparedNode::KineticModulator { .. }
        | PreparedNode::Fooglers { .. }
        | PreparedNode::LaSynth { .. }
        | PreparedNode::ChaoticOsc { .. }
        | PreparedNode::BeatDetector { .. }
        | PreparedNode::PitchTracker { .. }
        | PreparedNode::KeyboardPanner { .. }
        | PreparedNode::FractalOsc { .. }
        | PreparedNode::Euclidean { .. }
        | PreparedNode::RandomGates { .. }
        | PreparedNode::TuringMachine { .. }
        | PreparedNode::SpatialPanner { .. }
        | PreparedNode::EnvelopeFollower { .. }
        | PreparedNode::MidSide { .. }
        | PreparedNode::TiltEq { .. }
        | PreparedNode::SoftClip
        | PreparedNode::HardClamp
        | PreparedNode::Decimator(_)
        | PreparedNode::Latency { .. } => None,
        PreparedNode::Controller { .. } | PreparedNode::NoteSource => Some(ParameterValue::ZERO),
        PreparedNode::Lfo { rate, depth, .. } => match control {
            LFO_RATE => Some(ParameterValue::from_frequency(*rate)),
            LFO_DEPTH => Some(ParameterValue::from_level(*depth)),
            _ => None,
        },
        PreparedNode::Sampler {
            level,
            velocity_sensitivity,
            ..
        }
        | PreparedNode::NoteSampler {
            level,
            velocity_sensitivity,
            ..
        } => match control {
            SAMPLER_LEVEL => Some(ParameterValue::from_amplitude(*level)),
            SAMPLER_VELOCITY_SENSITIVITY => Some(ParameterValue::from_level(*velocity_sensitivity)),
            _ => None,
        },
        PreparedNode::Oscillator(prepared) => match control {
            SAMPLER_PITCH => Some(ParameterValue::from_frequency(Hertz::A4)),
            OSCILLATOR_LEVEL => Some(ParameterValue::from_gain(prepared.settings.level)),
            OSCILLATOR_UNISON_DETUNE => {
                Some(ParameterValue::from_cents(prepared.settings.unison_detune))
            }
            _ => None,
        },
        PreparedNode::VoiceAmplifier { level, pan, .. } => match control {
            VOICE_AMPLIFIER_LEVEL => Some(ParameterValue::from_amplitude(*level)),
            VOICE_AMPLIFIER_PAN => Some(ParameterValue::from_bipolar(*pan)),
            _ => None,
        },
        PreparedNode::Silence
        | PreparedNode::Constant { .. }
        | PreparedNode::ControlConstant { .. }
        | PreparedNode::TransportClock { .. }
        | PreparedNode::Impulse { .. }
        | PreparedNode::Gain { .. }
        | PreparedNode::Amplifier
        | PreparedNode::UnisonSum { .. }
        | PreparedNode::Copy
        | PreparedNode::VoiceOutput { .. }
        | PreparedNode::Compressor { .. }
        | PreparedNode::Script { .. } => None,
    }
}

/// Which control of a node kind a parameter event moves.
///
/// A node-local index, not an identity: the compiler resolves `(node, parameter)` to a
/// slot and this index once, and the render loop carries neither name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[must_use]
pub struct ControlIndex(u8);

impl ControlIndex {
    /// Restore the node's state to its prepared record at the frame named (ADR-0058).
    ///
    /// **Reserved to the render loop**: no declaration may use it, and a test holds every
    /// declared control below [`Self::RESERVED_FLOOR`]. It reaches a kernel as a timed
    /// control like any other, so the reset lands at a sample rather than a boundary.
    pub const RESET: Self = Self(u8::MAX);
    /// Fade the step's output linearly from one to zero over the frames the value carries,
    /// then hold silence until [`Self::RESET`] (ADR-0058). Handled by the voice-sum kernels.
    pub const FADE_OUT: Self = Self(u8::MAX - 1);
    /// Every declared control index is below this.
    pub const RESERVED_FLOOR: Self = Self(u8::MAX - 1);

    /// A control index.
    pub const fn new(index: u8) -> Self {
        Self(index)
    }

    /// The control of a setting that the prepared record holds. It has a slot only in a plan
    /// where something moves it.
    pub(crate) const fn driven(index: u8) -> Self {
        Self(Self::FIRST_DRIVEN + index)
    }

    /// The place of a driven control in the table of its kind.
    pub(crate) const fn as_driven(self) -> Option<u8> {
        if self.0 < Self::FIRST_DRIVEN || self.0 >= Self::RESERVED_FLOOR.0 {
            return None;
        }
        Some(self.0 - Self::FIRST_DRIVEN)
    }

    const FIRST_DRIVEN: u8 = 128;

    /// The raw index.
    pub const fn as_u8(self) -> u8 {
        self.0
    }
}

/// An envelope's gate control.
pub const ENVELOPE_GATE: ControlIndex = ControlIndex::new(0);

/// An envelope's velocity control: the scale its emitted level is multiplied by.
///
/// `SOUND-INV-021`'s velocity destination. It is a **level**, not an edge: a note-on writes
/// it beside the gate and it stays until the next one writes it, which is why it lives in
/// state rather than being consumed by the frame it arrives on.
///
/// It scales the *emitted* level rather than the attack's target, which is V1's law read at
/// `crates/synth_modules/src/envelope.rs` and recorded in ADR-0025: V1 attacks to `1.0`,
/// keeps the authored sustain as its internal target, and multiplies the completed level.
/// Aiming the attack at the velocity instead would hard-code full sensitivity and would break
/// on this kernel's own handoff, which assigns `level = 1.0` unconditionally.
pub const ENVELOPE_VELOCITY: ControlIndex = ControlIndex::new(1);

/// The envelope's velocity sensitivity, `s` in V1's `1 − s × (1 − v)` (ADR-0059): a
/// quantum-rate control, read per frame from its slot's ramp.
pub const ENVELOPE_VELOCITY_SENSITIVITY: ControlIndex = ControlIndex::new(2);
/// The envelope's attack, in seconds; quantum-rate (`P07-S002`).
pub const ENVELOPE_ATTACK: ControlIndex = ControlIndex::new(3);
/// The envelope's decay, in seconds.
pub const ENVELOPE_DECAY: ControlIndex = ControlIndex::new(4);
/// The envelope's sustain level.
pub const ENVELOPE_SUSTAIN: ControlIndex = ControlIndex::new(5);
/// The envelope's release, in seconds.
pub const ENVELOPE_RELEASE: ControlIndex = ControlIndex::new(6);
/// The filter's corner frequency; quantum-rate (`P07-S002`).
pub const FILTER_CUTOFF: ControlIndex = ControlIndex::new(0);
/// The filter's quality factor.
pub const FILTER_RESONANCE: ControlIndex = ControlIndex::new(1);

/// The velocity scaler's velocity destination (ADR-0059): `SOUND-INV-021`'s second velocity
/// write, held as a level like the envelope's.
pub const VELOCITY_SCALER_VELOCITY: ControlIndex = ControlIndex::new(0);
/// The lane of the note that a lane gate's voice plays.
pub const LANE_GATE_LANE: ControlIndex = ControlIndex::new(0);

/// The velocity scaler's sensitivity, `s` in V1's `(1 − s) + s × v` (ADR-0059).
pub const VELOCITY_SCALER_SENSITIVITY: ControlIndex = ControlIndex::new(1);
/// The sampler's trigger destination: the note's on and off edges (ADR-0026).
pub const SAMPLER_TRIGGER: ControlIndex = ControlIndex::new(0);
/// The sampler's pitch destination: the frequency the scope's tuning resolves.
pub const SAMPLER_PITCH: ControlIndex = ControlIndex::new(1);
/// MIDI key number normalized by 127 for keyboard panning.
pub const KEYBOARD_KEY: ControlIndex = ControlIndex::new(3);
/// The sampler's velocity destination.
pub const SAMPLER_VELOCITY: ControlIndex = ControlIndex::new(2);
/// The sampler's level, V1's `level`: a quantum-rate control, read per frame.
pub const SAMPLER_LEVEL: ControlIndex = ControlIndex::new(3);
/// The sampler's velocity sensitivity, `s` in V1's `(1 − s) + s × v`.
pub const SAMPLER_VELOCITY_SENSITIVITY: ControlIndex = ControlIndex::new(4);
/// A sine's frequency control.
pub const SINE_FREQUENCY: ControlIndex = ControlIndex::new(0);
/// A sine's amplitude control.
pub const SINE_AMPLITUDE: ControlIndex = ControlIndex::new(1);

/// A sawtooth's frequency control.
pub const SAW_FREQUENCY: ControlIndex = ControlIndex::new(0);

/// A sawtooth's amplitude control.
pub const SAW_AMPLITUDE: ControlIndex = ControlIndex::new(1);
/// An LFO's rate, quantum-rate (`SOUND-INV-027`).
pub const LFO_RATE: ControlIndex = ControlIndex::new(0);
/// An LFO's depth, quantum-rate.
pub const LFO_DEPTH: ControlIndex = ControlIndex::new(1);
/// A mix channel's fader, quantum-rate, read per frame from its ramp (`SOUND-INV-031`).
pub const CHANNEL_FADER: ControlIndex = ControlIndex::new(0);
/// A mix channel's pan, quantum-rate, read per frame from its ramp.
pub const CHANNEL_PAN: ControlIndex = ControlIndex::new(1);
/// A mix channel's mute, sample-positioned: held from the frame it lands on.
pub const CHANNEL_MUTE: ControlIndex = ControlIndex::new(2);
/// A balance stage's level, quantum-rate, read per frame from its ramp (`SOUND-INV-032`).
pub const BALANCE_LEVEL: ControlIndex = ControlIndex::new(0);
/// A balance stage's pan, quantum-rate, read per frame from its ramp.
pub const BALANCE_PAN: ControlIndex = ControlIndex::new(1);
/// A balance stage's mute, sample-positioned: held from the frame it lands on.
pub const BALANCE_MUTE: ControlIndex = ControlIndex::new(2);
/// A trim's level, quantum-rate, read per frame from its ramp (`SOUND-INV-032`).
pub const TRIM_LEVEL: ControlIndex = ControlIndex::new(0);
/// A voice amplifier's level, quantum-rate with `Smoothing::Quantum` (`P05-R001`).
pub const VOICE_AMPLIFIER_LEVEL: ControlIndex = ControlIndex::new(0);
/// A voice amplifier's pan, quantum-rate bipolar `[-1, 1]`.
pub const VOICE_AMPLIFIER_PAN: ControlIndex = ControlIndex::new(1);
/// An oscillator's linear output level, quantum-rate under `PhysicalLinearAdditive`.
pub const OSCILLATOR_LEVEL: ControlIndex = ControlIndex::new(2);
/// The cents between an oscillator's lowest and highest unison voice, quantum-rate.
pub const OSCILLATOR_UNISON_DETUNE: ControlIndex = ControlIndex::new(3);
/// A SID oscillator's pulse width as a part of its register, quantum-rate.
pub const SID_OSCILLATOR_PULSE_WIDTH: ControlIndex = ControlIndex::new(2);
/// A reverb's mix, quantum-rate.
pub const REVERB_MIX: ControlIndex = ControlIndex::new(0);
/// A send's level, quantum-rate, read per frame from its ramp (`SOUND-INV-034`).
pub const SEND_LEVEL: ControlIndex = ControlIndex::new(0);
/// A send's mute, sample-positioned: held from the frame it lands on.
pub const SEND_MUTE: ControlIndex = ControlIndex::new(1);
/// A post-fader send's fader, the channel's, quantum-rate (`SOUND-INV-034`).
pub const POST_FADER_SEND_FADER: ControlIndex = ControlIndex::new(0);
/// A post-fader send's pan, the channel's, quantum-rate.
pub const POST_FADER_SEND_PAN: ControlIndex = ControlIndex::new(1);
/// A post-fader send's mute, the channel's, sample-positioned.
pub const POST_FADER_SEND_MUTE: ControlIndex = ControlIndex::new(2);
/// A post-fader send's level, quantum-rate; the third ramp, after the fader's and the pan's.
pub const POST_FADER_SEND_LEVEL: ControlIndex = ControlIndex::new(3);
/// A distortion's drive (`SOUND-INV-033`).
pub const DISTORTION_DRIVE: ControlIndex = ControlIndex::new(0);
/// A distortion's tone.
pub const DISTORTION_TONE: ControlIndex = ControlIndex::new(1);
/// A distortion's mix.
pub const DISTORTION_MIX: ControlIndex = ControlIndex::new(2);
/// A delay's left time (`SOUND-INV-033`).
pub const DELAY_TIME_LEFT: ControlIndex = ControlIndex::new(0);
/// A delay's right time.
pub const DELAY_TIME_RIGHT: ControlIndex = ControlIndex::new(1);
/// A delay's feedback.
pub const DELAY_FEEDBACK: ControlIndex = ControlIndex::new(2);
/// A delay's mix.
pub const DELAY_MIX: ControlIndex = ControlIndex::new(3);
/// A delay's feedback high cut.
pub const DELAY_TONE: ControlIndex = ControlIndex::new(4);
/// A spectral blur's freeze toggle (`>= 0.5` locks spectrum under `ThresholdedBoolean`).
pub const SPECTRAL_BLUR_FREEZE: ControlIndex = ControlIndex::new(0);
/// A granular effect's freeze toggle (`>= 0.5` locks capture ring under `ThresholdedBoolean`).
pub const GRANULAR_FX_FREEZE: ControlIndex = ControlIndex::new(0);

/// What one of a kernel's inputs turned out to be.
///
/// Three states, and they mean three different things — collapsing any two of them is a
/// silent behaviour change. An unpatched input is silence the node must *produce*; an
/// in-place input is a buffer the node must read **from its own output**, which is
/// ADR-0005's merge; a patched input is an ordinary distinct region.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum InputBuffer<'a> {
    /// Nothing is patched here.
    Unpatched,
    /// The arena gave this input the output's own slot.
    InPlace,
    /// A distinct region of the arena.
    Patched(&'a [f32]),
}

/// The buffers one kernel call may touch, and where the quantum sits in the plan.
///
/// A borrow of the arena, resolved by [`bind`] from the slots the compiler assigned: one
/// mutable output and up to [`MAX_INPUTS`] inputs, each of them a distinct region or one
/// of the two states above.
///
/// The fields are public because this **is** the kernel interface: a kernel is a free
/// function over these three things, and a caller that writes one — or measures one, as
/// the ADR-0004 evidence harness does — needs to build the same borrow bundle the
/// renderer builds.
#[derive(Debug)]
pub struct NodeIo<'a> {
    /// Voice assignment positions in this quantum. Empty for unvoiced nodes.
    pub assignments: crate::time::VoiceAssignments,
    /// Optional signal buffers for additional independently routed outputs.
    pub auxiliary: [Option<&'a mut [f32]>; MAX_AUXILIARY_OUTPUTS],
    /// The buffer this node writes: `Q` frames of [`Self::channels`], interleaved.
    pub out: &'a mut [f32],
    /// How many channels the output holds, frame-major.
    ///
    /// ADR-0041. A kernel is told its channel count and must be correct for
    /// every count its own ports admit; a mono-only kernel is told `Mono` and its port
    /// table says why that is the only value it can see.
    pub channels: ChannelLayout,
    /// The buffers it reads, in port order.
    pub inputs: [InputBuffer<'a>; MAX_INPUTS],
    /// The plan position of each frame in this quantum.
    pub timeline: crate::time::QuantumTimeline<'a>,
    /// This node's sample-positioned control changes, due inside this quantum.
    ///
    /// ADR-0001, as ADR-0043 restated it: a note-on, note-off, gate or
    /// retrigger occurs at the offset its render position names rather than at the
    /// boundary that follows it, and a kernel is the only place that knows where its
    /// samples are. The renderer resolves that position before it builds this slice, so a
    /// kernel never sees the distinction between a stamp and a clamped position. Ascending by offset, and empty for every quantum
    /// and every node kind that has none — which is all of them but the envelope today.
    ///
    /// The renderer resolves these once per quantum, so this is not a control-rate
    /// evaluation happening more than once (ADR-0001) and it is not the
    /// event-boundary quantum split the rule reserves for Phase 3: the schedule is still
    /// walked exactly once, and only the node the edge names sees it.
    pub controls: &'a [TimedControl],
    /// This node's quantum-rate controls, one value per frame each, in the declaration's
    /// control order — `SOUND-INV-024`'s segment, already advanced by the slot.
    ///
    /// A kernel reads one value per sample from here and never advances anything: the
    /// renderer advanced every slot before the schedule walk, so what a frame reads is the
    /// segment's value at that frame, and its last frame reads exactly the target.
    pub ramps: &'a [f32],
    /// The signal this node keeps between quanta, at its output width — the history its
    /// kind declared (`SOUND-INV-033`), allocated once per scheduled step by the renderer
    /// and handed back to the same step every quantum. Empty for every kind that declares
    /// none, which is every kind but the delay today.
    pub history: &'a mut [f32],
    /// The plan's prepared samples, indexed by a prepared record's [`crate::plan::SampleSlot`]
    /// (ADR-0026). Read through one index; the frames sit behind an `Arc` the plan holds.
    pub samples: &'a [PreparedSample],
    /// The owner-qualified map bank; missing resources preserve state and silence output.
    pub sampler_maps: crate::sample::prepared::SamplerMapResources<'a>,
    /// Prepared numeric script bindings and parameter layers.
    pub scripts: crate::script::ScriptResources<'a>,
}

/// One control change at a resolved offset inside the quantum.
///
/// The sample-positioned twin of a slot's quantum-rate buffer: the same node-local control
/// index and the same value, plus the offset the change happens at. The renderer builds
/// these from the events a quantum is due; a kernel applies them as it reaches each frame.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct TimedControl {
    pub(crate) processing_rate: crate::oversampling::InstrumentRate,
    pub offset: QuantumOffset,
    pub action: NodeControlAction,
}

/// A scalar parameter or an owner-checked sampler context, never a float ordinal.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub enum NodeControlAction {
    Scalar(ScalarControl),
    Sampler(crate::sample::prepared::SamplerContext),
}
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct ScalarControl {
    pub control: ControlIndex,
    pub value: ParameterValue,
}
impl TimedControl {
    pub(crate) const fn frame(self) -> usize {
        self.offset.as_usize() * self.processing_rate.factor()
    }

    pub const fn parameter(
        offset: QuantumOffset,
        control: ControlIndex,
        value: ParameterValue,
    ) -> Self {
        Self {
            offset,
            processing_rate: crate::oversampling::InstrumentRate::Base,
            action: NodeControlAction::Scalar(ScalarControl { control, value }),
        }
    }
    pub(crate) const fn sampler(
        offset: QuantumOffset,
        context: crate::sample::prepared::SamplerContext,
    ) -> Self {
        Self {
            offset,
            processing_rate: crate::oversampling::InstrumentRate::Base,
            action: NodeControlAction::Sampler(context),
        }
    }
    pub const fn scalar(self) -> Option<ScalarControl> {
        match self.action {
            NodeControlAction::Scalar(value) => Some(value),
            NodeControlAction::Sampler(_) => None,
        }
    }
    pub(crate) const FILL: Self = Self::parameter(
        QuantumOffset::ZERO,
        ControlIndex::new(u8::MAX),
        ParameterValue::ZERO,
    );
}

/// Borrow the arena regions one step names.
///
/// The one place a kernel's slots become slices. It hands out **one** mutable region and
/// up to [`MAX_INPUTS`] shared ones, each a different chunk of one flat allocation, by
/// walking the chunks in ascending offset order and splitting each off in turn — so no
/// two borrows can overlap and none of it needs `unsafe`. An input naming the output's
/// chunk is reported as `None` rather than borrowed twice.
///
/// `regions` is the plan's table: since
/// ADR-0041
/// a slot's place in the arena is an offset and a length the plan **records**,
/// because a signal occupies `c * Q` samples and multiplying a slot index by the quantum
/// no longer describes anything.
pub fn bind<'a>(
    buffers: &'a mut [f32],
    regions: &[BufferRegion],
    step: &NodeStep,
    timeline: crate::time::QuantumTimeline<'a>,
    controls: &'a [TimedControl],
    ramps: &'a [f32],
    resources: NodeResources<'a>,
) -> Option<NodeIo<'a>> {
    let mut out: Option<&'a mut [f32]> = None;
    let mut auxiliary = [None, None, None];
    let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
    let mut rest = buffers;
    let mut consumed = 0_usize;

    // The roles in ascending offset order, worked out at admission. Walking them forwards
    // and splitting each region off in turn is what lets one mutable and up to 32 shared
    // borrows of one allocation coexist without `unsafe` — and there is nothing to decide
    // here, because the compiler already decided it.
    for role in *step.order() {
        let slot = match role {
            0 => step.out(),
            u8::MAX => break,
            role if usize::from(role) > MAX_INPUTS => step
                .auxiliary()
                .get(usize::from(role) - MAX_INPUTS - 1)
                .copied()
                .flatten()?,
            _ => match step.inputs().get(role as usize - 1).copied().flatten() {
                Some(slot) => slot,
                None => break,
            },
        };
        let region = regions.get(slot.index()).copied()?;
        let skip = region.offset().checked_sub(consumed)?;
        // `rest` is moved out and put back, which is what lets each piece keep the
        // arena's own lifetime instead of a reborrow that ends with the loop body.
        let taken = rest;
        let (_, tail) = taken.split_at_mut_checked(skip)?;
        let (piece, remainder) = tail.split_at_mut_checked(region.length())?;
        rest = remainder;
        consumed = consumed.checked_add(skip)?.checked_add(region.length())?;
        match role {
            0 => out = Some(piece),
            role if usize::from(role) > MAX_INPUTS => {
                *auxiliary.get_mut(usize::from(role) - MAX_INPUTS - 1)? = Some(piece);
            }
            _ => {
                if let Some(entry) = inputs.get_mut(role as usize - 1) {
                    *entry = InputBuffer::Patched(piece);
                }
            }
        }
    }

    // The inputs that borrow nothing of their own: unpatched, the output's own slot, or
    // a region an earlier input already holds.
    for (index, binding) in step.bindings().iter().enumerate() {
        let resolved = match binding {
            InputBinding::Distinct => continue,
            InputBinding::Unpatched => InputBuffer::Unpatched,
            InputBinding::InPlace => InputBuffer::InPlace,
            InputBinding::Mirrors(earlier) => match inputs.get(*earlier as usize).copied() {
                Some(source) => source,
                None => InputBuffer::Unpatched,
            },
        };
        if let Some(entry) = inputs.get_mut(index) {
            *entry = resolved;
        }
    }

    if step.reads_host_input() {
        inputs[0] = InputBuffer::Patched(resources.host_input);
    }

    let mut timeline = timeline;
    timeline.rate = step.processing_rate;
    Some(NodeIo {
        assignments: Default::default(),
        auxiliary,
        sampler_maps: resources.sampler_maps,
        out: out?,
        channels: step.out_layout(),
        inputs,
        timeline,
        controls,
        ramps,
        history: resources.history,
        samples: resources.samples,
        scripts: resources.scripts,
    })
}

/// Zeros.
pub fn silence(_prepared: &PreparedNode, _state: &mut NodeState, io: &mut NodeIo<'_>) {
    io.out.fill(0.0);
}

/// One level on every sample.
pub fn constant(prepared: &PreparedNode, _state: &mut NodeState, io: &mut NodeIo<'_>) {
    let PreparedNode::Constant { level } = prepared else {
        return;
    };
    io.out.fill(level.as_f32());
}

/// A constant normalized value in the control domain.
pub fn control_constant(prepared: &PreparedNode, _state: &mut NodeState, io: &mut NodeIo<'_>) {
    let PreparedNode::ControlConstant { value } = prepared else {
        return;
    };
    io.out.fill(value.as_f32());
}

/// Transport-derived control signal (beat phase, bar phase, normalized tempo, or beats).
pub fn transport_clock(prepared: &PreparedNode, _state: &mut NodeState, io: &mut NodeIo<'_>) {
    let PreparedNode::TransportClock {
        source,
        fallback_bpm,
        sample_rate,
        bar_beats,
    } = prepared
    else {
        return;
    };
    let factor = io.timeline.rate.factor();
    let mult = f64::from(io.timeline.rate.multiplier());
    let base_rate = f64::from(*sample_rate) / mult;
    for (frame, sample) in io.out.iter_mut().enumerate() {
        let beats = if let Some(beats) = io.timeline.beat_position(frame, *sample_rate) {
            beats
        } else {
            let pos = u16::try_from(frame / factor)
                .ok()
                .and_then(|o| crate::time::QuantumOffset::new(o).ok())
                .and_then(|o| io.timeline.position_at(o))
                .map_or(0, PlanPosition::as_u64);
            let sub = f64::from(u16::try_from(frame % factor).unwrap_or(0)) / mult;
            ((lfo_u64_to_f64(pos) + sub) / base_rate) * (*fallback_bpm / 60.0)
        };
        let value = match source {
            crate::ir::TransportClockSource::BeatPhase => beats.rem_euclid(1.0) as f32,
            crate::ir::TransportClockSource::BarPhase => {
                (beats / *bar_beats).rem_euclid(1.0) as f32
            }
            crate::ir::TransportClockSource::Tempo => {
                let bpm = io
                    .timeline
                    .beat_period(frame, *sample_rate)
                    .map_or(*fallback_bpm, |period| 60.0 / period);
                ((bpm - 20.0) / 280.0).clamp(0.0, 1.0) as f32
            }
            crate::ir::TransportClockSource::PositionBeats => beats as f32,
        };
        *sample = if value.is_finite() { value } else { 0.0 };
    }
}

/// A sample of `1.0` at every frame that visits the prepared plan position.
pub fn impulse(prepared: &PreparedNode, _state: &mut NodeState, io: &mut NodeIo<'_>) {
    let PreparedNode::Impulse { position } = prepared else {
        return;
    };
    io.out.fill(0.0);
    let Some(start) = io.timeline.position_at(QuantumOffset::ZERO) else {
        return;
    };
    let Some(offset) = position.as_u64().checked_sub(start.as_u64()) else {
        return;
    };
    let Ok(offset) = usize::try_from(offset) else {
        return;
    };
    if let Some(sample) = io
        .out
        .get_mut(offset.saturating_mul(io.timeline.rate.factor()))
    {
        *sample = 1.0;
    }
}

/// A sine, from a phase accumulator.
pub fn sine(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let PreparedNode::Sine {
        seconds_per_frame, ..
    } = prepared
    else {
        return;
    };
    let NodeState::Sine { phase, frequency } = state else {
        return;
    };
    // The amplitude is quantum-rate: a parameter event inside a quantum takes effect at
    // the next boundary — ADR-0001's causality made concrete — and from there
    // the slot's segment (`SOUND-INV-024`) supplies one value per frame, read below. The
    // frequency is sample-positioned, and the loop says why.
    let peak = io.timeline.rate.ramp(io.ramps, 0);
    let mut increment = f64::from(frequency.as_f32()) * seconds_per_frame;
    let mut running = *phase;
    let mut due = 0_usize;
    for (frame, sample) in io.out.iter_mut().enumerate() {
        // `SOUND-INV-021`'s pitch destination, applied before the frame it names is
        // written. A note's key describes the note its gate starts, so the frequency has
        // to be in force at that sample rather than at the boundary after it — otherwise
        // every note not landing on a boundary sounds its predecessor's pitch for up to a
        // quantum. `while` rather than `if` because two writes may share a quantum.
        while let Some(control) = io.controls.get(due) {
            if control.frame() != frame {
                break;
            }
            due += 1;
            let Some(control) = control.scalar() else {
                continue;
            };
            if matches!(control.control, SINE_FREQUENCY) {
                *frequency = control.value.into_frequency();
                increment = f64::from(frequency.as_f32()) * seconds_per_frame;
            } else if matches!(control.control, ControlIndex::RESET)
                && let NodeState::Sine {
                    phase: prepared_phase,
                    frequency: prepared_frequency,
                } = NodeState::initial(prepared)
            {
                // ADR-0058: the instance restarts as prepared before the frame is written.
                running = prepared_phase;
                *frequency = prepared_frequency;
                increment = f64::from(frequency.as_f32()) * seconds_per_frame;
            }
        }
        let amplitude = f64::from(peak.get(frame).or(peak.last()).copied().unwrap_or(0.0));
        *sample = (amplitude * (std::f64::consts::TAU * running).sin()) as f32;
        running += increment;
        // Both directions. A negative frequency is legal and means the phase runs
        // backwards, so wrapping only at 1.0 would let it fall below zero and grow
        // without bound — feeding `sin` ever-larger arguments, which loses precision to
        // range reduction instead of staying periodic.
        if !(0.0..1.0).contains(&running) {
            running -= running.floor();
        }
    }
    *phase = running;
}

/// A low-frequency oscillator (`SOUND-INV-027`, ADR-0104 Stage 6).
///
/// Per frame, `depth × shape(phase + offset)`, the shape folded to `[0, 1]` under the
/// unipolar polarity; then the phase advances by the frame's rate (or tempo-synced rate).
/// Both rate and depth are quantum-rate slots read per frame from the ramps.
///
/// Deterministic shapes trace `sin(2πp)`, triangle (`-1` to `1` and back), sawtooth
/// (`2p − 1`), and square (`1` first half, `-1` second half). `SampleAndHold` holds one
/// seeded random draw in `[-1, 1)` per cycle; `SmoothRandom` cosine-interpolates C1-smoothly
/// between per-cycle seeded random targets. Random shapes without a seed write silence (and
/// fail closed at validation).
///
/// When `synced_cycles_per_frame` is `Some` and `assignment_scope` is `None`, deterministic
/// shapes lock phase strictly to the active transport `QuantumTimeline` while playing and
/// continue smoothly at the synced rate while held; random shapes remain history-based per
/// ADR-0008 (seeks/loops draw fresh values on cycle-floor changes, and resuming from
/// held re-anchors `last_sync_cycle`). A steal reset (`ControlIndex::RESET`) restores the
/// per-instance seeded state; an opted-in voice assignment restarts the cycle and advances
/// random shapes once the voice has started.
pub fn lfo(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let PreparedNode::Lfo {
        assignment_scope,
        retrigger_enabled,
        seconds_per_frame,
        sample_rate,
        synced_cycles_per_frame,
        sync_division,
        waveform,
        polarity,
        phase_offset,
        seed,
        ..
    } = prepared
    else {
        return;
    };
    let NodeState::Lfo(memory) = state else {
        return;
    };
    let assignments = io.assignments.for_scope(*assignment_scope);
    let rate = io.timeline.rate.ramp(io.ramps, 0);
    let depth = io.timeline.rate.ramp(io.ramps, 1);
    let retrigger_patched = !matches!(io.inputs[0], InputBuffer::Unpatched);
    let rate_cv_patched = !matches!(io.inputs[1], InputBuffer::Unpatched);
    let mut due = 0_usize;
    let beat_lock = synced_cycles_per_frame.is_some() && assignment_scope.is_none();
    for (frame, sample) in io.out.iter_mut().enumerate() {
        while let Some(control) = io.controls.get(due) {
            if control.frame() != frame {
                break;
            }
            due += 1;
            let Some(control) = control.scalar() else {
                continue;
            };
            if matches!(control.control, ControlIndex::RESET) {
                *memory = LfoState::for_seed(memory.initial_seed);
                if retrigger_patched {
                    memory.prev_retrigger = voice_cv(io.inputs[0], &[], frame);
                }
            }
        }
        let mut gate_rising = false;
        if retrigger_patched {
            let gate = voice_cv(io.inputs[0], &[], frame);
            if *retrigger_enabled && gate > 0.5 && memory.prev_retrigger <= 0.5 {
                gate_rising = true;
            }
            memory.prev_retrigger = gate;
        }
        let timeline_pos = if beat_lock {
            u16::try_from(frame / io.timeline.rate.factor())
                .ok()
                .and_then(|offset| crate::time::QuantumOffset::new(offset).ok())
                .and_then(|offset| io.timeline.position_at(offset))
        } else {
            None
        };

        if (frame.is_multiple_of(io.timeline.rate.factor())
            && assignments.contains(frame / io.timeline.rate.factor()))
            || gate_rising
        {
            if memory.started {
                let current_position = lfo_wrap_unit(memory.phase + *phase_offset);
                memory.retrigger_random(current_position);
            }
            memory.phase = 0.0;
            memory.last_sync_cycle = None;
            if gate_rising
                && let (Some(sync_step), Some(pos)) = (synced_cycles_per_frame, timeline_pos)
            {
                let raw_beats_phase = if let Some(div) = sync_division
                    && let Some(beats) = io.timeline.beat_position(frame, *sample_rate)
                {
                    beats / *div
                } else {
                    let subframe = frame % io.timeline.rate.factor();
                    let offset = f64::from(u16::try_from(subframe).unwrap_or(0));
                    (lfo_u64_to_f64(pos.as_u64()) * f64::from(io.timeline.rate.multiplier())
                        + offset)
                        * *sync_step
                };
                memory.sync_origin = if raw_beats_phase.is_finite() {
                    raw_beats_phase
                } else {
                    0.0
                };
            }
        }

        let rate_scale = if rate_cv_patched {
            dsp_math::lfo_rate_cv_scale(voice_cv(io.inputs[1], &[], frame))
        } else {
            1.0
        };

        let (position, advance_step) = match (synced_cycles_per_frame, timeline_pos) {
            (Some(sync_step), Some(pos)) if !rate_cv_patched => {
                let (raw_beats_phase, inst_step) = if let Some(div) = sync_division
                    && let Some(beats) = io.timeline.beat_position(frame, *sample_rate)
                {
                    let step = io
                        .timeline
                        .beat_period(frame, *sample_rate)
                        .map_or(*sync_step, |period| *seconds_per_frame / (period * *div));
                    (beats / *div - memory.sync_origin, step)
                } else {
                    let subframe = frame % io.timeline.rate.factor();
                    let offset = f64::from(u16::try_from(subframe).unwrap_or(0));
                    (
                        (lfo_u64_to_f64(pos.as_u64()) * f64::from(io.timeline.rate.multiplier())
                            + offset)
                            * *sync_step
                            - memory.sync_origin,
                        *sync_step,
                    )
                };
                let raw_cycle = raw_beats_phase + *phase_offset;
                if raw_cycle.is_finite() {
                    let cycle_floor = raw_cycle.floor();
                    if let Some(prev) = memory.last_sync_cycle
                        && prev.to_bits() != cycle_floor.to_bits()
                    {
                        memory.advance_random();
                    }
                    memory.last_sync_cycle = Some(cycle_floor);
                    // Store the NEXT frame's phase so a playing-to-held transition advances
                    // cleanly without repeating the last locked sample.
                    memory.phase = lfo_wrap_unit(raw_beats_phase + inst_step);
                    (lfo_wrap_unit(raw_cycle), None)
                } else {
                    (lfo_wrap_unit(memory.phase + *phase_offset), None)
                }
            }
            (Some(sync_step), _) => {
                memory.last_sync_cycle = None;
                let base_step = if let Some(div) = sync_division
                    && let Some(period) = io.timeline.beat_period(frame, *sample_rate)
                {
                    *seconds_per_frame / (period * *div)
                } else {
                    *sync_step
                };
                let step = if rate_cv_patched {
                    base_step * rate_scale
                } else {
                    base_step
                };
                (lfo_wrap_unit(memory.phase + *phase_offset), Some(step))
            }
            (None, _) => {
                let raw_hz = f64::from(rate.get(frame).or(rate.last()).copied().unwrap_or(0.0));
                let hertz = if raw_hz.is_finite() {
                    if rate_cv_patched {
                        raw_hz * rate_scale
                    } else {
                        raw_hz
                    }
                } else {
                    0.0
                };
                (
                    lfo_wrap_unit(memory.phase + *phase_offset),
                    Some(hertz * *seconds_per_frame),
                )
            }
        };

        let raw = match waveform {
            crate::ir::LfoWaveform::Sine => (std::f64::consts::TAU * position).sin(),
            crate::ir::LfoWaveform::Triangle => {
                if position < 0.5 {
                    4.0 * position - 1.0
                } else {
                    3.0 - 4.0 * position
                }
            }
            crate::ir::LfoWaveform::Sawtooth => 2.0 * position - 1.0,
            crate::ir::LfoWaveform::Square => {
                if position < 0.5 {
                    1.0
                } else {
                    -1.0
                }
            }
            crate::ir::LfoWaveform::SampleAndHold => {
                if seed.is_some() {
                    memory.sh_value
                } else {
                    0.0
                }
            }
            crate::ir::LfoWaveform::SmoothRandom => {
                if seed.is_some() {
                    let interp = 0.5 * (1.0 - (std::f64::consts::PI * position).cos());
                    memory.smooth_start + (memory.smooth_target - memory.smooth_start) * interp
                } else {
                    0.0
                }
            }
        };
        let shaped = match polarity {
            crate::ir::LfoPolarity::Bipolar => raw,
            crate::ir::LfoPolarity::Unipolar => (raw + 1.0) * 0.5,
        };
        let raw_peak = f64::from(depth.get(frame).or(depth.last()).copied().unwrap_or(0.0));
        let peak = if raw_peak.is_finite() { raw_peak } else { 0.0 };
        let value = peak * shaped;
        *sample = if value.is_finite() { value as f32 } else { 0.0 };

        if let Some(step) = advance_step
            && step.is_finite()
            && step != 0.0
        {
            let old_pos = memory.phase + *phase_offset;
            let next_pos = old_pos + step;
            if next_pos.is_finite() {
                let next_floor = next_pos.floor();
                let old_floor = old_pos.floor();
                if next_floor > old_floor {
                    memory.advance_random();
                } else if next_floor < old_floor {
                    memory.advance_random_backward();
                }
                memory.phase = lfo_wrap_unit(memory.phase + step);
            }
        }
        memory.started = true;
    }
}

/// The PolyBLEP residual at a normalized phase, for a step of `dt` per frame.
///
/// A sawtooth's discontinuity is a unit step once per period. Sampling it directly puts a
/// perfect edge into a band-limited signal, and every harmonic above Nyquist folds back — so
/// the edge is *corrected* rather than filtered: this returns the difference between the ideal
/// band-limited step and the sampled one, over the two frames that straddle the wrap.
///
/// Away from the discontinuity it is exactly zero, which is what keeps the correction local
/// and the rest of the ramp untouched.
///
/// # Its domain, and what happens outside it
///
/// The two windows are `[0, dt)` and `(1 - dt, 1)`, so they are disjoint only while
/// `dt < 0.5` — a frequency below half the sample rate, which is Nyquist. At or above it they
/// overlap, the first branch wins for phases the second describes, and the residual stops
/// being small: at `dt = 2.1` and phase `0.9` it returns `-0.327`, which added to a naive
/// `0.8` gives `1.127` and breaks the kernel's own statement that the ramp runs between the
/// negated amplitude and it. An independent review found that, with those numbers.
///
/// So the correction is **zero outside its domain**, and [`saw`] does not use it there: what
/// the kernel emits past Nyquist is decided at the kernel, not here.
///
/// Real-time legal by inspection: four comparisons and four multiplies, no branch that
/// allocates, no call that can panic. `dt` is guarded against zero because the residual
/// divides by it, and a zero-frequency sawtooth is an ordinary thing to ask for.
#[inline]
fn poly_blep(phase: f64, dt: f64) -> f64 {
    // At or above Nyquist the two windows overlap and the residual is no longer a correction.
    // A non-finite step takes the same branch: it cannot be compared into the domain, so it is
    // not in it. Spelled as two positive tests rather than one negation, which reads as a
    // partial-order trap whether or not it is one.
    if !dt.is_finite() || dt >= 0.5 {
        return 0.0;
    }
    let dt = if dt > 0.0 { dt } else { f64::EPSILON };
    if phase < dt {
        // The frame after the wrap.
        let t = phase / dt;
        2.0 * t - t * t - 1.0
    } else if phase > 1.0 - dt {
        // The frame before it.
        let t = (phase - 1.0) / dt;
        t * t + 2.0 * t + 1.0
    } else {
        0.0
    }
}

/// A band-limited sawtooth, from a phase accumulator.
///
/// The naive ramp is `2·phase − 1`, rising from `−1` to `+1` across a period and dropping
/// discontinuously at the wrap. The PolyBLEP residual above subtracts the aliasing that
/// discontinuity would otherwise fold into the band.
///
/// **Above Nyquist it is silent**, because a sawtooth whose fundamental is at or above
/// Nyquist has no partial below it.
///
/// `SOUND-INV-013` requires this kernel to justify itself by its own checks rather than by
/// likeness to V1, and the checks are: a rising ramp between the wraps, no DC over whole
/// periods, amplitude scaling, a guarded divisor at zero frequency, bounded phase at a
/// negative one, silence past Nyquist, and aliasing measured at the bins the folded partials
/// actually land in. None of those mentions V1.
pub fn saw(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let PreparedNode::Saw {
        seconds_per_frame, ..
    } = prepared
    else {
        return;
    };
    let NodeState::Saw { phase, frequency } = state else {
        return;
    };
    // The amplitude is read per frame from the slot's segment, exactly as the sine's is;
    // the frequency is a pitch destination and is applied at the sample it names, for the
    // reason the sine gives.
    let peak = io.timeline.rate.ramp(io.ramps, 0);
    let mut increment = f64::from(frequency.as_f32()) * seconds_per_frame;
    // The residual is a function of the step's magnitude. A negative frequency runs the phase
    // backwards, and the discontinuity is the same size either way.
    let mut step = increment.abs();
    // A sawtooth's partials are its fundamental and every multiple of it. Once the
    // fundamental reaches Nyquist there is no partial below Nyquist at all, so the
    // band-limited signal is **exactly zero** — silence is the answer rather than a fallback.
    //
    // An earlier revision emitted the naive ramp here, reasoning that it was at least bounded.
    // An independent review showed what that actually produces: at a 48 kHz frequency the
    // phase advances by one whole period per frame and never moves, so every sample is `-1` —
    // constant DC from a node whose contract says DC-free. At 24 kHz it alternates `-1, 0`,
    // which is DC-biased by half the amplitude. Neither is a sawtooth.
    let mut representable = step.is_finite() && step < 0.5;
    let mut running = *phase;
    let mut due = 0_usize;
    for (frame, sample) in io.out.iter_mut().enumerate() {
        // `SOUND-INV-021`'s pitch destination, as the sine applies it. The three values
        // derived from the frequency are re-derived with it, because a stale `step` would
        // aim the band-limiting correction at the wrong discontinuity width.
        while let Some(control) = io.controls.get(due) {
            if control.frame() != frame {
                break;
            }
            due += 1;
            let Some(control) = control.scalar() else {
                continue;
            };
            if matches!(control.control, SAW_FREQUENCY) {
                *frequency = control.value.into_frequency();
                increment = f64::from(frequency.as_f32()) * seconds_per_frame;
                step = increment.abs();
                representable = step.is_finite() && step < 0.5;
            } else if matches!(control.control, ControlIndex::RESET)
                && let NodeState::Saw {
                    phase: prepared_phase,
                    frequency: prepared_frequency,
                } = NodeState::initial(prepared)
            {
                // ADR-0058: the instance restarts as prepared before the frame is written.
                running = prepared_phase;
                *frequency = prepared_frequency;
                increment = f64::from(frequency.as_f32()) * seconds_per_frame;
                step = increment.abs();
                representable = step.is_finite() && step < 0.5;
            }
        }
        *sample = if representable {
            let naive = 2.0 * running - 1.0;
            let amplitude = f64::from(peak.get(frame).or(peak.last()).copied().unwrap_or(0.0));
            (amplitude * (naive - poly_blep(running, step))) as f32
        } else {
            0.0
        };
        running += increment;
        // Both directions, for the reason the sine gives: a negative frequency would otherwise
        // walk the phase below zero without bound.
        if !(0.0..1.0).contains(&running) {
            running -= running.floor();
        }
    }
    *phase = running;
}

/// One input scaled by a constant factor.
pub fn gain(prepared: &PreparedNode, _state: &mut NodeState, io: &mut NodeIo<'_>) {
    let PreparedNode::Gain { factor } = prepared else {
        return;
    };
    let factor = factor.as_f32();
    let source = io.inputs[0];
    match source {
        InputBuffer::Patched(source) => {
            for (sample, input) in io.out.iter_mut().zip(source.iter()) {
                *sample = *input * factor;
            }
        }
        // In place, which is ADR-0005: the arena gave this node its input's
        // slot because nothing reads that value again.
        InputBuffer::InPlace => {
            for sample in io.out.iter_mut() {
                *sample *= factor;
            }
        }
        // An unpatched input is legal and quiet — validation warns about an unreached
        // *output*, not an unpatched input. Quiet has to be **made** true rather than
        // assumed: the buffer holds whatever an earlier value left in this arena slot.
        InputBuffer::Unpatched => io.out.fill(0.0),
    }
}

/// How many frames `seconds * time_scale` last at `rate`: rounded, and held to the
/// counter's range (ADR-0105).
///
/// The kernel's twin of preparation's `frames_in_scaled`, which **refuses** an authored
/// duration no counter holds; here the value came through a slot and nothing can refuse,
/// so an overflow saturates to the longest segment the counter names and a negative
/// modulated duration saturates to zero frames. The product is the same `f64` arithmetic,
/// so an unmodulated duration converts to exactly the frames preparation would have
/// counted, and at `time_scale == 1.0` matches ADR-0042 bit-for-bit.
fn frames_of_scaled(seconds: f32, time_scale: f32, rate: f64) -> SegmentFrames {
    let frames = (f64::from(seconds) * f64::from(time_scale) * rate).round();
    if frames.is_finite() && frames >= 0.0 && frames <= f64::from(u32::MAX) {
        // Proven to fit: finite, non-negative and at most `u32::MAX` by the test above.
        SegmentFrames::new(frames as u32)
    } else if frames.is_finite() && frames < 0.0 {
        SegmentFrames::NONE
    } else {
        SegmentFrames::new(u32::MAX)
    }
}

/// The value a quantum-rate control holds at `frame`, or the authored base where the node
/// was handed no buffer for it — a harness's shape, never the renderer's.
fn control_at(ramp: &[f32], frame: usize, authored: f32) -> f32 {
    ramp.get(frame).or(ramp.last()).copied().unwrap_or(authored)
}

/// The three integrator coefficients of a two-pole low-pass in the topology-preserving
/// state-variable form: `g = tan(pi f / fs)`, a damping of `1/Q`, and the three that follow.
///
/// In `f64`, as preparation always derived them; the kernel calls this where a corner or a
/// quality moves, and preparation where a plan is admitted, so an unmodulated filter and a
/// modulated one standing at its authored values read the same coefficients.
#[must_use]
pub fn low_pass_coefficients(cutoff: f64, resonance: f64, rate: f64) -> [f32; 3] {
    let g = (std::f64::consts::PI * cutoff / rate).tan();
    let damping = 1.0 / resonance;
    let first = 1.0 / (1.0 + g * (g + damping));
    [first as f32, (g * first) as f32, (g * g * first) as f32]
}

/// Whether every coefficient is representable: zero or normal, and the middle one normal.
///
/// A subnormal coefficient has lost most of its significand and would stall the audio
/// thread on processors without flush-to-zero; preparation refuses such a plan, and the
/// kernel holds its previous coefficients where a moved value produces one.
#[must_use]
pub fn coefficients_representable(integrator: [f32; 3]) -> bool {
    let representable = |value: f32| value == 0.0 || value.is_normal();
    integrator.iter().copied().all(representable) && integrator[1].is_normal()
}

/// Whether the recurrence with these coefficients is stable, by Jury's criterion over the
/// rounded values the kernel will multiply.
#[must_use]
pub fn coefficients_stable(integrator: [f32; 3]) -> bool {
    let (first, second, third) = (
        f64::from(integrator[0]),
        f64::from(integrator[1]),
        f64::from(integrator[2]),
    );
    let trace = 2.0 * first - 2.0 * third;
    let determinant = (2.0 * first - 1.0) * (1.0 - 2.0 * third) + 4.0 * second * second;
    determinant < 1.0 && trace.abs() < 1.0 + determinant
}

/// The coefficients for a corner and quality the slot handed the kernel, or `None` where
/// the pair has no usable filter: a corner not above zero or at or above Nyquist, a quality
/// not above zero, or coefficients preparation would have refused. The kernel then holds
/// the coefficients in force rather than rendering a filter nobody asked for.
fn usable_low_pass(cutoff: f64, resonance: f64, rate: f64) -> Option<[f32; 3]> {
    if !(cutoff > 0.0 && cutoff < rate * 0.5 && resonance > 0.0) {
        return None;
    }
    let integrator = low_pass_coefficients(cutoff, resonance, rate);
    (coefficients_representable(integrator) && coefficients_stable(integrator))
        .then_some(integrator)
}

/// The signed per-frame step and the frame count of one segment.
///
/// `level = target + remaining * step` holds at every frame, so the level starts exactly
/// where the previous segment left it and arrives exactly on its target — neither of
/// which an accumulated increment can promise.
const fn ramp(from: f32, to: f32, frames: SegmentFrames) -> (f32, SegmentFrames) {
    if frames.is_finished() {
        (0.0, SegmentFrames::NONE)
    } else {
        ((from - to) / frames.get() as f32, frames)
    }
}

/// A four-segment envelope, one value per sample.
///
/// Its gate is the phase's one sample-positioned control (ADR-0001), so this is
/// where a note edge takes effect: an edge at offset `k` is applied before frame `k` is
/// written and after frame `k - 1` was, which is what makes the note start on the sample
/// it named rather than on the quantum boundary that follows it.
pub fn envelope(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let (PreparedNode::Envelope {
        attack,
        decay,
        release,
        sustain,
        shaping,
        rate,
        ..
    }
    | PreparedNode::AuxEnvelope {
        attack,
        decay,
        release,
        sustain,
        shaping,
        rate,
        ..
    }) = prepared
    else {
        return;
    };
    // ADR-0059: the velocity sensitivity, quantum-rate, one value per frame from its slot.
    let sensitivity = io.timeline.rate.ramp(io.ramps, 0);
    // `P07-S002`: the times and the sustain level, quantum-rate slots read per frame in the
    // declaration's order. A time is converted where its segment starts; the sustain is
    // read where it is held.
    let (attacks, decays, sustains, releases) = (
        io.timeline.rate.ramp(io.ramps, 1),
        io.timeline.rate.ramp(io.ramps, 2),
        io.timeline.rate.ramp(io.ramps, 3),
        io.timeline.rate.ramp(io.ramps, 4),
    );
    let (attack, decay, release, shaping, rate) = (
        attack.as_f32(),
        decay.as_f32(),
        release.as_f32(),
        *shaping,
        *rate,
    );
    let time_scale = shaping.time_scale.as_f32();
    let NodeState::Envelope {
        segment,
        level,
        start,
        target,
        step,
        remaining,
        total,
        curve,
        held,
        velocity,
    } = state
    else {
        return;
    };
    if *segment == Segment::Idle && io.controls.is_empty() {
        io.out.fill(0.0);
        *level = 0.0;
        return;
    }
    let mut run = Run {
        stage: *segment,
        level: *level,
        start: *start,
        target: *target,
        step: *step,
        remaining: *remaining,
        total: *total,
        curve: *curve,
        held: *held,
        velocity: *velocity,
    };

    let authored_sustain = sustain.as_f32();
    let mut sustain = authored_sustain;
    let mut decay_frames = SegmentFrames::NONE;
    let mut decay_frames_valid = false;
    // The envelope's own port table admits one channel, so a frame is a sample and an
    // offset indexes `out` directly. Deriving the frame from the channel count anyway
    // would be arithmetic defending against a layout this kind cannot be given.
    let mut due = 0_usize;
    for (frame, sample) in io.out.iter_mut().enumerate() {
        sustain = control_at(sustains, frame, authored_sustain);
        // Before `hand_over` and before the write, which is exactly where the boundary
        // path put a gate when it was an ordinary control: the edge is applied to the
        // level the frame was going to start from. `while` rather than `if` because two
        // edges may share a quantum — a note released and retriggered inside 1.33 ms —
        // and each of them is a separate edge at its own sample.
        while let Some(control) = io.controls.get(due) {
            if control.frame() != frame {
                break;
            }
            due += 1;
            let Some(control) = control.scalar() else {
                continue;
            };
            match control.control {
                ENVELOPE_GATE => run.gate(
                    control.value,
                    sustain,
                    frames_of_scaled(control_at(attacks, frame, attack), time_scale, rate),
                    frames_of_scaled(control_at(releases, frame, release), time_scale, rate),
                    shaping,
                ),
                // `SOUND-INV-021`'s velocity destination. A level rather than an edge, so
                // it is stored and not consumed: it stands until the next note-on writes
                // it. Written **before** the gate of the note it arrives with, which is
                // what the renderer's expansion order guarantees and what makes this a
                // plain assignment rather than a rule about which came first.
                //
                // Through the **saturating constructor**, which is where the domain lives:
                // `Velocity::new` refuses out-of-range input and is what the note
                // payload is built through, while this path has no way to refuse and so
                // takes the documented policy the type owns. See that constructor for why
                // the two differ.
                ENVELOPE_VELOCITY => {
                    run.velocity = Velocity::saturating(control.value.as_f32());
                }
                // ADR-0058: the taken voice's envelope is idle again, at zero, with nothing
                // held, so the note that follows attacks from silence as a fresh voice does.
                ControlIndex::RESET => {
                    run = Run {
                        stage: Segment::Idle,
                        level: 0.0,
                        start: 0.0,
                        target: 0.0,
                        step: 0.0,
                        remaining: SegmentFrames::NONE,
                        total: SegmentFrames::NONE,
                        curve: 0.0,
                        held: false,
                        velocity: Velocity::FULL,
                    };
                }
                _ => {}
            }
        }
        if run.stage == Segment::Attack && run.remaining == SegmentFrames::NONE {
            decay_frames = frames_of_scaled(control_at(decays, frame, decay), time_scale, rate);
            decay_frames_valid = true;
        }
        run.hand_over(sustain, decay_frames, shaping);
        let level = match run.stage {
            Segment::Idle => 0.0,
            Segment::Sustain => sustain,
            Segment::Attack | Segment::Decay | Segment::Release => {
                // The start of the segment on its first frame and one step short of its
                // target on its last: the target itself belongs to the segment that
                // follows, which is what makes a chain of segments continuous and each
                // of them exactly as long as it was authored. Under ADR-0105, `curve == 0.0`
                // takes the exact linear fast path `target + remaining * step`.
                let value = run.boundary_level(sustain, shaping);
                run.remaining = run.remaining.spent();
                value
            }
        };
        // The **unscaled** level is what the run carries forward: every segment's
        // arithmetic, and the level a gate edge releases from, are in the authored space.
        // Velocity scales what leaves the node and nothing else, which is V1's law — it
        // multiplies the completed envelope rather than aiming a segment at the velocity.
        run.level = level;
        // ADR-0059, V1's own arithmetic: `1 − s × (1 − v)`.
        let s = sensitivity
            .get(frame)
            .or(sensitivity.last())
            .copied()
            .unwrap_or(1.0);
        *sample = level * (1.0 - s * (1.0 - run.velocity.as_f32()));
    }
    // Settled before it is stored, so a quantum that ends exactly on a segment boundary
    // leaves the state on the segment that follows rather than on the exhausted one.
    if run.stage == Segment::Attack
        && run.remaining == SegmentFrames::NONE
        && (!decay_frames_valid || !decays.is_empty())
    {
        let last_frame = io.out.len().saturating_sub(1);
        decay_frames = frames_of_scaled(control_at(decays, last_frame, decay), time_scale, rate);
    }
    run.hand_over(sustain, decay_frames, shaping);
    // And the level stored is the one the **next** sample will have, not the last one
    // written: the counter has already moved past it. A gate edge arriving at a quantum
    // boundary starts its ramp from this value, and starting from the previous sample
    // instead would put a step in the signal that nothing in the plan asked for.
    run.level = run.boundary_level(sustain, shaping);

    (
        *segment, *level, *start, *target, *step, *remaining, *total, *curve, *held, *velocity,
    ) = (
        run.stage,
        run.level,
        run.start,
        run.target,
        run.step,
        run.remaining,
        run.total,
        run.curve,
        run.held,
        run.velocity,
    );
}

/// An envelope's ramp, while a quantum is being written.
struct Run {
    stage: Segment,
    level: f32,
    start: f32,
    target: f32,
    step: f32,
    remaining: SegmentFrames,
    total: SegmentFrames,
    curve: f32,
    held: bool,
    velocity: Velocity,
}

impl Run {
    /// Curvature parameter for the active segment (ADR-0105).
    const fn curve_for(stage: Segment, shaping: crate::voice::EnvelopeShaping) -> f32 {
        match stage {
            Segment::Attack => shaping.attack_curve.as_f32(),
            Segment::Decay => shaping.decay_curve.as_f32(),
            Segment::Release => shaping.release_curve.as_f32(),
            Segment::Idle | Segment::Sustain => 0.0,
        }
    }

    /// Apply a gate edge at the frame the run has reached.
    ///
    /// The **one** authority on what a gate does. It reads `self.level`, which is the
    /// level the frame about to be written would otherwise have started from, so a note
    /// let go during its attack releases from where it had actually reached rather than
    /// from the sustain level it never got to.
    fn gate(
        &mut self,
        value: ParameterValue,
        sustain: f32,
        attack: SegmentFrames,
        release: SegmentFrames,
        shaping: crate::voice::EnvelopeShaping,
    ) {
        let raised = value.as_f32() > 0.0;
        if raised == self.held {
            // Not an edge. A held gate re-asserted is the same note, and restarting its
            // attack would be a retrigger nobody asked for.
            return;
        }
        self.held = raised;
        // The level **this** frame starts from, which after frame 0 is one step further
        // along the ramp than the sample written at the frame before: the counter has
        // already moved past it. Reading `self.level` directly would compute the new
        // segment from a level the signal has left, so a note let go mid-attack would
        // repeat one sample and ramp from the wrong amplitude. At a quantum boundary the
        // two agree, because the epilogue stores exactly this value — which is why the
        // committed layout baselines, whose every edge is on a boundary, cannot see it.
        self.level = self.boundary_level(sustain, shaping);
        let (destination, frames) = if raised {
            (1.0, attack)
        } else {
            (0.0, release)
        };
        self.stage = match (raised, self.level > 0.0) {
            (true, _) => Segment::Attack,
            (false, true) => Segment::Release,
            (false, false) => Segment::Idle,
        };
        self.start = self.level;
        self.target = destination;
        (self.step, self.remaining) = ramp(self.level, destination, frames);
        self.total = self.remaining;
        self.curve = Self::curve_for(self.stage, shaping);
    }

    /// The level the next sample of this segment will have, using the curve latched
    /// when the current segment started.
    fn boundary_level(&self, sustain: f32, shaping: crate::voice::EnvelopeShaping) -> f32 {
        match self.stage {
            Segment::Idle => 0.0,
            Segment::Sustain => sustain,
            Segment::Attack | Segment::Decay | Segment::Release => shaping.segment_level(
                self.start,
                self.target,
                self.step,
                self.remaining,
                self.total,
                self.curve,
            ),
        }
    }

    /// Move past every segment that has no frames left.
    ///
    /// Two at most — an instant attack into an instant decay — and the bound is what
    /// keeps this a loop the audio thread can afford.
    fn hand_over(
        &mut self,
        sustain: f32,
        decay_frames: SegmentFrames,
        shaping: crate::voice::EnvelopeShaping,
    ) {
        for _ in 0..2 {
            if !self.remaining.is_finished() {
                break;
            }
            match self.stage {
                Segment::Attack => {
                    self.level = 1.0;
                    self.stage = Segment::Decay;
                    self.start = 1.0;
                    self.target = sustain;
                    (self.step, self.remaining) = ramp(1.0, sustain, decay_frames);
                    self.total = self.remaining;
                    self.curve = shaping.decay_curve.as_f32();
                }
                // Neither of these sets the level: the segment they hand over to writes
                // it unconditionally, and assigning it here as well would be two
                // authorities on one value.
                Segment::Decay => {
                    self.stage = Segment::Sustain;
                    self.curve = 0.0;
                }
                Segment::Release => {
                    self.stage = Segment::Idle;
                    self.curve = 0.0;
                }
                Segment::Idle | Segment::Sustain => break,
            }
        }
    }
}

/// A two-pole low-pass, as a topology-preserving state-variable filter.
pub fn filter(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let PreparedNode::Filter {
        cutoff: authored_cutoff,
        resonance: authored_resonance,
        rate,
        ..
    } = prepared
    else {
        return;
    };
    let NodeState::Filter {
        band,
        low,
        cutoff,
        resonance,
        integrator,
    } = state
    else {
        return;
    };
    // `P07-S002`: the corner and the quality are quantum-rate slots read per frame. The
    // coefficients are re-derived only where the pair moves, so an unmodulated filter reads
    // the prepared ones throughout; a pair with no usable filter — a corner at or above
    // Nyquist, a quality not above zero, coefficients preparation would refuse — holds the
    // coefficients in force rather than rendering a filter nobody asked for.
    let (cutoffs, resonances) = (
        io.timeline.rate.ramp(io.ramps, 0),
        io.timeline.rate.ramp(io.ramps, 1),
    );
    let (mut last_cutoff, mut last_resonance) = (*cutoff, *resonance);
    let mut coefficients = *integrator;
    let source = io.inputs[0];
    let (mut first, mut second) = (*band, *low);
    let mut due = 0_usize;
    for (index, sample) in io.out.iter_mut().enumerate() {
        // The filter declares no sample-positioned control of its own; the one control it
        // takes is the loop's reset (ADR-0058), which clears both integrators at the frame
        // and returns the pair and coefficients to the prepared ones as the reference the
        // slot's values are then compared against — a modulated pair re-derives at the same
        // frame, an unmodulated one reads the prepared coefficients on.
        while let Some(control) = io.controls.get(due) {
            if control.frame() != index {
                break;
            }
            due += 1;
            let Some(control) = control.scalar() else {
                continue;
            };
            if matches!(control.control, ControlIndex::RESET)
                && let NodeState::Filter {
                    cutoff: prepared_cutoff,
                    resonance: prepared_resonance,
                    integrator: prepared_integrator,
                    ..
                } = NodeState::initial(prepared)
            {
                (first, second) = (0.0, 0.0);
                (last_cutoff, last_resonance) = (prepared_cutoff, prepared_resonance);
                coefficients = prepared_integrator;
            }
        }
        let wanted_cutoff = control_at(cutoffs, index, authored_cutoff.as_f32());
        let wanted_resonance = control_at(resonances, index, authored_resonance.as_f32());
        if wanted_cutoff != last_cutoff || wanted_resonance != last_resonance {
            (last_cutoff, last_resonance) = (wanted_cutoff, wanted_resonance);
            if let Some(next) =
                usable_low_pass(f64::from(wanted_cutoff), f64::from(wanted_resonance), *rate)
            {
                coefficients = next;
            }
        }
        // The three input states again, and the filter is where collapsing them would be
        // least visible: an unpatched filter must ring down from its own state rather
        // than through whatever the arena slot contained.
        let input = match source {
            InputBuffer::Patched(source) => {
                finite_or_zero(source.get(index).copied().unwrap_or(0.0))
            }
            InputBuffer::InPlace => finite_or_zero(*sample),
            InputBuffer::Unpatched => 0.0,
        };
        let drive = input - second;
        let band_pass = coefficients[0] * first + coefficients[1] * drive;
        let low_pass = second + coefficients[1] * first + coefficients[2] * drive;
        let next_first = 2.0 * band_pass - first;
        let next_second = 2.0 * low_pass - second;
        if is_nonfinite(low_pass) || is_nonfinite(next_first) || is_nonfinite(next_second) {
            first = 0.0;
            second = 0.0;
            *sample = 0.0;
        } else {
            first = next_first;
            second = next_second;
            *sample = low_pass;
        }
    }
    // Flushed once per quantum, not per sample. A filter's history decays through the
    // subnormal range after its input stops, and there it *stays*: the products that
    // would carry it further underflow to zero, so the state keeps a value around
    // `1e-45` indefinitely and every later silent sample performs subnormal arithmetic —
    // which stalls on processors without flush-to-zero, exactly the cost the preparation
    // check refuses subnormal coefficients to avoid. The threshold is roughly -600 dB,
    // far below anything a signal path carries.
    (*band, *low) = (flush(first), flush(second));
    (*cutoff, *resonance, *integrator) = (last_cutoff, last_resonance, coefficients);
}

#[inline]
const fn is_nonfinite(value: f32) -> bool {
    value.is_nan() || value.is_infinite()
}

#[inline]
const fn is_nonfinite_f64(value: f64) -> bool {
    value.is_nan() || value.is_infinite()
}

#[inline]
const fn finite_or_zero(value: f32) -> f32 {
    if is_nonfinite(value) { 0.0 } else { value }
}

/// Zero, where a value is non-finite or too small to be signal.
const fn flush(value: f32) -> f32 {
    if is_nonfinite(value) || value.abs() < SUBNORMAL_GUARD {
        0.0
    } else {
        value
    }
}

/// Zero, where an `f64` filter state is non-finite or subnormal.
const fn flush_f64(value: f64) -> f64 {
    if is_nonfinite_f64(value) || value.abs() < SUBNORMAL_GUARD as f64 {
        0.0
    } else {
        value
    }
}

/// The level below which a filter's history is treated as silence.
const SUBNORMAL_GUARD: f32 = 1e-30;

/// One audio input scaled, sample by sample, by one control input.
pub fn amplifier(_prepared: &PreparedNode, _state: &mut NodeState, io: &mut NodeIo<'_>) {
    let [audio, control, ..] = io.inputs;
    let InputBuffer::Patched(control) = control else {
        // A control input is never the in-place one — the arena merges the first input
        // only — so this is the unpatched case, and an amplifier with nothing driving it
        // is silent.
        io.out.fill(0.0);
        return;
    };
    match audio {
        InputBuffer::Patched(audio) => {
            for ((sample, input), level) in io.out.iter_mut().zip(audio.iter()).zip(control.iter())
            {
                *sample = *input * *level;
            }
        }
        InputBuffer::InPlace => {
            for (sample, level) in io.out.iter_mut().zip(control.iter()) {
                *sample *= *level;
            }
        }
        InputBuffer::Unpatched => io.out.fill(0.0),
    }
}

/// A monitor: the input passed through unchanged, so the tap on its output names the
/// signal that entered it (`SOUND-INV-022`, passive).
///
/// In-place safe, and nothing to do in place: the output already holds the input. The
/// layouts are equal by the declaration, so this is a plain per-sample copy where the
/// arena gave the two distinct regions.
pub fn monitor(_prepared: &PreparedNode, _state: &mut NodeState, io: &mut NodeIo<'_>) {
    match io.inputs[0] {
        InputBuffer::Patched(source) => {
            for (index, sample) in io.out.iter_mut().enumerate() {
                *sample = source.get(index).copied().unwrap_or(0.0);
            }
        }
        InputBuffer::InPlace => {}
        InputBuffer::Unpatched => io.out.fill(0.0),
    }
}

/// Fold each interleaved stereo frame as a half-sum, with f64 intermediates.
/// The wider sum preserves both finite extreme values and subnormal dual-mono
/// inputs. Round to f32 once; do not clamp, compensate gain or retain state.
/// The declaration requires Stereo input, Mono output and separate arena regions.
pub fn stereo_to_mono(_prepared: &PreparedNode, _state: &mut NodeState, io: &mut NodeIo<'_>) {
    let InputBuffer::Patched(source) = io.inputs[0] else {
        // Unpatched means silence. In-place cannot be admitted across these layouts.
        io.out.fill(0.0);
        return;
    };
    for (frame, sample) in io.out.iter_mut().enumerate() {
        let offset = frame.saturating_mul(2);
        let left = source.get(offset).copied().unwrap_or(0.0);
        let right = source.get(offset.saturating_add(1)).copied().unwrap_or(0.0);
        // A mean of finite f32 values is bounded by their extrema, so this
        // narrowing cannot overflow. Wider intermediates preserve subnormal ties.
        #[allow(
            clippy::cast_possible_truncation,
            reason = "a finite f32 mean fits f32; round once"
        )]
        let mono = ((f64::from(left) + f64::from(right)) * 0.5) as f32;
        *sample = mono;
    }
}

/// A mix channel (`SOUND-INV-031`): every frame scaled per side by the fader and V1's
/// constant-power pan, and silenced while the mute is held.
///
/// The pan law is V1's `Gain::from_pan`, computed here rather than called: the angle is
/// `(pan + 1) × π/4`, the left gain its cosine and the right its sine, so centre is
/// `cos(π/4)` per side and never unity. The per-side gain is formed as V1's channel stage
/// forms it — the pan coefficient times the fader, then the sample times that — so a test
/// oracle built from V1's own function matches bit for bit. The fader and the pan are read
/// per frame from their ramps; the mute is applied at the frame its control lands on, as
/// every sample-positioned control is. Channel `0` takes the left gain and every further
/// channel the right, which is correct for the one layout the port table admits.
pub fn channel(_prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let NodeState::Channel { muted } = state else {
        return;
    };
    let fader = io.timeline.rate.ramp(io.ramps, 0);
    let pan = io.timeline.rate.ramp(io.ramps, 1);
    let channels = io.channels.channels().max(1);
    let frames = io.out.len() / channels;
    let source = io.inputs[0];
    let mut held = *muted;
    let mut due = 0_usize;
    for frame in 0..frames {
        while let Some(control) = io.controls.get(due) {
            if control.frame() != frame {
                break;
            }
            due += 1;
            let Some(control) = control.scalar() else {
                continue;
            };
            if matches!(control.control, CHANNEL_MUTE) {
                held = control.value.as_f32() > 0.0;
            }
        }
        let level = if held {
            0.0
        } else {
            fader.get(frame).or(fader.last()).copied().unwrap_or(1.0)
        };
        let position = pan.get(frame).or(pan.last()).copied().unwrap_or(0.0);
        let angle = (position + 1.0) * core::f32::consts::FRAC_PI_4;
        let left = angle.cos() * level;
        let right = angle.sin() * level;
        for channel in 0..channels {
            let index = frame * channels + channel;
            let input = match source {
                InputBuffer::Patched(source) => source.get(index).copied().unwrap_or(0.0),
                InputBuffer::InPlace => io.out.get(index).copied().unwrap_or(0.0),
                InputBuffer::Unpatched => 0.0,
            };
            let gain = if channel == 0 { left } else { right };
            if let Some(sample) = io.out.get_mut(index) {
                *sample = input * gain;
            }
        }
    }
    *muted = held;
}

/// An explicit sum's step (`SOUND-INV-031`): the region the compiler summed its cables
/// into, passed through unchanged — as the monitor passes its input — so the arena may give
/// the node that very region and the step writes nothing.
pub fn mix(_prepared: &PreparedNode, _state: &mut NodeState, io: &mut NodeIo<'_>) {
    match io.inputs[0] {
        InputBuffer::Patched(source) => {
            for (index, sample) in io.out.iter_mut().enumerate() {
                *sample = source.get(index).copied().unwrap_or(0.0);
            }
        }
        InputBuffer::InPlace => {}
        InputBuffer::Unpatched => io.out.fill(0.0),
    }
}

/// A balance stage (`SOUND-INV-032`): every frame scaled per side by the level and V1's
/// **balance** law, and zeroed while the mute is held.
///
/// The law is V1's `apply_track_control`, term for term: the left gain is
/// `sqrt(1 − pan) × level` and the right `sqrt(1 + pan) × level`, so centre is unity and not
/// the constant-power `cos(π/4)` the mix channel forms — the two stages are two laws in V1
/// and two kinds here (`SOUND-INV-013`). The level and the pan are read per frame from their
/// ramps; the mute is applied at the frame its control lands on, and a muted frame is
/// written as zero, as V1 fills a muted voice. Channel `0` takes the left gain and every
/// further channel the right, which is correct for the one layout the port table admits.
pub fn balance(_prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let NodeState::Balance { muted } = state else {
        return;
    };
    let level = io.timeline.rate.ramp(io.ramps, 0);
    let pan = io.timeline.rate.ramp(io.ramps, 1);
    let channels = io.channels.channels().max(1);
    let frames = io.out.len() / channels;
    let source = io.inputs[0];
    let mut held = *muted;
    if io.controls.is_empty() {
        if held {
            io.out.fill(0.0);
            return;
        }
        if ramp_is_constant(level) && ramp_is_constant(pan) {
            let volume = level.first().copied().unwrap_or(1.0);
            let position = pan.first().copied().unwrap_or(0.0);
            let left = (1.0 - position).sqrt() * volume;
            let right = (1.0 + position).sqrt() * volume;
            match source {
                InputBuffer::Patched(src) => {
                    for frame in 0..frames {
                        for channel in 0..channels {
                            let index = frame * channels + channel;
                            let input = src.get(index).copied().unwrap_or(0.0);
                            let gain = if channel == 0 { left } else { right };
                            if let Some(sample) = io.out.get_mut(index) {
                                *sample = input * gain;
                            }
                        }
                    }
                }
                InputBuffer::InPlace => {
                    for frame in 0..frames {
                        for channel in 0..channels {
                            let index = frame * channels + channel;
                            let gain = if channel == 0 { left } else { right };
                            if let Some(sample) = io.out.get_mut(index) {
                                *sample *= gain;
                            }
                        }
                    }
                }
                InputBuffer::Unpatched => {
                    io.out.fill(0.0);
                }
            }
            return;
        }
    }
    let mut due = 0_usize;
    for frame in 0..frames {
        while let Some(control) = io.controls.get(due) {
            if control.frame() != frame {
                break;
            }
            due += 1;
            let Some(control) = control.scalar() else {
                continue;
            };
            if matches!(control.control, BALANCE_MUTE) {
                held = control.value.as_f32() > 0.0;
            }
        }
        let volume = level.get(frame).or(level.last()).copied().unwrap_or(1.0);
        let position = pan.get(frame).or(pan.last()).copied().unwrap_or(0.0);
        let left = (1.0 - position).sqrt() * volume;
        let right = (1.0 + position).sqrt() * volume;
        for channel in 0..channels {
            let index = frame * channels + channel;
            let input = match source {
                InputBuffer::Patched(source) => source.get(index).copied().unwrap_or(0.0),
                InputBuffer::InPlace => io.out.get(index).copied().unwrap_or(0.0),
                InputBuffer::Unpatched => 0.0,
            };
            let gain = if channel == 0 { left } else { right };
            if let Some(sample) = io.out.get_mut(index) {
                *sample = if held { 0.0 } else { input * gain };
            }
        }
    }
    *muted = held;
}

/// A trim (`SOUND-INV-032`): every sample times the level, read per frame from its ramp.
///
/// V1's master stage multiplies each side by the one master volume it read for the
/// callback; this is the same multiplication, at quantum grain.
pub fn trim(_prepared: &PreparedNode, _state: &mut NodeState, io: &mut NodeIo<'_>) {
    scale_by_level(io);
}

/// Linear-additive master gain clamped to `[0, 2]`, matching static Mod Grid folding.
pub fn master_gain(_prepared: &PreparedNode, _state: &mut NodeState, io: &mut NodeIo<'_>) {
    let level = io.timeline.rate.ramp(io.ramps, 0);
    let channels = io.channels.channels().max(1);
    let frames = io.out.len() / channels;
    let source = io.inputs[0];
    for frame in 0..frames {
        let gain = level
            .get(frame)
            .or(level.last())
            .copied()
            .unwrap_or(1.0)
            .clamp(0.0, 2.0);
        for channel in 0..channels {
            let index = frame * channels + channel;
            let input = match source {
                InputBuffer::Patched(source) => source.get(index).copied().unwrap_or(0.0),
                InputBuffer::InPlace => io.out.get(index).copied().unwrap_or(0.0),
                InputBuffer::Unpatched => 0.0,
            };
            if let Some(sample) = io.out.get_mut(index) {
                *sample = input * gain;
            }
        }
    }
}

/// A send (`SOUND-INV-034`): every sample times the level, read per frame from its ramp, and
/// zero while the mute is held.
///
/// V1's `apply_send_tap` multiplies the tapped signal by the send level it read for the
/// block, and taps nothing from a channel that is not audible; this is the same
/// multiplication at quantum grain, with the mute applied at the frame its control lands
/// on, as every sample-positioned control is.
pub fn send(_prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let NodeState::Send { muted } = state else {
        return;
    };
    let level = io.timeline.rate.ramp(io.ramps, 0);
    let channels = io.channels.channels().max(1);
    let frames = io.out.len() / channels;
    let source = io.inputs[0];
    let mut held = *muted;
    let mut due = 0_usize;
    for frame in 0..frames {
        while let Some(control) = io.controls.get(due) {
            if control.frame() != frame {
                break;
            }
            due += 1;
            let Some(control) = control.scalar() else {
                continue;
            };
            if matches!(control.control, SEND_MUTE) {
                held = control.value.as_f32() > 0.0;
            }
        }
        let gain = if held {
            0.0
        } else {
            level.get(frame).or(level.last()).copied().unwrap_or(1.0)
        };
        for channel in 0..channels {
            let index = frame * channels + channel;
            let input = match source {
                InputBuffer::Patched(source) => source.get(index).copied().unwrap_or(0.0),
                InputBuffer::InPlace => io.out.get(index).copied().unwrap_or(0.0),
                InputBuffer::Unpatched => 0.0,
            };
            if let Some(sample) = io.out.get_mut(index) {
                *sample = input * gain;
            }
        }
    }
    *muted = held;
}

/// V1's post-fader channel send (`SOUND-INV-034`): every frame scaled per side by the
/// channel's gain times the send level, formed in V1's order, and zero while the mute is
/// held.
///
/// The law is V1's `mix_channel_busses` and `apply_send_tap`, term for term: the pan
/// coefficient times the fader is the side's gain, that gain times the level is what the
/// sample is multiplied by. The three products round in that order, which is why this is a
/// kind of its own rather than a channel feeding a send. The fader, the pan and the level
/// are read per frame from their ramps, the level from the third; the mute is applied at
/// the frame its control lands on. Channel `0` takes the left gain and every further
/// channel the right, which is correct for the one layout the port table admits.
pub fn post_fader_send(_prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let NodeState::PostFaderSend { muted } = state else {
        return;
    };
    let fader = io.timeline.rate.ramp(io.ramps, 0);
    let pan = io.timeline.rate.ramp(io.ramps, 1);
    let level = io.timeline.rate.ramp(io.ramps, 2);
    let channels = io.channels.channels().max(1);
    let frames = io.out.len() / channels;
    let source = io.inputs[0];
    let mut held = *muted;
    let mut due = 0_usize;
    for frame in 0..frames {
        while let Some(control) = io.controls.get(due) {
            if control.frame() != frame {
                break;
            }
            due += 1;
            let Some(control) = control.scalar() else {
                continue;
            };
            if matches!(control.control, POST_FADER_SEND_MUTE) {
                held = control.value.as_f32() > 0.0;
            }
        }
        let volume = fader.get(frame).or(fader.last()).copied().unwrap_or(1.0);
        let position = pan.get(frame).or(pan.last()).copied().unwrap_or(0.0);
        let amount = level.get(frame).or(level.last()).copied().unwrap_or(1.0);
        let angle = (position + 1.0) * core::f32::consts::FRAC_PI_4;
        let left_gain = angle.cos() * volume;
        let right_gain = angle.sin() * volume;
        let (left, right) = if held {
            (0.0, 0.0)
        } else {
            (left_gain * amount, right_gain * amount)
        };
        for channel in 0..channels {
            let index = frame * channels + channel;
            let input = match source {
                InputBuffer::Patched(source) => source.get(index).copied().unwrap_or(0.0),
                InputBuffer::InPlace => io.out.get(index).copied().unwrap_or(0.0),
                InputBuffer::Unpatched => 0.0,
            };
            let gain = if channel == 0 { left } else { right };
            if let Some(sample) = io.out.get_mut(index) {
                *sample = input * gain;
            }
        }
    }
    *muted = held;
}

/// Every sample times the node's one quantum-rate level, read per frame from its ramp.
fn scale_by_level(io: &mut NodeIo<'_>) {
    let level = io.timeline.rate.ramp(io.ramps, 0);
    let channels = io.channels.channels().max(1);
    let frames = io.out.len() / channels;
    let source = io.inputs[0];
    if ramp_is_constant(level) {
        let gain = level.first().copied().unwrap_or(1.0);
        match source {
            InputBuffer::Patched(src) => {
                if gain == 1.0 && src.len() == io.out.len() {
                    io.out.copy_from_slice(src);
                    return;
                }
                for (index, sample) in io.out.iter_mut().enumerate() {
                    let input = src.get(index).copied().unwrap_or(0.0);
                    *sample = input * gain;
                }
            }
            InputBuffer::InPlace => {
                if gain == 1.0 {
                    return;
                }
                for sample in io.out.iter_mut() {
                    *sample *= gain;
                }
            }
            InputBuffer::Unpatched => {
                io.out.fill(0.0);
            }
        }
        return;
    }
    for frame in 0..frames {
        let gain = level.get(frame).or(level.last()).copied().unwrap_or(1.0);
        for channel in 0..channels {
            let index = frame * channels + channel;
            let input = match source {
                InputBuffer::Patched(source) => source.get(index).copied().unwrap_or(0.0),
                InputBuffer::InPlace => io.out.get(index).copied().unwrap_or(0.0),
                InputBuffer::Unpatched => 0.0,
            };
            if let Some(sample) = io.out.get_mut(index) {
                *sample = input * gain;
            }
        }
    }
}

/// The knee of V1's soft clipper: a sample within it passes unchanged.
const SOFT_CLIP_THRESHOLD: f32 = 0.8;

/// V1's `soft_clip`, term for term (`SOUND-INV-032`): identity to the knee, and above it
/// `knee + headroom × (1 − e^(−excess / headroom))` with the sample's sign, where the
/// headroom is what remains to full scale. Computed here rather than called
/// (`SOUND-INV-013`) and held to V1's own function by a bit-for-bit test.
fn soft_clip_law(sample: f32) -> f32 {
    if sample.abs() <= SOFT_CLIP_THRESHOLD {
        return sample;
    }
    let abs_sample = sample.abs();
    let excess = abs_sample - SOFT_CLIP_THRESHOLD;
    let headroom = 1.0 - SOFT_CLIP_THRESHOLD;
    let compressed = SOFT_CLIP_THRESHOLD + headroom * (1.0 - (-excess / headroom).exp());
    if sample < 0.0 {
        -compressed
    } else {
        compressed
    }
}

/// V1's soft clipper as a node (`SOUND-INV-032`): every sample through V1's law.
pub fn soft_clip(_prepared: &PreparedNode, _state: &mut NodeState, io: &mut NodeIo<'_>) {
    let source = io.inputs[0];
    for index in 0..io.out.len() {
        let input = match source {
            InputBuffer::Patched(source) => source.get(index).copied().unwrap_or(0.0),
            InputBuffer::InPlace => io.out.get(index).copied().unwrap_or(0.0),
            InputBuffer::Unpatched => 0.0,
        };
        if let Some(sample) = io.out.get_mut(index) {
            *sample = soft_clip_law(input);
        }
    }
}

/// V1's output clamp as a node (`SOUND-INV-032`): every sample held to `[−1, 1]`, as V1's
/// output stage holds each side after its master volume.
pub fn hard_clamp(_prepared: &PreparedNode, _state: &mut NodeState, io: &mut NodeIo<'_>) {
    let source = io.inputs[0];
    for index in 0..io.out.len() {
        let input = match source {
            InputBuffer::Patched(source) => source.get(index).copied().unwrap_or(0.0),
            InputBuffer::InPlace => io.out.get(index).copied().unwrap_or(0.0),
            InputBuffer::Unpatched => 0.0,
        };
        if let Some(sample) = io.out.get_mut(index) {
            *sample = input.clamp(-1.0, 1.0);
        }
    }
}

/// V1's line length per delay side, in seconds (`SOUND-INV-033`).
pub const MAX_DELAY_SECONDS: f32 = 2.0;

/// V1's drive law's scale: the drive squared times this, plus one, is the gain.
const DRIVE_SCALE: f32 = 50.0;

/// V1's rational `tanh` (`fast_tanh`), term for term: clamped past `±3`, and the Padé form
/// `x (27 + x²) / (27 + 9 x²)` within. The distortion's law, and not the delay's, which
/// limits its feedback write with `f32::tanh` — the two are kept distinct so each kernel's
/// bits are V1's (`SOUND-INV-013`).
pub(crate) fn rational_tanh(x: f32) -> f32 {
    if x.is_nan() {
        return 0.0;
    }
    if x < -3.0 {
        return -1.0;
    }
    if x > 3.0 {
        return 1.0;
    }
    let x2 = x * x;
    x * (27.0 + x2) / (27.0 + 9.0 * x2)
}

/// V1's one-pole coefficient for a corner at `hertz`: `e^(−2π f / rate)`, in `f32` as V1's
/// `Hertz::to_exp_coeff` forms it.
fn exp_coefficient(hertz: f32, rate: f32) -> f32 {
    (-core::f32::consts::TAU * hertz / rate).exp()
}

/// The distortion's tone coefficient at `tone`: V1's corner `200 + tone² × 15000` Hz through
/// [`exp_coefficient`]. Public to the crate so the declaration's timing states the decay
/// the kernel renders.
pub(crate) fn distortion_tone_coefficient(tone: f32, rate: f32) -> f32 {
    exp_coefficient(200.0 + tone * tone * 15_000.0, rate)
}

/// The delay's feedback high-cut coefficient at `tone`: V1's corner `200 + tone × 19800` Hz,
/// spelled as V1 spells it, through [`exp_coefficient`].
pub(crate) fn delay_high_cut_coefficient(tone: f32, rate: f32) -> f32 {
    exp_coefficient(200.0 + tone * (20_000.0 - 200.0), rate)
}

/// One input sample of a stereo stage, from whichever of the three input states the arena
/// bound: a distinct region, the output's own slot, or nothing.
fn stage_input(source: InputBuffer<'_>, out: &[f32], index: usize) -> f32 {
    let sample = match source {
        InputBuffer::Patched(source) => source.get(index).copied().unwrap_or(0.0),
        InputBuffer::InPlace => out.get(index).copied().unwrap_or(0.0),
        InputBuffer::Unpatched => 0.0,
    };
    finite_or_zero(sample)
}

/// V1's distortion insert in its soft-clip mode as a node (`SOUND-INV-033`), term for term:
/// per sample, the input times `1 + drive² × 50`, through V1's rational `tanh`, through the
/// side's one-pole tone filter as V1 writes it — `y × (1 − coef) + state × coef` — and
/// blended with the dry sample as `dry × (1 − mix) + wet × mix`. The coefficient is
/// re-derived only where the tone moves; a sample-positioned reset clears the filters.
pub fn distortion(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let PreparedNode::Distortion {
        drive: authored_drive,
        tone: authored_tone,
        mix: authored_mix,
        rate,
    } = prepared
    else {
        return;
    };
    let NodeState::Distortion {
        filters,
        tone,
        coef,
    } = state
    else {
        return;
    };
    let (drives, tones, mixes) = (
        io.timeline.rate.ramp(io.ramps, 0),
        io.timeline.rate.ramp(io.ramps, 1),
        io.timeline.rate.ramp(io.ramps, 2),
    );
    let channels = io.channels.channels().max(1);
    let frames = io.out.len() / channels;
    let source = io.inputs[0];
    let mut states = *filters;
    let (mut last_tone, mut coefficient) = (*tone, *coef);
    let mut due = 0_usize;
    for frame in 0..frames {
        while let Some(control) = io.controls.get(due) {
            if control.frame() != frame {
                break;
            }
            due += 1;
            let Some(control) = control.scalar() else {
                continue;
            };
            if matches!(control.control, ControlIndex::RESET) {
                states = [0.0; 2];
            }
        }
        let drive = control_at(drives, frame, authored_drive.as_f32());
        let wanted_tone = control_at(tones, frame, authored_tone.as_f32());
        let mix = control_at(mixes, frame, authored_mix.as_f32());
        if wanted_tone != last_tone {
            last_tone = wanted_tone;
            coefficient = distortion_tone_coefficient(wanted_tone, *rate);
        }
        let gain = 1.0 + drive * drive * DRIVE_SCALE;
        for channel in 0..channels {
            let index = frame * channels + channel;
            let dry = stage_input(source, io.out, index);
            let shaped = rational_tanh(dry * gain);
            let filtered = match states.get_mut(channel.min(1)) {
                Some(filter) => {
                    *filter = finite_or_zero(shaped * (1.0 - coefficient) + *filter * coefficient);
                    *filter
                }
                None => shaped,
            };
            if let Some(sample) = io.out.get_mut(index) {
                *sample = finite_or_zero(dry * (1.0 - mix) + filtered * mix);
            }
        }
    }
    *filters = states;
    *tone = last_tone;
    *coef = coefficient;
}

/// Visit stereo frames in stream order. Both dry samples are captured before either
/// output is overwritten. Reset applies immediately before the addressed frame.
fn stereo_insert_frames(
    io: &mut NodeIo<'_>,
    mix: f32,
    mut render_wet_frame: impl FnMut([f32; 2], bool, &mut [f32], &mut [f32]) -> [f32; 2],
) {
    stereo_insert_frames_counted(io, mix, |dry, count, left, right| {
        render_wet_frame(dry, count != 0, left, right)
    });
}
/// Preserve every reset at an offset for effects whose reset advances a random stream.
fn stereo_insert_frames_counted(
    io: &mut NodeIo<'_>,
    mix: f32,
    mut render_wet_frame: impl FnMut([f32; 2], usize, &mut [f32], &mut [f32]) -> [f32; 2],
) {
    let source = io.inputs[0];
    let Some((left_line, right_line)) = io.history.split_at_mut_checked(io.history.len() / 2)
    else {
        return;
    };
    let mut due = 0;
    for frame in 0..io.out.len() / 2 {
        let mut reset_count = 0;
        while let Some(event) = io.controls.get(due) {
            if event.frame() != frame {
                break;
            }
            due += 1;
            reset_count += usize::from(
                event
                    .scalar()
                    .is_some_and(|c| c.control == ControlIndex::RESET),
            );
        }
        let i = frame * 2;
        let dry = [
            stage_input(source, io.out, i),
            stage_input(source, io.out, i + 1),
        ];
        let [left, right] = render_wet_frame(dry, reset_count, left_line, right_line);
        io.out[i] = finite_or_zero(dry[0] * (1.0 - mix) + finite_or_zero(left) * mix);
        io.out[i + 1] = finite_or_zero(dry[1] * (1.0 - mix) + finite_or_zero(right) * mix);
    }
}

/// History frames per channel for the limiter: `line` audio delay frames plus
/// `line.next_power_of_two()` frames for the bottom-up sliding-window peak max-tree
/// (internal nodes in the left half, leaf peaks in the right half).
pub(crate) const fn limiter_history_frames(line: usize) -> usize {
    if line == 0 {
        0
    } else {
        let mut cap = 1_usize;
        while cap < line && cap <= usize::MAX / 2 {
            cap <<= 1;
        }
        line.saturating_add(cap)
    }
}

/// Linked peak limiting with a bounded O(log L) sliding-window peak max-tree
/// spanning the look-ahead interval.
pub fn limiter(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let (
        PreparedNode::Limiter {
            settings,
            rate,
            line,
        },
        NodeState::Limiter {
            cursor,
            gain,
            goal,
            attack_step,
        },
    ) = (prepared, state)
    else {
        return;
    };
    let ceiling = dsp_math::db_to_linear_f32(settings.ceiling.as_f32());
    let release = transient_coefficient(settings.release.as_f32() * 0.001, rate.as_f32());
    let len = *line;
    stereo_insert_frames(io, 1.0, |dry, reset, left, right| {
        if reset {
            left.fill(0.0);
            right.fill(0.0);
            *cursor = 0;
            *gain = 1.0;
            *goal = 1.0;
            *attack_step = 0.0;
        }
        let peak = dry[0].abs().max(dry[1].abs());
        let (delayed, window_peak) = if len == 0 {
            (dry, peak)
        } else if let (Some((audio_l, nodes)), Some((audio_r, leaves))) = (
            left.split_at_mut_checked(len),
            right.split_at_mut_checked(len),
        ) && nodes.len() == leaves.len()
            && leaves.len() >= len
            && (leaves.len() & leaves.len().saturating_sub(1)) == 0
        {
            let slot = *cursor % len;
            let delayed = [audio_l[slot], audio_r[slot]];
            audio_l[slot] = dry[0];
            audio_r[slot] = dry[1];
            *cursor = (slot + 1) % len;
            let cap = leaves.len();
            leaves[slot] = peak;
            let upcoming = if cap == 1 {
                leaves[0]
            } else {
                let pair = slot & !1;
                let mut idx = (cap + slot) >> 1;
                if let (Some(&a), Some(&b), Some(dst)) =
                    (leaves.get(pair), leaves.get(pair + 1), nodes.get_mut(idx))
                {
                    *dst = a.max(b);
                }
                while idx > 1 {
                    idx >>= 1;
                    let child = idx << 1;
                    let a = nodes.get(child).copied().unwrap_or(0.0);
                    let b = nodes.get(child + 1).copied().unwrap_or(0.0);
                    if let Some(dst) = nodes.get_mut(idx) {
                        *dst = a.max(b);
                    }
                }
                nodes.get(1).copied().unwrap_or(peak)
            };
            (delayed, upcoming)
        } else {
            (dry, peak)
        };
        let target = if peak > ceiling { ceiling / peak } else { 1.0 };
        let aligned_peak = delayed[0].abs().max(delayed[1].abs());
        let aligned_target = if aligned_peak > ceiling {
            ceiling / aligned_peak
        } else {
            1.0
        };
        let upcoming_target = if window_peak > ceiling {
            ceiling / window_peak
        } else {
            1.0
        };
        let active_floor = upcoming_target.min(aligned_target);
        if target < *gain {
            *goal = goal.min(target);
            *attack_step = attack_step.max((*gain - target) / len.max(1) as f32);
        }
        if *goal < *gain {
            *gain = (*gain - *attack_step).max(*goal);
        } else if *gain < active_floor {
            *attack_step = 0.0;
            *gain = active_floor + release * (*gain - active_floor);
            *goal = *gain;
        } else {
            *attack_step = 0.0;
            *goal = *gain;
        }
        // The aligned frame also bounds rounding at the end of an attack.
        if aligned_peak > ceiling {
            *gain = gain.min(aligned_target);
            *goal = goal.min(*gain);
        }
        let mix = settings.mix.as_f32();
        let scale = (1.0 - mix) + mix * *gain;
        [delayed[0] * scale, delayed[1] * scale]
    });
}

/// Interpolate relative to the written frame so the fractional weight stays
/// identical when the ring cursor wraps or an input is shifted in time.
fn relative_tap(line: &[f32], cursor: usize, delay: f32) -> f32 {
    let len = line.len();
    if len == 0 {
        return 0.0;
    }
    let whole = (delay as usize) % len;
    let newer = (cursor % len + len - whole) % len;
    let older = (newer + len - 1) % len;
    line[newer] + (line[older] - line[newer]) * delay.fract()
}

/// Stereo delay taps with evenly spaced modulation phases.
pub fn chorus(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let (PreparedNode::Chorus { settings, rate, .. }, NodeState::Chorus { cursor, phase }) =
        (prepared, state)
    else {
        return;
    };
    let count = settings.voices.as_u8();
    let rate = rate.as_f32();
    stereo_insert_frames(io, settings.mix.as_f32(), |dry, reset, left, right| {
        if reset {
            left.fill(0.0);
            right.fill(0.0);
            *phase = 0.0;
            *cursor = 0;
        }
        if !left.is_empty() {
            *cursor %= left.len();
        }
        let mut wet = [0.0; 2];
        for voice in 0..count {
            let angle = std::f32::consts::TAU * (*phase + f32::from(voice) / f32::from(count));
            let (s, c) = angle.sin_cos();
            let base = 0.011 + 0.002 * f32::from(voice);
            let span = 0.007 * settings.depth.as_f32();
            wet[0] += relative_tap(left, *cursor, rate * (base + span * s));
            wet[1] += relative_tap(right, *cursor, rate * (base + span * c));
        }
        if let (Some(l), Some(r)) = (left.get_mut(*cursor), right.get_mut(*cursor)) {
            *l = dry[0];
            *r = dry[1];
            *cursor = (*cursor + 1) % left.len();
        }
        *phase = (*phase + settings.rate.as_f32() / rate).fract();
        [wet[0] / f32::from(count), wet[1] / f32::from(count)]
    });
}

/// Pre-delay feeding two damped, diffusely coupled room reflections.
pub fn reverb(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let (
        PreparedNode::Reverb { settings, rate, .. },
        NodeState::Reverb {
            cursor,
            low,
            input_low,
        },
    ) = (prepared, state)
    else {
        return;
    };
    let rate = rate.as_f32();
    let pre = (rate * settings.pre_delay.as_f32()).round() as usize;
    let room = 0.013 + 0.056 * settings.room_size.as_f32();
    let damping_48 = 0.95 - 0.88 * settings.damping.as_f32();
    let damping = if (rate - 48_000.0).abs() < 1e-3 {
        damping_48
    } else {
        1.0 - ((1.0 - damping_48).ln() * (48_000.0 / rate)).exp()
    };
    let decay = 0.17 + 0.80 * settings.decay.as_f32();
    let coupling = 0.06 + 0.44 * settings.diffusion.as_f32();
    let hp = 1.0 - (-std::f32::consts::TAU * settings.low_cut.as_f32() / rate).exp();
    let mix = control_at(io.timeline.rate.ramp(io.ramps, 0), 0, settings.mix.as_f32());
    if io.controls.is_empty() {
        let source = io.inputs[0];
        let width = settings.width.as_f32();
        let Some((left_line, right_line)) = io.history.split_at_mut_checked(io.history.len() / 2)
        else {
            return;
        };
        let (Some((pl, l)), Some((pr, r))) = (
            left_line.split_at_mut_checked(pre),
            right_line.split_at_mut_checked(pre),
        ) else {
            for frame in 0..io.out.len() / 2 {
                let i = frame * 2;
                let dry0 = stage_input(source, io.out, i);
                let dry1 = stage_input(source, io.out, i + 1);
                io.out[i] = finite_or_zero(dry0 * (1.0 - mix));
                io.out[i + 1] = finite_or_zero(dry1 * (1.0 - mix));
            }
            return;
        };
        if l.is_empty() || r.is_empty() {
            for frame in 0..io.out.len() / 2 {
                let i = frame * 2;
                let dry0 = stage_input(source, io.out, i);
                let dry1 = stage_input(source, io.out, i + 1);
                io.out[i] = finite_or_zero(dry0 * (1.0 - mix));
                io.out[i + 1] = finite_or_zero(dry1 * (1.0 - mix));
            }
            return;
        }
        let delay_l = rate * room;
        let delay_r = rate * room * 1.173;
        let whole_l = (delay_l as usize) % l.len();
        let frac_l = delay_l.fract();
        let whole_r = (delay_r as usize) % r.len();
        let frac_r = delay_r.fract();
        let l_len = l.len();
        let r_len = r.len();
        let mut cur = *cursor;
        let mut lo = *low;
        let mut in_lo = *input_low;
        for frame in 0..io.out.len() / 2 {
            let i = frame * 2;
            let dry = [
                stage_input(source, io.out, i),
                stage_input(source, io.out, i + 1),
            ];
            let pos = cur % l_len;
            let newer_l = (pos + l_len - whole_l) % l_len;
            let older_l = (newer_l + l_len - 1) % l_len;
            let wet_l = l[newer_l] + (l[older_l] - l[newer_l]) * frac_l;
            let pos_r = pos % r_len;
            let newer_r = (pos_r + r_len - whole_r) % r_len;
            let older_r = (newer_r + r_len - 1) % r_len;
            let wet_r = r[newer_r] + (r[older_r] - r[newer_r]) * frac_r;
            let mut input = dry;
            if pre > 0 {
                let pi = cur % pre;
                input = [pl[pi], pr[pi]];
                pl[pi] = dry[0];
                pr[pi] = dry[1];
            }
            in_lo[0] = flush(in_lo[0] + hp * (input[0] - in_lo[0]));
            input[0] -= in_lo[0];
            lo[0] = flush(lo[0] + damping * (wet_l - lo[0]));
            in_lo[1] = flush(in_lo[1] + hp * (input[1] - in_lo[1]));
            input[1] -= in_lo[1];
            lo[1] = flush(lo[1] + damping * (wet_r - lo[1]));
            l[pos] = flush(input[0] + decay * ((1.0 - coupling) * lo[0] + coupling * lo[1]));
            r[pos] = flush(input[1] + decay * ((1.0 - coupling) * lo[1] - coupling * lo[0]));
            cur = cur.wrapping_add(1);
            let mid = (wet_l + wet_r) * 0.5;
            let side = (wet_l - wet_r) * 0.5 * width;
            io.out[i] = finite_or_zero(dry[0] * (1.0 - mix) + finite_or_zero(mid + side) * mix);
            io.out[i + 1] = finite_or_zero(dry[1] * (1.0 - mix) + finite_or_zero(mid - side) * mix);
        }
        *cursor = cur;
        *low = lo;
        *input_low = in_lo;
        return;
    }
    stereo_insert_frames(io, mix, |dry, reset, left, right| {
        if reset {
            left.fill(0.0);
            right.fill(0.0);
            *cursor = 0;
            *low = [0.0; 2];
            *input_low = [0.0; 2];
        }
        let (Some((pl, l)), Some((pr, r))) = (
            left.split_at_mut_checked(pre),
            right.split_at_mut_checked(pre),
        ) else {
            return [0.0; 2];
        };
        if l.is_empty() || r.is_empty() {
            return [0.0; 2];
        }
        let pos = *cursor % l.len();
        let wet = [
            relative_tap(l, pos, rate * room),
            relative_tap(r, pos, rate * room * 1.173),
        ];
        let mut input = dry;
        if pre > 0 {
            let i = *cursor % pre;
            input = [pl[i], pr[i]];
            pl[i] = dry[0];
            pr[i] = dry[1];
        }
        for ch in 0..2 {
            input_low[ch] = flush(input_low[ch] + hp * (input[ch] - input_low[ch]));
            input[ch] -= input_low[ch];
            low[ch] = flush(low[ch] + damping * (wet[ch] - low[ch]));
        }
        l[pos] = flush(input[0] + decay * ((1.0 - coupling) * low[0] + coupling * low[1]));
        r[pos] = flush(input[1] + decay * ((1.0 - coupling) * low[1] - coupling * low[0]));
        *cursor = cursor.wrapping_add(1);
        let mid = (wet[0] + wet[1]) * 0.5;
        let side = (wet[0] - wet[1]) * 0.5 * settings.width.as_f32();
        [mid + side, mid - side]
    });
}

/// Two first-order bilinear shelves and an RBJ peaking mid band.
pub fn eq(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let (
        PreparedNode::Eq {
            settings, sections, ..
        },
        NodeState::Eq { memory },
    ) = (prepared, state)
    else {
        return;
    };
    stereo_insert_frames(io, settings.mix.as_f32(), |dry, reset, _, _| {
        if reset {
            *memory = [[0.0; 4]; 2];
        }
        let mut wet = dry;
        for ch in 0..2 {
            let [low, first, second, high] = &mut memory[ch];
            let x = first_order(sections.low, low, f64::from(dry[ch]));
            // The peak is a state variable filter: what it remembers means the same at every
            // frequency and quality, so its settings can move while it sounds.
            let [a1, a2, a3, amount] = sections.mid;
            let v3 = x - *second;
            let v1 = a1 * *first + a2 * v3;
            let v2 = *second + a2 * *first + a3 * v3;
            *first = flush_f64(2.0 * v1 - *first);
            *second = flush_f64(2.0 * v2 - *second);
            let x = first_order(sections.high, high, x + amount * v1);
            if is_nonfinite_f64(x) {
                memory[ch] = [0.0; 4];
                wet[ch] = 0.0;
                continue;
            }
            wet[ch] = finite_or_zero(x as f32);
        }
        wet
    });
}

fn first_order([b0, b1, a1]: [f64; 3], memory: &mut f64, x: f64) -> f64 {
    let y = b0 * x + *memory;
    *memory = flush_f64(b1 * x - a1 * y);
    y
}

fn transient_coefficient(seconds: f32, sample_rate: f32) -> f32 {
    (-1.0 / (seconds * sample_rate).max(1.0)).exp()
}
/// Stereo transient/body envelope comparison.
pub fn transient_shaper(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let (
        PreparedNode::TransientShaper { settings, rate },
        NodeState::TransientShaper { envelopes },
    ) = (prepared, state)
    else {
        return;
    };
    let window = settings.window.as_f32() / 1000.0;
    let fast = transient_coefficient(0.0005, rate.as_f32());
    let body = transient_coefficient(window, rate.as_f32());
    let release = transient_coefficient(window * 4.0, rate.as_f32());
    stereo_insert_frames(io, settings.mix.as_f32(), |dry, reset, _, _| {
        if reset {
            *envelopes = [0.0; 2];
        }
        let x = dry[0].abs().max(dry[1].abs());
        let fc = if x > envelopes[0] { fast } else { body };
        let sc = if x > envelopes[1] { body } else { release };
        envelopes[0] = finite_or_zero(fc * envelopes[0] + (1.0 - fc) * x);
        envelopes[1] = finite_or_zero(sc * envelopes[1] + (1.0 - sc) * x);
        let transient = if envelopes[0] > 1e-6 {
            ((envelopes[0] - envelopes[1]) / envelopes[0]).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let db = settings.sensitivity.as_f32()
            * (settings.attack.as_f32() * transient
                + settings.sustain.as_f32() * (1.0 - transient));
        let gain = dsp_math::db_to_linear_f32(db);
        [dry[0] * gain, dry[1] * gain]
    });
}
fn crossover_stage(state: &mut [f32; 4], input: f32, b0: f32, b1: f32, a1: f32, a2: f32) -> f32 {
    let y = b0 * input + b1 * state[0] + b0 * state[1] - a1 * state[2] - a2 * state[3];
    if is_nonfinite(y) {
        *state = [0.0; 4];
        0.0
    } else {
        *state = [input, state[0], y, state[2]];
        y
    }
}
/// Fourth-order Linkwitz–Riley split and band recombination.
pub fn crossover_splitter(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let (
        PreparedNode::CrossoverSplitter { settings, rate },
        NodeState::CrossoverSplitter { stages },
    ) = (prepared, state)
    else {
        return;
    };
    let omega = std::f32::consts::TAU * settings.frequency.as_f32() / rate.as_f32();
    let cs = omega.cos();
    let alpha = omega.sin() / (2.0 * std::f32::consts::FRAC_1_SQRT_2);
    let inv = 1.0 / (1.0 + alpha);
    let a1 = (-2.0 * cs) * inv;
    let a2 = (1.0 - alpha) * inv;
    let lp = ((1.0 - cs) * 0.5) * inv;
    let lp1 = (1.0 - cs) * inv;
    let hp = ((1.0 + cs) * 0.5) * inv;
    let hp1 = -(1.0 + cs) * inv;
    stereo_insert_frames(io, settings.mix.as_f32(), |dry, reset, _, _| {
        if reset {
            *stages = [[[0.0; 4]; 4]; 2];
        }
        let mut wet = [0.0; 2];
        for ch in 0..2 {
            let s = &mut stages[ch];
            let low = crossover_stage(&mut s[0], dry[ch], lp, lp1, a1, a2);
            let low = crossover_stage(&mut s[1], low, lp, lp1, a1, a2);
            let high = crossover_stage(&mut s[2], dry[ch], hp, hp1, a1, a2);
            let high = crossover_stage(&mut s[3], high, hp, hp1, a1, a2);
            wet[ch] = low * settings.low_gain.as_f32() + high * settings.high_gain.as_f32();
        }
        wet
    });
}
/// Two cascaded 2nd-order Niemitalo Hilbert all-pass branches (with a `z^-1` delay on
/// branch 0) per channel feed single-sideband modulation.
pub fn frequency_shifter(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let (
        PreparedNode::FrequencyShifter { settings, rate },
        NodeState::FrequencyShifter {
            stages,
            delay,
            phase,
        },
    ) = (prepared, state)
    else {
        return;
    };
    let shift = settings.shift.as_f32();
    let increment = shift.abs() / rate.as_f32();
    // Squared Niemitalo coefficients for H(z) = (a^2 - z^-2) / (1 - a^2 z^-2).
    const COEFFS: [[f32; 4]; 2] = [
        [
            0.6923878 * 0.6923878,
            0.9360654 * 0.9360654,
            0.9882295 * 0.9882295,
            0.9987488 * 0.9987488,
        ],
        [
            0.4021921 * 0.4021921,
            0.856_171 * 0.856_171,
            0.9722909 * 0.9722909,
            0.9952884 * 0.9952884,
        ],
    ];
    stereo_insert_frames(io, settings.mix.as_f32(), |dry, reset, _, _| {
        if reset {
            *phase = crate::dsp::Phase::ZERO;
            *stages = [[[[0.0; 4]; 4]; 2]; 2];
            *delay = [0.0; 2];
        }
        let angle = phase.as_f32() * std::f32::consts::TAU;
        *phase = crate::dsp::Phase::advance(*phase, increment);
        let mut wet = [0.0; 2];
        for ch in 0..2 {
            let mut branches = [dry[ch]; 2];
            for branch in 0..2 {
                for stage in 0..4 {
                    let c = COEFFS[branch][stage];
                    let mem = &mut stages[ch][branch][stage];
                    let input = branches[branch];
                    let y = c * (input + mem[3]) - mem[1];
                    if is_nonfinite(y) {
                        *mem = [0.0; 4];
                        branches[branch] = 0.0;
                    } else {
                        *mem = [input, mem[0], y, mem[2]];
                        branches[branch] = y;
                    }
                }
            }
            // Branch 0 carries the z^-1 delay so it lags branch 1 by 90° (quadrature).
            let delayed_q = delay[ch];
            delay[ch] = finite_or_zero(branches[0]);
            let in_phase = branches[1];
            let quadrature = delayed_q;
            let a = in_phase * angle.cos();
            let b = quadrature * angle.sin() * shift.signum();
            let mode = settings.mode.as_f32();
            wet[ch] = if mode < 0.33 || (mode >= 0.66 && ch == 0) {
                a - b
            } else {
                a + b
            };
        }
        wet
    });
}
/// Resonant modes retain their biquad history and restart with the next deterministic detuning.
pub fn modal_resonator(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let (
        PreparedNode::ModalResonator {
            settings,
            rate,
            line,
            root,
            custom_tuned,
        },
        NodeState::ModalResonator { seed, drawn, dirty },
    ) = (prepared, state)
    else {
        return;
    };
    if *line != 64 || io.history.len() != 128 {
        io.out.fill(0.0);
        return;
    }
    let count = usize::from(settings.modes.as_u8()).min(16);
    let root = root.as_f32();
    let brightness = settings.brightness.as_f32();
    // Keep 12-TET bit-exact with the pre-existing RBJ TDF-II path across all MIDI notes and
    // sample rates. For custom non-12-TET roots, use unconditionally passive Cytomic TPT SVF
    // bandpass (`g = tan(pi*f/sr)`, zero `1 - cos(omega)` cancellation) so low and microtonal
    // frequencies stay accurately pitched and strictly stable up to 192 kHz.
    let use_tpt = *custom_tuned;
    stereo_insert_frames_counted(io, settings.mix.as_f32(), |dry, resets, coeff, mem| {
        if resets != 0 {
            // Construction and each reset consume a full detuning set. Only the last set sounds.
            let discarded = if *dirty { resets } else { resets - 1 };
            for _ in 0..discarded {
                for _ in 0..16 {
                    let _draw = crate::dsp::NoiseState::next_bipolar(seed);
                }
            }

            mem.fill(0.0);
            *dirty = true;
        }
        if *dirty {
            *drawn = *seed;
            for i in 0..16 {
                let detune = 1.0
                    + settings.spread.as_f32() * crate::dsp::NoiseState::next_bipolar(seed) * 0.02;
                let freq = root * ((i + 1) as f32) * detune;
                let start = i * 4;
                if freq >= rate.as_f32() * 0.5 * 0.95 {
                    coeff[start..start + 4].fill(0.0);
                } else {
                    let q = ((0.5 + settings.decay.as_f32() * 20.0)
                        * (1.0 - i as f32 / 16.0 * (1.0 - brightness)))
                        .max(0.5);
                    if use_tpt {
                        let g = (std::f32::consts::PI * freq / rate.as_f32()).tan();
                        let k = 1.0 / q;
                        let a1 = 1.0 / (1.0 + g * (g + k));
                        let a2 = g * a1;
                        let a3 = g * a2;
                        coeff[start] = a1;
                        coeff[start + 1] = a2;
                        coeff[start + 2] = a3;
                        coeff[start + 3] = k;
                    } else {
                        let omega = std::f32::consts::TAU * freq / rate.as_f32();
                        let alpha = omega.sin() / (2.0 * q);
                        let a0 = 1.0 + alpha;
                        let b0 = alpha / a0;
                        let b2 = -alpha / a0;
                        let a1 = -2.0 * omega.cos() / a0;
                        let a2 = (1.0 - alpha) / a0;
                        // Guard against f32 pole rounding onto or outside the unit circle.
                        if a2.abs() < 1.0 && f64::from(a1).abs() < 1.0 + f64::from(a2) {
                            coeff[start] = b0;
                            coeff[start + 1] = b2;
                            coeff[start + 2] = a1;
                            coeff[start + 3] = a2;
                        } else {
                            coeff[start..start + 4].fill(0.0);
                        }
                    }
                }
            }
            *dirty = false;
        }
        let x = (dry[0] + dry[1]) * 0.5;
        let mut y = 0.0;
        if use_tpt {
            for i in 0..count {
                let c = i * 4;
                let h = i * 2;
                let v3 = x - mem[h + 1];
                let v1 = coeff[c] * mem[h] + coeff[c + 1] * v3;
                let v2 = mem[h + 1] + coeff[c + 1] * mem[h] + coeff[c + 2] * v3;
                if is_nonfinite(v1) || is_nonfinite(v2) {
                    mem[h] = 0.0;
                    mem[h + 1] = 0.0;
                } else {
                    mem[h] = finite_or_zero(2.0 * v1 - mem[h]);
                    mem[h + 1] = finite_or_zero(2.0 * v2 - mem[h + 1]);
                    let out = coeff[c + 3] * v1;
                    y += out * (1.0 - i as f32 / count as f32 * (1.0 - brightness));
                }
            }
        } else {
            for i in 0..count {
                let k = i * 4;
                let h = i * 2;
                let out = coeff[k] * x + mem[h];
                if is_nonfinite(out) {
                    mem[h] = 0.0;
                    mem[h + 1] = 0.0;
                } else {
                    mem[h] = finite_or_zero(0.0 * x - coeff[k + 2] * out + mem[h + 1]);
                    mem[h + 1] = finite_or_zero(coeff[k + 1] * x - coeff[k + 3] * out);
                    y += out * (1.0 - i as f32 / count as f32 * (1.0 - brightness));
                }
            }
        }
        [y / (count as f32).sqrt(); 2]
    });
}
fn bbd_noise(seed: &mut u32) -> f32 {
    *seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
    ((*seed >> 1) as f32 / (u32::MAX >> 1) as f32) * 2.0 - 1.0
}
/// Companded bucket-brigade delay with independent band-limiting and feedback filters.
pub fn bbd_delay(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let (
        PreparedNode::BbdDelay {
            feedback_cutoff,
            settings,
            rate,
            line,
        },
        NodeState::BbdDelay {
            cursor,
            noise,
            phase,
            input_filter,
            feedback_filter,
        },
    ) = (prepared, state)
    else {
        return;
    };
    if *line < 2 || *cursor >= *line || io.history.len() != line.saturating_mul(2) {
        io.out.fill(0.0);
        return;
    }
    let sr = rate.as_f32();
    let t = settings.time.as_f32();
    let time = ((t - 0.01) / (1.0 - 0.01)).clamp(0.0, 1.0);
    let bw = exp_coefficient(10000.0 * (1.0 - time) + 3000.0 * time, sr);
    let tone = exp_coefficient(feedback_cutoff.as_f32(), sr);
    let wow = settings.wow_flutter.as_f32();
    let inc = (0.3 + wow * 0.2) / sr;
    let span = 0.0005 * sr * wow;
    let max = (*line - 1) as f32;
    let base = (t * sr).min(max);
    let noise_scale = settings.clock_noise.as_f32() * 0.003 * t;
    stereo_insert_frames(io, settings.mix.as_f32(), |dry, reset, left, right| {
        if reset {
            left.fill(0.0);
            right.fill(0.0);
            *cursor = 0;
            *phase = 0.0;
            *noise = 0x5EED_CAFE;
            *input_filter = [0.0; 2];
            *feedback_filter = [0.0; 2];
        }
        let delay = (base + (*phase * std::f32::consts::TAU).sin() * span)
            .max(1.0)
            .min(max);
        *phase = (*phase + inc).rem_euclid(1.0);
        let delayed = [
            read_delayed(left, *cursor, delay),
            read_delayed(right, *cursor, delay),
        ];
        let mut write = [0.0; 2];
        let mut wet = [0.0; 2];
        for ch in 0..2 {
            let input = feedback_low_pass(&mut input_filter[ch], (dry[ch] * 1.5).tanh(), bw);
            let fb = feedback_low_pass(&mut feedback_filter[ch], delayed[ch], tone)
                + bbd_noise(noise) * noise_scale;
            write[ch] = (input + fb * settings.feedback.as_f32()).tanh();
            let x = delayed[ch].clamp(-0.99, 0.99);
            wet[ch] = x / (1.0 - x * x * 0.33);
        }
        left[*cursor] = write[0];
        right[*cursor] = write[1];
        *cursor = (*cursor + 1) % left.len();
        wet
    });
}
/// Capture/playback windows for reverse, gated and repeated stereo audio.
pub fn reverse_gate_reverb(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let (
        PreparedNode::ReverseGateReverb {
            settings,
            rate,
            line,
        },
        NodeState::ReverseGateReverb {
            capture,
            snapshot,
            play,
            playing,
            rms,
            count,
            period,
        },
    ) = (prepared, state)
    else {
        return;
    };
    let window = *line / 2;
    let rms_window = ((rate.as_f32() * (64.0 / 48_000.0)).round() as usize).max(1);
    if window == 0
        || *capture >= *line
        || *snapshot >= *line
        || *play >= window
        || *period >= window
        || *count >= rms_window
        || io.history.len() != line.saturating_mul(2)
    {
        io.out.fill(0.0);
        return;
    }
    let threshold = dsp_math::db_to_linear(settings.threshold);
    let gate = ((settings.gate_time.as_f32() / 1000.0 * rate.as_f32()).round() as usize).max(1);
    stereo_insert_frames(io, settings.mix.as_f32(), |dry, reset, l, r| {
        if reset {
            l.fill(0.0);
            r.fill(0.0);
            *capture = 0;
            *snapshot = 0;
            *play = 0;
            *playing = false;
            *rms = 0.0;
            *count = 0;
            *period = 0;
        }
        // Two windows retain a triggered snapshot for its whole playback without copying it.
        // Threshold-triggered stutter loops that snapshot until reset and never retriggers.
        if !(*playing
            && settings.trigger == crate::inserts::ReverseGateTrigger::Threshold
            && settings.mode == crate::inserts::ReverseGateMode::Stutter)
        {
            l[*capture] = dry[0];
            r[*capture] = dry[1];
            *capture = (*capture + 1) % *line;
        }
        let trigger = match settings.trigger {
            crate::inserts::ReverseGateTrigger::Periodic => {
                *period += 1;
                if *period == window {
                    *period = 0;
                    true
                } else {
                    false
                }
            }
            crate::inserts::ReverseGateTrigger::Threshold => {
                // Linked stereo RMS avoids anti-phase mono collapse while matching mono on L=R.
                *rms += 0.5 * (dry[0] * dry[0] + dry[1] * dry[1]);
                *count += 1;
                if *count == rms_window {
                    let hit = !*playing && (*rms / rms_window as f32).sqrt() > threshold;
                    *rms = 0.0;
                    *count = 0;
                    hit
                } else {
                    false
                }
            }
        };
        if trigger {
            *snapshot = (*capture + window) % *line;
            *play = 0;
            *playing = true;
        }
        if !*playing {
            return [0.0; 2];
        }
        let env = match settings.mode {
            crate::inserts::ReverseGateMode::Reverse => (*play as f32 / gate as f32).min(1.0),
            crate::inserts::ReverseGateMode::Gate => (-(*play as f32) / gate as f32).exp(),
            crate::inserts::ReverseGateMode::Stutter => 1.0,
        };
        let offset = if settings.mode == crate::inserts::ReverseGateMode::Reverse {
            window - 1 - *play
        } else {
            *play
        };
        let index = (*snapshot + offset) % *line;
        let wet = [l[index] * env, r[index] * env];
        *play += 1;
        if *play == window {
            *play = 0;
            *playing = settings.mode == crate::inserts::ReverseGateMode::Stutter;
        }
        wet
    });
}
fn interpolate_ring(buffer: &[f32], pos: f32) -> f32 {
    if buffer.is_empty() {
        return 0.0;
    }
    let len = buffer.len();
    let wrapped = pos.rem_euclid(len as f32);
    let i = (wrapped as usize) % len;
    let frac = wrapped - wrapped.floor();
    buffer[i] * (1.0 - frac) + buffer[(i + 1) % len] * frac
}
/// A bounded 64-grain pool reads the stereo capture ring.
pub fn granular_fx(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let (
        PreparedNode::GranularFx {
            settings,
            rate,
            line,
        },
        NodeState::GranularFx {
            cursor,
            spawn,
            noise,
            captured,
            was_unfrozen,
        },
    ) = (prepared, state)
    else {
        return;
    };
    if *line < 32 + 192
        || *cursor >= line.saturating_sub(192)
        || io.history.len() != line.saturating_mul(2)
    {
        io.out.fill(0.0);
        return;
    }
    let freeze_ramp = io.timeline.rate.ramp(io.ramps, 0);
    let authored_freeze = if settings.freeze { 1.0 } else { 0.0 };
    let freeze = control_at(freeze_ramp, 0, authored_freeze) > 0.5;
    // Each side ends with three scalars per grain. The left side holds active, start and speed.
    // The right side holds position and stereo gains. The stream rate bounds the start frame
    // below 768001, so the integer start is represented exactly in the preallocated f32 slab.
    let len = *line - 192;
    let sr = rate.as_f32();
    let interval = sr / (1.0 + settings.density.as_f32() * 59.0);
    let length = ((settings.grain_size.as_f32() / 1000.0 * sr) as usize)
        .max(16)
        .min(len);
    stereo_insert_frames(io, settings.mix.as_f32(), |dry, reset, l, r| {
        if reset {
            l.fill(0.0);
            r.fill(0.0);
            *cursor = 0;
            *spawn = 0.0;
            *noise = crate::dsp::NoiseState::DEFAULT;
            *captured = 0;
            *was_unfrozen = false;
        }
        let (Some((left, grains)), Some((right, positions))) =
            (l.split_at_mut_checked(len), r.split_at_mut_checked(len))
        else {
            return [0.0; 2];
        };
        if !freeze {
            left[*cursor] = dry[0];
            right[*cursor] = dry[1];
            *cursor = (*cursor + 1) % len;
            *captured = (*captured).saturating_add(1).min(len);
            *was_unfrozen = true;
        } else if settings.freeze && !*was_unfrozen && *captured < len {
            // Authored with initial `freeze: true`: fill the capture ring once before locking
            // so initial freeze sustains incoming audio rather than permanent silence.
            left[*cursor] = dry[0];
            right[*cursor] = dry[1];
            *cursor = (*cursor + 1) % len;
            *captured = (*captured).saturating_add(1);
        }
        *spawn += 1.0;
        if *spawn >= interval {
            *spawn -= interval;
            let available = (*captured).min(len);
            if available > 0 {
                for i in 0..64 {
                    let j = i * 3;
                    if grains[j] == 0.0 {
                        let pos = (settings.position.as_f32()
                            + crate::dsp::NoiseState::next_bipolar(noise)
                                * settings.pos_spread.as_f32()
                                * 0.5)
                            .clamp(0.0, 1.0);
                        let speed = settings.next_grain_speed(noise);
                        let pan = crate::dsp::NoiseState::next_bipolar(noise)
                            * settings.pan_spread.as_f32();
                        // Position grains behind `*cursor` inside captured history so live audio
                        // plays without startup silence and read heads never cross the write head
                        // in either direction (fast grains catching up or slow grains being
                        // overtaken before completion). Keep 0.5-sample headroom against f32
                        // rounding at max buffer length and cap lookback strictly below `len` so
                        // `position = 1.0` never aliases onto `*cursor`.
                        let max_valid_lb = ((available as f32) - 0.5).min((len as f32) - 1.5);
                        let (grain_len, min_lookback, max_lookback) = if freeze {
                            let max_frozen_span = ((max_valid_lb - 2.0) / speed).floor();
                            let bounded_len = (max_frozen_span + 1.0).min(length as f32);
                            if bounded_len >= 2.0 {
                                let span = bounded_len - 1.0;
                                let min_lb = (span * speed + 2.0).min(max_valid_lb);
                                (bounded_len, min_lb, max_valid_lb)
                            } else {
                                (0.0, 1.0, 0.0)
                            }
                        } else {
                            let span = length.saturating_sub(1) as f32;
                            let fast_margin = ((speed - 1.0).max(0.0) * span).ceil() + 2.0;
                            let slow_margin = ((1.0 - speed).max(0.0) * span).ceil() + 1.5;
                            let max_lb = max_valid_lb.min((len as f32) - slow_margin);
                            (length as f32, fast_margin, max_lb)
                        };
                        if grain_len >= 2.0 && min_lookback <= max_lookback {
                            // Map `position = 0.0` to the start (oldest) of the captured history
                            // window and `position = 1.0` to the newest audio behind `*cursor`,
                            // preserving natural start-to-end buffer ordering.
                            let lookback = max_lookback - pos * (max_lookback - min_lookback);
                            let start = ((*cursor as f32) - lookback).rem_euclid(len as f32);
                            grains[j] = grain_len;
                            grains[j + 1] = start;
                            grains[j + 2] = speed;
                            positions[j] = 0.0;
                            positions[j + 1] = (0.5 - pan * 0.5).sqrt();
                            positions[j + 2] = (0.5 + pan * 0.5).sqrt();
                        }
                        break;
                    }
                }
            }
        }
        let mut wet = [0.0; 2];
        let max_dist = (*captured).min(len.saturating_sub(1)) as f32;
        for i in 0..64 {
            let j = i * 3;
            let grain_len = grains[j];
            if grain_len == 0.0 {
                continue;
            }
            if grain_len < 0.0 {
                // Smooth 64-sample raised-cosine fade-out for grains retired across a freeze or
                // unfreeze boundary so transitioning grains never click or cross `*cursor`.
                let fade_len = -grain_len;
                let f = positions[j] / fade_len;
                if f >= 1.0 {
                    grains[j] = 0.0;
                    continue;
                }
                let mut idx = (grains[j + 1] + positions[j] * grains[j + 2]).rem_euclid(len as f32);
                let dist = ((*cursor as f32) - idx).rem_euclid(len as f32);
                if dist < 1.5 || dist > max_dist {
                    let safe_lb = 2.0_f32.min(max_dist).max(1.0);
                    idx = ((*cursor as f32) - safe_lb).rem_euclid(len as f32);
                }
                let env = 0.5 * (1.0 + (f * std::f32::consts::PI).cos());
                wet[0] += interpolate_ring(left, idx) * env * positions[j + 1];
                wet[1] += interpolate_ring(right, idx) * env * positions[j + 2];
                positions[j] += 1.0;
                continue;
            }
            let t = positions[j] / grain_len;
            if t >= 1.0 {
                grains[j] = 0.0;
                continue;
            }
            let env = 0.5 * (1.0 - (t * std::f32::consts::TAU).cos());
            let idx = grains[j + 1] + positions[j] * grains[j + 2];
            // Transition any active grain into a click-free fade-out before its read head can
            // cross `*cursor` into uncaptured or freshly overwritten audio on freeze/unfreeze.
            let dist = ((*cursor as f32) - idx).rem_euclid(len as f32);
            if dist < 1.5 || dist > max_dist {
                *spawn = (*spawn).max(interval);
                if env < 1e-4 || max_dist < 1.5 {
                    grains[j] = 0.0;
                    continue;
                }
                let prev_dist = ((*cursor as f32) - (idx - grains[j + 2])).rem_euclid(len as f32);
                let (safe_lb, retreat_speed) = if prev_dist < max_dist * 0.5 {
                    (2.0_f32.min(max_dist), -grains[j + 2].abs())
                } else {
                    ((max_dist - 1.0).max(2.0_f32.min(max_dist)), 1.5)
                };
                let safe_idx = ((*cursor as f32) - safe_lb).rem_euclid(len as f32);
                grains[j] = -64.0;
                grains[j + 1] = safe_idx;
                grains[j + 2] = retreat_speed;
                positions[j] = 1.0;
                positions[j + 1] *= env;
                positions[j + 2] *= env;
                wet[0] += interpolate_ring(left, safe_idx) * positions[j + 1];
                wet[1] += interpolate_ring(right, safe_idx) * positions[j + 2];
                continue;
            }
            wet[0] += interpolate_ring(left, idx) * env * positions[j + 1];
            wet[1] += interpolate_ring(right, idx) * env * positions[j + 2];
            positions[j] += 1.0;
        }
        wet
    });
}
/// Levinson–Durbin recursion over incrementally accumulated autocorrelation lags `r[0..=order]`.
fn vocoder_levinson(r: &[f32; 33], order: usize, out: &mut [f32]) -> f32 {
    if order > 32 || out.len() < 32 {
        return 1.0;
    }
    out.fill(0.0);
    let energy = r[0];
    if energy.abs() < 1e-10 || !energy.is_finite() {
        return 1.0;
    }
    let mut prev = [0.0_f32; 32];
    let mut err = energy;
    for i in 0..order {
        let mut sum = 0.0;
        for j in 0..i {
            sum += prev[j] * r[i - j];
        }
        let raw = -(r[i + 1] + sum) / err;
        if !raw.is_finite() {
            out.fill(0.0);
            return 1.0;
        }
        let k = raw.clamp(-0.95, 0.95);
        out[i] = k;
        for j in 0..i {
            out[j] = prev[j] + k * prev[i - 1 - j];
        }
        err *= 1.0 - k * k;
        if err.abs() < 1e-10 || !err.is_finite() {
            break;
        }
        prev[..=i].copy_from_slice(&out[..=i]);
    }
    if energy > 1e-10 && err.is_finite() && err >= 0.0 {
        (err / energy).sqrt().clamp(0.0, 1.0)
    } else {
        1.0
    }
}
/// LPC analysis, all-pole synthesis and dry/wet loudness matching.
pub fn vocoder(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let (
        PreparedNode::Vocoder {
            settings,
            rate,
            line,
        },
        NodeState::Vocoder {
            pos,
            gain,
            dry_env,
            wet_env,
            corr,
        },
    ) = (prepared, state)
    else {
        return;
    };
    if *line < 64 || *pos >= *line || io.history.len() != line.saturating_mul(2) {
        io.out.fill(0.0);
        return;
    }
    let order = ((4.0 + settings.order.as_f32() * 28.0) as usize).min(32);
    let coeff = (-1.0 / (0.010 * rate.as_f32()).max(1.0)).exp();
    stereo_insert_frames(io, settings.mix.as_f32(), |dry, reset, samples, memory| {
        if reset {
            samples.fill(0.0);
            memory.fill(0.0);
            *pos = 0;
            *gain = 1.0;
            *dry_env = 0.0;
            *wet_env = 0.0;
            corr.fill(0.0);
        }
        let x = crate::spectral::spectral_input((dry[0] + dry[1]) * 0.5);
        let Some((taps, filter)) = memory.split_at_mut_checked(32) else {
            return dry;
        };
        let idx = *pos;
        samples[idx] = x;
        // Accumulate autocorrelation lags incrementally in exact sample order so per-callback
        // cost stays bounded O(order) even for 50 ms windows at 192 kHz (9,600 frames).
        let max_lag = order.min(idx);
        for lag in 0..=max_lag {
            corr[lag] += samples[idx - lag] * x;
        }
        *pos = idx + 1;
        if *pos == samples.len() {
            *pos = 0;
            *gain = vocoder_levinson(corr, order, taps);
            corr.fill(0.0);
        }
        let mut y = *gain * x;
        for i in 0..order {
            y -= taps[i] * filter[i];
        }
        if is_nonfinite(y) {
            filter.fill(0.0);
            taps.fill(0.0);
            *gain = 1.0;
            y = x;
        } else {
            for i in (1..order).rev() {
                filter[i] = filter[i - 1];
            }
            filter[0] = y;
        }
        *dry_env = finite_or_zero(*dry_env + (1.0 - coeff) * (x.abs() - *dry_env));
        *wet_env = finite_or_zero(*wet_env + (1.0 - coeff) * (y.abs() - *wet_env));
        let level = if *wet_env > 1e-4 {
            (*dry_env / *wet_env).min(1.0)
        } else {
            1.0
        };
        [y * level; 2]
    });
}
/// FDN delay lengths and cursor wrap match the original eight delay lines.
pub(crate) const SHIMMER_BASE: [usize; 8] = [2039, 2311, 2543, 2719, 2917, 3109, 3301, 3511];
pub(crate) fn shimmer_bank_len(side: usize) -> usize {
    let mut size = 0;
    for ch in 0..8 {
        if ch % 2 == side {
            size += SHIMMER_BASE[ch] * 48 + 16;
        }
    }
    size
}
/// Sample-rate-scaled granular pitch-shifter grain length (~23.2 ms, even).
pub(crate) fn shimmer_grain_len(rate: SampleRate) -> usize {
    let sr = rate
        .as_f32()
        .max(1.0)
        .min(SampleRate::MAX_SUPPORTED.as_f32());
    let raw = ((1024.0 * sr / 44_100.0).round() as usize).max(64);
    raw + (raw & 1)
}
/// Sample-rate-scaled granular pitch-shifter ring length (`4 * grain_len`, ~92.9 ms).
pub(crate) fn shimmer_ring_len(rate: SampleRate) -> usize {
    shimmer_grain_len(rate) * 4
}
/// Eight modulated feedback lines, a mono pre-delay and a click-free two-head granular pitch shifter.
pub fn shimmer_reverb(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let (
        PreparedNode::ShimmerReverb {
            settings,
            rate,
            line,
        },
        NodeState::ShimmerReverb {
            cursors,
            phases,
            low,
            high,
            pre,
            shift,
            read,
            feedback,
        },
    ) = (prepared, state)
    else {
        return;
    };
    let pre_len = ((0.5 * rate.as_f32()) as usize).max(1);
    let grain_len = shimmer_grain_len(*rate);
    let ring_len = shimmer_ring_len(*rate);
    let a = shimmer_bank_len(0);
    let b = shimmer_bank_len(1);
    if *pre >= pre_len
        || *shift >= ring_len
        || *line < a.saturating_add(pre_len).max(b + ring_len)
        || io.history.len() != line.saturating_mul(2)
    {
        io.out.fill(0.0);
        return;
    }
    let pre_samples = ((settings.pre_delay.as_f32() * rate.as_f32()) as usize).min(pre_len - 1);
    let scale = rate.as_f32() / 44100.0;
    let room = 0.5 + settings.room_size.as_f32() * 1.5;
    let gain = 0.3 + settings.decay.as_f32() * 0.63;
    let damping_44k = settings.damping.as_f32() * 0.9;
    let damping = if damping_44k > 0.0 {
        (damping_44k.ln() * (44_100.0 / rate.as_f32().max(1.0))).exp()
    } else {
        0.0
    };
    let dc_pole = (-std::f32::consts::TAU * 20.0 / rate.as_f32()).exp();
    let ratio = dsp_math::semitones_to_ratio(settings.pitch).clamp(0.25, 4.0);
    let grain_f = grain_len as f32;
    let ring_f = ring_len as f32;
    let phase_step = (1.0 - ratio) / grain_f;
    let reciprocal = 1.0 / rate.as_f32();
    let lfo = [0.27, 0.31, 0.29, 0.33, 0.26, 0.34, 0.28, 0.32];
    let mut offsets = [0; 8];
    let mut next = [0; 2];
    let mut delays = [0; 8];
    for ch in 0..8 {
        let side = ch % 2;
        if cursors[ch] >= SHIMMER_BASE[ch] * 48 + 16 {
            io.out.fill(0.0);
            return;
        }
        offsets[ch] = next[side];
        next[side] += SHIMMER_BASE[ch] * 48 + 16;
        delays[ch] = ((SHIMMER_BASE[ch] as f32 * scale * room) as usize).max(1);
    }
    stereo_insert_frames(io, settings.mix.as_f32(), |dry, reset, left, right| {
        if reset {
            left.fill(0.0);
            right.fill(0.0);
            *cursors = [0; 8];
            *phases = [crate::dsp::Phase::ZERO; 8];
            *low = [0.0; 8];
            *high = [0.0; 8];
            *pre = 0;
            *shift = 0;
            *read = 0.0;
            *feedback = 0.0;
        }
        let mono = (dry[0] + dry[1]) * 0.5;
        let delayed = if pre_samples > 0 {
            let sample = left[a + (*pre + pre_len - pre_samples) % pre_len];
            left[a + *pre] = mono;
            *pre = (*pre + 1) % pre_len;
            sample
        } else {
            mono
        };
        // Share the feedback budget between the orthogonal diffusion matrix and
        // the mono pitch-shifter return, including when decay is at its maximum.
        let input = delayed + (1.0 - gain) * 0.5 * *feedback;
        let mut taps = [0.0; 8];
        for ch in 0..8 {
            let len = SHIMMER_BASE[ch] * 48 + 16;
            let offset = offsets[ch];
            let buffer = if ch % 2 == 0 {
                &left[offset..offset + len]
            } else {
                &right[offset..offset + len]
            };
            let d = (delays[ch] as f32
                + (phases[ch].as_f32() * std::f32::consts::TAU).sin() * (0.3 * 3.0))
                .max(1.0)
                .min((len - 2) as f32);
            taps[ch] = read_delayed(buffer, cursors[ch], d);
        }
        for ch in 0..8 {
            let mut sum = 0.0;
            for j in 0..8 {
                let sign = if usize::count_ones(ch & j) & 1 == 0 {
                    0.353_553_39
                } else {
                    -0.353_553_39
                };
                sum += sign * taps[j];
            }
            let lp = feedback_low_pass(&mut low[ch], sum * gain, damping);
            let hp = lp - feedback_low_pass(&mut high[ch], lp, dc_pole);
            let at = offsets[ch] + cursors[ch];
            let next_sample = finite_or_zero(hp + input);
            if ch % 2 == 0 {
                left[at] = next_sample;
            } else {
                right[at] = next_sample;
            }
            cursors[ch] = (cursors[ch] + 1) % (SHIMMER_BASE[ch] * 48 + 16);
            phases[ch] = crate::dsp::Phase::advance(phases[ch], lfo[ch] * reciprocal);
        }
        let mut wet = [0.0; 2];
        for ch in 0..8 {
            wet[ch % 2] += taps[ch];
        }
        wet[0] *= 0.25;
        wet[1] *= 0.25;
        let mid = (wet[0] + wet[1]) * 0.5;
        wet = [mid + (wet[0] - mid), mid + (wet[1] - mid)];
        let mono = finite_or_zero((wet[0] + wet[1]) * 0.5);
        let ring = &mut right[b..b + ring_len];
        ring[*shift] = mono;
        *shift = (*shift + 1) % ring_len;
        // Dual-head delay-line pitch shifter: both read heads stay strictly behind `*shift`
        // (`1..=grain_len + 1`) and wrap only where their Hann windows reach exact zero.
        let p1 = *read;
        let p2 = (*read + 0.5).rem_euclid(1.0);
        let w1 = 0.5 * (1.0 - (p1 * std::f32::consts::TAU).cos());
        let w2 = 0.5 * (1.0 - (p2 * std::f32::consts::TAU).cos());
        let pos1 = (*shift as f32 - (1.0 + p1 * grain_f)).rem_euclid(ring_f);
        let pos2 = (*shift as f32 - (1.0 + p2 * grain_f)).rem_euclid(ring_f);
        let shifted = interpolate_ring(ring, pos1) * w1 + interpolate_ring(ring, pos2) * w2;
        *read = (*read + phase_step).rem_euclid(1.0);
        let shimmer = settings.shimmer.as_f32();
        *feedback = rational_tanh(mono * (1.0 - shimmer) + shifted * shimmer);
        wet
    });
}

/// Apply the selected V1 waveshaping curve to each sample.
pub fn waveshaper(prepared: &PreparedNode, _: &mut NodeState, io: &mut NodeIo<'_>) {
    use crate::inserts::WaveshaperCurve;
    let PreparedNode::Waveshaper { settings } = prepared else {
        return;
    };
    let drive = settings.drive.as_f32();
    let gain = 1.0 + drive * drive * 19.0;
    let symmetry = settings.symmetry.as_f32();
    let levels = (2.0 + (1.0 - drive) * 254.0).round();
    let mix = settings.mix.as_f32();
    let source = io.inputs[0];
    for i in 0..io.out.len() {
        let dry = stage_input(source, io.out, i);
        let biased = dry + settings.bias.as_f32();
        let driven = biased * gain;
        let wet = match settings.curve {
            WaveshaperCurve::SoftClip => rational_tanh(driven),
            WaveshaperCurve::Asymmetric => {
                let scale = if driven >= 0.0 {
                    1.0 + (1.0 + symmetry) * 0.5
                } else {
                    1.0 + (1.0 - symmetry) * 0.5
                };
                (driven * scale).tanh()
            }
            WaveshaperCurve::Fold => FoldbackLaw::shape(driven, drive, levels),
            WaveshaperCurve::Chebyshev => {
                let x = if driven.is_finite() {
                    driven.clamp(-1.0, 1.0)
                } else {
                    0.0
                };
                // DC-centered even Chebyshev term `(T_2(x) - T_2(0)) * 0.5 = x^2` so silence outputs 0.0.
                let even = x * x;
                let odd = 4.0 * x * x * x - 3.0 * x;
                let blend = (symmetry + 1.0) * 0.5;
                (even * (1.0 - blend) + odd * blend).clamp(-1.0, 1.0)
            }
            WaveshaperCurve::SineFold => (driven * std::f32::consts::PI).sin(),
            WaveshaperCurve::Quantize => BitcrushLaw::shape(biased, drive, levels),
        };
        io.out[i] = dry * (1.0 - mix) + wet * mix;
    }
}

/// Six first-order all-pass stages with a quarter-cycle stereo LFO offset.
pub fn phaser(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let (
        PreparedNode::Phaser { settings, rate },
        NodeState::Phaser {
            phase,
            stages,
            feedback,
        },
    ) = (prepared, state)
    else {
        return;
    };
    let increment = settings.rate.as_f32() / rate.as_f32();
    stereo_insert_frames(io, settings.mix.as_f32(), |dry, reset, _, _| {
        if reset {
            *phase = crate::dsp::Phase::ZERO;
            *feedback = [0.0; 2];
            *stages = [[crate::dsp::AllpassState::ZERO; 2]; 6];
        }
        let p = phase.as_f32();
        *phase = crate::dsp::Phase::advance(*phase, increment);
        let mut wet = dry;
        let offsets = [p, (p + 0.25).rem_euclid(1.0)];
        for ch in 0..2 {
            let offset = offsets[ch];
            let lfo = (offset * std::f32::consts::TAU).sin();
            let freq = settings.center_freq.as_f32() * (1.0 + lfo * settings.depth.as_f32() * 0.8);
            let t = (std::f32::consts::PI * freq.max(100.0).min(rate.as_f32() * 0.45)
                / rate.as_f32())
            .tan();
            let coeff = (t - 1.0) / (t + 1.0);
            wet[ch] += rational_tanh(feedback[ch] * settings.feedback.as_f32());
            for stage in &mut *stages {
                wet[ch] = crate::dsp::AllpassState::process(&mut stage[ch], wet[ch], coeff);
            }
            if is_nonfinite(wet[ch]) {
                for stage in &mut *stages {
                    stage[ch] = crate::dsp::AllpassState::ZERO;
                }
                wet[ch] = 0.0;
                feedback[ch] = 0.0;
            } else {
                feedback[ch] = wet[ch];
            }
        }
        wet
    });
}

/// Four optocoupler-modulated all-pass stages.
pub fn univibe(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let (
        PreparedNode::Univibe { settings, rate },
        NodeState::Univibe {
            phase,
            stages,
            feedback,
        },
    ) = (prepared, state)
    else {
        return;
    };
    let increment = settings.rate.as_f32() / rate.as_f32();
    stereo_insert_frames(io, settings.mix.as_f32(), |dry, reset, _, _| {
        if reset {
            *phase = crate::dsp::Phase::ZERO;
            *stages = [[0.0; 2]; 4];
            *feedback = [0.0; 2];
        }
        let raw = (phase.as_f32() * std::f32::consts::TAU).sin();
        let lfo = if raw > 0.0 {
            raw.sqrt()
        } else {
            -(-raw).sqrt()
        };
        *phase = crate::dsp::Phase::advance(*phase, increment);
        let mut wet = [
            dry[0] + feedback[0] * settings.feedback.as_f32(),
            dry[1] + feedback[1] * settings.feedback.as_f32(),
        ];
        let bases = [300.0, 600.0, 1200.0, 2400.0];
        for index in 0..4 {
            let stage = &mut stages[index];
            let base = bases[index];
            let freq = (base * (1.0 + lfo * settings.depth.as_f32() * 0.8))
                .max(20.0)
                .min(rate.as_f32() * 0.45);
            let t = (std::f32::consts::PI * freq / rate.as_f32()).tan();
            let coeff = (t - 1.0) / (t + 1.0);
            for ch in 0..2 {
                let input = wet[ch];
                let y = coeff * input + stage[ch];
                let next_state = input - coeff * y;
                if is_nonfinite(y) || is_nonfinite(next_state) {
                    wet[ch] = 0.0;
                    stage[ch] = 0.0;
                } else {
                    wet[ch] = y;
                    stage[ch] = next_state;
                }
            }
        }
        *feedback = [rational_tanh(wet[0]), rational_tanh(wet[1])];
        wet
    });
}

/// Triangle-modulated stereo delay with independent feedback.
pub fn flanger(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let (
        PreparedNode::Flanger {
            settings,
            rate,
            line,
        },
        NodeState::Flanger {
            phase,
            feedback,
            write,
        },
    ) = (prepared, state)
    else {
        return;
    };
    if *line == 0 || line.checked_mul(2) != Some(io.history.len()) {
        io.out.fill(0.0);
        return;
    }
    let increment = settings.rate.as_f32() / rate.as_f32();
    let base = settings.delay.as_f32();
    let span = base.min(20.0 - base);
    stereo_insert_frames(io, settings.mix.as_f32(), |dry, reset, left, right| {
        if reset {
            left.fill(0.0);
            right.fill(0.0);
            *write = crate::dsp::BufferIndex::ZERO;
            *phase = crate::dsp::Phase::ZERO;
            *feedback = [0.0; 2];
        }
        let p = phase.as_f32();
        let lfo = if p < 0.5 {
            p * 4.0 - 1.0
        } else {
            3.0 - p * 4.0
        };
        *phase = crate::dsp::Phase::advance(*phase, increment);
        let max_delay = (*line).saturating_sub(1).max(1) as f32;
        let delay = ((base + lfo * span * settings.depth.as_f32()) / 1000.0 * rate.as_f32())
            .max(1.0)
            .min(max_delay);
        let index = write.as_usize();
        let (Some(l), Some(r)) = (left.get_mut(index), right.get_mut(index)) else {
            return dry;
        };
        *l = finite_or_zero(dry[0] + rational_tanh(feedback[0] * settings.feedback.as_f32()));
        *r = finite_or_zero(dry[1] + rational_tanh(feedback[1] * settings.feedback.as_f32()));
        *feedback = [
            finite_or_zero(read_delayed(left, write.as_usize(), delay)),
            finite_or_zero(read_delayed(right, write.as_usize(), delay)),
        ];
        *write = crate::dsp::BufferIndex::advance(*write, *line);
        *feedback
    });
}

/// Each chorus voice reads the same dry history with its own modulation, tone and noise.
pub fn ensemble_chorus(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let (
        PreparedNode::EnsembleChorus {
            settings,
            rate,
            line,
        },
        NodeState::EnsembleChorus {
            phases,
            tone,
            noise,
            write,
        },
    ) = (prepared, state)
    else {
        return;
    };
    if *line == 0 || line.checked_mul(2) != Some(io.history.len()) {
        io.out.fill(0.0);
        return;
    }
    let increment = settings.rate.as_f32() / rate.as_f32();
    let depth = settings.depth.as_f32() / 1000.0 * rate.as_f32();
    let base = settings.base_delay.as_f32() / 1000.0 * rate.as_f32();
    let coeff = exp_coefficient(1000.0 + settings.tone.as_f32() * 7000.0, rate.as_f32());
    let noise_level = settings.noise.as_f32() * 0.005;
    let voices = settings.voices.as_u8();
    stereo_insert_frames(io, settings.mix.as_f32(), |dry, reset, left, right| {
        // Match the effect reset: modulation and the noise stream keep their phase.
        if reset {
            left.fill(0.0);
            right.fill(0.0);
            *tone = [[0.0; 2]; 3];
            *write = crate::dsp::BufferIndex::ZERO;
        }
        let index = write.as_usize();
        let (Some(l), Some(r)) = (left.get_mut(index), right.get_mut(index)) else {
            return dry;
        };
        *l = dry[0];
        *r = dry[1];
        let mut wet = [0.0; 2];
        for voice in 0..3 {
            if voice >= usize::from(voices) {
                break;
            }
            let phase = &mut phases[voice];
            let filter = &mut tone[voice];
            let lfo = (phase.as_f32() * std::f32::consts::TAU).sin();
            let l = read_delayed(left, write.as_usize(), (base + depth * lfo).max(1.0));
            let r = read_delayed(right, write.as_usize(), (base - depth * lfo).max(1.0));
            *filter = [
                finite_or_zero(filter[0] * coeff + l * (1.0 - coeff)),
                finite_or_zero(filter[1] * coeff + r * (1.0 - coeff)),
            ];
            for ch in 0..2 {
                let mut sample = filter[ch];
                if noise_level > 0.0 {
                    sample += crate::dsp::NoiseState::next_bipolar(noise) * noise_level;
                }
                wet[ch] += sample;
            }
            *phase = crate::dsp::Phase::advance(*phase, increment);
        }
        *write = crate::dsp::BufferIndex::advance(*write, *line);
        let l = wet[0] / f32::from(voices);
        let r = wet[1] / f32::from(voices);
        let mid = (l + r) * 0.5;
        let side = (l - r) * 0.5;
        let width = settings.stereo_width.as_f32();
        [mid + side * width, mid - side * width]
    });
}

/// Read both dry channels before writing either output, including in-place operation.
pub fn mid_side(prepared: &PreparedNode, _: &mut NodeState, io: &mut NodeIo<'_>) {
    let PreparedNode::MidSide {
        width,
        mid_gain,
        side_gain,
        cos,
        sin,
        mix,
    } = prepared
    else {
        return;
    };
    let mix = mix.as_f32();
    let source = io.inputs[0];
    for frame in 0..io.out.len() / 2 {
        let index = frame * 2;
        let left = stage_input(source, io.out, index);
        let right = stage_input(source, io.out, index + 1);
        let mid = ((left + right) * 0.5) * mid_gain.as_f32();
        let side = ((left - right) * 0.5) * side_gain.as_f32();
        let wet_l = mid + side * width;
        let wet_r = mid - side * width;
        let rotated_l = wet_l * cos - wet_r * sin;
        let rotated_r = wet_l * sin + wet_r * cos;
        io.out[index] = left * (1.0 - mix) + rotated_l * mix;
        io.out[index + 1] = right * (1.0 - mix) + rotated_r * mix;
    }
}

/// Apply V1 spectral tilt independently to both stereo channels.
pub fn tilt_eq(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let (
        PreparedNode::TiltEq {
            low_gain,
            high_gain,
            coefficient,
            mix,
        },
        NodeState::TiltEq(filters),
    ) = (prepared, state)
    else {
        return;
    };
    let source = io.inputs[0];
    let mix = mix.as_f32();
    let mut due = 0;
    for frame in 0..io.out.len() / 2 {
        while let Some(event) = io.controls.get(due) {
            if event.frame() != frame {
                break;
            }
            due += 1;
            if event
                .scalar()
                .is_some_and(|c| c.control == ControlIndex::RESET)
            {
                *filters = [0.0; 2];
            }
        }
        for channel in 0..2 {
            let Some(low) = filters.get_mut(channel) else {
                continue;
            };
            let index = frame * 2 + channel;
            let dry = stage_input(source, io.out, index);
            *low = finite_or_zero(*low + coefficient * (dry - *low));
            let wet = *low * low_gain + (dry - *low) * high_gain;
            io.out[index] = finite_or_zero(dry * (1.0 - mix) + wet * mix);
        }
    }
}

trait DistortionLaw {
    fn shape(driven: f32, drive: f32, levels: f32) -> f32;
}
struct HardClipLaw;
impl DistortionLaw for HardClipLaw {
    fn shape(driven: f32, _: f32, _: f32) -> f32 {
        let finite = if driven.is_finite() { driven } else { 0.0 };
        finite.clamp(-1.0, 1.0)
    }
}
struct TubeLaw;
impl DistortionLaw for TubeLaw {
    fn shape(driven: f32, _: f32, _: f32) -> f32 {
        if is_nonfinite(driven) {
            return if driven.is_nan() {
                0.0
            } else {
                1.0_f32.copysign(driven)
            };
        }
        if driven >= 0.0 {
            1.0 - (-driven).exp()
        } else {
            -1.0 + driven.exp()
        }
    }
}
struct FoldbackLaw;
impl DistortionLaw for FoldbackLaw {
    fn shape(driven: f32, _: f32, _: f32) -> f32 {
        let value = finite_or_zero(driven);
        if value.abs() <= 1.0 {
            return value;
        }
        // Analytical period-4 triangle fold in O(1) for arbitrary drive.
        // Reduce modulo 4 before adding +1 so large finite f32 values (e.g. 2^24)
        // preserve the +1 phase offset without rounding loss.
        let t = (value.rem_euclid(4.0) + 1.0).rem_euclid(4.0);
        let folded = if t <= 2.0 { t - 1.0 } else { 3.0 - t };
        folded.clamp(-1.0, 1.0)
    }
}
struct BitcrushLaw;
impl DistortionLaw for BitcrushLaw {
    fn shape(driven: f32, _: f32, levels: f32) -> f32 {
        let finite = finite_or_zero(driven);
        finite_or_zero((finite * levels).round() / levels).clamp(-1.0, 1.0)
    }
}
struct VariableClipLaw;
impl DistortionLaw for VariableClipLaw {
    fn shape(driven: f32, drive: f32, _: f32) -> f32 {
        if driven.is_nan() {
            return 0.0;
        }
        let k = 1.0 + drive * 19.0;
        finite_or_zero((k * driven).atan() / k.atan().max(0.001))
    }
}

/// Fixed V1 HardClipDistortion; no runtime algorithm selector.
pub fn hard_clip_distortion(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    if !matches!(prepared, PreparedNode::HardClipDistortion { .. }) {
        return;
    }
    distortion_law::<HardClipLaw>(prepared, state, io);
}

/// Fixed V1 TubeDistortion; no runtime algorithm selector.
pub fn tube_distortion(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    if !matches!(prepared, PreparedNode::TubeDistortion { .. }) {
        return;
    }
    distortion_law::<TubeLaw>(prepared, state, io);
}

/// Fixed V1 FoldbackDistortion; no runtime algorithm selector.
pub fn foldback_distortion(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    if !matches!(prepared, PreparedNode::FoldbackDistortion { .. }) {
        return;
    }
    distortion_law::<FoldbackLaw>(prepared, state, io);
}

/// Fixed V1 BitcrushDistortion; no runtime algorithm selector.
pub fn bitcrush_distortion(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    if !matches!(prepared, PreparedNode::BitcrushDistortion { .. }) {
        return;
    }
    distortion_law::<BitcrushLaw>(prepared, state, io);
}

/// Fixed V1 VariableDistortion; no runtime algorithm selector.
pub fn variable_clip_distortion(
    prepared: &PreparedNode,
    state: &mut NodeState,
    io: &mut NodeIo<'_>,
) {
    if !matches!(prepared, PreparedNode::VariableDistortion { .. }) {
        return;
    }
    distortion_law::<VariableClipLaw>(prepared, state, io);
}

fn distortion_law<L: DistortionLaw>(
    prepared: &PreparedNode,
    state: &mut NodeState,
    io: &mut NodeIo<'_>,
) {
    let (authored_drive, authored_tone, authored_mix, rate, levels) = match prepared {
        PreparedNode::HardClipDistortion {
            drive,
            tone,
            mix,
            rate,
        }
        | PreparedNode::TubeDistortion {
            drive,
            tone,
            mix,
            rate,
        }
        | PreparedNode::FoldbackDistortion {
            drive,
            tone,
            mix,
            rate,
        }
        | PreparedNode::VariableDistortion {
            drive,
            tone,
            mix,
            rate,
        } => (drive, tone, mix, rate, 0.0),
        PreparedNode::BitcrushDistortion {
            drive,
            tone,
            mix,
            rate,
            levels,
            ..
        } => (drive, tone, mix, rate, *levels),
        _ => return,
    };
    let NodeState::Distortion {
        filters,
        tone,
        coef,
    } = state
    else {
        return;
    };
    let (drives, tones, mixes) = (
        io.timeline.rate.ramp(io.ramps, 0),
        io.timeline.rate.ramp(io.ramps, 1),
        io.timeline.rate.ramp(io.ramps, 2),
    );
    let channels = io.channels.channels().max(1);
    let frames = io.out.len() / channels;
    let source = io.inputs[0];
    let mut states = *filters;
    let (mut last_tone, mut coefficient) = (*tone, *coef);
    let mut due = 0_usize;
    for frame in 0..frames {
        while let Some(control) = io.controls.get(due) {
            if control.frame() != frame {
                break;
            }
            due += 1;
            let Some(control) = control.scalar() else {
                continue;
            };
            if matches!(control.control, ControlIndex::RESET) {
                states = [0.0; 2];
            }
        }
        let drive = control_at(drives, frame, authored_drive.as_f32());
        let wanted_tone = control_at(tones, frame, authored_tone.as_f32());
        let mix = control_at(mixes, frame, authored_mix.as_f32());
        if wanted_tone != last_tone {
            last_tone = wanted_tone;
            coefficient = distortion_tone_coefficient(wanted_tone, *rate);
        }
        let gain = 1.0 + drive * drive * DRIVE_SCALE;
        for channel in 0..channels {
            let index = frame * channels + channel;
            let dry = stage_input(source, io.out, index);
            let shaped = L::shape(dry * gain, drive, levels);
            let filtered = match states.get_mut(channel.min(1)) {
                Some(filter) => {
                    *filter = finite_or_zero(shaped * (1.0 - coefficient) + *filter * coefficient);
                    *filter
                }
                None => shaped,
            };
            if let Some(sample) = io.out.get_mut(index) {
                *sample = finite_or_zero(dry * (1.0 - mix) + filtered * mix);
            }
        }
    }
    *filters = states;
    *tone = last_tone;
    *coef = coefficient;
}

/// V1's two-tap read of a delay line, term for term (`BufferIndex::read_interpolated`): the
/// read position `write − delay` wrapped into the line in `f32`, its floor and the frame
/// after as the two taps, and their weighted sum by the fraction.
fn read_delayed(line: &[f32], write: usize, delay: f32) -> f32 {
    if line.is_empty() {
        return 0.0;
    }
    let len = line.len();
    let read_pos = (write as f32 - delay).rem_euclid(len as f32);
    let idx0 = (read_pos as usize) % len;
    let idx1 = (idx0 + 1) % len;
    let frac = read_pos - read_pos.floor();
    line.get(idx0).copied().unwrap_or(0.0) * (1.0 - frac)
        + line.get(idx1).copied().unwrap_or(0.0) * frac
}

/// V1's one-pole as `FilterState::one_pole` writes it: `input + (state − input) × coef`.
/// Not the distortion's form, which V1 spells differently; the two round apart.
fn feedback_low_pass(state: &mut f32, input: f32, coef: f32) -> f32 {
    *state = finite_or_zero(input + (*state - input) * coef);
    *state
}

/// Stereo delay with independently timed or tempo-following taps (`SOUND-INV-033`).
///
/// Each line produces an unfiltered wet tap. Filtered returns are summed, kept
/// separate or crossed according to the routing mode. A positioned reset clears
/// both lines and filters before processing that frame.
pub fn delay(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let PreparedNode::Delay {
        mode,
        sync_division,
        time_left: authored_left,
        time_right: authored_right,
        feedback: authored_feedback,
        mix: authored_mix,
        tone: authored_tone,
        rate,
        line,
    } = prepared
    else {
        return;
    };
    let NodeState::Delay {
        write,
        filters,
        tone,
        coef,
    } = state
    else {
        return;
    };
    let len = *line;
    let channels = io.channels.channels().max(1);
    let frames = io.out.len() / channels;
    let source = io.inputs[0];
    let Some((left_line, rest)) = io.history.split_at_mut_checked(len) else {
        return;
    };
    let Some(right_line) = rest.get_mut(..len) else {
        return;
    };
    if len == 0 {
        return;
    }
    let (lefts, rights, feedbacks, mixes, tones) = (
        io.timeline.rate.ramp(io.ramps, 0),
        io.timeline.rate.ramp(io.ramps, 1),
        io.timeline.rate.ramp(io.ramps, 2),
        io.timeline.rate.ramp(io.ramps, 3),
        io.timeline.rate.ramp(io.ramps, 4),
    );
    let last = (len - 1) as f32;
    let mut position = *write;
    let mut states = *filters;
    let (mut last_tone, mut coefficient) = (*tone, *coef);
    let mut due = 0_usize;
    for frame in 0..frames {
        while let Some(control) = io.controls.get(due) {
            if control.frame() != frame {
                break;
            }
            due += 1;
            let Some(control) = control.scalar() else {
                continue;
            };
            if matches!(control.control, ControlIndex::RESET) {
                left_line.fill(0.0);
                right_line.fill(0.0);
                states = [0.0; 2];
                position = 0;
            }
        }
        let (time_left, time_right) = if let Some(division) = sync_division
            && let Some(period) = io.timeline.beat_period(frame, *rate)
        {
            let seconds = (period * division.as_f64()).clamp(0.001, 2.0) as f32;
            (seconds, seconds)
        } else {
            (
                control_at(lefts, frame, authored_left.as_f32()),
                control_at(rights, frame, authored_right.as_f32()),
            )
        };
        let feedback = control_at(feedbacks, frame, authored_feedback.as_f32());
        let mix = control_at(mixes, frame, authored_mix.as_f32());
        let wanted_tone = control_at(tones, frame, authored_tone.as_f32());
        if wanted_tone != last_tone {
            last_tone = wanted_tone;
            coefficient = delay_high_cut_coefficient(wanted_tone, *rate);
        }
        let delay_left = (time_left * *rate).min(last);
        let delay_right = (time_right * *rate).min(last);
        let index = frame * channels;
        let dry_left = stage_input(source, io.out, index);
        let dry_right = if channels > 1 {
            stage_input(source, io.out, index + 1)
        } else {
            dry_left
        };
        let delayed_left = read_delayed(left_line, position, delay_left);
        let delayed_right = read_delayed(right_line, position, delay_right);
        let (fed_left, fed_right) = (
            feedback_low_pass(&mut states[0], delayed_left, coefficient),
            feedback_low_pass(&mut states[1], delayed_right, coefficient),
        );
        let (left, right) = match mode {
            crate::inserts::DelayMode::Mono => {
                let dry = (dry_left + dry_right) * 0.5;
                let fed = (fed_left + fed_right) * 0.5;
                let written = (dry + fed * feedback).tanh();
                (written, written)
            }
            crate::inserts::DelayMode::Stereo => (
                (dry_left + fed_left * feedback).tanh(),
                (dry_right + fed_right * feedback).tanh(),
            ),
            crate::inserts::DelayMode::PingPong => (
                (dry_left + fed_right * feedback).tanh(),
                (dry_right + fed_left * feedback).tanh(),
            ),
        };
        if let Some(cell) = left_line.get_mut(position) {
            *cell = finite_or_zero(left);
        }
        if let Some(cell) = right_line.get_mut(position) {
            *cell = finite_or_zero(right);
        }
        position = (position + 1) % len;
        let dry_amount = 1.0 - mix;
        if let Some(sample) = io.out.get_mut(index) {
            *sample = finite_or_zero(dry_left * dry_amount + delayed_left * mix);
        }
        if channels > 1
            && let Some(sample) = io.out.get_mut(index + 1)
        {
            *sample = finite_or_zero(dry_right * dry_amount + delayed_right * mix);
        }
    }
    *write = position;
    *filters = states;
    *tone = last_tone;
    *coef = coefficient;
}

/// Pan one stereo unison member after applying the fade belonging to its physical lane.
fn sum_unison(pan: [f32; 2], state: &mut NodeState, io: &mut NodeIo<'_>, accumulate: bool) {
    let (
        InputBuffer::Patched(source),
        NodeState::Sum {
            fade_remaining,
            fade_total,
        },
    ) = (io.inputs[0], state)
    else {
        return;
    };
    let mut fade = Fade {
        remaining: *fade_remaining,
        total: *fade_total,
    };
    let mut due = 0;
    for (index, (out, input)) in io
        .out
        .as_chunks_mut::<2>()
        .0
        .iter_mut()
        .zip(source.as_chunks::<2>().0)
        .enumerate()
    {
        fade.take(io.controls, &mut due, index);
        let gain = fade.gain();
        for channel in 0..2 {
            let value = input[channel] * pan[channel] * gain;
            if accumulate {
                out[channel] += value;
            } else {
                out[channel] = value;
            }
        }
    }
    (*fade_remaining, *fade_total) = (fade.remaining, fade.total);
}

/// One voice instance's output added into the voice sum (`P06-S001`).
///
/// The compiler inserts one of these per instance after the first, whose output is copied
/// into the sum region instead; the region is this step's **in-place** second input, so the
/// sum accumulates where the downstream node reads it. An unpatched first input adds nothing,
/// which is what an instance that produced no buffer contributes.
pub fn accumulate(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let InputBuffer::Patched(source) = io.inputs[0] else {
        return;
    };
    if let PreparedNode::UnisonSum { pan } = prepared {
        sum_unison(*pan, state, io, true);
        return;
    }
    let NodeState::Sum {
        fade_remaining,
        fade_total,
    } = state
    else {
        return;
    };
    if *fade_total == 0 && io.controls.is_empty() {
        // No fade in force and none due: the sum as it always was, bit for bit.
        for (index, sample) in io.out.iter_mut().enumerate() {
            *sample += source.get(index).copied().unwrap_or(0.0);
        }
        return;
    }
    let mut fade = Fade {
        remaining: *fade_remaining,
        total: *fade_total,
    };
    let mut due = 0_usize;
    let channels = io.channels.channels();
    for frame in 0..io.out.len() / channels {
        fade.take(io.controls, &mut due, frame);
        let gain = fade.gain();
        for channel in 0..channels {
            let index = frame * channels + channel;
            if let Some(sample) = io.out.get_mut(index) {
                *sample += gain * source.get(index).copied().unwrap_or(0.0);
            }
        }
    }
    (*fade_remaining, *fade_total) = (fade.remaining, fade.total);
}

/// A voice sum step's fade (ADR-0058), while a quantum is being written.
///
/// `gain` is `remaining / total` and falls by one frame per frame; at zero it holds until
/// a reset, so a taken voice whose fade completed contributes nothing until the new note
/// starts on it. With no fade in force the gain is exactly one.
struct Fade {
    remaining: u32,
    total: u32,
}

impl Fade {
    /// Apply the controls due at `frame`: a fade-out starts one, a reset ends it.
    fn take(&mut self, controls: &[TimedControl], due: &mut usize, frame: usize) {
        while let Some(control) = controls.get(*due) {
            if control.frame() != frame {
                break;
            }
            *due += 1;
            let factor = u32::from(control.processing_rate.multiplier());
            let Some(control) = control.scalar() else {
                continue;
            };
            match control.control {
                ControlIndex::FADE_OUT => {
                    let frames = control.value.as_frames().saturating_mul(factor);
                    (self.remaining, self.total) = (frames, frames);
                }
                ControlIndex::RESET => (self.remaining, self.total) = (0, 0),
                _ => {}
            }
        }
    }

    /// This frame's gain, and one frame of the fade spent.
    fn gain(&mut self) -> f32 {
        if self.total == 0 {
            return 1.0;
        }
        let gain = self.remaining as f32 / self.total as f32;
        self.remaining = self.remaining.saturating_sub(1);
        gain
    }
}

/// V1's voice-output velocity stage (ADR-0059): every sample scaled by `(1 − s) + s × v`,
/// `v` the velocity its own destination last received — held, as the envelope holds its —
/// and `s` its sensitivity, read per frame from its slot's ramp. In place, like a gain.
pub fn velocity_scaler(_prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let NodeState::Scaled { velocity } = state else {
        return;
    };
    let sensitivity = io.timeline.rate.ramp(io.ramps, 0);
    let source = io.inputs[0];
    let mut held = *velocity;
    if io.controls.is_empty() && ramp_is_constant(sensitivity) {
        let s = sensitivity.first().copied().unwrap_or(1.0);
        let scale = (1.0 - s) + s * held.as_f32();
        for index in 0..io.out.len() {
            let input = stage_input(source, io.out, index);
            if let Some(sample) = io.out.get_mut(index) {
                *sample = input * scale;
            }
        }
        return;
    }
    let mut due = 0_usize;
    let channels = io.channels.channels();
    for frame in 0..io.out.len() / channels {
        while let Some(control) = io.controls.get(due) {
            if control.frame() != frame {
                break;
            }
            due += 1;
            let Some(control) = control.scalar() else {
                continue;
            };
            if matches!(control.control, VELOCITY_SCALER_VELOCITY) {
                held = Velocity::saturating(control.value.as_f32());
            }
        }
        let s = sensitivity
            .get(frame)
            .or(sensitivity.last())
            .copied()
            .unwrap_or(1.0);
        let scale = (1.0 - s) + s * held.as_f32();
        for channel in 0..channels {
            let index = frame * channels + channel;
            let input = stage_input(source, io.out, index);
            if let Some(sample) = io.out.get_mut(index) {
                *sample = input * scale;
            }
        }
    }
    *velocity = held;
}

/// Passes the voice while the note it plays belongs to the gate's own lane.
pub fn lane_gate(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let (PreparedNode::LaneGate { lane: own }, NodeState::LaneGate { lane: held }) =
        (prepared, state)
    else {
        return;
    };
    let own = own.as_f32().to_bits();
    let channels = io.channels.channels().max(1);
    let source = io.inputs[0];
    let mut due = 0_usize;
    for frame in 0..io.out.len() / channels {
        while let Some(control) = io.controls.get(due) {
            if control.frame() != frame {
                break;
            }
            due += 1;
            if let Some(control) = control.scalar()
                && control.control == LANE_GATE_LANE
            {
                *held = control.value.as_f32();
            }
        }
        for index in frame * channels..(frame + 1) * channels {
            let input = stage_input(source, io.out, index);
            if let Some(sample) = io.out.get_mut(index) {
                *sample = if held.to_bits() == own { input } else { 0.0 };
            }
        }
    }
}

/// A declared latency as a node, and the compiler's compensation step (`SOUND-INV-035`):
/// each output frame is the line's oldest frame and the input frame takes its place, so the
/// output lags the input by exactly the line's length, at the output's width. The line is
/// the history the renderer keeps for the step; a line of zero frames is the identity.
/// In-place safe: a frame is read from the line and from its own input before either is
/// written. A sample-positioned reset — a stolen voice's, where the node runs in the voice
/// scope — resets the index and valid-frame count in constant time. Old samples are
/// replaced during normal processing and cannot be read before the line fills again.
pub fn latency(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let PreparedNode::Latency { frames: len } = prepared else {
        return;
    };
    let NodeState::Latency { write, valid } = state else {
        return;
    };
    let len = *len;
    let source = io.inputs[0];
    if len == 0 {
        for index in 0..io.out.len() {
            let input = stage_input(source, io.out, index);
            if let Some(sample) = io.out.get_mut(index) {
                *sample = input;
            }
        }
        return;
    }
    let channels = io.channels.channels().max(1);
    let frames = io.out.len() / channels;
    let mut position = *write;
    let mut due = 0_usize;
    for frame in 0..frames {
        while let Some(control) = io.controls.get(due) {
            if control.frame() != frame {
                break;
            }
            due += 1;
            let Some(control) = control.scalar() else {
                continue;
            };
            if matches!(control.control, ControlIndex::RESET) {
                *valid = 0;
                position = 0;
            }
        }
        let kept = position * channels;
        for channel in 0..channels {
            let index = frame * channels + channel;
            let input = stage_input(source, io.out, index);
            let delayed = match io.history.get_mut(kept + channel) {
                Some(slot) => {
                    let oldest = if *valid == len { *slot } else { 0.0 };
                    *slot = input;
                    oldest
                }
                None => 0.0,
            };
            if let Some(sample) = io.out.get_mut(index) {
                *sample = delayed;
            }
        }
        *valid = valid.saturating_add(1).min(len);
        position = (position + 1) % len;
    }
    *write = position;
}

/// One buffer copied into another.
pub fn copy(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let source = io.inputs[0];
    let InputBuffer::Patched(source) = source else {
        // Neither other state can be produced for a copy: the compiler inserts it with a
        // source, and it is not in-place safe.
        io.out.fill(0.0);
        return;
    };
    if let PreparedNode::UnisonSum { pan } = prepared {
        sum_unison(*pan, state, io, false);
        return;
    }
    // ADR-0041: the one implicit conversion this phase inserts writes each
    // sample into **both channels of one wider region**, frame-major. At one channel it
    // is the plain copy it was, which is what a mono path renders through.
    //
    // The source is either mono, widened into every channel, or already the output's own
    // layout — a stereo instance output seeding its voice sum (`P08-S002`) — and copied
    // verbatim. Decided from the lengths the arena bound rather than assumed mono: before
    // this, a stereo voice-scope output was read as twice as many mono frames and its sum
    // came out interleaved wrongly, which a probe of a two-voice stereo script showed.
    let channels = io.channels.channels().max(1);
    let source_channels = if source.len() == io.out.len() {
        channels
    } else {
        1
    };
    let frames = source.len() / source_channels;
    let fading = matches!(state, NodeState::Sum { fade_total, .. } if *fade_total != 0)
        || !io.controls.is_empty();
    if !fading {
        if source.len() == io.out.len() {
            io.out.copy_from_slice(source);
            return;
        }
        for frame in 0..frames {
            for channel in 0..channels {
                let read = frame * source_channels + channel.min(source_channels - 1);
                let input = source.get(read).copied().unwrap_or(0.0);
                if let Some(sample) = io.out.get_mut(frame * channels + channel) {
                    *sample = input;
                }
            }
        }
        return;
    }
    // ADR-0058: the copy is instance 0's voice-sum step, so it carries that instance's
    // fade exactly as the accumulates carry the others'.
    let NodeState::Sum {
        fade_remaining,
        fade_total,
    } = state
    else {
        return;
    };
    let mut fade = Fade {
        remaining: *fade_remaining,
        total: *fade_total,
    };
    let mut due = 0_usize;
    for frame in 0..frames {
        fade.take(io.controls, &mut due, frame);
        let gain = fade.gain();
        for channel in 0..channels {
            let read = frame * source_channels + channel.min(source_channels - 1);
            let input = source.get(read).copied().unwrap_or(0.0);
            if let Some(sample) = io.out.get_mut(frame * channels + channel) {
                *sample = gain * input;
            }
        }
    }
    (*fade_remaining, *fade_total) = (fade.remaining, fade.total);
}

/// A one-zone sampler — ADR-0026, V1's playback law.
///
/// Per frame: every control due at the frame is applied first, as every kernel does; then
/// one frame is read from the zone's region at the fractional position, two-tap linear with
/// the second tap wrapped into the loop's start at the loop's end and clamped at the
/// region's end, a stereo sample summed to mono as `(left + right) × 0.5`; then the zone's
/// gain, the level ramp, the velocity under `(1 − s) + s × v` and the fade are applied, and
/// the position advances by the rate. The rate was set by the pitch destination as the
/// resolved frequency over the root's, times the fine-tune factor — V1's `set_voice_pitch`.
///
/// The on edge starts the read at the region's start, or at V1's `start_offset` into it
/// when the offset is above `0.001`; the off edge starts the fade in `Sustain` and `Loop`
/// mode and is ignored in `OneShot`. `Loop` repeats the loop region while the read
/// continues, fade included, as V1's player keeps looping through its release. A reset
/// (ADR-0058) silences it. A sample the slot does not resolve renders silence: the audio
/// thread has no honest substitute for the frames a plan was admitted with. Missing or
/// foreign map/PCM resources return before controls or player state advance.
/// Loop advance keeps the first subtraction's rounding; larger jumps use a remainder
/// rather than repeated subtraction, which need not progress at finite pitch extremes.
pub fn sampler(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    use crate::sample::prepared::SamplerContextKind;
    let (PreparedNode::Sampler {
        map,
        start_offset,
        play_mode,
        pitch_tracking,
        direction,
        glide: prepared_glide,
        ..
    }
    | PreparedNode::NoteSampler {
        map,
        start_offset,
        play_mode,
        pitch_tracking,
        direction,
        glide: prepared_glide,
        ..
    }) = prepared
    else {
        return;
    };
    let NodeState::Sampler {
        cursor,
        pitch,
        glide,
        position,
        descending,
        seam_l,
        seam_r,
        seam_remaining,
        rate,
        velocity,
        playback,
        fade_remaining,
        held,
    } = state
    else {
        return;
    };
    let Some(mut source) = sampler_source(*map, *cursor, io.sampler_maps, io.samples) else {
        zero_sampler_outputs(io, 0);
        return;
    };
    if *playback == Playback::Idle
        && io.controls.is_empty()
        && glide.is_settled(*prepared_glide)
        && !io.timeline.has_pitch_articulation()
    {
        zero_sampler_outputs(io, 0);
        return;
    }
    let level = io.timeline.rate.ramp(io.ramps, 0);
    let sensitivity = io.timeline.rate.ramp(io.ramps, 1);
    let sustain_frames = SUSTAIN_FADE_FRAMES * u32::from(io.timeline.rate.multiplier());
    let fade_total = sustain_frames as f32;
    let offset = start_offset.as_f32();
    let initial_pitch =
        glide.current_hz_articulated(*pitch, *prepared_glide, io.timeline.pitch_sample(0));
    let mut run = SamplerRun {
        cursor: *cursor,
        pitch: *pitch,
        glide: *glide,
        position: *position,
        descending: *descending,
        seam_l: *seam_l,
        seam_r: *seam_r,
        seam_remaining: *seam_remaining,
        rate: sampler_rate(
            initial_pitch,
            source.zone.root_frequency(),
            source.zone.fine_factor(),
            *pitch_tracking,
        ),
        velocity: *velocity,
        playback: *playback,
        fade_remaining: *fade_remaining,
        held: *held,
    };
    let mut due = 0_usize;
    'frames: for frame in 0..io.out.len() {
        while let Some(timed) = io.controls.get(due) {
            if timed.frame() != frame {
                break;
            }
            due += 1;
            let control = match timed.action {
                NodeControlAction::Scalar(value) => value,
                NodeControlAction::Sampler(context) => {
                    if context.map() != *map {
                        zero_sampler_outputs(io, frame);
                        break 'frames;
                    }
                    match context.kind() {
                        SamplerContextKind::Selected(cursor) => {
                            let Some(selected) =
                                sampler_source(*map, cursor, io.sampler_maps, io.samples)
                            else {
                                zero_sampler_outputs(io, frame);
                                break 'frames;
                            };
                            source = selected;
                            run.cursor = cursor;
                            run.rate = sampler_rate(
                                run.glide.current_hz_articulated(
                                    run.pitch,
                                    *prepared_glide,
                                    io.timeline.pitch_sample(frame),
                                ),
                                source.zone.root_frequency(),
                                source.zone.fine_factor(),
                                *pitch_tracking,
                            );
                        }
                        SamplerContextKind::Miss | SamplerContextKind::Cut => {
                            run = SamplerRun::stopped(run.cursor)
                        }
                    }
                    continue;
                }
            };
            match control.control {
                SAMPLER_TRIGGER => {
                    let raised = control.value.as_f32() > 0.0;
                    if raised && !run.held {
                        let start = source.zone.region().start().as_index();
                        let end = source.zone.region().end().as_index();
                        let span = (end - start) as f64;
                        run.descending = false;
                        run.seam_l = 0.0;
                        run.seam_r = 0.0;
                        run.seam_remaining = 0.0;
                        run.position = if offset > 0.001 {
                            start as f64 + span * f64::from(offset)
                        } else if *direction == crate::sample::PlayDirection::Reverse {
                            (end - 1) as f64
                        } else {
                            start as f64
                        };
                        run.playback = Playback::Playing;
                        run.fade_remaining = 0;
                        run.rate = sampler_rate(
                            run.glide.current_hz_articulated(
                                run.pitch,
                                *prepared_glide,
                                io.timeline.pitch_sample(frame),
                            ),
                            source.zone.root_frequency(),
                            source.zone.fine_factor(),
                            *pitch_tracking,
                        );
                    } else if !raised && run.held && run.playback == Playback::Playing {
                        match play_mode {
                            SamplerPlayMode::OneShot => {}
                            SamplerPlayMode::Sustain | SamplerPlayMode::Loop => {
                                run.playback = Playback::Fading;
                                run.fade_remaining = sustain_frames;
                            }
                        }
                    }
                    run.held = raised;
                }
                SAMPLER_PITCH => {
                    run.pitch = control.value.into_frequency();
                    run.glide.set_target(run.pitch, *prepared_glide);
                    run.rate = sampler_rate(
                        run.glide.current_hz_articulated(
                            run.pitch,
                            *prepared_glide,
                            io.timeline.pitch_sample(frame),
                        ),
                        source.zone.root_frequency(),
                        source.zone.fine_factor(),
                        *pitch_tracking,
                    );
                }
                SAMPLER_VELOCITY => run.velocity = Velocity::saturating(control.value.as_f32()),
                ControlIndex::RESET => run = SamplerRun::stopped(run.cursor),
                _ => {}
            }
        }
        if !prepared_glide.is_snap()
            || run.glide.is_moving()
            || io.timeline.has_pitch_articulation()
        {
            let glided_pitch = run.glide.next_sample_articulated(
                run.pitch,
                *prepared_glide,
                io.timeline.pitch_sample(frame),
            );
            if *pitch_tracking == crate::sample::PitchTracking::Follow {
                run.rate = sampler_rate(
                    glided_pitch,
                    source.zone.root_frequency(),
                    source.zone.fine_factor(),
                    *pitch_tracking,
                );
            }
        }
        let width = source.audio.channels.channels();
        let frames = &source.audio.frames;
        let region = source.zone.region();
        let start = region.start().as_index();
        let end = region.end().as_index();
        let loop_region = source.zone.loop_region();
        let (loop_start, loop_end) = match loop_region {
            Some(region) => (
                region.start().as_index().max(start).min(end),
                region.end().as_index().max(start).min(end),
            ),
            None => (start, end),
        };
        let looping = matches!(play_mode, SamplerPlayMode::Loop)
            && loop_region.is_some()
            && loop_end > loop_start;
        let reflecting = looping && *direction == crate::sample::PlayDirection::PingPong;
        let loop_len = loop_end.saturating_sub(loop_start);
        let crossfade = if looping && !reflecting {
            loop_region
                .map_or(0, |region| region.crossfade().as_index())
                .min(loop_len / 2)
        } else {
            0
        };
        let effective_len = loop_len.saturating_sub(crossfade);
        let authored_reverse = *direction == crate::sample::PlayDirection::Reverse;
        let advances_reverse = authored_reverse != (run.rate < 0.0);
        // Key the canonical crossfade ring strictly on the immutable authored `direction` rather
        // than the runtime sign of `run.rate`. Both `[loop_start + cf, loop_end)` (Forward) and
        // `[loop_start, loop_end - cf)` (Reverse) form a single C1-continuous circle under
        // forward, paused (`rate == 0`), and signed-pitch reversed traversal.
        let (wrap_start, wrap_end) = if crossfade > 0 {
            if authored_reverse {
                (loop_start, loop_end - crossfade)
            } else {
                (loop_start + crossfade, loop_end)
            }
        } else {
            (loop_start, loop_end)
        };
        // A normalized offset of one names the exclusive crop end. Never read
        // a sentinel beyond the crop: loops normalize it before their first read,
        // and finite playback ends there. This also bounds signed pitch writes.
        if run.playback != Playback::Idle
            && (run.position < start as f64
                || run.position >= end as f64
                || (reflecting && run.position > (loop_end - 1) as f64))
        {
            if looping {
                if reflecting {
                    run.reflect(loop_start, loop_end, run.position - loop_start as f64);
                } else {
                    run.wrap_loop_window(wrap_start, wrap_end);
                }
            } else {
                run.playback = Playback::Idle;
            }
        }
        let gain = source.zone.gain().as_f32();
        let (read_l_post, read_r_post, out_mono, out_l, out_r) = if run.playback == Playback::Idle {
            (0.0, 0.0, 0.0, 0.0, 0.0)
        } else {
            let whole = run.position.floor();
            let frac = (run.position - whole) as f32;
            let index = whole as usize;
            let in_forward_fade = crossfade > 0
                && effective_len > 0
                && !authored_reverse
                && run.position >= (loop_end - crossfade) as f64
                && run.position < loop_end as f64;
            let in_reverse_fade = crossfade > 0
                && effective_len > 0
                && authored_reverse
                && run.position >= loop_start as f64
                && run.position < (loop_start + crossfade) as f64;
            let mut next = index + 1;
            if crossfade > 0 && looping && !reflecting && index >= loop_start && index < loop_end {
                // Keep all in-loop primary interpolation (including unblended reverse intro at
                // `loop_end - 1 + frac`) strictly inside `[loop_start, loop_end)`.
                if next >= loop_end {
                    next = index;
                }
            } else if crossfade == 0 && looping && index < loop_end && next >= loop_end {
                next = if reflecting { index } else { loop_start };
            } else if next >= end {
                next = index;
            }
            let (mut read_l, mut read_r) = read_stereo_frame(frames, width, index, next, frac);
            if in_forward_fade {
                let fade_start = (loop_end - crossfade) as f64;
                let t = ((run.position - fade_start) / crossfade as f64).clamp(0.0, 1.0) as f32;
                let w_in = 0.5 - 0.5 * (std::f32::consts::PI * t).cos();
                let w_out = 1.0 - w_in;
                let partner = run.position - effective_len as f64;
                let p_whole = partner.floor();
                let p_frac = (partner - p_whole) as f32;
                let p_idx = p_whole as usize;
                let p_next = if p_idx + 1 >= loop_end {
                    p_idx
                } else {
                    p_idx + 1
                };
                let (pl, pr) = read_stereo_frame(frames, width, p_idx, p_next, p_frac);
                read_l = read_l * w_out + pl * w_in;
                read_r = read_r * w_out + pr * w_in;
            } else if in_reverse_fade {
                let fade_end = (loop_start + crossfade) as f64;
                let t = ((fade_end - run.position) / crossfade as f64).clamp(0.0, 1.0) as f32;
                let w_in = 0.5 - 0.5 * (std::f32::consts::PI * t).cos();
                let w_out = 1.0 - w_in;
                let partner = run.position + effective_len as f64;
                let p_whole = partner.floor();
                let p_frac = (partner - p_whole) as f32;
                let p_idx = p_whole as usize;
                let p_next = if p_idx + 1 >= loop_end {
                    p_idx
                } else {
                    p_idx + 1
                };
                let (pl, pr) = read_stereo_frame(frames, width, p_idx, p_next, p_frac);
                read_l = read_l * w_out + pl * w_in;
                read_r = read_r * w_out + pr * w_in;
            }
            if crossfade > 0 && run.seam_remaining > 0.0 {
                let t = (1.0 - run.seam_remaining / crossfade as f64).clamp(0.0, 1.0) as f32;
                let w_in = 0.5 - 0.5 * (std::f32::consts::PI * t).cos();
                let w_out = 1.0 - w_in;
                read_l = run.seam_l * w_out + read_l * w_in;
                read_r = run.seam_r * w_out + read_r * w_in;
            }
            let read_mono = if width > 1 {
                (read_l + read_r) * 0.5
            } else {
                read_l
            };
            let fade = if run.playback == Playback::Fading {
                run.fade_remaining as f32 / fade_total
            } else {
                1.0
            };
            let l = level.get(frame).or(level.last()).copied().unwrap_or(1.0);
            let s = sensitivity
                .get(frame)
                .or(sensitivity.last())
                .copied()
                .unwrap_or(1.0);
            let scale = (1.0 - s) + s * run.velocity.as_f32();
            (
                read_l,
                read_r,
                read_mono * gain * l * scale * fade,
                read_l * gain * l * scale * fade,
                read_r * gain * l * scale * fade,
            )
        };
        if let Some(sample_out) = io.out.get_mut(frame) {
            *sample_out = out_mono;
        }
        if let Some(left_out) = io.auxiliary[0]
            .as_deref_mut()
            .and_then(|buf| buf.get_mut(frame))
        {
            *left_out = out_l;
        }
        if let Some(right_out) = io.auxiliary[1]
            .as_deref_mut()
            .and_then(|buf| buf.get_mut(frame))
        {
            *right_out = out_r;
        }

        if run.playback != Playback::Idle {
            let step = if authored_reverse {
                -run.rate
            } else {
                run.rate
            };
            let step = step / f64::from(io.timeline.rate.multiplier());
            let prev_position = run.position;
            if reflecting {
                let first = loop_start as f64;
                let last = (loop_end - 1) as f64;
                let next = run.position + if run.descending { -step } else { step };
                if step != 0.0
                    && ((next >= last && next > run.position)
                        || (next <= first && next < run.position && run.position >= first))
                {
                    let distance = if run.descending {
                        first - run.position
                    } else {
                        run.position - first
                    };
                    run.reflect(loop_start, loop_end, distance + step);
                } else {
                    run.position = next;
                }
            } else {
                run.position += step;
            }
            if run.seam_remaining > 0.0 && step != 0.0 {
                run.seam_remaining = (run.seam_remaining - step.abs()).max(0.0);
            }
            if looping && !reflecting && step != 0.0 {
                let span = (wrap_end - wrap_start) as f64;
                if crossfade == 0 {
                    if !advances_reverse && run.position >= loop_end as f64 {
                        run.position -= span;
                        if run.position >= loop_end as f64 {
                            run.position =
                                loop_start as f64 + (run.position - loop_start as f64) % span;
                            // Adding the start can round a remainder up to the exclusive end.
                            if run.position >= loop_end as f64 {
                                run.position = loop_start as f64;
                            }
                        }
                    } else if advances_reverse && run.position < loop_start as f64 {
                        run.wrap_loop_window(loop_start, loop_end);
                    }
                } else {
                    let in_wrap_window =
                        prev_position >= wrap_start as f64 && prev_position < wrap_end as f64;
                    if !advances_reverse
                        && ((in_wrap_window && run.position >= wrap_end as f64)
                            || (!in_wrap_window && run.position >= loop_end as f64))
                    {
                        run.position -= span;
                        if run.position >= wrap_end as f64 {
                            run.position =
                                wrap_start as f64 + (run.position - wrap_start as f64) % span;
                            // Adding the start can round a remainder up to the exclusive end.
                            if run.position >= wrap_end as f64 {
                                run.position = wrap_start as f64;
                            }
                        }
                        if !in_wrap_window {
                            run.seam_l = read_l_post;
                            run.seam_r = read_r_post;
                            run.seam_remaining = crossfade as f64;
                        }
                    } else if advances_reverse
                        && ((in_wrap_window && run.position < wrap_start as f64)
                            || (!in_wrap_window && run.position < loop_start as f64))
                    {
                        run.wrap_loop_window(wrap_start, wrap_end);
                        if !in_wrap_window {
                            run.seam_l = read_l_post;
                            run.seam_r = read_r_post;
                            run.seam_remaining = crossfade as f64;
                        }
                    } else if (!authored_reverse
                        && advances_reverse
                        && prev_position >= loop_end as f64
                        && run.position < loop_end as f64
                        && run.position >= (loop_end - crossfade) as f64)
                        || (authored_reverse
                            && !advances_reverse
                            && prev_position < loop_start as f64
                            && run.position >= loop_start as f64
                            && run.position < (loop_start + crossfade) as f64)
                    {
                        run.seam_l = read_l_post;
                        run.seam_r = read_r_post;
                        run.seam_remaining = crossfade as f64;
                    }
                }
            } else if !looping && (run.position >= end as f64 || run.position < start as f64) {
                run.playback = Playback::Idle;
            }
            if run.playback == Playback::Fading {
                run.fade_remaining = run.fade_remaining.saturating_sub(1);
                if run.fade_remaining == 0 {
                    run.playback = Playback::Idle;
                }
            }
        }
    }

    (
        *cursor,
        *pitch,
        *glide,
        *position,
        *descending,
        *seam_l,
        *seam_r,
        *seam_remaining,
        *rate,
        *velocity,
        *playback,
        *fade_remaining,
        *held,
    ) = (
        run.cursor,
        run.pitch,
        run.glide,
        run.position,
        run.descending,
        run.seam_l,
        run.seam_r,
        run.seam_remaining,
        run.rate,
        run.velocity,
        run.playback,
        run.fade_remaining,
        run.held,
    );
}

/// A sampler's state for the duration of one quantum, written back at its end.
struct SamplerRun {
    cursor: crate::sample::prepared::SamplerCursor,
    pitch: Hertz,
    glide: crate::voice::PitchGlideState,
    position: f64,
    descending: bool,
    seam_l: f32,
    seam_r: f32,
    seam_remaining: f64,
    rate: f64,
    velocity: Velocity,
    playback: Playback,
    fade_remaining: u32,
    held: bool,
}

impl SamplerRun {
    fn reflect(&mut self, start: usize, end: usize, distance: f64) {
        let span = (end - 1 - start) as f64;
        if span == 0.0 {
            self.position = start as f64;
            self.descending = false;
            return;
        }
        let phase = distance.rem_euclid(2.0 * span);
        self.descending = phase >= span;
        self.position = start as f64
            + if self.descending {
                2.0 * span - phase
            } else {
                phase
            };
    }
    fn wrap_loop_window(&mut self, start: usize, end: usize) {
        let start = start as f64;
        let end = end as f64;
        let span = end - start;
        let position = start + (self.position - start).rem_euclid(span);
        // Adding the start may round a remainder up to the exclusive end.
        self.position = if position >= end { start } else { position };
    }
    fn stopped(cursor: crate::sample::prepared::SamplerCursor) -> Self {
        Self {
            cursor,
            pitch: Hertz::ZERO,
            glide: crate::voice::PitchGlideState::default(),
            position: 0.0,
            descending: false,
            seam_l: 0.0,
            seam_r: 0.0,
            seam_remaining: 0.0,
            rate: 0.0,
            velocity: Velocity::FULL,
            playback: Playback::Idle,
            fade_remaining: 0,
            held: false,
        }
    }
}
struct SamplerSource<'a> {
    zone: &'a crate::sample::prepared::PreparedSamplerZone,
    audio: &'a PreparedSample,
}
fn zero_sampler_outputs(io: &mut NodeIo<'_>, start: usize) {
    if let Some(rest) = io.out.get_mut(start..) {
        rest.fill(0.0);
    }
    for slot in 0..2 {
        if let Some(aux) = io.auxiliary[slot].as_deref_mut()
            && let Some(rest) = aux.get_mut(start..)
        {
            rest.fill(0.0);
        }
    }
}
fn read_stereo_frame(
    frames: &[f32],
    width: usize,
    index: usize,
    next: usize,
    frac: f32,
) -> (f32, f32) {
    if width <= 1 {
        let s0 = frames.get(index).copied().unwrap_or(0.0);
        let s1 = frames.get(next).copied().unwrap_or(0.0);
        let v = s0 + (s1 - s0) * frac;
        (v, v)
    } else {
        let l0 = frames.get(index * width).copied().unwrap_or(0.0);
        let l1 = frames.get(next * width).copied().unwrap_or(0.0);
        let r0 = frames.get(index * width + 1).copied().unwrap_or(0.0);
        let r1 = frames.get(next * width + 1).copied().unwrap_or(0.0);
        (l0 + (l1 - l0) * frac, r0 + (r1 - r0) * frac)
    }
}
fn sampler_source<'a>(
    map: crate::sample::prepared::SamplerMapSlot,
    cursor: crate::sample::prepared::SamplerCursor,
    resources: crate::sample::prepared::SamplerMapResources<'a>,
    samples: &'a [PreparedSample],
) -> Option<SamplerSource<'a>> {
    let zone = resources.resolve_zone(map, cursor)?;
    let audio = samples.get(zone.sample().index())?;
    Some(SamplerSource { zone, audio })
}

/// Resolve a zone's playback cache from the effective pitch without reversing old rounding.
fn sampler_rate(
    pitch: Hertz,
    root: Hertz,
    fine_factor: f64,
    tracking: crate::sample::PitchTracking,
) -> f64 {
    if tracking == crate::sample::PitchTracking::Fixed {
        return fine_factor;
    }
    let root = f64::from(root.as_f32());
    if root > 0.0 {
        f64::from(pitch.as_f32()) / root * fine_factor
    } else {
        0.0
    }
}

/// Emit the centrally resolved source value. No controller or note composition in kernels.
pub fn control_source(_: &PreparedNode, _: &mut NodeState, io: &mut NodeIo<'_>) {
    let values = io.timeline.rate.ramp(io.ramps, 0);
    for (frame, sample) in io.out.iter_mut().enumerate() {
        *sample = values.get(frame).copied().unwrap_or(0.0);
    }
}
/// The source's sole quantum-rate control.
pub const SOURCE_VALUE: ControlIndex = ControlIndex::new(0);
/// Stateless control-source kernel.
pub const CONTROL_SOURCE: Kernel = Kernel(control_source);

/// What a kernel borrows beside the arena: the plan's immutable tables, and the one mutable
/// thing that is neither arena nor state — the step's history (`SOUND-INV-033`).
#[derive(Debug, Default)]
pub struct NodeResources<'a> {
    pub host_input: &'a [f32],
    pub samples: &'a [PreparedSample],
    /// The owner-qualified map bank; missing resources preserve state and silence output.
    pub sampler_maps: crate::sample::prepared::SamplerMapResources<'a>,
    pub scripts: crate::script::ScriptResources<'a>,
    /// The step's slice of the renderer's history slab, empty for a kind that keeps none.
    pub history: &'a mut [f32],
}

/// Silence detector floor (`20 * log10(1e-6) = -120 dBFS`) for compressor envelope init/reset.
const COMPRESSOR_SILENCE_DB: f32 = -120.0;

/// V1's stereo compressor arithmetic, with detector audio supplied by the compiled graph.
pub fn compressor(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let PreparedNode::Compressor {
        settings,
        attack,
        release,
        high_pass,
    } = prepared
    else {
        return;
    };
    let NodeState::Compressor {
        envelope,
        filtered,
        previous,
    } = state
    else {
        return;
    };
    let main = io.inputs[0];
    let side = io.inputs[1];
    let external = matches!(
        settings.detector,
        crate::dynamics::CompressorDetector::External { .. }
    ) && !matches!(side, InputBuffer::Unpatched);
    let mut due = 0;
    for frame in 0..io.out.len() / 2 {
        while let Some(control) = io.controls.get(due) {
            if control.frame() != frame {
                break;
            }
            due += 1;
            let Some(control) = control.scalar() else {
                continue;
            };
            if control.control == ControlIndex::RESET {
                *envelope = COMPRESSOR_SILENCE_DB;
                *filtered = 0.0;
                *previous = 0.0;
            }
        }
        let index = frame * 2;
        let left = stage_input(main, io.out, index);
        let right = stage_input(main, io.out, index + 1);
        let mut peak = if external {
            stage_input(side, io.out, index)
                .abs()
                .max(stage_input(side, io.out, index + 1).abs())
        } else {
            left.abs().max(right.abs())
        };
        if external && *high_pass > 0.0 {
            let next = finite_or_zero(*high_pass * (*filtered + peak - *previous));
            *previous = peak;
            *filtered = next;
            peak = next.abs();
        }
        let peak_db = finite_or_zero(20.0 * peak.max(1e-6).log10());
        let coefficient = if peak_db > *envelope {
            *attack
        } else {
            *release
        };
        *envelope = finite_or_zero(coefficient * *envelope + (1.0 - coefficient) * peak_db);
        let gain_db = if *envelope > settings.threshold.as_f32() {
            let overshoot = *envelope - settings.threshold.as_f32();
            overshoot / settings.ratio.as_f32() - overshoot + settings.makeup.as_f32()
        } else {
            settings.makeup.as_f32()
        };
        // Unit conversion only; parameter-layer composition stays in render::slot.
        let gain = finite_or_zero(dsp_math::db_to_linear_f32(gain_db));
        let mix = settings.mix.as_f32();
        if let Some(out) = io.out.get_mut(index..index + 2) {
            out[0] = finite_or_zero(left * (1.0 - mix) + (left * gain) * mix);
            out[1] = finite_or_zero(right * (1.0 - mix) + (right * gain) * mix);
        }
    }
}

#[inline]
fn read_amplifier_cv(cv_in: InputBuffer<'_>, out: &[f32], frame: usize, cv_bipolar: bool) -> f32 {
    match cv_in {
        InputBuffer::Unpatched => 1.0,
        InputBuffer::Patched(values) => {
            let raw = values.get(frame).copied().unwrap_or(0.0);
            if !raw.is_finite() {
                0.0
            } else if cv_bipolar {
                raw
            } else {
                raw.max(0.0)
            }
        }
        InputBuffer::InPlace => {
            let raw = out.get(frame).copied().unwrap_or(0.0);
            if !raw.is_finite() {
                0.0
            } else if cv_bipolar {
                raw
            } else {
                raw.max(0.0)
            }
        }
    }
}

/// Native voice amplifier with quantum-smoothed level (`P05-R001`), pan,
/// mono (`in`) or direct stereo (`in_l`/`in_r`) inputs, and unipolar or bipolar CV.
pub fn voice_amplifier(prepared: &PreparedNode, _state: &mut NodeState, io: &mut NodeIo<'_>) {
    let PreparedNode::VoiceAmplifier {
        level,
        pan,
        left,
        right,
        cv_bipolar,
    } = prepared
    else {
        return;
    };
    let levels = io.timeline.rate.ramp(io.ramps, 0);
    let pans = io.timeline.rate.ramp(io.ramps, 1);
    let authored_level = level.as_f32();
    let authored_pan = pan.as_f32();
    let source = io.inputs[0];
    let cv_in = io.inputs[crate::node::AMPLIFIER_CONTROL_INDEX];
    let in_l = io.inputs[crate::node::AMPLIFIER_IN_L_INDEX];
    let in_r = io.inputs[crate::node::AMPLIFIER_IN_R_INDEX];
    let has_stereo_in =
        !matches!(in_l, InputBuffer::Unpatched) || !matches!(in_r, InputBuffer::Unpatched);
    let (aux0, rest) = io.auxiliary.split_at_mut(1);
    let mut out_l_buf = aux0[0].as_deref_mut();
    let mut out_r_buf = rest[0].as_deref_mut();
    if ramp_is_constant(levels) && ramp_is_constant(pans) {
        let level_now = control_at(levels, 0, authored_level);
        let pan_now = control_at(pans, 0, authored_pan);
        let (gain_l, gain_r) = if pan_now.to_bits() == authored_pan.to_bits() {
            (*left, *right)
        } else {
            dsp_math::pan_gains(pan_now)
        };
        for frame in 0..io.out.len() {
            let cv = read_amplifier_cv(cv_in, io.out, frame, *cv_bipolar);
            let (input_l, input_r) = if has_stereo_in {
                let raw_l = stage_input(in_l, io.out, frame);
                let raw_r = stage_input(in_r, io.out, frame);
                (
                    if raw_l.is_finite() { raw_l } else { 0.0 },
                    if raw_r.is_finite() { raw_r } else { 0.0 },
                )
            } else {
                let raw_input = stage_input(source, io.out, frame);
                let mono = if raw_input.is_finite() {
                    raw_input
                } else {
                    0.0
                };
                (mono, mono)
            };
            let raw_gain = level_now * cv;
            let gain = if raw_gain.is_finite() { raw_gain } else { 0.0 };
            let raw_l = input_l * gain * gain_l;
            let raw_r = input_r * gain * gain_r;
            let l = if raw_l.is_finite() { raw_l } else { 0.0 };
            let r = if raw_r.is_finite() { raw_r } else { 0.0 };
            if let Some(sample) = io.out.get_mut(frame) {
                *sample = (l + r) * 0.5;
            }
            if let Some(buf) = out_l_buf.as_deref_mut()
                && let Some(out_l) = buf.get_mut(frame)
            {
                *out_l = l;
            }
            if let Some(buf) = out_r_buf.as_deref_mut()
                && let Some(out_r) = buf.get_mut(frame)
            {
                *out_r = r;
            }
        }
        return;
    }
    for frame in 0..io.out.len() {
        let cv = read_amplifier_cv(cv_in, io.out, frame, *cv_bipolar);
        let level_now = control_at(levels, frame, authored_level);
        let pan_now = control_at(pans, frame, authored_pan);
        let (gain_l, gain_r) = if pan_now.to_bits() == authored_pan.to_bits() {
            (*left, *right)
        } else {
            dsp_math::pan_gains(pan_now)
        };
        let (input_l, input_r) = if has_stereo_in {
            let raw_l = stage_input(in_l, io.out, frame);
            let raw_r = stage_input(in_r, io.out, frame);
            (
                if raw_l.is_finite() { raw_l } else { 0.0 },
                if raw_r.is_finite() { raw_r } else { 0.0 },
            )
        } else {
            let raw_input = stage_input(source, io.out, frame);
            let mono = if raw_input.is_finite() {
                raw_input
            } else {
                0.0
            };
            (mono, mono)
        };
        let raw_gain = level_now * cv;
        let gain = if raw_gain.is_finite() { raw_gain } else { 0.0 };
        let raw_l = input_l * gain * gain_l;
        let raw_r = input_r * gain * gain_r;
        let l = if raw_l.is_finite() { raw_l } else { 0.0 };
        let r = if raw_r.is_finite() { raw_r } else { 0.0 };
        if let Some(sample) = io.out.get_mut(frame) {
            *sample = (l + r) * 0.5;
        }
        if let Some(buf) = out_l_buf.as_deref_mut()
            && let Some(out_l) = buf.get_mut(frame)
        {
            *out_l = l;
        }
        if let Some(buf) = out_r_buf.as_deref_mut()
            && let Some(out_r) = buf.get_mut(frame)
        {
            *out_r = r;
        }
    }
}

#[inline]
fn apply_output_limiting(
    value: f32,
    limiting: crate::output::OutputLimiting,
    threshold: f32,
) -> f32 {
    match limiting {
        crate::output::OutputLimiting::Unbounded => value,
        crate::output::OutputLimiting::HardClamp => value.clamp(-1.0, 1.0),
        crate::output::OutputLimiting::SoftKnee => {
            let magnitude = value.abs();
            if magnitude > threshold {
                let excess = magnitude - threshold;
                value.signum() * (threshold + (1.0 - threshold) * (excess / (1.0 + excess)).tanh())
            } else {
                value
            }
        }
    }
}

/// Stereo terminating gain, pan, limiting, and optional 24-bit noise-shaped dither.
pub fn voice_output(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let (
        PreparedNode::VoiceOutput {
            left,
            right,
            threshold,
            muted,
            limiting,
            dither,
        },
        NodeState::VoiceOutput(memory),
    ) = (prepared, state)
    else {
        return;
    };
    // Dedicated inputs take precedence. A single connected side feeds both channels.
    let split = match (io.inputs[1], io.inputs[2]) {
        (InputBuffer::Unpatched, InputBuffer::Unpatched) => None,
        (side, InputBuffer::Unpatched) | (InputBuffer::Unpatched, side) => Some([side, side]),
        (l, r) => Some([l, r]),
    };
    if io.controls.is_empty() && !*dither {
        if *muted {
            memory.reset();
            io.out.fill(0.0);
            return;
        }
        let frames = io.out.len() / 2;
        let gl = *left;
        let gr = *right;
        let thresh = *threshold;
        match split {
            Some([InputBuffer::Patched(src_l), InputBuffer::Patched(src_r)]) => {
                for frame in 0..frames {
                    let idx = frame * 2;
                    let raw_l = src_l.get(frame).copied().unwrap_or(0.0);
                    let raw_r = src_r.get(frame).copied().unwrap_or(0.0);
                    let vl = if raw_l.is_finite() { raw_l } else { 0.0 } * gl;
                    let vr = if raw_r.is_finite() { raw_r } else { 0.0 } * gr;
                    io.out[idx] = apply_output_limiting(vl, *limiting, thresh);
                    io.out[idx + 1] = apply_output_limiting(vr, *limiting, thresh);
                }
                return;
            }
            None => {
                if let InputBuffer::Patched(src) = io.inputs[0] {
                    for frame in 0..frames {
                        let idx = frame * 2;
                        let raw_l = src.get(idx).copied().unwrap_or(0.0);
                        let raw_r = src.get(idx + 1).copied().unwrap_or(0.0);
                        let vl = if raw_l.is_finite() { raw_l } else { 0.0 } * gl;
                        let vr = if raw_r.is_finite() { raw_r } else { 0.0 } * gr;
                        io.out[idx] = apply_output_limiting(vl, *limiting, thresh);
                        io.out[idx + 1] = apply_output_limiting(vr, *limiting, thresh);
                    }
                    return;
                }
            }
            _ => {}
        }
    }
    let mut due = 0_usize;
    for index in 0..io.out.len() {
        let frame = index / 2;
        let channel = index % 2;
        if channel == 0 {
            while let Some(control) = io.controls.get(due) {
                if control.frame() != frame {
                    break;
                }
                due += 1;
                if let Some(scalar) = control.scalar()
                    && scalar.control == ControlIndex::RESET
                {
                    memory.reset();
                }
            }
        }
        let input = match split {
            Some(sides) => stage_input(sides[channel], io.out, frame),
            None => stage_input(io.inputs[0], io.out, index),
        };
        let gain = if channel == 0 { *left } else { *right };
        let value = if *muted { 0.0 } else { input * gain };
        let limited = apply_output_limiting(value, *limiting, *threshold);
        let result = if *muted {
            memory.reset();
            0.0
        } else if *dither {
            memory.quantize_24bit(channel, limited)
        } else {
            limited
        };
        if let Some(sample) = io.out.get_mut(index) {
            *sample = result;
        }
    }
}

/// Process the four saturating stages of the native ladder filter.
pub fn ladder_filter(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let (PreparedNode::LadderFilter { settings, rate }, NodeState::LadderFilter(memory)) =
        (prepared, state)
    else {
        return;
    };
    let resonance = settings.resonance.as_f32().min(0.99) * 4.0;
    // Feedback uses the previous integrator delay of the last stage.
    let mut next = 0;
    for index in 0..io.out.len() {
        while let Some(event) = voice_control(io.controls, &mut next, index) {
            if event.control == ControlIndex::RESET {
                *memory = Default::default();
            }
        }
        let input = stage_input(io.inputs[0], io.out, index);
        let cutoff = if matches!(io.inputs[1], InputBuffer::Unpatched) {
            settings.cutoff.as_f32()
        } else {
            let cv = stage_input(io.inputs[1], io.out, index);
            let cv = if cv.is_finite() { cv } else { 0.0 };
            crate::voice::ladder_cutoff(settings.cutoff, cv).as_f32()
        };
        let g = dsp_math::to_tan_coeff(cutoff.max(20.0).min(rate.as_f32() * 0.49), *rate);
        let mut signal =
            rational_tanh(input * settings.drive.as_f32()) - resonance * memory.0[3].as_f32();
        for delay in &mut memory.0 {
            let previous = delay.as_f32();
            let saturated = rational_tanh((signal - previous) * g / (1.0 + g) + previous);
            let next_delay = 2.0 * saturated - previous;
            if is_nonfinite(saturated) || is_nonfinite(next_delay) {
                signal = 0.0;
                *delay = crate::dsp::FilterState::ZERO;
            } else {
                signal = crate::dsp::FilterState::new(saturated).as_f32();
                *delay = crate::dsp::FilterState::new(next_delay);
            }
        }
        io.out[index] = signal;
    }
}

/// Three parallel bandpass resonators with V1's weighted wet/dry mix.
pub fn body_resonance(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let (PreparedNode::BodyResonance { settings, rate }, NodeState::BodyResonance(memory)) =
        (prepared, state)
    else {
        return;
    };
    let freq = settings.freq.as_f32();
    let size = settings.size.as_f32();
    let q = 0.5 + settings.resonance.as_f32() * 10.0;
    let modes = [
        (freq * (1.0 - size * 0.3), q),
        (freq * (1.0 + settings.bright.as_f32() * 0.5), q * 0.7),
        (freq * (1.5 + size * 0.5), q * 0.5),
    ];
    let mut coefficients = [[0.0; 3]; 3];
    for (band, &(freq, q)) in modes.iter().enumerate() {
        let omega = std::f32::consts::TAU * freq.min(rate.as_f32() * 0.49) / rate.as_f32();
        let alpha = omega.sin() / (2.0 * q.max(0.5));
        let a0 = 1.0 + alpha;
        coefficients[band] = [alpha / a0, (-2.0 * omega.cos()) / a0, (1.0 - alpha) / a0];
    }
    let mut next = 0;
    for index in 0..io.out.len() {
        while let Some(event) = voice_control(io.controls, &mut next, index) {
            if event.control == ControlIndex::RESET {
                *memory = Default::default();
            }
        }
        let dry = stage_input(io.inputs[0], io.out, index);
        let mut modes = [0.0; 3];
        for band in 0..3 {
            let [b0, a1, a2] = coefficients[band];
            let state = &mut memory.0[band];
            let y = b0 * dry + state[0].as_f32();
            if is_nonfinite(y) {
                state[0] = crate::dsp::FilterState::ZERO;
                state[1] = crate::dsp::FilterState::ZERO;
                modes[band] = 0.0;
            } else {
                state[0] =
                    crate::dsp::FilterState::new(finite_or_zero(-a1 * y + state[1].as_f32()));
                state[1] = crate::dsp::FilterState::new(finite_or_zero(-b0 * dry - a2 * y));
                modes[band] = y;
            }
        }
        let wet = modes[0] * 0.5 + modes[1] * 0.3 + modes[2] * 0.2;
        io.out[index] =
            finite_or_zero(dry * (1.0 - settings.mix.as_f32()) + wet * settings.mix.as_f32());
    }
}

/// Cytomic TPT state-variable bandpass coefficients `[a1, a2, a3, k * gain]` per formant band.
///
/// TPT SVF bandpass preserves exact unity peak gain at `center` and exact `-3 dB` bandwidth `bw`
/// (`k = tan(pi * bw / sr) * (1 + g^2) / g`), while its Lyapunov state energy `ic1eq^2 + ic2eq^2`
/// is monotonically non-increasing under arbitrary per-sample `vowel_cv` modulation.
fn formant_coefficients(
    settings: crate::voice::FormantFilterSettings,
    vowel: f32,
    rate: f32,
) -> [[f32; 4]; 3] {
    let scale = settings.cutoff.as_f32() / 1000.0;
    let width = 1.0 - settings.resonance.as_f32() * 0.8;
    crate::voice::vowel_bands(vowel).map(|[freq, bw, gain]| {
        let center = (freq * scale).max(20.0).min(rate * 0.45);
        let bandwidth = (bw * width).max(10.0).min(rate * 0.45);
        let g = (std::f32::consts::PI * center / rate).tan();
        let t_bw = (std::f32::consts::PI * bandwidth / rate).tan();
        let k = t_bw * (1.0 + g * g) / g;
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        let a3 = g * a2;
        [a1, a2, a3, k * gain]
    })
}
/// Vowel filter bank with per-sample authored-relative vowel CV modulation.
pub fn formant_filter(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let (PreparedNode::FormantFilter { settings, rate }, NodeState::FormantFilter(memory)) =
        (prepared, state)
    else {
        return;
    };
    let mut vowel = settings.vowel.as_f32();
    let mut coefficients = formant_coefficients(*settings, vowel, rate.as_f32());
    let mut next = 0;
    for i in 0..io.out.len() {
        while let Some(event) = voice_control(io.controls, &mut next, i) {
            if event.control == ControlIndex::RESET {
                *memory = Default::default();
                vowel = settings.vowel.as_f32();
                coefficients = formant_coefficients(*settings, vowel, rate.as_f32());
            }
        }
        let input = stage_input(io.inputs[0], io.out, i);
        let cv = voice_cv(io.inputs[1], io.out, i);
        let next = (settings.vowel.as_f32() + cv * 0.5).clamp(0.0, 1.0);
        if next != vowel {
            vowel = next;
            coefficients = formant_coefficients(*settings, vowel, rate.as_f32());
        }
        let mut wet = 0.0;
        for band in 0..3 {
            let [a1, a2, a3, bp_gain] = coefficients[band];
            let [ic1eq, ic2eq, _, _] = memory.0[band];
            let v3 = input - ic2eq;
            let v1 = a1 * ic1eq + a2 * v3;
            let v2 = ic2eq + a2 * ic1eq + a3 * v3;
            let next_ic1 = 2.0 * v1 - ic1eq;
            let next_ic2 = 2.0 * v2 - ic2eq;
            if is_nonfinite(v1) || is_nonfinite(next_ic1) || is_nonfinite(next_ic2) {
                memory.0[band] = [0.0; 4];
            } else {
                memory.0[band] = [next_ic1, next_ic2, 0.0, 0.0];
                wet += v1 * bp_gain;
            }
        }
        io.out[i] = finite_or_zero(
            input * (1.0 - settings.mix.as_f32()) + (wet * 0.7) * settings.mix.as_f32(),
        );
    }
}

/// Deterministic drift with per-sample rate CV and one-pole smoothing.
pub fn drift_generator(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let (PreparedNode::DriftGenerator { settings, rate, .. }, NodeState::DriftGenerator(memory)) =
        (prepared, state)
    else {
        return;
    };
    let slew = 1.0 - settings.smoothness.as_f32() * 0.999;
    let mut next = 0;
    for i in 0..io.out.len() {
        while let Some(event) = voice_control(io.controls, &mut next, i) {
            if event.control == ControlIndex::RESET {
                *memory = crate::voice::DriftGeneratorState::for_seed(memory.seed);
            }
        }
        let frequency = if matches!(io.inputs[0], InputBuffer::Unpatched) {
            settings.rate
        } else {
            let cv = stage_input(io.inputs[0], io.out, i);
            dsp_math::apply_fm(
                settings.rate,
                BipolarValue::saturating(if cv.is_finite() { cv } else { 0.0 }),
            )
        };
        let old = memory.phase.as_f32();
        memory.phase = memory
            .phase
            .advance(dsp_math::phase_increment(frequency, *rate));
        if memory.phase.as_f32() < old {
            memory.random ^= memory.random << 13;
            memory.random ^= memory.random >> 17;
            memory.random ^= memory.random << 5;
            let r = (memory.random as f32 / u32::MAX as f32) * 2.0 - 1.0;
            memory.target = (r * std::f32::consts::FRAC_PI_2).sin();
        }
        let coefficient = (slew * frequency.as_f32() / rate.as_f32() * 100.0).clamp(0.0001, 1.0);
        memory.current += (memory.target - memory.current) * coefficient;
        io.out[i] = memory.current * settings.depth.as_f32();
    }
}

/// Consume only scalar writes due at this frame, preserving their scheduler order.
fn voice_control(events: &[TimedControl], next: &mut usize, frame: usize) -> Option<ScalarControl> {
    while let Some(event) = events.get(*next) {
        if event.frame() != frame {
            return None;
        }
        *next += 1;
        if let Some(value) = event.scalar() {
            return Some(value);
        }
    }
    None
}
fn voice_cv(input: InputBuffer<'_>, out: &[f32], index: usize) -> f32 {
    let value = stage_input(input, out, index);
    if value.is_finite() { value } else { 0.0 }
}

/// Render the native SubOscillator across sample-positioned note changes.
pub fn sub_oscillator(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let (
        PreparedNode::SubOscillator {
            settings,
            rate,
            glide,
        },
        NodeState::SubOscillator(memory),
    ) = (prepared, state)
    else {
        return;
    };

    let mut next = 0;
    for i in 0..io.out.len() {
        while let Some(event) = voice_control(io.controls, &mut next, i) {
            if event.control == ControlIndex::RESET {
                *memory = Default::default();
                continue;
            }
            if event.control == SAMPLER_PITCH {
                memory.pitch = Hertz::new(event.value.as_f32().max(0.0)).unwrap_or(Hertz::ZERO);
                memory.glide.set_target(memory.pitch, *glide);
            }
            if event.control == SAMPLER_TRIGGER {
                let raised = event.value.as_f32() > 0.0;
                if raised {
                    memory.phase = crate::dsp::Phase::ZERO;
                    memory.phase_sub = 0.0;
                }
                memory.held = raised;
            }
        }

        let glided_pitch =
            memory
                .glide
                .next_sample_articulated(memory.pitch, *glide, io.timeline.pitch_sample(i));
        let base = Hertz::new(
            glided_pitch.as_f32() / crate::voice::SubOscOctave::divisor(settings.octave),
        )
        .unwrap_or(Hertz::ZERO);
        let freq = dsp_math::apply_cv(
            base,
            dsp_math::PitchCvOctaves::saturating(voice_cv(io.inputs[0], io.out, i)),
        );
        let dt = dsp_math::phase_increment(freq, *rate);
        let phase = memory.phase.as_f32();
        let sample = if dt >= 0.5 {
            // Suppress fundamentals at or above Nyquist when extended pitch CV
            // drives the sub-oscillator out of band.
            0.0
        } else {
            match settings.waveform {
                crate::voice::SubOscWaveform::Sine => (phase * std::f32::consts::TAU).sin(),
                crate::voice::SubOscWaveform::Triangle => crate::dsp::Phase::triangle(memory.phase),
                crate::voice::SubOscWaveform::Sawtooth => crate::dsp::Phase::sawtooth(memory.phase),
                crate::voice::SubOscWaveform::Square => {
                    if phase < 0.5 {
                        1.0
                    } else {
                        -1.0
                    }
                }
                crate::voice::SubOscWaveform::Pulse25 => {
                    if phase < 0.25 {
                        1.0
                    } else {
                        -1.0
                    }
                }
                crate::voice::SubOscWaveform::DsfSaw => {
                    // Band-limited sawtooth (harmonic sum) — alias-free even though
                    // the other shapes are naive; cheap here because sub frequencies
                    // are low so the harmonic count stays small.
                    let max_harmonics = rate.as_f32() / (2.0 * freq.as_f32());
                    #[allow(clippy::cast_possible_truncation)]
                    let num_harmonics = if max_harmonics.is_finite() && max_harmonics >= 1.0 {
                        max_harmonics.floor().min(100_000.0) as u32
                    } else {
                        0
                    };
                    crate::voice::dsf_sawtooth(
                        memory.phase,
                        num_harmonics,
                        NormalizedValue::saturating(0.95),
                    )
                }
            }
        };
        advance_phase_compensated(&mut memory.phase, &mut memory.phase_sub, dt);
        io.out[i] =
            sample * (settings.level.as_f32() + voice_cv(io.inputs[1], io.out, i)).clamp(0.0, 1.0);
    }
}

/// Advance a `[0, 1)` `Phase` without `f32` sub-ULP stalls under extended negative pitch CV
/// (e.g. `dt = 8.14e-9` at `phase >= 0.25`) while remaining bit-exact with plain `Phase::advance`
/// at ordinary pitches (`dt >= 1e-5`).
#[inline]
fn advance_phase_compensated(phase: &mut crate::dsp::Phase, sub: &mut f32, dt: f32) {
    if dt < 1e-5 {
        let cur = phase.as_f32();
        let total_dt = dt + *sub;
        let sum = cur + total_dt;
        let actual = sum - cur;
        *sub = total_dt - actual;
        *phase = crate::dsp::Phase::new(sum);
    } else if *sub != 0.0 {
        let sum = phase.as_f32() + dt + *sub;
        *sub = 0.0;
        *phase = crate::dsp::Phase::new(sum);
    } else {
        *phase = phase.advance(dt);
    }
}

/// Render the native RingMod across sample-positioned note changes.
pub fn ring_mod(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let (
        PreparedNode::RingMod {
            settings,
            rate,
            glide,
        },
        NodeState::RingMod(memory),
    ) = (prepared, state)
    else {
        return;
    };
    let ratio = crate::voice::carrier_ratio(settings.freq_ratio);
    let mut next = 0;
    for i in 0..io.out.len() {
        while let Some(event) = voice_control(io.controls, &mut next, i) {
            if event.control == ControlIndex::RESET {
                *memory = Default::default();
                continue;
            }
            if event.control == SAMPLER_PITCH {
                memory.pitch = Hertz::new(event.value.as_f32().max(0.0)).unwrap_or(Hertz::ZERO);
                memory.glide.set_target(memory.pitch, *glide);
            }
            if event.control == SAMPLER_TRIGGER {
                let raised = event.value.as_f32() > 0.0;
                if raised {
                    memory.phase = crate::dsp::Phase::ZERO;
                    memory.phase_sub = 0.0;
                }
                memory.held = raised;
            }
        }

        let dry = stage_input(io.inputs[0], io.out, i);
        let track = settings.key_track.as_f32();
        let glided_pitch =
            memory
                .glide
                .next_sample_articulated(memory.pitch, *glide, io.timeline.pitch_sample(i));
        let base = Hertz::new(
            settings.carrier_freq.as_f32() * ratio * (1.0 - track)
                + glided_pitch.as_f32() * ratio * track,
        )
        .unwrap_or(Hertz::ZERO);
        let freq = dsp_math::apply_cv(
            base,
            dsp_math::PitchCvOctaves::saturating(voice_cv(io.inputs[1], io.out, i)),
        );
        let dt = dsp_math::phase_increment(freq, *rate);
        let p = memory.phase.as_f32();
        let carrier = if dt >= 0.5 {
            // Suppress carriers at or above Nyquist when extended pitch CV pushes the
            // fundamental out of band (also prevents PolyBLEP breakdown for dt >= 0.5).
            0.0
        } else {
            match settings.carrier_wave {
                crate::voice::Waveform::Sine => (p * std::f32::consts::TAU).sin(),
                crate::voice::Waveform::Triangle => crate::voice::triangle_wave(p),
                crate::voice::Waveform::Sawtooth => {
                    let mut saw = 2.0 * p - 1.0;
                    saw -= crate::voice::poly_blep(p, dt);
                    saw
                }
                crate::voice::Waveform::Square | crate::voice::Waveform::Pulse => {
                    let mut sq = if p < 0.5 { 1.0 } else { -1.0 };
                    sq += crate::voice::poly_blep(p, dt);
                    sq -= crate::voice::poly_blep((p + 0.5).rem_euclid(1.0), dt);
                    sq
                }
                crate::voice::Waveform::DsfSaw => {
                    let max_harmonics = rate.as_f32() / (2.0 * freq.as_f32().max(1.0));
                    #[allow(clippy::cast_possible_truncation)]
                    let num_harmonics = if max_harmonics.is_finite() && max_harmonics >= 1.0 {
                        max_harmonics.floor().min(64.0) as u32
                    } else {
                        0
                    };
                    crate::voice::dsf_sawtooth(
                        memory.phase,
                        num_harmonics,
                        NormalizedValue::saturating(0.95),
                    )
                }
            }
        };
        advance_phase_compensated(&mut memory.phase, &mut memory.phase_sub, dt);
        io.out[i] = dry * (1.0 - settings.mix.as_f32()) + (dry * carrier) * settings.mix.as_f32();
    }
}

/// Render the native AmFormant across sample-positioned note changes.
pub fn am_formant(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let (
        PreparedNode::AmFormant {
            settings,
            rate,
            glide,
        },
        NodeState::AmFormant(memory),
    ) = (prepared, state)
    else {
        return;
    };

    let inv = 1.0 / rate.as_f32();
    let vowel_patched = !matches!(io.inputs[1], InputBuffer::Unpatched);
    let mut bands = crate::voice::vowel_bands(settings.vowel.as_f32());
    let ratio = crate::voice::carrier_ratio(settings.carrier_ratio);
    let initial_sum = bands[0][2] + bands[1][2] + bands[2][2];
    let mut norm = if initial_sum > 0.0 {
        1.0 / initial_sum
    } else {
        1.0
    };

    let mut next = 0;
    for i in 0..io.out.len() {
        while let Some(event) = voice_control(io.controls, &mut next, i) {
            if event.control == ControlIndex::RESET {
                *memory = Default::default();
                continue;
            }
            if event.control == SAMPLER_PITCH {
                memory.pitch = Hertz::new(event.value.as_f32().max(0.0)).unwrap_or(Hertz::ZERO);
                memory.glide.set_target(memory.pitch, *glide);
            }
            if event.control == SAMPLER_TRIGGER {
                let raised = event.value.as_f32() > 0.0;
                if raised {
                    memory.phase = crate::dsp::Phase::ZERO;
                    memory.phase_sub = 0.0;
                    memory.carriers.fill(crate::dsp::Phase::ZERO);
                }
                memory.held = raised;
            }
        }

        if vowel_patched {
            let vowel =
                (settings.vowel.as_f32() + voice_cv(io.inputs[1], io.out, i)).clamp(0.0, 1.0);
            bands = crate::voice::vowel_bands(vowel);
            let sum = bands[0][2] + bands[1][2] + bands[2][2];
            norm = if sum > 0.0 { 1.0 / sum } else { 1.0 };
        }

        let glided_pitch =
            memory
                .glide
                .next_sample_articulated(memory.pitch, *glide, io.timeline.pitch_sample(i));
        if glided_pitch.as_f32() <= 0.0 {
            io.out[i] = 0.0;
            continue;
        }
        let pitch = dsp_math::apply_cv(
            glided_pitch,
            dsp_math::PitchCvOctaves::saturating(voice_cv(io.inputs[0], io.out, i)),
        );
        let mod_dt = pitch.as_f32() * inv;
        // Suppress AC amplitude modulation when extended pitch CV drives the modulator
        // at or above Nyquist so out-of-band frequencies do not fold into audible sidebands.
        let modulator = if mod_dt >= 0.5 {
            0.0
        } else {
            crate::voice::fast_sin_turns(memory.phase.as_f32())
        };
        let depth = settings.depth.as_f32();
        let envelope = 1.0 - depth + depth * (modulator * 0.5 + 0.5);
        let mut sample = 0.0;
        for (band, phase) in bands.iter().zip(&mut memory.carriers) {
            sample += crate::voice::fast_sin_turns(phase.as_f32()) * band[2] * envelope;
            *phase = crate::dsp::Phase::new(f32::fract(phase.as_f32() + band[0] * ratio * inv));
        }
        io.out[i] = sample * norm * settings.level.as_f32();
        if mod_dt < 1e-5 || memory.phase_sub != 0.0 {
            advance_phase_compensated(&mut memory.phase, &mut memory.phase_sub, mod_dt);
        } else {
            memory.phase = crate::dsp::Phase::new(f32::fract(memory.phase.as_f32() + mod_dt));
        }
    }
}

/// Render the native AdditiveOsc across sample-positioned note changes.
pub fn additive_osc(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let (
        PreparedNode::AdditiveOsc {
            settings,
            rate,
            glide,
        },
        NodeState::AdditiveOsc(memory),
    ) = (prepared, state)
    else {
        return;
    };

    let Some((phases, subs)) = io.history.get_mut(..64).map(|h| h.split_at_mut(32)) else {
        io.out.fill(0.0);
        return;
    };
    let mut amplitudes = [0.0; 32];
    for (h, amp) in amplitudes.iter_mut().enumerate() {
        let n = (h + 1) as f32;
        *amp = (crate::voice::spectral_rolloff(n, settings.tilt.as_f32() * 2.0)
            * crate::voice::odd_even_balance(h, settings.odd_even.as_f32())
            * crate::voice::brightness_boost(n, settings.brightness.as_f32()))
        .clamp(0.0, 1.0);
    }
    let inv = 1.0 / rate.as_f32();

    let mut next = 0;
    for i in 0..io.out.len() {
        while let Some(event) = voice_control(io.controls, &mut next, i) {
            if event.control == ControlIndex::RESET {
                *memory = Default::default();
                phases.fill(0.0);
                subs.fill(0.0);
                continue;
            }
            if event.control == SAMPLER_PITCH {
                memory.pitch = Hertz::new(event.value.as_f32().max(0.0)).unwrap_or(Hertz::ZERO);
                memory.glide.set_target(memory.pitch, *glide);
            }
            if event.control == SAMPLER_TRIGGER {
                let raised = event.value.as_f32() > 0.0;
                if raised {
                    for (h, phase) in phases.iter_mut().enumerate() {
                        *phase = if settings.randomize.as_f32() < 0.001 {
                            0.0
                        } else {
                            ((h as u32).wrapping_mul(2654435761) as f32 / u32::MAX as f32)
                                * settings.randomize.as_f32()
                        };
                    }
                    subs.fill(0.0);
                }
                memory.held = raised;
            }
        }

        let glided_pitch =
            memory
                .glide
                .next_sample_articulated(memory.pitch, *glide, io.timeline.pitch_sample(i));
        let base = dsp_math::apply_cv(
            glided_pitch,
            dsp_math::PitchCvOctaves::saturating(voice_cv(io.inputs[0], io.out, i)),
        );
        let mut active = 0usize;
        let mut sample = 0.0;
        for (h, (phase, sub)) in phases.iter_mut().zip(subs.iter_mut()).enumerate() {
            let amp = amplitudes[h];
            if amp < 0.001 {
                continue;
            }
            let n = (h + 1) as f32;
            let frequency = base.as_f32()
                * n
                * (1.0 + settings.stretch.as_f32() * 0.01 * (n - 1.0) * (n - 1.0));
            if frequency >= rate.as_f32() * 0.5 {
                break;
            }
            active += 1;
            sample += crate::voice::fast_sin_turns(*phase) * amp;
            let dt = frequency * inv;
            if dt < 1e-5 {
                let cur = *phase;
                let total_dt = dt + *sub;
                let sum = cur + total_dt;
                let actual = sum - cur;
                *sub = total_dt - actual;
                *phase = sum.rem_euclid(1.0);
            } else if *sub != 0.0 {
                let sum = *phase + dt + *sub;
                *sub = 0.0;
                *phase = sum.rem_euclid(1.0);
            } else {
                *phase = (*phase + dt).rem_euclid(1.0);
            }
        }
        io.out[i] = sample * (1.0 / (active.max(1) as f32).sqrt()) * settings.level.as_f32();
    }
}

/// Render the native EnvelopeFollower across sample-positioned note changes.
pub fn envelope_follower(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let (PreparedNode::EnvelopeFollower { settings, rate }, NodeState::EnvelopeFollower(memory)) =
        (prepared, state)
    else {
        return;
    };
    let attack = dsp_math::ms_to_exp_coeff(settings.attack, *rate);
    let release = dsp_math::ms_to_exp_coeff(settings.release, *rate);
    let scale = settings.sensitivity.as_f32() * 4.0;
    let mut next = 0;
    for i in 0..io.out.len() {
        while let Some(event) = voice_control(io.controls, &mut next, i) {
            if event.control == ControlIndex::RESET {
                *memory = Default::default();
                continue;
            }
            if event.control == SAMPLER_TRIGGER {
                let raised = event.value.as_f32() > 0.0;
                if raised {
                    memory.envelope = crate::dsp::FilterState::ZERO;
                }
                memory.held = raised;
            }
        }

        let rectified = stage_input(io.inputs[0], io.out, i).abs();
        let current = memory.envelope.as_f32();
        let coeff = if rectified > current { attack } else { release };
        let envelope = finite_or_zero(coeff * current + (1.0 - coeff) * rectified);
        memory.envelope = crate::dsp::FilterState::new(envelope);
        io.out[i] = finite_or_zero(envelope * scale).clamp(0.0, 1.0);
    }
}

fn start_burst(
    state: &mut crate::voice::MechanicalNoiseState,
    settings: crate::voice::MechanicalNoiseSettings,
    rate: SampleRate,
    velocity: Velocity,
) {
    state.strength =
        NormalizedValue::saturating(1.0 - settings.vel_sens.as_f32() * (1.0 - velocity.as_f32()));
    state.length = dsp_math::ms_to_samples(settings.duration, rate).max(1);
    state.position = 0;
    state.filtered = crate::dsp::FilterState::ZERO;
}
/// Generate a deterministic burst on the selected key edge or the trigger cable.
pub fn mechanical_noise(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    use crate::voice::MechanicalNoiseType;
    let (PreparedNode::MechanicalNoise { settings, rate, .. }, NodeState::MechanicalNoise(memory)) =
        (prepared, state)
    else {
        return;
    };
    let alpha = (1.0 - (-std::f32::consts::TAU * settings.cutoff.as_f32() / rate.as_f32()).exp())
        .clamp(0.0, 1.0);
    let mut next = 0;
    for i in 0..io.out.len() {
        while let Some(event) = voice_control(io.controls, &mut next, i) {
            if event.control == ControlIndex::RESET {
                *memory = crate::voice::MechanicalNoiseState::for_seed(memory.seed);
                continue;
            }
            if event.control == SAMPLER_VELOCITY {
                memory.velocity = Velocity::saturating(event.value.as_f32());
            }
            if event.control == SAMPLER_TRIGGER {
                let raised = event.value.as_f32() > 0.0;
                if raised
                    && matches!(
                        settings.noise_type,
                        MechanicalNoiseType::KeyDown | MechanicalNoiseType::Hammer
                    )
                {
                    start_burst(memory, *settings, *rate, memory.velocity);
                } else if !raised
                    && memory.held
                    && settings.noise_type == MechanicalNoiseType::KeyUp
                {
                    start_burst(memory, *settings, *rate, Velocity::saturating(0.5));
                }
                memory.held = raised;
            }
        }
        let gate = voice_cv(io.inputs[0], io.out, i);
        if gate > 0.5 && memory.last_trigger <= 0.5 {
            start_burst(memory, *settings, *rate, Velocity::saturating(gate));
        }
        memory.last_trigger = gate;
        let level = (settings.level.as_f32() + voice_cv(io.inputs[1], io.out, i)).clamp(0.0, 1.0);
        if memory.position >= memory.length {
            io.out[i] = 0.0;
            continue;
        }
        let noise = crate::hash::RtRng::next_bipolar(&mut memory.random);
        memory.filtered =
            crate::dsp::FilterState::new(memory.filtered.as_f32() * (1.0 - alpha) + noise * alpha);
        let envelope =
            crate::voice::mechanical_envelope(settings.noise_type, memory.position, memory.length);
        memory.position += 1;
        io.out[i] = memory.filtered.as_f32() * envelope * memory.strength.as_f32() * level;
    }
}

pub fn fooglers(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let (PreparedNode::Fooglers { settings, .. }, NodeState::Fooglers(memory)) = (prepared, state)
    else {
        return;
    };
    let Ok(line): Result<&mut [f32; 256], _> = io.history.try_into() else {
        io.out.fill(0.0);
        return;
    };
    let tap1 = (settings.tap1.as_f32() * 255.0) as usize;
    let tap2 = (settings.tap2.as_f32() * 255.0) as usize;
    let damp = settings.damping.as_f32();
    let lp_coeff = 1.0 - damp * 0.95;
    let mut next = 0;
    for i in 0..io.out.len() {
        let mut excite = 0.0_f32;
        while let Some(event) = voice_control(io.controls, &mut next, i) {
            if event.control == ControlIndex::RESET {
                line.fill(0.0);
                *memory = Default::default();
                excite = 0.0;
            }
            if event.control == SAMPLER_TRIGGER && event.value.as_f32() > 0.0 {
                excite = 0.8;
            }
        }
        let tapped = (line[(memory.write + 256 - tap1) % 256]
            + line[(memory.write + 256 - tap2) % 256])
            * 0.5;
        memory.damping = finite_or_zero(memory.damping + lp_coeff * (tapped - memory.damping));
        let damped = finite_or_zero(tapped * (1.0 - damp) + memory.damping * damp);
        line[memory.write] = rational_tanh(
            excite + stage_input(io.inputs[0], io.out, i) + damped * settings.feedback.as_f32(),
        );
        memory.write = (memory.write + 1) % 256;
        io.out[i] = finite_or_zero(damped * settings.level.as_f32());
    }
}

pub fn kinetic_modulator(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let (PreparedNode::KineticModulator { settings, rate }, NodeState::KineticModulator(memory)) =
        (prepared, state)
    else {
        return;
    };
    let duration = settings.duration.as_f32();
    let mut next = 0;
    for i in 0..io.out.len() {
        let mut trigger = false;
        while let Some(event) = voice_control(io.controls, &mut next, i) {
            if event.control == ControlIndex::RESET {
                *memory = Default::default();
            }
            if event.control == SAMPLER_TRIGGER && event.value.as_f32() > 0.0 {
                trigger = true;
            }
        }
        let gate = stage_input(io.inputs[0], io.out, i);
        if trigger || (gate > 0.5 && memory.last_trigger <= 0.5) {
            if settings.retrigger || !memory.active {
                memory.phase = 0.0;
                memory.backwards = false;
            }
            memory.active = true;
        }
        memory.last_trigger = gate;
        if memory.active {
            let cv = stage_input(io.inputs[1], io.out, i);
            let effective = crate::voice::kinetic_duration(duration, cv);
            let step = 1.0 / (effective * rate.as_f32());
            memory.phase += if memory.backwards { -step } else { step };
            if memory.phase >= 1.0 {
                match settings.loop_mode {
                    crate::voice::KineticLoopMode::OneShot => {
                        memory.phase = 1.0;
                        memory.active = false;
                    }
                    crate::voice::KineticLoopMode::Loop => memory.phase -= 1.0,
                    crate::voice::KineticLoopMode::PingPong => {
                        memory.phase = 2.0 - memory.phase;
                        memory.backwards = true;
                    }
                }
            } else if memory.phase <= 0.0 && memory.backwards {
                memory.phase = -memory.phase;
                memory.backwards = false;
            }
        }
        let phase_clamped = memory.phase.clamp(0.0, 1.0);
        let pos =
            crate::dsp::easing_position(settings.curve, phase_clamped, settings.overshoot.as_f32());
        io.out[i] = if settings.bipolar {
            2.0 * pos - 1.0
        } else {
            pos
        };
        if let Some(aux_vel) = &mut io.auxiliary[0]
            && let Some(slot) = aux_vel.get_mut(i)
        {
            *slot = if memory.active {
                let vel = crate::dsp::easing_velocity(
                    settings.curve,
                    phase_clamped,
                    settings.overshoot.as_f32(),
                );
                if memory.backwards { -vel } else { vel }
            } else {
                0.0
            };
        }
        if let Some(aux_acc) = &mut io.auxiliary[1]
            && let Some(slot) = aux_acc.get_mut(i)
        {
            *slot = if memory.active {
                crate::dsp::easing_acceleration(
                    settings.curve,
                    phase_clamped,
                    settings.overshoot.as_f32(),
                )
            } else {
                0.0
            };
        }
    }
}

pub fn la_synth(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let (PreparedNode::LaSynth { settings, rate }, NodeState::LaSynth(memory)) = (prepared, state)
    else {
        return;
    };
    let attack = dsp_math::ms_to_samples(settings.attack_time, *rate);
    let crossfade = dsp_math::ms_to_samples(settings.x_fade_time, *rate);
    let total = (attack + crossfade).max(1);
    let fc = crate::voice::la_brightness_cutoff(settings.brightness);
    let coef = (1.0 - (-std::f32::consts::TAU * fc * (1.0 / rate.as_f32())).exp()).clamp(0.0, 1.0);
    let mut next = 0;
    for i in 0..io.out.len() {
        while let Some(event) = voice_control(io.controls, &mut next, i) {
            if event.control == ControlIndex::RESET {
                *memory = Default::default();
            }
            if event.control == SAMPLER_TRIGGER && event.value.as_f32() > 0.0 {
                memory.elapsed = Some(0);
                memory.filter = 0.0;
            }
        }
        let dry = stage_input(io.inputs[0], io.out, i);
        let Some(elapsed) = memory.elapsed else {
            io.out[i] = dry;
            continue;
        };
        let phase = elapsed as f32 / attack.max(1) as f32;
        let time = elapsed as f32 / rate.as_f32();
        let kind = settings.attack_type.as_f32();
        let raw = if kind < 0.25 {
            (-phase * 10.0).exp()
        } else if kind < 0.5 {
            memory.noise.next_bipolar() * (-phase * 5.0).exp()
        } else if kind < 0.75 {
            let hz = (1200.0 + (800.0 + 400.0 * (1.0 - phase))) * 0.5;
            (time * hz * std::f32::consts::TAU).sin() * (-phase * 6.0).exp()
        } else if phase < 0.2 {
            memory.noise.next_bipolar() * (1.0 - phase * 5.0)
        } else {
            (time * 300.0 * std::f32::consts::TAU).sin() * (-(phase - 0.2) * 8.0).exp() * 0.5
        };
        memory.filter += coef * (raw - memory.filter);
        let wet = memory.filter * settings.attack_level.as_f32();
        io.out[i] = if elapsed < attack {
            wet
        } else {
            let blend = ((elapsed - attack) as f32 / crossfade.max(1) as f32).clamp(0.0, 1.0);
            wet * ((1.0 - blend) * std::f32::consts::FRAC_PI_2).sin()
                + dry * (blend * std::f32::consts::FRAC_PI_2).sin()
        };
        memory.elapsed = (elapsed + 1 < total).then_some(elapsed + 1);
    }
}

/// Read a prepared harmonic pad table at the current voice pitch.
pub fn pad_synth(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let (
        PreparedNode::PadSynth {
            settings,
            rate,
            base_bin,
            glide,
        },
        NodeState::PadSynth(memory),
    ) = (prepared, state)
    else {
        return;
    };
    let Some(table) = io.history.get(..crate::spectral::PAD_SIZE) else {
        io.out.fill(0.0);
        return;
    };
    let mut next = 0;
    for i in 0..io.out.len() {
        while let Some(event) = voice_control(io.controls, &mut next, i) {
            if event.control == ControlIndex::RESET {
                *memory = Default::default();
            }
            if event.control == SAMPLER_PITCH {
                memory.pitch = event.value.into_frequency();
                memory.glide.set_target(memory.pitch, *glide);
            }
            if event.control == SAMPLER_TRIGGER {
                memory.held = event.value.as_f32() > 0.0;
            }
            if event.control == SAMPLER_TRIGGER && memory.held {
                memory.phase = 0.0;
                memory.active = true;
            }
        }
        let glided_pitch =
            memory
                .glide
                .next_sample_articulated(memory.pitch, *glide, io.timeline.pitch_sample(i));
        if !memory.active {
            io.out[i] = 0.0;
            continue;
        }
        let base = Hertz::new(glided_pitch.as_f32().clamp(1.0, 20_000.0)).unwrap_or(Hertz::ZERO);
        let tuned = dsp_math::apply_cv(
            base,
            dsp_math::PitchCvOctaves::saturating(voice_cv(io.inputs[0], io.out, i)),
        );
        let pos = memory.phase * crate::spectral::PAD_SIZE as f64;
        let index = pos as usize;
        let frac = (pos - index as f64) as f32;
        io.out[i] = if tuned.as_f32() >= rate.as_f32() * 0.5 {
            0.0
        } else {
            (table[index % table.len()] * (1.0 - frac) + table[(index + 1) % table.len()] * frac)
                * settings.level.as_f32()
        };
        memory.phase = (memory.phase
            + f64::from(tuned.as_f32()) / (*base_bin * f64::from(rate.as_f32())))
        .rem_euclid(1.0);
    }
}

impl crate::voice::ChaoticOscState {
    /// Rössler attractor: dx/dt = -y - z, dy/dt = x + a*y, dz/dt = b + z*(x - c).
    /// Returns x and y, scaled by the size of the attractor, which follows c.
    #[inline]
    fn rossler_step(&mut self, dt: f64, chaos: NormalizedValue) -> (f32, f32) {
        let a = 0.2;
        let b = 0.2;
        // c controls chaos: 4.0 = periodic, 5.7 = chaotic, 18.0 = highly chaotic
        let c = 4.0 + f64::from(chaos.as_f32()) * 14.0;
        self.advance(
            dt,
            [
                -self.y - self.z,
                self.x + a * self.y,
                b + self.z * (self.x - c),
            ],
        );
        let size = 1.0 + 2.0 * c;
        ((self.x / size) as f32, (self.y / size) as f32)
    }

    /// Lorenz attractor: dx/dt = s*(y-x), dy/dt = x*(r-z) - y, dz/dt = x*y - b*z.
    /// Returns x and y, scaled by the size of the attractor, which follows r.
    #[inline]
    fn lorenz_step(&mut self, dt: f64, chaos: NormalizedValue) -> (f32, f32) {
        let sigma = 10.0;
        let beta = 8.0 / 3.0;
        // rho controls chaos: 28.0 = standard chaotic regime. Below about 24.7 it settles.
        let rho = 10.0 + f64::from(chaos.as_f32()) * 40.0;
        self.advance(
            dt,
            [
                sigma * (self.y - self.x),
                self.x * (rho - self.z) - self.y,
                self.x * self.y - beta * self.z,
            ],
        );
        (
            (self.x / (5.0 + 0.55 * rho)) as f32,
            (self.y / (2.0 + rho)) as f32,
        )
    }

    /// The bound must not act on ordinary values. A limiter that shrinks the state on
    /// every sample outweighs a step of `dt` and stops the attractor.
    ///
    /// The state is `f64`. At the lowest rate a step is so small that `f32` rounds it away.
    #[inline]
    fn advance(&mut self, dt: f64, [dx, dy, dz]: [f64; 3]) {
        self.x = (self.x + dx * dt).clamp(-500.0, 500.0);
        self.y = (self.y + dy * dt).clamp(-500.0, 500.0);
        self.z = (self.z + dz * dt).clamp(-500.0, 500.0);
    }
}

/// Advance both attractor axes once from the same sample state.
pub fn chaotic_osc(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let (PreparedNode::ChaoticOsc { settings, rate }, NodeState::ChaoticOsc(memory)) =
        (prepared, state)
    else {
        return;
    };
    let mut next = 0;
    for i in 0..io.out.len() {
        while let Some(event) = voice_control(io.controls, &mut next, i) {
            if event.control == ControlIndex::RESET {
                *memory = Default::default();
            }
        }
        let gate = voice_cv(io.inputs[0], io.out, i);
        if gate > 0.5 && memory.previous_reset <= 0.5 {
            *memory = Default::default();
        }
        memory.previous_reset = gate;
        let hertz = dsp_math::apply_fm(
            settings.rate,
            BipolarValue::saturating(voice_cv(io.inputs[1], io.out, i)),
        );
        let dt = f64::from(hertz.as_f32()) / f64::from(rate.as_f32());
        // Fast modulation at a low sample rate makes one step too coarse for the attractor.
        let steps = (dt / 0.0025).ceil().clamp(1.0, 4.0);
        let dt = dt / steps;
        let mut step = || match settings.system {
            crate::voice::ChaoticSystem::Rossler => memory.rossler_step(dt, settings.chaos),
            crate::voice::ChaoticSystem::Lorenz => memory.lorenz_step(dt, settings.chaos),
        };
        let (mut x, mut y) = step();
        for _ in 1..steps as u8 {
            (x, y) = step();
        }
        io.out[i] = (x * settings.depth.as_f32()).clamp(-1.0, 1.0);
        if let Some(secondary) = &mut io.auxiliary[0]
            && let Some(sample) = secondary.get_mut(i)
        {
            *sample = (y * settings.depth.as_f32()).clamp(-1.0, 1.0);
        }
    }
}

/// Render the selected algorithm with per-sample FM and two parameter CVs.
pub fn math_oscillator(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let (
        PreparedNode::MathOscillator {
            settings,
            rate,
            glide,
        },
        NodeState::MathOscillator(memory),
    ) = (prepared, state)
    else {
        return;
    };
    if settings.algorithm == crate::voice::MathAlgo::KarplusStrong
        && io.history.len() != crate::voice::math_oscillator::DELAY_SIZE
    {
        io.out.fill(0.0);
        return;
    }
    let mut next = 0;
    for i in 0..io.out.len() {
        while let Some(event) = voice_control(io.controls, &mut next, i) {
            if event.control == ControlIndex::RESET {
                *memory = crate::voice::MathOscillatorState::new(*settings, *rate);
                io.history.fill(0.0);
            }
            if event.control == SAMPLER_PITCH {
                memory.pitch = event.value.into_frequency();
                memory.glide.set_target(memory.pitch, *glide);
                memory.frequency = memory.glide.current_hz_articulated(
                    memory.pitch,
                    *glide,
                    io.timeline.pitch_sample(i),
                );
            }
            if event.control == SAMPLER_TRIGGER {
                memory.held = event.value.as_f32() > 0.0;
                if memory.held {
                    memory.reset_state();
                    if settings.algorithm == crate::voice::MathAlgo::KarplusStrong {
                        memory.trigger_burst(io.history);
                    }
                }
            }
        }
        let glided_pitch =
            memory
                .glide
                .next_sample_articulated(memory.pitch, *glide, io.timeline.pitch_sample(i));
        memory.frequency = dsp_math::apply_fm(
            glided_pitch,
            BipolarValue::saturating(voice_cv(io.inputs[0], io.out, i)),
        );
        let a =
            (settings.param_a.as_f32() + voice_cv(io.inputs[1], io.out, i) * 0.5).clamp(0.0, 1.0);
        let b =
            (settings.param_b.as_f32() + voice_cv(io.inputs[2], io.out, i) * 0.5).clamp(0.0, 1.0);
        io.out[i] = memory.generate_sample(io.history, a, b, settings.param_c.as_f32())
            * settings.level.as_f32();
    }
}

/// Audio envelope and independently routable Schmitt gate.
pub fn beat_detector(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let (PreparedNode::BeatDetector { settings, rate }, NodeState::BeatDetector(s)) =
        (prepared, state)
    else {
        return;
    };
    let coeff = dsp_math::to_exp_coeff(settings.filter_freq, *rate);
    let high = 1.0 - settings.sensitivity.as_f32() * 0.9;
    let hold = (settings.hold_time.as_f32() * rate.as_f32() / 1000.0) as u32;
    let mut next = 0;
    for i in 0..io.out.len() {
        while let Some(event) = voice_control(io.controls, &mut next, i) {
            if event.control == ControlIndex::RESET {
                *s = Default::default();
            }
        }
        let previous = s.envelope;
        s.envelope = finite_or_zero(
            s.envelope + (1.0 - coeff) * (stage_input(io.inputs[0], io.out, i).abs() - s.envelope),
        );
        if s.envelope > high && previous <= high {
            s.gate = 1.0;
            s.remaining = hold;
        }
        if s.remaining > 0 {
            s.remaining -= 1;
        } else if s.envelope < high * 0.6 {
            s.gate = 0.0;
        }
        io.out[i] = s.envelope.clamp(0.0, 1.0);
        if let Some(gate) = &mut io.auxiliary[0]
            && let Some(out) = gate.get_mut(i)
        {
            *out = s.gate;
        }
    }
}

/// Estimate voice pitch and confidence using bounded autocorrelation.
pub fn pitch_tracker(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let (PreparedNode::PitchTracker { settings, rate }, NodeState::PitchTracker(s)) =
        (prepared, state)
    else {
        return;
    };
    if io.history.len() != crate::spectral::TRACKER_HISTORY {
        clear_voice_outputs(io);
        return;
    }
    let smooth = settings.smoothing.as_f32();
    let mut next = 0;
    for i in 0..io.out.len() {
        while let Some(event) = voice_control(io.controls, &mut next, i) {
            if event.control == ControlIndex::RESET {
                *s = Default::default();
                io.history.fill(0.0);
            }
        }
        io.history[s.cursor] =
            crate::spectral::spectral_input(stage_input(io.inputs[0], io.out, i));
        s.cursor = (s.cursor + 1) % 2048;
        if s.filled < 2048 {
            s.filled += 1;
        }
        s.hop += 1;
        let prev_gate = s.gate;
        if s.hop == 512 {
            s.hop = 0;
            if s.filled >= 2048 {
                crate::spectral::track(*settings, *rate, s, io.history);
            } else {
                s.gate = false;
            }
        }
        if s.gate && s.frequency > 0.0 {
            if s.smoothed <= 0.0 || !prev_gate {
                s.smoothed = finite_or_zero(s.frequency);
            } else {
                s.smoothed =
                    finite_or_zero(s.smoothed + (1.0 - smooth) * (s.frequency - s.smoothed));
            }
        }
        io.out[i] = if s.smoothed > 0.0 {
            (s.smoothed / 261.63).log2()
        } else {
            0.0
        };
        if let Some(gate) = &mut io.auxiliary[0]
            && let Some(out) = gate.get_mut(i)
        {
            *out = if s.gate { 1.0 } else { 0.0 };
        }
    }
}

pub(crate) fn fractal_sine(turns: f32) -> f32 {
    // Wrap to [0, 1) — floor is a single instruction on x86 (vroundss)
    let phase = turns - turns.floor();
    // Map to [-0.5, 0.5] centered at zero crossing
    let x = if phase < 0.5 { phase } else { phase - 1.0 };
    // Parabolic approximation: exact at 0, ±0.25, ±0.5
    let y = 16.0 * x * (0.5 - x.abs());
    // Correction term: reduces max error from ~0.056 to ~0.001
    y * (0.225 * y.abs() + 0.775)
}
/// Render independently panned partials from a shared set of phase accumulators.
pub fn fractal_osc(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let (
        PreparedNode::FractalOsc {
            settings,
            rate,
            glide,
        },
        NodeState::FractalOsc(memory),
    ) = (prepared, state)
    else {
        return;
    };
    if io.history.len() != 128 {
        clear_voice_outputs(io);
        return;
    }
    let (phases, subs) = io.history.split_at_mut(64);
    let a = settings.roughness.as_f32() * 0.99;
    let b = 1.01 + settings.spacing.as_f32() * (10.0 - 1.01);
    let dispersion = settings.dispersion.as_f32();
    let spread = settings.spread.as_f32();
    let (even_pan_r, even_pan_l) = ((1.0 - spread) * 0.5 * std::f32::consts::FRAC_PI_2).sin_cos();
    let (odd_pan_r, odd_pan_l) = ((1.0 + spread) * 0.5 * std::f32::consts::FRAC_PI_2).sin_cos();
    let inv_rate = 1.0 / rate.as_f32();
    let nyquist = rate.as_f32() * 0.5;
    let mut next = 0;
    for i in 0..io.out.len() {
        while let Some(event) = voice_control(io.controls, &mut next, i) {
            if event.control == ControlIndex::RESET {
                *memory = Default::default();
                phases.fill(0.0);
                subs.fill(0.0);
            }
            if event.control == SAMPLER_PITCH {
                memory.pitch = event.value.into_frequency();
                memory.glide.set_target(memory.pitch, *glide);
            }
        }
        let glided_pitch =
            memory
                .glide
                .next_sample_articulated(memory.pitch, *glide, io.timeline.pitch_sample(i));
        let freq = dsp_math::apply_cv(
            glided_pitch,
            dsp_math::PitchCvOctaves::saturating(voice_cv(io.inputs[0], io.out, i)),
        )
        .as_f32();
        // Early out: frequency out of valid range
        if freq <= 0.0 || freq >= nyquist {
            io.out[i] = 0.0;
            if let Some(aux) = &mut io.auxiliary[0]
                && let Some(v) = aux.get_mut(i)
            {
                *v = 0.0;
            }
            continue;
        }

        let mut out_l = 0.0_f32;
        let mut out_r = 0.0_f32;
        let mut sum_a = 0.0_f32;

        // Iterative power accumulators: a_pow = a^n, b_pow = b^n
        let mut a_pow = 1.0_f32;
        let mut b_pow = 1.0_f32;

        for n in 0..64 {
            // Partial frequency: freq * b^n
            let f_n = freq * b_pow;

            // Anti-aliasing: stop when partial exceeds Nyquist
            if f_n >= nyquist {
                break;
            }

            // Partial amplitude: a^n
            let amp = a_pow;
            sum_a += amp;

            // Weierstrass phase with dispersion offset (in cycles)
            let phase_with_disp = phases[n] + (n as f32) * dispersion;

            // Fast sine approximation (max error ~0.001, inaudible)
            let value = fractal_sine(phase_with_disp);

            // Equal-power stereo panning (pre-computed):
            // Even partials pan left, odd partials pan right
            let (gain_l, gain_r) = if n % 2 == 0 {
                (even_pan_l, even_pan_r)
            } else {
                (odd_pan_l, odd_pan_r)
            };

            out_l += amp * value * gain_l;
            out_r += amp * value * gain_r;

            // Advance phase for this partial: phase += f_n / sample_rate
            let dt = f_n * inv_rate;
            if dt < 1e-5 {
                let cur = phases[n];
                let total_dt = dt + subs[n];
                let sum = cur + total_dt;
                let actual = sum - cur;
                subs[n] = total_dt - actual;
                phases[n] = sum.rem_euclid(1.0);
            } else if subs[n] != 0.0 {
                let sum = phases[n] + dt + subs[n];
                subs[n] = 0.0;
                phases[n] = sum.rem_euclid(1.0);
            } else {
                phases[n] += dt;
                // Wrap phase to [0, 1) — use fract() to handle extreme frequencies
                if phases[n] >= 1.0 {
                    phases[n] = phases[n].fract();
                }
            }

            // Step iterative powers
            a_pow *= a;
            b_pow *= b;
        }

        // Normalize by total amplitude to keep consistent output level
        if sum_a > 1e-7 {
            out_l /= sum_a;
            out_r /= sum_a;
        }

        io.out[i] = out_l * settings.level.as_f32();
        if let Some(aux) = &mut io.auxiliary[0]
            && let Some(v) = aux.get_mut(i)
        {
            *v = out_r * settings.level.as_f32();
        }
    }
}
/// Pan by the original note key, independent of its tuning table.
pub fn keyboard_panner(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let (PreparedNode::KeyboardPanner { settings, .. }, NodeState::KeyboardPanner(memory)) =
        (prepared, state)
    else {
        return;
    };
    let mut next = 0;
    for i in 0..io.out.len() {
        while let Some(event) = voice_control(io.controls, &mut next, i) {
            if event.control == ControlIndex::RESET {
                *memory = Default::default();
            }
            if event.control == KEYBOARD_KEY {
                let position = ((event.value.as_f32() * 127.0).round()
                    - f32::from(settings.center.as_u8()))
                    / 44.0;
                let shaped = crate::voice::keyboard_position(position, settings.curve);
                memory.pan = crate::dsp::StereoBalance::saturating(
                    shaped * settings.spread.as_f32() * settings.invert.multiplier(),
                );
            }
        }
        let sample = crate::dsp::StereoSample::from_mono(stage_input(io.inputs[0], io.out, i))
            .apply_pan(memory.pan);
        io.out[i] = sample.left;
        if let Some(aux) = &mut io.auxiliary[0]
            && let Some(v) = aux.get_mut(i)
        {
            *v = sample.right;
        }
    }
}

impl crate::voice::TuringMachineState {
    fn step(&mut self, settings: crate::voice::TuringMachineSettings, mutation: f32, range: f32) {
        let length = settings.length.as_u8();
        let mask = if length >= 16 {
            0xFFFF
        } else {
            (1u16 << length) - 1
        };

        // Get the bit that's about to fall off
        let feedback_bit = (self.shift_register >> (length - 1)) & 1;

        // Mutation: probability of flipping the feedback bit
        let bit = if mutation < 0.01 {
            // Locked: always feed back the same bit
            feedback_bit
        } else if mutation > 0.99 {
            // Fully random
            if clock_random(&mut self.rng_state) > 0.5 {
                1
            } else {
                0
            }
        } else {
            // Probabilistic mutation
            if clock_random(&mut self.rng_state) < mutation {
                feedback_bit ^ 1 // Flip the bit
            } else {
                feedback_bit // Keep the bit
            }
        };

        // Shift and insert new bit
        self.shift_register = ((self.shift_register << 1) | bit) & mask;

        // Convert register to CV (0.0..=2.0 octaves, 1V/oct).
        let raw_value = (self.shift_register as f32) / (mask as f32);
        self.current_cv = crate::voice::PitchOctaves::saturating(Self::quantize_to_scale(
            settings.scale,
            raw_value,
            range,
        ));
        self.gate_active = true;
    }

    /// Quantize a 0.0-1.0 value to a scale. `range` is the effective output range.
    fn quantize_to_scale(scale: crate::voice::TuringScale, value: f32, range: f32) -> f32 {
        let range_semitones = range * 24.0; // Up to 2 octaves
        let semitone = value * range_semitones;

        const CHROMATIC: [u8; 12] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
        const MAJOR: [u8; 7] = [0, 2, 4, 5, 7, 9, 11];
        const MINOR: [u8; 7] = [0, 2, 3, 5, 7, 8, 10];
        const PENTATONIC: [u8; 5] = [0, 2, 4, 7, 9];
        let intervals: &[u8] = match scale {
            crate::voice::TuringScale::Chromatic => &CHROMATIC,
            crate::voice::TuringScale::Major => &MAJOR,
            crate::voice::TuringScale::Minor => &MINOR,
            crate::voice::TuringScale::Pentatonic => &PENTATONIC,
        };

        quantize_register(semitone, intervals)
    }
}

pub(crate) fn clock_random(state: &mut u32) -> f32 {
    *state ^= *state << 13;
    *state ^= *state >> 17;
    *state ^= *state << 5;
    *state as f32 / u32::MAX as f32
}

/// Render the Euclidean clock and its two signal outputs.
pub fn euclidean(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let (
        PreparedNode::Euclidean {
            settings,
            rate,
            pattern,
        },
        NodeState::Euclidean(memory),
    ) = (prepared, state)
    else {
        return;
    };
    let rate_f64 = f64::from(rate.as_f32());
    let base_samples_per_step = rate_f64 * 60.0 / settings.tempo.as_f64().max(20.0) / 4.0;
    let external = !matches!(io.inputs[0], InputBuffer::Unpatched);
    let mut next = 0;
    let steps = settings.steps.as_usize();
    let swing_amount = f64::from(settings.swing.as_f32()) * 0.33;
    for i in 0..io.out.len() {
        let samples_per_step = io
            .timeline
            .beat_period(i, rate.as_f32())
            .map_or(base_samples_per_step, |period| {
                (rate_f64 * period / 4.0).max(1.0)
            });
        while let Some(event) = voice_control(io.controls, &mut next, i) {
            if event.control == ControlIndex::RESET {
                *memory = Default::default();
            } else if event.control == SAMPLER_TRIGGER && event.value.as_f32() > 0.0 {
                memory.current_step = 0;
                memory.next_step = 0;
                memory.sample_counter = 0.0;
                memory.gate_active = false;
                memory.external_elapsed = 0;
                memory.external_period = 0;
                memory.external_seen = false;
                memory.retrigger_delayed = false;
            }
        }
        // Check for external clock rising edge
        let level = voice_cv(io.inputs[0], io.out, i);
        let clock_trigger = level > 0.5 && memory.previous <= 0.5;
        memory.previous = level;

        // Internal clock or external
        let advance = if external {
            if clock_trigger {
                if memory.external_seen {
                    memory.external_period = memory.external_elapsed.saturating_add(1);
                }
                memory.external_seen = true;
                memory.external_elapsed = 0;
                memory.retrigger_delayed = memory.gate_high;
                true
            } else {
                if memory.external_seen {
                    memory.external_elapsed = memory.external_elapsed.saturating_add(1);
                }
                false
            }
        } else {
            // Integrate fractional step phase so tempo changes and ramps preserve remaining phase.
            let swing_factor = if memory.next_step % 2 == 1 {
                1.0 + swing_amount
            } else {
                1.0
            };
            let step_len = (samples_per_step * swing_factor).max(1.0);
            memory.sample_counter += 1.0 / step_len;
            if memory.sample_counter >= 1.0 - 1e-9 {
                memory.sample_counter = (memory.sample_counter - 1.0).max(0.0);
                true
            } else {
                false
            }
        };

        if advance && steps > 0 {
            let step = memory.next_step % steps;
            memory.current_step = step;
            memory.next_step = (step + 1) % steps;
            memory.gate_active = pattern[step];
        }

        // Gate output (~50% duty cycle; under external clock use exact integer sample counts so
        // very long intervals never lose precision past 2^24 samples, follow the input pulse before
        // a period is measured, and insert a 1-sample low break on sudden speedups or retriggers).
        let gate_on = if external {
            if !memory.gate_active {
                false
            } else if memory.external_period > 0 {
                let width = (memory.external_period / 2).max(1);
                if memory.retrigger_delayed {
                    memory.external_elapsed >= 1 && memory.external_elapsed <= width
                } else {
                    memory.external_elapsed < width
                }
            } else {
                #[allow(clippy::cast_possible_truncation)]
                let half_step = (samples_per_step * 0.5).max(1.0) as u32;
                if memory.retrigger_delayed {
                    memory.external_elapsed >= 1
                        && (memory.external_elapsed == 1
                            || (level > 0.5 && memory.external_elapsed <= half_step))
                } else {
                    level > 0.5 && memory.external_elapsed < half_step
                }
            }
        } else {
            memory.gate_active && (memory.sample_counter < 0.5)
        };
        memory.gate_high = gate_on;
        io.out[i] = if gate_on { 1.0 } else { 0.0 };

        // Accent: stronger on downbeat (step 0) and every 4th pulse
        let accent = if gate_on && memory.current_step.is_multiple_of(4) {
            1.0
        } else if gate_on {
            0.6
        } else {
            0.0
        };
        if let Some(aux) = &mut io.auxiliary[0]
            && let Some(v) = aux.get_mut(i)
        {
            *v = accent;
        }
    }
}

/// Render the RandomGates clock and its two signal outputs.
pub fn random_gates(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let (PreparedNode::RandomGates { settings, rate }, NodeState::RandomGates(memory)) =
        (prepared, state)
    else {
        return;
    };
    let rate_f64 = f64::from(rate.as_f32());
    let base_samples_per_step = rate_f64 * 60.0 / settings.tempo.as_f64().max(20.0) / 4.0;
    let external = !matches!(io.inputs[0], InputBuffer::Unpatched);
    let mut next = 0;
    let eff_density = settings.density.as_f32();
    let eff_burst = settings.burst.as_f32();
    for i in 0..io.out.len() {
        let samples_per_step = io
            .timeline
            .beat_period(i, rate.as_f32())
            .map_or(base_samples_per_step, |period| {
                (rate_f64 * period / 4.0).max(1.0)
            });
        let gate_samples = settings.gate_len.as_f32() * (samples_per_step as f32) * 0.9 + 10.0;
        while let Some(event) = voice_control(io.controls, &mut next, i) {
            if event.control == ControlIndex::RESET {
                *memory = crate::voice::RandomGatesState {
                    initial_seed: memory.initial_seed,
                    rng_state: memory.initial_seed,
                    ..Default::default()
                };
            } else if event.control == SAMPLER_TRIGGER && event.value.as_f32() > 0.0 {
                memory.step_counter = 0.0;
                memory.gate_active = false;
                memory.gate_remaining = 0.0;
                memory.burst_remaining = 0;
                memory.rng_state = memory.initial_seed;
            }
        }
        // Clock detection
        let level = voice_cv(io.inputs[0], io.out, i);
        let clock_trigger = level > 0.5 && memory.previous <= 0.5;
        memory.previous = level;

        let advance = if external {
            if clock_trigger {
                memory.step_counter = 0.0;
                true
            } else {
                false
            }
        } else {
            memory.step_counter += 1.0 / samples_per_step.max(1.0);
            if memory.step_counter >= 1.0 - 1e-9 {
                memory.step_counter = (memory.step_counter - 1.0).max(0.0);
                true
            } else {
                false
            }
        };

        if advance {
            // Handle burst mode
            if memory.burst_remaining > 0 {
                memory.burst_remaining -= 1;
                memory.gate_active = true;
                memory.gate_remaining = gate_samples;
                memory.cv_value = NormalizedValue::saturating(clock_random(&mut memory.rng_state));
            } else {
                // Normal density check
                let trigger = clock_random(&mut memory.rng_state) < eff_density;
                if trigger {
                    memory.gate_active = true;
                    memory.gate_remaining = gate_samples;
                    memory.cv_value =
                        NormalizedValue::saturating(clock_random(&mut memory.rng_state));

                    // Check for burst
                    if clock_random(&mut memory.rng_state) < eff_burst {
                        memory.burst_remaining =
                            2 + (clock_random(&mut memory.rng_state) * 3.0) as u8; // 2-4 burst gates
                    }
                }
            }
        }

        // Decay gate
        if memory.gate_remaining > 0.0 {
            memory.gate_remaining -= 1.0;
            memory.gate_active = memory.gate_remaining > 0.0;
        } else {
            memory.gate_active = false;
        }

        io.out[i] = if memory.gate_active { 1.0 } else { 0.0 };
        if let Some(aux) = &mut io.auxiliary[0]
            && let Some(v) = aux.get_mut(i)
        {
            *v = memory.cv_value.as_f32();
        }
    }
}

/// Render the TuringMachine clock and its two signal outputs.
pub fn turing_machine(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let (PreparedNode::TuringMachine { settings, rate }, NodeState::TuringMachine(memory)) =
        (prepared, state)
    else {
        return;
    };
    let rate_f64 = f64::from(rate.as_f32());
    let base_samples_per_step = rate_f64 * 60.0 / settings.tempo.as_f64().max(20.0) / 4.0;
    let external = !matches!(io.inputs[0], InputBuffer::Unpatched);
    let mut next = 0;
    let eff_mutation = settings.mutation.as_f32();
    let eff_range = settings.range.as_f32();
    for i in 0..io.out.len() {
        let samples_per_step = io
            .timeline
            .beat_period(i, rate.as_f32())
            .map_or(base_samples_per_step, |period| {
                (rate_f64 * period / 4.0).max(1.0)
            });
        while let Some(event) = voice_control(io.controls, &mut next, i) {
            if event.control == ControlIndex::RESET {
                *memory = Default::default();
            } else if event.control == SAMPLER_TRIGGER && event.value.as_f32() > 0.0 {
                memory.step_counter = 0.0;
                memory.gate_active = false;
                memory.external_elapsed = 0;
                memory.external_period = 0;
                memory.external_seen = false;
                memory.retrigger_delayed = false;
            }
        }
        // Clock detection
        let level = voice_cv(io.inputs[0], io.out, i);
        let clock_trigger = level > 0.5 && memory.previous <= 0.5;
        memory.previous = level;

        let advance = if external {
            if clock_trigger {
                if memory.external_seen {
                    memory.external_period = memory.external_elapsed.saturating_add(1);
                }
                memory.external_seen = true;
                memory.external_elapsed = 0;
                memory.retrigger_delayed = memory.gate_high;
                true
            } else {
                if memory.external_seen {
                    memory.external_elapsed = memory.external_elapsed.saturating_add(1);
                }
                false
            }
        } else {
            memory.step_counter += 1.0 / samples_per_step.max(1.0);
            if memory.step_counter >= 1.0 - 1e-9 {
                memory.step_counter = (memory.step_counter - 1.0).max(0.0);
                true
            } else {
                false
            }
        };

        if advance {
            memory.step(*settings, eff_mutation, eff_range);
        }

        // Gate: short pulse on step (under external clock use exact integer sample counts so
        // very long intervals never lose precision past 2^24 samples, follow input pulse before
        // a period is measured, and insert a 1-sample low break on sudden speedups or retriggers).
        let gate_on = if external {
            if !memory.gate_active {
                false
            } else if memory.external_period > 0 {
                let width = (memory.external_period / 2).max(1);
                if memory.retrigger_delayed {
                    memory.external_elapsed >= 1 && memory.external_elapsed <= width
                } else {
                    memory.external_elapsed < width
                }
            } else {
                #[allow(clippy::cast_possible_truncation)]
                let half_step = (samples_per_step * 0.5).max(1.0) as u32;
                if memory.retrigger_delayed {
                    memory.external_elapsed >= 1
                        && (memory.external_elapsed == 1
                            || (level > 0.5 && memory.external_elapsed <= half_step))
                } else {
                    level > 0.5 && memory.external_elapsed < half_step
                }
            }
        } else {
            memory.gate_active && (memory.step_counter < 0.5)
        };
        memory.gate_high = gate_on;
        if let Some(aux) = &mut io.auxiliary[0]
            && let Some(v) = aux.get_mut(i)
        {
            *v = if gate_on { 1.0 } else { 0.0 };
        }

        // Pitch CV (constant until next step)
        io.out[i] = memory.current_cv.as_f32();
    }
}

fn quantize_register(semitones: f32, intervals: &[u8]) -> f32 {
    if intervals.is_empty() {
        return 0.0;
    }
    let octave = (semitones / 12.0).floor();
    let note_in_octave = semitones - octave * 12.0;

    let mut closest = intervals[0];
    let mut min_dist = f32::MAX;
    for &interval in intervals {
        let dist = (note_in_octave - interval as f32).abs();
        if dist < min_dist {
            min_dist = dist;
            closest = interval;
        }
    }
    (octave * 12.0 + closest as f32) / 12.0
}

/// Each prepared grain record holds playback state and its stereo gains.
pub fn granular_osc(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let (
        PreparedNode::GranularOsc {
            settings,
            rate,
            glide,
        },
        NodeState::GranularOsc(s),
    ) = (prepared, state)
    else {
        return;
    };
    let len = crate::voice::grain_table_samples(rate.as_f32());
    if len < 32 || io.history.len() != len + crate::voice::GRAIN_POOL_SAMPLES {
        io.out.fill(0.0);
        return;
    }
    let (table, slots) = io.history.split_at_mut(len);
    let grains = slots
        .as_chunks_mut::<{ crate::voice::GRAIN_RECORD_SAMPLES }>()
        .0;
    let size = (settings.grain_size.as_f32() * 0.001 * rate.as_f32()) as usize;
    let length = size.max(16).min(len / 2) as f32;
    let mut next = 0;
    for i in 0..io.out.len() {
        while let Some(event) = voice_control(io.controls, &mut next, i) {
            if event.control == ControlIndex::RESET {
                *s = Default::default();
                grains.fill([0.0; crate::voice::GRAIN_RECORD_SAMPLES]);
            }
            if event.control == SAMPLER_PITCH {
                s.pitch = event.value.into_frequency();
                s.glide.set_target(s.pitch, *glide);
            }
            if event.control == SAMPLER_TRIGGER && event.value.as_f32() > 0.0 {
                s.playhead = 0.0;
                s.next = 0.0;
            }
        }
        let glided_pitch =
            s.glide
                .next_sample_articulated(s.pitch, *glide, io.timeline.pitch_sample(i));
        let playback = f64::from(
            dsp_math::apply_cv(
                glided_pitch,
                dsp_math::PitchCvOctaves::saturating(voice_cv(io.inputs[0], io.out, i)),
            )
            .as_f32(),
        ) / 110.0;
        s.next -= 1.0;
        if s.next <= 0.0 {
            for grain in &mut *grains {
                if grain[2] != 0.0 {
                    continue;
                }
                let position = (settings.position.as_f32() + voice_cv(io.inputs[1], io.out, i))
                    .clamp(0.0, 1.0);
                let start_f64 = (s.playhead
                    + f64::from(
                        position
                            + (clock_random(&mut s.rng) * 2.0 - 1.0)
                                * settings.pos_spread.as_f32()
                                * 0.5,
                    ) * len as f64)
                    .rem_euclid(len as f64);
                let start_int = start_f64.floor();
                let start_frac = (start_f64 - start_int) as f32;
                let semitones = (clock_random(&mut s.rng) * 2.0 - 1.0)
                    * (settings.pitch_spread.as_f32() * 24.0);
                let pan = (2.0 * clock_random(&mut s.rng) - 1.0) * settings.pan_spread.as_f32();
                let (right, left) = ((pan + 1.0) * std::f32::consts::FRAC_PI_4).sin_cos();
                *grain = [
                    start_int as f32,
                    0.0,
                    length,
                    crate::voice::grain_pitch_ratio(semitones),
                    left,
                    right,
                    start_frac,
                ];
                break;
            }
            let density =
                (settings.density.as_f32() + voice_cv(io.inputs[2], io.out, i)).clamp(0.0, 1.0);
            s.next = (s.next + rate.as_f32() / (1.0 + density * 99.0)).max(1.0);
        }
        let nyquist = f64::from(rate.as_f32()) * 0.5;
        let is_noise = settings.source == crate::voice::GrainSource::Noise;
        let mut left = 0.0;
        let mut right = 0.0;
        for g in &mut *grains {
            if g[1] >= g[2] {
                g[2] = 0.0;
                continue;
            }
            let step = playback * f64::from(g[3]);
            // Suppress periodic-source grains whose effective playback fundamental (`110 Hz * step`)
            // reaches or exceeds Nyquist under extended pitch CV / pitch spread so they do not alias
            // back into the audible band. Noise tables have no 110 Hz fundamental and remain active.
            if is_noise || 110.0 * step < nyquist {
                let t = g[1] / g[2];
                let env = match settings.window {
                    crate::voice::GrainWindow::Hann => {
                        0.5 * (1.0 - (t * std::f32::consts::TAU).cos())
                    }
                    crate::voice::GrainWindow::Gaussian => {
                        let x = (t - 0.5) / 0.4;
                        (-0.5 * x * x).exp()
                    }
                    crate::voice::GrainWindow::Trapezoid => {
                        if t < 0.1 {
                            t / 0.1
                        } else if t > 0.9 {
                            (1.0 - t) / 0.1
                        } else {
                            1.0
                        }
                    }
                };
                let index = (g[0].rem_euclid(len as f32) as usize).min(len - 1);
                let frac = g[6].clamp(0.0, 1.0);
                let sample =
                    (table[index] + (table[(index + 1) % len] - table[index]) * frac) * env;
                left += sample * g[4];
                right += sample * g[5];
            }
            let next_frac = f64::from(g[6]) + step;
            let whole = next_frac.floor();
            g[0] = (f64::from(g[0]) + whole).rem_euclid(len as f64) as f32;
            g[6] = (next_frac - whole) as f32;
            g[1] += 1.0;
        }
        let left = finite_audio(left * settings.level.as_f32());
        let right = finite_audio(right * settings.level.as_f32());
        io.out[i] = left * 0.5 + right * 0.5;
        for (port, sample) in io.auxiliary[..2].iter_mut().zip([left, right]) {
            if let Some(output) = port.as_deref_mut().and_then(|buffer| buffer.get_mut(i)) {
                *output = sample;
            }
        }
        if !settings.freeze {
            s.playhead = (s.playhead + playback).rem_euclid(len as f64);
        }
    }
}

pub fn vocal_tract(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let (
        PreparedNode::VocalTract {
            settings,
            rate,
            glide,
            aa_stages,
        },
        NodeState::VocalTract(s),
    ) = (prepared, state)
    else {
        return;
    };
    let Some(mut tube) = crate::voice::tract::Tube::borrow(io.history, *settings) else {
        io.out.fill(0.0);
        return;
    };
    let mut next = 0;
    for i in 0..io.out.len() {
        while let Some(event) = voice_control(io.controls, &mut next, i) {
            if event.control == ControlIndex::RESET {
                *s = Default::default();
                tube.reset();
            }
            if event.control == SAMPLER_PITCH {
                s.pitch = event.value.into_frequency();
                s.glide.set_target(s.pitch, *glide);
            }
            if event.control == SAMPLER_TRIGGER && event.value.as_f32() > 0.0 {
                s.start();
                tube.reset();
            }
        }
        let glided_pitch =
            s.glide
                .next_sample_articulated(s.pitch, *glide, io.timeline.pitch_sample(i));
        if !s.playing {
            io.out[i] = 0.0;
            continue;
        }
        let cv = [
            voice_cv(io.inputs[0], io.out, i),
            voice_cv(io.inputs[1], io.out, i),
            voice_cv(io.inputs[2], io.out, i),
        ];
        io.out[i] =
            rational_tanh(tube.sample(s, *settings, *rate, *aa_stages, glided_pitch.as_f32(), cv));
    }
}

/// Render binaural direct sound and six first-order reflections.
pub fn spatial_panner(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let (PreparedNode::SpatialPanner { settings, rate }, NodeState::SpatialPanner(s)) =
        (prepared, state)
    else {
        return;
    };
    if io.history.len() != crate::voice::spatial::HISTORY {
        clear_voice_outputs(io);
        return;
    }
    let cv_patched = !matches!(io.inputs[1], InputBuffer::Unpatched)
        || !matches!(io.inputs[2], InputBuffer::Unpatched)
        || !matches!(io.inputs[3], InputBuffer::Unpatched)
        || !matches!(io.inputs[4], InputBuffer::Unpatched);
    let mut next = 0;
    for i in 0..io.out.len() {
        let mut update = i == 0 || cv_patched;
        while let Some(event) = voice_control(io.controls, &mut next, i) {
            if event.control == ControlIndex::RESET {
                *s = Default::default();
                io.history.fill(0.0);
                update = true;
            }
        }
        if update {
            s.update(
                *settings,
                *rate,
                [
                    voice_cv(io.inputs[1], io.out, i),
                    voice_cv(io.inputs[2], io.out, i),
                    voice_cv(io.inputs[3], io.out, i),
                    voice_cv(io.inputs[4], io.out, i),
                ],
            );
        }
        let input = stage_input(io.inputs[0], io.out, i);
        let (left, right) = s.process(
            if input.is_finite() { input } else { 0.0 },
            io.history,
            *settings,
        );
        io.out[i] = left;
        if let Some(aux) = &mut io.auxiliary[0]
            && let Some(v) = aux.get_mut(i)
        {
            *v = right;
        }
    }
}

fn choir(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    use crate::voice::choir::Source;
    let (source, s, rate, glide) = match (prepared, state) {
        (
            PreparedNode::Fof {
                settings,
                rate,
                glide,
            },
            NodeState::Fof(s),
        ) => (Source::Grains(*settings), s, *rate, *glide),
        (
            PreparedNode::VoiceSynth {
                settings,
                rate,
                glide,
            },
            NodeState::VoiceSynth(s),
        ) => (Source::Filters(*settings), s, *rate, *glide),
        _ => return,
    };
    if io.history.len() != history_frames(prepared) {
        clear_voice_outputs(io);
        return;
    }
    let mut next = 0;
    for i in 0..io.out.len() {
        let mut start = i == 0;
        while let Some(event) = voice_control(io.controls, &mut next, i) {
            if event.control == ControlIndex::RESET {
                *s = Default::default();
                io.history.fill(0.0);
            }
            if event.control == SAMPLER_PITCH {
                s.pitch = event.value.into_frequency();
                s.glide.set_target(s.pitch, glide);
                start = true;
            }
            if event.control == SAMPLER_TRIGGER && event.value.as_f32() > 0.0 {
                source.start(s, io.history, rate);
                start = true;
            }
        }
        let cv = [
            voice_cv(io.inputs[0], io.out, i),
            voice_cv(io.inputs[1], io.out, i),
            voice_cv(io.inputs[2], io.out, i),
        ];
        let [mono, left, right] = source.sample(
            s,
            io.history,
            rate,
            crate::voice::choir::ChoirSampleInputs {
                glide,
                pitch_articulation: io.timeline.pitch_sample(i),
                cv,
                block_start: start,
                connected: [
                    !matches!(io.inputs[0], InputBuffer::Unpatched),
                    !matches!(io.inputs[1], InputBuffer::Unpatched),
                ],
            },
        );
        io.out[i] = mono;
        for (ch, v) in [left, right].iter().copied().enumerate() {
            if let Some(aux) = &mut io.auxiliary[ch]
                && let Some(slot) = aux.get_mut(i)
            {
                *slot = v;
            }
        }
    }
}

pub fn sid_oscillator(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let (
        PreparedNode::SidOscillator {
            settings,
            rate,
            glide,
        },
        NodeState::SidOscillator(s),
    ) = (prepared, state)
    else {
        return;
    };
    let authored_width = settings.pw_reg.as_normalized().as_f32();
    let width = control_at(io.timeline.rate.ramp(io.ramps, 0), 0, authored_width);
    let mut chip = crate::voice::sid::Chip {
        s,
        settings,
        pulse_width: crate::voice::SidPulseWidthRegister::from_normalized(
            NormalizedValue::saturating(width),
        ),
    };
    let mut next = 0;
    let connected = std::array::from_fn(|p| !matches!(io.inputs[p], InputBuffer::Unpatched));
    for i in 0..io.out.len() {
        while let Some(event) = voice_control(io.controls, &mut next, i) {
            if event.control == ControlIndex::RESET {
                *chip.s = crate::voice::SidOscillatorState::initial(*settings);
            }
            if event.control == SAMPLER_PITCH {
                let hz = event.value.into_frequency();
                chip.s.glide.set_target(hz, *glide);
                if (glide.is_snap() && !io.timeline.has_pitch_articulation()) || hz.as_f32() <= 0.0
                {
                    chip.pitch(hz);
                }
            }
            if event.control == SAMPLER_TRIGGER && event.value.as_f32() > 0.0 {
                chip.s.trigger();
            }
        }
        if (!glide.is_snap() || chip.s.glide.is_moving() || io.timeline.has_pitch_articulation())
            && chip.s.glide.is_initialized()
        {
            let hz = chip.s.glide.next_sample_articulated(
                chip.s.glide.target_hz(),
                *glide,
                io.timeline.pitch_sample(i),
            );
            chip.pitch(hz);
        }
        let inputs = std::array::from_fn(|p| voice_cv(io.inputs[p], io.out, i));
        let (audio, msb) = chip.frame(*rate, inputs, connected, i + 1 == io.out.len());
        io.out[i] = audio;
        if let Some(aux) = &mut io.auxiliary[0]
            && let Some(sample) = aux.get_mut(i)
        {
            *sample = msb;
        }
    }
}

/// Render the fof voice.
pub fn fof(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    choir(prepared, state, io);
}

/// Render the voice synth voice.
pub fn voice_synth(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    choir(prepared, state, io);
}

/// Whether a monotone per-quantum parameter ramp holds one constant bit pattern.
#[inline]
fn ramp_is_constant(ramp: &[f32]) -> bool {
    match (ramp.first(), ramp.last()) {
        (Some(&first), Some(&last)) => first.to_bits() == last.to_bits(),
        _ => true,
    }
}

/// Render the native multi-waveform oscillator voice.
pub fn oscillator(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let (PreparedNode::Oscillator(prepared), NodeState::Oscillator(s)) = (prepared, state) else {
        return;
    };
    let levels = io.timeline.rate.ramp(io.ramps, 0);
    let authored_detune = prepared.settings.unison_detune.as_f32();
    let detune = control_at(io.timeline.rate.ramp(io.ramps, 1), 0, authored_detune);
    let moved;
    let unison_ratios = if detune.to_bits() == authored_detune.to_bits() {
        &prepared.unison_detune_ratios
    } else {
        moved = prepared.detuned_ratios(detune);
        &moved
    };
    let mut mod_unpatched = true;
    for port in 0..9 {
        if !matches!(io.inputs[port], InputBuffer::Unpatched) {
            mod_unpatched = false;
            break;
        }
    }
    if io.controls.is_empty()
        && s.glide.is_settled(prepared.glide)
        && mod_unpatched
        && !io.timeline.has_pitch_articulation()
    {
        let (aux0, rest) = io.auxiliary.split_at_mut(1);
        let (aux1, rest2) = rest.split_at_mut(1);
        s.render_static_block(
            prepared,
            unison_ratios,
            levels,
            crate::voice::oscillator::OscillatorBlockOutputs {
                mono: io.out,
                left: aux0[0].as_deref_mut(),
                right: aux1[0].as_deref_mut(),
                phase: rest2[0].as_deref_mut(),
            },
        );
        return;
    }
    let pwm_connected = !matches!(io.inputs[2], InputBuffer::Unpatched)
        || !matches!(io.inputs[7], InputBuffer::Unpatched);
    let sync_connected = !matches!(io.inputs[4], InputBuffer::Unpatched);
    let authored_level = prepared.settings.level.as_f32();
    let mut next = 0;
    for i in 0..io.out.len() {
        while let Some(event) = voice_control(io.controls, &mut next, i) {
            if event.control == ControlIndex::RESET {
                *s = crate::voice::OscillatorState::initial(prepared.settings);
            }
            if event.control == SAMPLER_PITCH {
                s.pitch = event.value.into_frequency();
                s.glide.set_target(s.pitch, prepared.glide);
            }
            if event.control == SAMPLER_TRIGGER && event.value.as_f32() > 0.0 {
                s.trigger(prepared.settings);
            }
        }
        let fm = voice_cv(io.inputs[0], io.out, i) + voice_cv(io.inputs[5], io.out, i);
        let pm = voice_cv(io.inputs[1], io.out, i) + voice_cv(io.inputs[6], io.out, i);
        let pwm = voice_cv(io.inputs[2], io.out, i) + voice_cv(io.inputs[7], io.out, i);
        let cross_mod = voice_cv(io.inputs[3], io.out, i) + voice_cv(io.inputs[8], io.out, i);
        let sync = voice_cv(io.inputs[4], io.out, i);
        let level = control_at(levels, i, authored_level);
        let [mono, left, right, raw_phase] = s.frame(
            prepared,
            crate::voice::oscillator::OscillatorFrameInputs {
                fm,
                pm,
                pwm,
                pwm_connected,
                cross_mod,
                sync,
                sync_connected,
                level: Some(level),
                unison_ratios: Some(unison_ratios),
                pitch_articulation: io.timeline.pitch_sample(i),
            },
        );
        io.out[i] = mono;
        if let Some(aux) = &mut io.auxiliary[0]
            && let Some(slot) = aux.get_mut(i)
        {
            *slot = left;
        }
        if let Some(aux) = &mut io.auxiliary[1]
            && let Some(slot) = aux.get_mut(i)
        {
            *slot = right;
        }
        if let Some(aux) = &mut io.auxiliary[2]
            && let Some(slot) = aux.get_mut(i)
        {
            *slot = raw_phase;
        }
    }
}

/// Extract a constant CV value when a control input is unpatched or holds one constant
/// finite/bit-identical sample across the quantum.
#[inline]
fn constant_voice_cv(buffer: InputBuffer<'_>, frames: usize) -> Option<f32> {
    match buffer {
        InputBuffer::Unpatched => Some(0.0),
        InputBuffer::Patched(values) => {
            if values.len() < frames {
                return None;
            }
            let first = values.first().copied().unwrap_or(0.0);
            let bits = first.to_bits();
            for index in 1..frames {
                if values.get(index).copied().unwrap_or(0.0).to_bits() != bits {
                    return None;
                }
            }
            Some(if first.is_finite() { first } else { 0.0 })
        }
        InputBuffer::InPlace => None,
    }
}

/// Render the native multimode and character filter voice.
pub fn multimode_filter(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let (PreparedNode::MultimodeFilter(prepared), NodeState::MultimodeFilter(s)) =
        (prepared, state)
    else {
        return;
    };
    let (cutoffs, resonances) = (
        io.timeline.rate.ramp(io.ramps, 0),
        io.timeline.rate.ramp(io.ramps, 1),
    );
    let frames = io.out.len();
    if io.controls.is_empty()
        && !io.timeline.has_pitch_articulation()
        && ramp_is_constant(cutoffs)
        && ramp_is_constant(resonances)
        && let (Some(cutoff_cv), Some(res_cv)) = (
            constant_voice_cv(io.inputs[1], frames),
            constant_voice_cv(io.inputs[2], frames),
        )
    {
        let cutoff_hz = control_at(cutoffs, 0, prepared.settings().cutoff.as_f32());
        let resonance = control_at(resonances, 0, prepared.settings().resonance.as_f32());
        let src = match io.inputs[0] {
            InputBuffer::Patched(buf) => Some(buf),
            InputBuffer::InPlace => None,
            InputBuffer::Unpatched => Some(&[][..]),
        };
        s.render_static_block(
            prepared,
            crate::voice::filter::StaticFilterControls {
                cutoff_hz,
                resonance,
                cutoff_cv,
                res_cv,
            },
            src,
            io.out,
        );
        s.flush_subnormals();
        return;
    }
    let mut next = 0;
    for i in 0..io.out.len() {
        while let Some(event) = voice_control(io.controls, &mut next, i) {
            if event.control == ControlIndex::RESET {
                s.reset();
            }
            if event.control == SAMPLER_VELOCITY {
                s.set_velocity(
                    prepared.settings().velocity_sensitivity,
                    Velocity::saturating(event.value.as_f32()),
                );
            }
            if event.control == KEYBOARD_KEY {
                s.set_normalized_key(event.value.as_f32());
            }
        }
        let input = stage_input(io.inputs[0], io.out, i);
        let cutoff_cv = voice_cv(io.inputs[1], io.out, i);
        let res_cv = voice_cv(io.inputs[2], io.out, i);
        let cutoff_hz = control_at(cutoffs, i, prepared.settings().cutoff.as_f32());
        let resonance = control_at(resonances, i, prepared.settings().resonance.as_f32());
        io.out[i] = s.frame(
            prepared,
            crate::voice::filter::MultimodeFilterFrameInputs {
                input,
                cutoff_hz,
                resonance,
                cutoff_cv,
                res_cv,
                glide_semitones: io
                    .timeline
                    .pitch_sample(i)
                    .map_or(0.0, |sample| sample.filter_glide_semitones),
            },
        );
    }
    s.flush_subnormals();
}

fn clear_voice_outputs(io: &mut NodeIo<'_>) {
    io.out.fill(0.0);
    for outlet in io.auxiliary.iter_mut().flatten() {
        outlet.fill(0.0);
    }
}

/// Sample-continuous noise with per-voice reproducible colour history.
pub fn noise(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let (
        PreparedNode::Noise {
            settings,
            rate,
            brown_pole,
            brown_gain,
        },
        NodeState::Noise(memory),
    ) = (prepared, state)
    else {
        return;
    };
    let mut next = 0;
    for frame in 0..io.out.len() {
        while let Some(event) = voice_control(io.controls, &mut next, frame) {
            if event.control == ControlIndex::RESET {
                memory.reset();
            }
        }
        let gain =
            finite_audio(settings.level.as_f32() + voice_cv(io.inputs[0], io.out, frame)).max(0.0);
        io.out[frame] =
            gain * memory.sample(settings.color, rate.as_f32(), *brown_pole, *brown_gain);
    }
}

fn finite_audio(sample: f32) -> f32 {
    if sample.is_nan() {
        0.0
    } else if sample.is_infinite() {
        f32::MAX.copysign(sample)
    } else {
        sample
    }
}

/// Sum up to eight audio or control channels with per-channel and master gain,
/// applying optional `tanh` soft-limiting when `limiter_enabled` is set.
pub fn mixer(prepared: &PreparedNode, _: &mut NodeState, io: &mut NodeIo<'_>) {
    let PreparedNode::Mixer { settings } = prepared else {
        return;
    };
    if settings.mute {
        io.out.fill(0.0);
        return;
    }
    let master = f64::from(settings.master.as_f32());
    let mut patched: [(&[f32], f64); 8] = [(&[], 0.0); 8];
    let mut count = 0_usize;
    let mut has_in_place = false;
    for (port, gain) in settings.input_levels.iter().enumerate() {
        match io.inputs[port] {
            InputBuffer::Patched(buf) => {
                patched[count] = (buf, f64::from(gain.as_f32()));
                count += 1;
            }
            InputBuffer::InPlace => {
                has_in_place = true;
                break;
            }
            InputBuffer::Unpatched => {}
        }
    }
    if !has_in_place {
        let active = &patched[..count];
        for (frame, dst) in io.out.iter_mut().enumerate() {
            let mut sum = 0.0_f64;
            for &(buf, gain) in active {
                let raw = buf.get(frame).copied().unwrap_or(0.0);
                let val = if raw.is_finite() { raw } else { 0.0 };
                sum += f64::from(val) * gain;
            }
            let output = sum * master;
            *dst = if settings.limiter_enabled {
                if output == 0.0 {
                    output as f32
                } else {
                    output.tanh() as f32
                }
            } else {
                finite_audio(output as f32)
            };
        }
        return;
    }
    for frame in 0..io.out.len() {
        let mut sum = 0.0_f64;
        for (port, gain) in settings.input_levels.iter().enumerate() {
            sum += f64::from(voice_cv(io.inputs[port], io.out, frame)) * f64::from(gain.as_f32());
        }
        let output = sum * master;
        io.out[frame] = if settings.limiter_enabled {
            if output == 0.0 {
                output as f32
            } else {
                output.tanh() as f32
            }
        } else {
            finite_audio(output as f32)
        };
    }
}

pub fn wavetable(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let (
        PreparedNode::Wavetable {
            settings,
            rate,
            glide,
            transpose,
        },
        NodeState::Wavetable(memory),
    ) = (prepared, state)
    else {
        return;
    };
    let mut next = 0;
    for frame in 0..io.out.len() {
        while let Some(event) = voice_control(io.controls, &mut next, frame) {
            if event.control == ControlIndex::RESET {
                *memory = Default::default();
            }
            if event.control == SAMPLER_PITCH {
                memory.pitch = event.value.into_frequency();
                memory.glide.set_target(memory.pitch, *glide);
            }
            if event.control == SAMPLER_TRIGGER && event.value.as_f32() > 0.0 {
                memory.phase = crate::dsp::Phase::ZERO;
                memory.phase_sub = 0.0;
            }
        }
        let pitch = memory.glide.next_sample_articulated(
            memory.pitch,
            *glide,
            io.timeline.pitch_sample(frame),
        );
        let fm = dsp_math::PitchCvOctaves::saturating(voice_cv(io.inputs[0], io.out, frame));
        let frequency = dsp_math::apply_cv(pitch, fm).as_f32() * transpose.as_f32();
        let position = settings.position.as_f32() + voice_cv(io.inputs[1], io.out, frame);
        io.out[frame] = if frequency >= rate.as_f32() * 0.5 {
            0.0
        } else {
            settings.level.as_f32()
                * crate::voice::wavetable::read(io.history, memory.phase.as_f32(), position)
        };
        let dt = (frequency / rate.as_f32()).clamp(0.0, 0.499);
        if dt < 1e-5 || memory.phase_sub != 0.0 {
            advance_phase_compensated(&mut memory.phase, &mut memory.phase_sub, dt);
        } else {
            memory.phase = memory.phase.advance_fract(dt);
        }
    }
}

pub fn mseg(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let (PreparedNode::Mseg { settings }, NodeState::Mseg(memory)) = (prepared, state) else {
        return;
    };
    let mut next = 0;
    for frame in 0..io.out.len() {
        let mut restart = false;
        while let Some(event) = voice_control(io.controls, &mut next, frame) {
            if event.control == ControlIndex::RESET {
                *memory = Default::default();
            }
            if event.control == SAMPLER_TRIGGER {
                memory.note_gate = event.value.as_f32() > 0.0;
                restart = memory.note_gate;
            }
        }
        let external = !matches!(io.inputs[0], InputBuffer::Unpatched);
        let gate = if external {
            voice_cv(io.inputs[0], io.out, frame) > 0.5
        } else {
            memory.note_gate
        };
        let trigger = voice_cv(io.inputs[1], io.out, frame) > 0.5;
        memory.update_gate(
            gate,
            (!external && restart) || (trigger && !memory.previous_trigger),
            settings,
        );
        memory.previous_trigger = trigger;
        io.out[frame] = memory.sample(settings);
    }
}

/// Live input aligned to the current quantum and shared by every active voice.
pub fn audio_input(prepared: &PreparedNode, _: &mut NodeState, io: &mut NodeIo<'_>) {
    let PreparedNode::AudioInput { level } = prepared else {
        return;
    };
    for frame in 0..io.out.len() {
        let input = voice_cv(io.inputs[0], io.out, frame);
        io.out[frame] = finite_audio(input * level.as_f32());
    }
}
