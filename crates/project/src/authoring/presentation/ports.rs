//! What each type's sockets are called and what they carry. The socket set is
//! the one a converted project can hold: the V1 constructors' ports, checked
//! against the catalogue, the voice metadata and the owned-patch renderer.
//! A Script has the sockets of its domain.
use super::PortPresentation;

/// `In "key" Signal/Domain "Name" / "Short" "Description" -> "/field";`
/// The optional field is the one the input modulates.
macro_rules! sockets {
    ($($variant:literal {
        $($direction:ident $key:literal $signal:ident / $domain:ident $name:literal / $short:literal
            $description:literal $(-> $field:literal)?;)*
    })*) => {
        &[$(($variant, &[$(PortPresentation {
            key: $key,
            name: $name,
            short_name: $short,
            description: $description,
            direction: sockets!(@direction $direction),
            signal: super::PortType::$signal,
            domain: super::PortValueDomain::$domain,
            parameter: sockets!(@field $($field)?),
        }),*])),*]
    };
    (@direction In) => { super::PortDirection::Input };
    (@direction Out) => { super::PortDirection::Output };
    (@field) => { None };
    (@field $field:literal) => { Some($field) };
}

pub(super) static PORTS: &[(&str, &[PortPresentation])] = sockets! {
    "additive_osc" {
        In "freq_cv" Control/Octaves "Pitch modulation" / "Freq CV"
            "Modulates pitch, in octaves.";
        Out "out" Audio/Audio "Audio output" / "Out"
            "The generated signal.";
    }
    "am_formant" {
        In "pitch_cv" Control/Octaves "Pitch modulation" / "Pitch CV"
            "Modulates pitch, in octaves.";
        In "vowel_cv" Control/Control "Vowel modulation" / "Vowel CV"
            "Modulates the vowel." -> "/vowel";
        Out "out" Audio/Audio "Audio output" / "Out"
            "The generated signal.";
    }
    "amplifier" {
        In "in" Audio/Audio "Audio input" / "In"
            "Signal to process.";
        In "in_l" Audio/Audio "Left input" / "In L"
            "Left channel of the signal to process.";
        In "in_r" Audio/Audio "Right input" / "In R"
            "Right channel of the signal to process.";
        In "cv" Control/Control "Level control" / "CV"
            "Scales the level, as a voltage-controlled amplifier." -> "/level";
        In "pan_cv" Control/Control "Pan modulation" / "Pan CV"
            "Modulates the pan position." -> "/pan";
        Out "out" Audio/Audio "Audio output" / "Out"
            "The processed signal.";
        Out "out_l" Audio/Audio "Left output" / "Out L"
            "Left channel of the result.";
        Out "out_r" Audio/Audio "Right output" / "Out R"
            "Right channel of the result.";
    }
    "audio_input" {
        Out "out" Audio/Audio "Audio output" / "Out"
            "The live input signal.";
    }
    "beat_detector" {
        In "in" Audio/Audio "Audio input" / "In"
            "Signal whose beats are detected.";
        Out "out" Control/Unipolar "Detection envelope" / "Env"
            "Follows the energy the detector listens to.";
        Out "gate" Gate/Gate "Beat gate" / "Gate"
            "Opens on a detected beat. Closes once the hold time has passed and the level has fallen below the release threshold.";
    }
    "body_resonance" {
        In "in" Audio/Audio "Audio input" / "In"
            "Signal to process.";
        Out "out" Audio/Audio "Audio output" / "Out"
            "The processed signal.";
    }
    "chaotic_osc" {
        In "reset" Gate/Gate "Reset" / "Reset"
            "A rising edge restarts the attractor.";
        In "rate_cv" Control/Control "Rate modulation" / "Rate CV"
            "Modulates the rate." -> "/rate";
        Out "out" Control/Bipolar "X output" / "X"
            "The attractor's first coordinate.";
        Out "out_y" Control/Bipolar "Y output" / "Y"
            "The attractor's second coordinate.";
    }
    "audio_utility" {
        In "in_l" Audio/Audio "Left input" / "In L"
            "Left channel of the signal to process.";
        In "in_r" Audio/Audio "Right input" / "In R"
            "Right channel of the signal to process.";
        Out "out_l" Audio/Audio "Left output" / "Out L"
            "Left channel of the result.";
        Out "out_r" Audio/Audio "Right output" / "Out R"
            "Right channel of the result.";
    }
    "comb_filter" {
        In "in" Audio/Audio "Audio input" / "In"
            "Mono audio signal to filter.";
        In "pitch_cv" Control/Control "Pitch modulation" / "Pitch CV"
            "Modulates comb frequency in octaves (V/oct)." -> "/frequency";
        In "feedback_cv" Control/Control "Feedback modulation" / "FB CV"
            "Modulates comb feedback amount." -> "/feedback";
        In "damp_cv" Control/Control "Damping modulation" / "Damp CV"
            "Modulates feedback loop damping." -> "/damping";
        Out "out" Audio/Audio "Audio output" / "Out"
            "Filtered mono audio output.";
    }
    "fm_synth" {
        In "pitch_cv" Control/Control "Pitch modulation" / "Pitch CV"
            "Modulates pitch in octaves (V/oct).";
        In "index_cv" Control/Control "Index modulation" / "Index CV"
            "Modulates overall FM index depth (±4 rad at full scale, scaled by index velocity sensitivity)." -> "/index";
        In "feedback_cv" Control/Control "Feedback modulation" / "FB CV"
            "Modulates Operator 4 self-feedback." -> "/feedback";
        Out "out" Audio/Audio "Audio output" / "Out"
            "Synthesized mono audio output.";
    }
    "attenuverter" {
        In "in" Control/Control "Control input" / "In"
            "Control signal to scale and offset.";
        Out "out" Control/Control "Control output" / "Out"
            "Scaled and offset control signal.";
    }
    "clock_divider" {
        In "clock" Gate/Gate "Clock input" / "Clock"
            "Rising edges advance the divider counter.";
        In "reset" Gate/Gate "Reset input" / "Reset"
            "A rising edge resets the divider phase to zero.";
        Out "out" Gate/Gate "Divided gate" / "Out"
            "Divided clock pulse output.";
    }
    "sample_hold" {
        In "in" Control/Control "Signal input" / "In"
            "External control signal sampled in Input mode.";
        In "trig" Gate/Gate "Trigger input" / "Trig"
            "Rising edge samples in S&H mode; high tracks in T&H mode.";
        Out "out" Control/Control "Held output" / "Out"
            "Sampled and held control signal.";
    }
    "slew_limiter" {
        In "in" Control/Control "Signal input" / "In"
            "Control signal to smooth.";
        In "rise_cv" Control/Control "Rise modulation" / "Rise CV"
            "Modulates rise time." -> "/rise";
        In "fall_cv" Control/Control "Fall modulation" / "Fall CV"
            "Modulates fall time." -> "/fall";
        Out "out" Control/Control "Slewed output" / "Out"
            "Smoothed control signal.";
    }
    "compressor" {
        In "in_l" Audio/Audio "Left input" / "In L"
            "Left channel of the signal to process.";
        In "in_r" Audio/Audio "Right input" / "In R"
            "Right channel of the signal to process.";
        Out "out_l" Audio/Audio "Left output" / "Out L"
            "Left channel of the result.";
        Out "out_r" Audio/Audio "Right output" / "Out R"
            "Right channel of the result.";
    }
    "noise_gate" {
        In "in_l" Audio/Audio "Left input" / "In L"
            "Left channel of the signal to process.";
        In "in_r" Audio/Audio "Right input" / "In R"
            "Right channel of the signal to process.";
        Out "out_l" Audio/Audio "Left output" / "Out L"
            "Left channel of the result.";
        Out "out_r" Audio/Audio "Right output" / "Out R"
            "Right channel of the result.";
    }
    "crossover_splitter" {
        In "in_l" Audio/Audio "Left input" / "In L"
            "Left channel of the signal to process.";
        In "in_r" Audio/Audio "Right input" / "In R"
            "Right channel of the signal to process.";
        Out "out_l" Audio/Audio "Left output" / "Out L"
            "Left channel of the result.";
        Out "out_r" Audio/Audio "Right output" / "Out R"
            "Right channel of the result.";
    }
    "drift_generator" {
        In "rate_cv" Control/Control "Rate modulation" / "Rate CV"
            "Modulates the rate of drift." -> "/rate";
        Out "out" Control/Bipolar "Drift output" / "Out"
            "A slowly wandering value.";
    }
    "envelope" {
        In "gate" Gate/Gate "Gate" / "Gate"
            "Opening starts the envelope; closing starts the release.";
        In "velocity" Control/Unipolar "Velocity" / "Vel"
            "Note velocity, scaled by velocity sensitivity.";
        Out "out" Control/Unipolar "Envelope output" / "Out"
            "The envelope's level.";
    }
    "envelope_follower" {
        In "in" Audio/Audio "Audio input" / "In"
            "Signal whose level is followed.";
        Out "out" Control/Unipolar "Envelope output" / "Out"
            "The followed level.";
    }
    "eq" {
        In "in_l" Audio/Audio "Left input" / "In L"
            "Left channel of the signal to process.";
        In "in_r" Audio/Audio "Right input" / "In R"
            "Right channel of the signal to process.";
        Out "out_l" Audio/Audio "Left output" / "Out L"
            "Left channel of the result.";
        Out "out_r" Audio/Audio "Right output" / "Out R"
            "Right channel of the result.";
    }
    "euclidean" {
        In "clock" Gate/Gate "Clock" / "Clock"
            "Each rising edge advances the pattern one step.";
        Out "gate" Gate/Gate "Gate output" / "Gate"
            "Opens on each pulse of the pattern.";
        Out "accent" Control/Unipolar "Accent output" / "Accent"
            "High on accented pulses.";
    }
    "filter" {
        In "in" Audio/Audio "Audio input" / "In"
            "Signal to filter.";
        In "cutoff_cv" Control/Control "Cutoff modulation" / "Cutoff CV"
            "Modulates the cutoff frequency, scaled by Cutoff CV amount." -> "/cutoff";
        In "res_cv" Control/Control "Resonance modulation" / "Res CV"
            "Modulates the resonance." -> "/resonance";
        Out "out" Audio/Audio "Audio output" / "Out"
            "The filtered signal.";
    }
    "flanger" {
        In "in_l" Audio/Audio "Left input" / "In L"
            "Left channel of the signal to process.";
        In "in_r" Audio/Audio "Right input" / "In R"
            "Right channel of the signal to process.";
        Out "out_l" Audio/Audio "Left output" / "Out L"
            "Left channel of the result.";
        Out "out_r" Audio/Audio "Right output" / "Out R"
            "Right channel of the result.";
    }
    "fof" {
        In "pitch_cv" Control/Semitones "Pitch modulation" / "Pitch CV"
            "Modulates pitch, in semitones.";
        In "vowel_cv" Control/Control "Vowel modulation" / "Vowel CV"
            "Modulates the vowel." -> "/vowel";
        In "breath_cv" Control/Control "Breath modulation" / "Breath CV"
            "Modulates the breathiness." -> "/breathiness";
        Out "out" Audio/Audio "Audio output" / "Out"
            "The generated signal.";
        Out "out_l" Audio/Audio "Left output" / "Out L"
            "Left channel of the generated signal.";
        Out "out_r" Audio/Audio "Right output" / "Out R"
            "Right channel of the generated signal.";
    }
    "fooglers" {
        In "in" Audio/Audio "Excitation input" / "In"
            "Signal that excites the model.";
        Out "out" Audio/Audio "Audio output" / "Out"
            "The generated signal.";
    }
    "formant_filter" {
        In "in" Audio/Audio "Audio input" / "In"
            "Signal to shape.";
        In "vowel_cv" Control/Control "Vowel modulation" / "Vowel CV"
            "Modulates the vowel." -> "/vowel";
        Out "out" Audio/Audio "Audio output" / "Out"
            "The processed signal.";
    }
    "fractal_osc" {
        In "freq_cv" Control/Octaves "Pitch modulation" / "Freq CV"
            "Modulates pitch, in octaves.";
        Out "out_l" Audio/Audio "Left output" / "Out L"
            "Left channel of the generated signal.";
        Out "out_r" Audio/Audio "Right output" / "Out R"
            "Right channel of the generated signal.";
    }
    "frequency_shifter" {
        In "in_l" Audio/Audio "Left input" / "In L"
            "Left channel of the signal to process.";
        In "in_r" Audio/Audio "Right input" / "In R"
            "Right channel of the signal to process.";
        Out "out_l" Audio/Audio "Left output" / "Out L"
            "Left channel of the result.";
        Out "out_r" Audio/Audio "Right output" / "Out R"
            "Right channel of the result.";
    }
    "granular_osc" {
        In "pitch_cv" Control/Octaves "Pitch modulation" / "Pitch CV"
            "Modulates pitch, in octaves.";
        In "pos_cv" Control/Control "Position modulation" / "Pos CV"
            "Modulates where grains start in the source." -> "/position";
        In "density_cv" Control/Control "Density modulation" / "Density CV"
            "Modulates how many grains play." -> "/density";
        Out "out" Audio/Audio "Audio output" / "Out"
            "Arithmetic mean of the left and right grain signals.";
        Out "out_l" Audio/Audio "Left output" / "Out L"
            "Left channel of the grain mix.";
        Out "out_r" Audio/Audio "Right output" / "Out R"
            "Right channel of the grain mix.";
    }
    "keyboard_panner" {
        In "in" Audio/Audio "Audio input" / "In"
            "Mono signal to place in the stereo field.";
        Out "out_l" Audio/Audio "Left output" / "Out L"
            "Left channel of the result.";
        Out "out_r" Audio/Audio "Right output" / "Out R"
            "Right channel of the result.";
    }
    "kinetic_modulator" {
        In "trigger" Gate/Gate "Trigger" / "Trigger"
            "A rising edge restarts the motion.";
        In "duration_cv" Control/Control "Duration modulation" / "Dur CV"
            "Modulates the duration of the motion." -> "/duration";
        Out "out" Control/Control "Motion output" / "Out"
            "The position along the motion.";
    }
    "la_synth" {
        In "in" Audio/Audio "Sustain input" / "In"
            "Signal that follows the attack transient.";
        Out "out" Audio/Audio "Audio output" / "Out"
            "The generated signal.";
    }
    "ladder_filter" {
        In "in" Audio/Audio "Audio input" / "In"
            "Signal to filter.";
        In "cutoff_cv" Control/Control "Cutoff modulation" / "Cutoff CV"
            "Modulates the cutoff frequency." -> "/cutoff";
        Out "out" Audio/Audio "Audio output" / "Out"
            "The filtered signal.";
    }
    "lfo" {
        In "retrigger" Gate/Gate "Retrigger" / "Retrig"
            "With Retrigger on, a rising edge restarts the cycle.";
        In "rate_cv" Control/Control "Rate modulation" / "Rate CV"
            "Modulates the rate." -> "/rate";
        Out "out" Control/Bipolar "Modulation output" / "Out"
            "The waveform, scaled by depth.";
    }
    "math_oscillator" {
        In "fm" Control/Control "Frequency modulation" / "FM"
            "Modulates pitch.";
        In "param_a" Control/Control "Parameter A modulation" / "Mod A"
            "Modulates parameter A." -> "/param_a";
        In "param_b" Control/Control "Parameter B modulation" / "Mod B"
            "Modulates parameter B." -> "/param_b";
        Out "out" Audio/Audio "Audio output" / "Out"
            "The generated signal.";
    }
    "mechanical_noise" {
        In "trigger" Gate/Gate "Trigger" / "Trigger"
            "A rising edge starts a noise burst.";
        In "level_cv" Control/Control "Level modulation" / "Level CV"
            "Modulates the level." -> "/level";
        Out "out" Audio/Audio "Audio output" / "Out"
            "The generated signal.";
    }
    "mixer" {
        In "in1" Audio/Audio "Input 1" / "In 1"
            "Signal for channel 1.";
        In "in2" Audio/Audio "Input 2" / "In 2"
            "Signal for channel 2.";
        In "in3" Audio/Audio "Input 3" / "In 3"
            "Signal for channel 3.";
        In "in4" Audio/Audio "Input 4" / "In 4"
            "Signal for channel 4.";
        In "in5" Audio/Audio "Input 5" / "In 5"
            "Signal for channel 5.";
        In "in6" Audio/Audio "Input 6" / "In 6"
            "Signal for channel 6.";
        In "in7" Audio/Audio "Input 7" / "In 7"
            "Signal for channel 7.";
        In "in8" Audio/Audio "Input 8" / "In 8"
            "Signal for channel 8.";
        Out "out" Audio/Audio "Audio output" / "Out"
            "The mix of all channels.";
    }
    "mseg" {
        In "gate" Gate/Gate "Gate" / "Gate"
            "Opening starts the envelope; closing releases a sustain segment.";
        In "trigger" Gate/Gate "Trigger" / "Trigger"
            "A rising edge restarts the envelope.";
        Out "out" Control/Unipolar "Envelope output" / "Out"
            "The envelope's level.";
    }
    "noise" {
        In "level_cv" Control/Control "Level modulation" / "Level CV"
            "Modulates the level." -> "/level";
        Out "out" Audio/Audio "Audio output" / "Out"
            "The generated signal.";
    }
    "oscillator" {
        In "fm" Control/Control "Frequency modulation" / "FM"
            "Modulates pitch, scaled by FM amount.";
        In "pm" Control/Control "Phase modulation" / "PM"
            "Modulates the phase of the waveform.";
        In "pwm" Control/Control "Pulse width modulation" / "PWM"
            "Modulates the pulse width." -> "/pulse_width";
        In "cross_mod" Control/Control "Cross modulation" / "X-Mod"
            "Modulates frequency, scaled by Cross modulation.";
        In "sync" Audio/Audio "Hard sync" / "Sync"
            "Restarts the waveform when the source wraps at the end of its cycle. Another oscillator's Phase output is the clearest source.";
        Out "out" Audio/Audio "Audio output" / "Out"
            "The waveform, summed to mono.";
        Out "out_l" Audio/Audio "Left output" / "Out L"
            "Left channel of the generated signal.";
        Out "out_r" Audio/Audio "Right output" / "Out R"
            "Right channel of the generated signal.";
        Out "phase" Audio/Unipolar "Phase output" / "Phase"
            "The waveform's phase, from 0 to 1.";
    }
    "pad_synth" {
        In "pitch_cv" Control/Octaves "Pitch modulation" / "Pitch CV"
            "Modulates pitch, in octaves.";
        Out "out" Audio/Audio "Audio output" / "Out"
            "The generated signal.";
    }
    "phaser" {
        In "in_l" Audio/Audio "Left input" / "In L"
            "Left channel of the signal to process.";
        In "in_r" Audio/Audio "Right input" / "In R"
            "Right channel of the signal to process.";
        Out "out_l" Audio/Audio "Left output" / "Out L"
            "Left channel of the result.";
        Out "out_r" Audio/Audio "Right output" / "Out R"
            "Right channel of the result.";
    }
    "pitch_tracker" {
        In "in" Audio/Audio "Audio input" / "In"
            "Signal whose pitch is tracked.";
        Out "pitch_cv" Control/Octaves "Pitch output" / "Pitch"
            "The detected pitch, in octaves.";
        Out "gate" Gate/Gate "Confidence gate" / "Gate"
            "Open while a pitch is detected with enough confidence.";
    }
    "random_gates" {
        In "clock" Gate/Gate "Clock" / "Clock"
            "Each rising edge is a chance for a gate.";
        Out "gate" Gate/Gate "Gate output" / "Gate"
            "Opens on the gates chosen at random.";
        Out "cv" Control/Unipolar "Random value" / "CV"
            "A new random value with each gate.";
    }
    "ring_mod" {
        In "in" Audio/Audio "Audio input" / "In"
            "Signal to modulate.";
        In "freq_cv" Control/Octaves "Carrier modulation" / "Freq CV"
            "Modulates the carrier frequency, in octaves." -> "/carrier_freq";
        Out "out" Audio/Audio "Audio output" / "Out"
            "The processed signal.";
    }
    "sampler" {
        In "pitch_cv" Control/Octaves "Pitch modulation" / "Pitch CV"
            "Modulates pitch, in octaves.";
        Out "out" Audio/Audio "Audio output" / "Out"
            "The generated signal.";
        Out "out_l" Audio/Audio "Left output" / "Out L"
            "Left stereo output.";
        Out "out_r" Audio/Audio "Right output" / "Out R"
            "Right stereo output.";
    }
    "script" {
        In "in1" Control/Control "Input 1" / "In 1"
            "The Script reads it as in1.";
        In "in2" Control/Control "Input 2" / "In 2"
            "The Script reads it as in2.";
        In "in3" Control/Control "Input 3" / "In 3"
            "The Script reads it as in3.";
        In "in4" Control/Control "Input 4" / "In 4"
            "The Script reads it as in4.";
        Out "out" Control/Control "Output 1" / "Out 1"
            "The Script writes it as out or out1.";
        Out "out2" Control/Control "Output 2" / "Out 2"
            "The Script writes it as out2.";
        Out "out3" Control/Control "Output 3" / "Out 3"
            "The Script writes it as out3.";
        Out "out4" Control/Control "Output 4" / "Out 4"
            "The Script writes it as out4.";
    }
    "script/audio_mono" {
        In "in" Audio/Audio "Audio input" / "In"
            "The Script reads it as in.";
        Out "out" Audio/Audio "Audio output" / "Out"
            "What the Script writes.";
    }
    "script/audio_stereo" {
        In "in" Audio/Audio "Audio input" / "In"
            "Both channels of the signal. A cable to one side replaces that side.";
        In "in_l" Audio/Audio "Left input" / "In L"
            "The Script reads it as in_l.";
        In "in_r" Audio/Audio "Right input" / "In R"
            "The Script reads it as in_r.";
        Out "out" Audio/Audio "Stereo output" / "Out"
            "Both channels that the Script writes.";
        Out "out_l" Audio/Audio "Left output" / "Out L"
            "The left channel.";
        Out "out_r" Audio/Audio "Right output" / "Out R"
            "The right channel.";
    }
    "sid_oscillator" {
        In "fm" Control/SidFrequencyRegisterOffset "Frequency register offset" / "FM"
            "Added to the frequency register." -> "/freq_reg";
        In "pwm" Control/SidPulseWidthRegisterOffset "Pulse width register offset" / "PWM"
            "Added to the pulse width register." -> "/pw_reg";
        In "sync" Audio/Audio "Hard sync source" / "Sync"
            "With Hard sync on, a rising edge restarts the waveform.";
        In "ring" Audio/Audio "Ring modulation source" / "Ring"
            "With Ring modulation on, a high source inverts the triangle wave.";
        In "test" Gate/Gate "Test bit" / "Test"
            "While high, holds the oscillator in reset like the Test switch.";
        Out "out" Audio/Audio "Audio output" / "Out"
            "The generated waveform.";
        Out "msb" Audio/Gate "Top bit" / "MSB"
            "The accumulator's top bit, for syncing or ring-modulating another SID oscillator.";
    }
    "signal_monitor" {
        In "in" Audio/Audio "Audio input" / "In"
            "Signal to display.";
        Out "out" Audio/Audio "Audio output" / "Out"
            "The input, passed through unchanged.";
    }
    "spatial_panner" {
        In "in" Audio/Audio "Audio input" / "In"
            "Mono signal to place in the room.";
        In "x_cv" Control/Control "X modulation" / "X CV"
            "Modulates the left–right position." -> "/x";
        In "y_cv" Control/Control "Y modulation" / "Y CV"
            "Modulates the front–back position." -> "/y";
        In "z_cv" Control/Control "Z modulation" / "Z CV"
            "Modulates the height." -> "/z";
        In "distance_cv" Control/Control "Distance modulation" / "Distance CV"
            "Modulates the distance." -> "/distance";
        Out "out_l" Audio/Audio "Left output" / "Out L"
            "Left channel of the result.";
        Out "out_r" Audio/Audio "Right output" / "Out R"
            "Right channel of the result.";
    }
    "stereo_output" {
        In "in" Audio/Audio "Mono input" / "In"
            "Signal sent to both channels.";
        In "in_l" Audio/Audio "Left input" / "In L"
            "Signal for the left channel.";
        In "in_r" Audio/Audio "Right input" / "In R"
            "Signal for the right channel.";
        Out "out" Audio/Audio "Mono output" / "Out"
            "The output stage's result, summed to mono.";
        Out "out_l" Audio/Audio "Left output" / "Out L"
            "The output stage's left channel.";
        Out "out_r" Audio/Audio "Right output" / "Out R"
            "The output stage's right channel.";
    }
    "sub_oscillator" {
        In "pitch_cv" Control/Octaves "Pitch modulation" / "Pitch CV"
            "Modulates pitch, in octaves.";
        In "level_cv" Control/Control "Level modulation" / "Level CV"
            "Modulates the level." -> "/level";
        Out "out" Audio/Audio "Audio output" / "Out"
            "The generated signal.";
    }
    "tilt_eq" {
        In "in_l" Audio/Audio "Left input" / "In L"
            "Left channel of the signal to process.";
        In "in_r" Audio/Audio "Right input" / "In R"
            "Right channel of the signal to process.";
        Out "out_l" Audio/Audio "Left output" / "Out L"
            "Left channel of the result.";
        Out "out_r" Audio/Audio "Right output" / "Out R"
            "Right channel of the result.";
    }
    "transient_shaper" {
        In "in_l" Audio/Audio "Left input" / "In L"
            "Left channel of the signal to process.";
        In "in_r" Audio/Audio "Right input" / "In R"
            "Right channel of the signal to process.";
        Out "out_l" Audio/Audio "Left output" / "Out L"
            "Left channel of the result.";
        Out "out_r" Audio/Audio "Right output" / "Out R"
            "Right channel of the result.";
    }
    "turing_machine" {
        In "clock" Gate/Gate "Clock" / "Clock"
            "Each rising edge shifts the register one step.";
        Out "pitch" Control/Octaves "Pitch output" / "Pitch"
            "The register's value as pitch, in octaves.";
        Out "gate" Gate/Gate "Gate output" / "Gate"
            "Opens on every step for half a step at the set tempo. With a clock patched, it opens on each clock edge and holds for half the measured clock period (with an initial pulse before the second edge establishes the period).";
    }
    "univibe" {
        In "in_l" Audio/Audio "Left input" / "In L"
            "Left channel of the signal to process.";
        In "in_r" Audio/Audio "Right input" / "In R"
            "Right channel of the signal to process.";
        Out "out_l" Audio/Audio "Left output" / "Out L"
            "Left channel of the result.";
        Out "out_r" Audio/Audio "Right output" / "Out R"
            "Right channel of the result.";
    }
    "vector_mixer" {
        In "in_a" Audio/Audio "Input A" / "In A"
            "Signal at the top-left corner.";
        In "in_b" Audio/Audio "Input B" / "In B"
            "Signal at the top-right corner.";
        In "in_c" Audio/Audio "Input C" / "In C"
            "Signal at the bottom-left corner.";
        In "in_d" Audio/Audio "Input D" / "In D"
            "Signal at the bottom-right corner.";
        In "x_cv" Control/Control "X modulation" / "X CV"
            "Modulates the horizontal position." -> "/x";
        In "y_cv" Control/Control "Y modulation" / "Y CV"
            "Modulates the vertical position." -> "/y";
        Out "out" Audio/Audio "Audio output" / "Out"
            "The blend of the four inputs.";
    }
    "vocal_tract" {
        In "tongue_cv" Control/Control "Tongue modulation" / "Tongue CV"
            "Modulates the tongue position." -> "/tongue";
        In "lips_cv" Control/Control "Lips modulation" / "Lips CV"
            "Modulates the lip opening." -> "/lips";
        In "nasality_cv" Control/Control "Nasality modulation" / "Nasal CV"
            "Modulates the nasality." -> "/nasality";
        Out "out" Audio/Audio "Audio output" / "Out"
            "The generated signal.";
    }
    "vocoder" {
        In "in_l" Audio/Audio "Left input" / "In L"
            "Left channel of the signal to process.";
        In "in_r" Audio/Audio "Right input" / "In R"
            "Right channel of the signal to process.";
        Out "out_l" Audio/Audio "Left output" / "Out L"
            "Left channel of the result.";
        Out "out_r" Audio/Audio "Right output" / "Out R"
            "Right channel of the result.";
    }
    "voice_synth" {
        In "pitch_cv" Control/Semitones "Pitch modulation" / "Pitch CV"
            "Modulates pitch, in semitones.";
        In "vowel_cv" Control/Control "Vowel modulation" / "Vowel CV"
            "Modulates the vowel." -> "/vowel";
        In "breath_cv" Control/Control "Breath modulation" / "Breath CV"
            "Modulates the breathiness." -> "/breathiness";
        Out "out" Audio/Audio "Audio output" / "Out"
            "The generated signal.";
        Out "out_l" Audio/Audio "Left output" / "Out L"
            "Left channel of the generated signal.";
        Out "out_r" Audio/Audio "Right output" / "Out R"
            "Right channel of the generated signal.";
    }
    "wavetable_oscillator" {
        In "fm" Control/Octaves "Pitch modulation" / "FM"
            "Modulates pitch, in octaves.";
        In "pos_cv" Control/Control "Position modulation" / "Pos CV"
            "Modulates the position in the wavetable." -> "/position";
        Out "out" Audio/Audio "Audio output" / "Out"
            "The generated signal.";
    }
};
