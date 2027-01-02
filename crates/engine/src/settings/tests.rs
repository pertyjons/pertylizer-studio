use super::*;
use crate::{
    compile::compile,
    ir::{ExecutionScope, IrNodeKind, NodeId, PortId, SignalDomain},
    node::tests::every_kind,
    profile::HostProfile,
    quantities::{Amplitude, ChannelLayout, Decibels, Hertz, NormalizedValue, SampleRate, Seconds},
    render::{AudioBlockMut, PreparedRenderer, Renderer, TimedEvents},
    stream::StreamControl,
    tests::render_allocation::count_allocs,
    time::{FrameCount, PlanPosition, SampleTime, StreamAnchor},
    validate::PortDirection,
};

const SOURCE: NodeId = NodeId::new(1);
const SUBJECT: NodeId = NodeId::new(2);
const OUTPUT: NodeId = NodeId::new(3);
const LEVEL: NodeId = NodeId::new(4);
const WOBBLE: NodeId = NodeId::new(5);
const SUM: NodeId = NodeId::new(6);
const ASIDE: NodeId = NodeId::new(7);

fn config() -> RenderConfig {
    config_at(48_000.0)
}

fn config_at(rate: f32) -> RenderConfig {
    let rate = SampleRate::new(rate).unwrap();
    let block = FrameCount::new(512);
    RenderConfig::new(HostProfile::harness(rate, block, ChannelLayout::Stereo).unwrap())
}

/// `source` through `subject` into the output.
fn chain(source: IrNodeKind, subject: IrNodeKind) -> GraphIr {
    moving(source, subject, &[])
}

/// The same, where the schedule moves these parameters of `subject`.
fn moving(source: IrNodeKind, subject: IrNodeKind, moved: &[crate::ir::ParameterId]) -> GraphIr {
    wired(source, subject, moved, false)
}

/// The same, with a cable at every port of `subject` or only at the first of each side.
fn wired(
    source: IrNodeKind,
    subject: IrNodeKind,
    moved: &[crate::ir::ParameterId],
    every_port: bool,
) -> GraphIr {
    let first = PortId::FIRST;
    let mut builder = GraphIr::builder()
        .tuning(
            ExecutionScope::Global,
            crate::tuning::PreparedTuning::equal_temperament().unwrap(),
        )
        .node(SOURCE, source, ExecutionScope::Global)
        .node(SUBJECT, subject, ExecutionScope::Global)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global);
    let declared = crate::node::descriptor(subject).unwrap();
    let ports = |direction| {
        (declared.ports.iter())
            .filter(move |port| port.direction() == direction)
            .map(|port| ((SUBJECT, port.id()), port.domain()))
    };
    let count = if every_port { usize::MAX } else { 1 };
    let mut inputs = ports(PortDirection::Input).take(count).collect::<Vec<_>>();
    inputs.retain(|(port, domain)| {
        (every_port || *domain == SignalDomain::Audio)
            && !(matches!(subject, IrNodeKind::ClockDivider { .. }) && port.1 == PortId::new(1))
    });
    if inputs
        .iter()
        .any(|(_, domain)| *domain == SignalDomain::Control)
    {
        builder = builder.node(WOBBLE, wobble(), ExecutionScope::Global);
    }
    // The sides differ for a module that is about their difference.
    let sides = matches!(subject, IrNodeKind::MidSide { .. });
    if sides {
        let aside = IrNodeKind::Balance {
            level: Amplitude::UNITY,
            pan: crate::controller::BipolarValue::new(0.5).unwrap(),
            muted: false,
        };
        builder = builder.node(ASIDE, aside, ExecutionScope::Global).connect(
            (SOURCE, first),
            (ASIDE, first),
            SignalDomain::Audio,
        );
    }
    for (input, domain) in inputs {
        let from = match domain {
            SignalDomain::Control => WOBBLE,
            _ if sides => ASIDE,
            _ => SOURCE,
        };
        builder = builder.connect((from, first), input, domain);
    }
    let mut outputs = ports(PortDirection::Output).take(count).collect::<Vec<_>>();
    let domain = outputs[0].1;
    outputs.retain(|(_, other)| *other == domain);
    let output = if let [(output, _)] = outputs[..] {
        output
    } else {
        let sum = if domain == SignalDomain::Control {
            IrNodeKind::ControlSum
        } else {
            IrNodeKind::MonoSum
        };
        builder = builder.node(SUM, sum, ExecutionScope::Global);
        for (output, domain) in outputs {
            builder = builder.connect(output, (SUM, first), domain);
        }
        (SUM, first)
    };
    builder = if domain == SignalDomain::Control {
        // Heard as the level of the source.
        let control = crate::node::AMPLIFIER_CONTROL;
        builder = builder
            .node(LEVEL, IrNodeKind::Amplifier, ExecutionScope::Global)
            .connect((SOURCE, first), (LEVEL, first), SignalDomain::Audio)
            .connect((LEVEL, first), (OUTPUT, first), SignalDomain::Audio);
        builder.connect(output, (LEVEL, control), domain)
    } else {
        builder.connect(output, (OUTPUT, first), domain)
    };
    for parameter in moved {
        builder = builder.moves(SUBJECT, *parameter);
    }
    if matches!(
        subject,
        IrNodeKind::Sampler { .. } | IrNodeKind::NoteSampler { .. }
    ) {
        builder = builder.sample(long_sample()).sample_map(whole_keyboard());
    }
    builder.build().unwrap()
}

/// A second of a loud wave.
fn long_sample() -> crate::sample::PreparedSample {
    let wave = (0..48_000).map(|n| if n % 100 < 50 { 0.8 } else { -0.8 });
    let rate = SampleRate::new(48_000.0).unwrap();
    crate::sample::PreparedSample::prepare(wave.collect(), ChannelLayout::Mono, rate).unwrap()
}

fn whole_keyboard() -> crate::sample::SampleMap {
    use crate::sample::{PlaybackRegion, SampleFrame, SampleMap, SampleRef, SampleZone};
    let region = PlaybackRegion::new(SampleFrame::new(0), SampleFrame::new(48_000)).unwrap();
    let key = crate::quantities::MidiNote::new(60).unwrap();
    SampleMap::new(vec![SampleZone::new(SampleRef::new(0), key, region)])
}

/// A sine into the output, and `subject` connected to nothing.
fn beside(subject: IrNodeKind) -> GraphIr {
    let first = PortId::FIRST;
    GraphIr::builder()
        .node(SOURCE, sine(), ExecutionScope::Global)
        .node(SUBJECT, subject, ExecutionScope::Global)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect((SOURCE, first), (OUTPUT, first), SignalDomain::Audio)
        .build()
        .unwrap()
}

/// A slow wave for the control inputs.
fn wobble() -> IrNodeKind {
    let mut kinds = every_kind().into_iter();
    let mut lfo = kinds
        .rfind(|kind| matches!(kind, IrNodeKind::Lfo { .. }))
        .unwrap();
    if let IrNodeKind::Lfo { rate, .. } = &mut lfo {
        *rate = Hertz::new(7.0).unwrap();
    }
    lfo
}

fn sine() -> IrNodeKind {
    sine_at(440.0)
}

fn sine_at(frequency: f32) -> IrNodeKind {
    IrNodeKind::Sine {
        frequency: Hertz::new(frequency).unwrap(),
        amplitude: Amplitude::new(0.5).unwrap(),
    }
}

struct Playing {
    plan: Arc<CompiledPlan>,
    renderer: PreparedRenderer,
}

impl Playing {
    /// One quantum that begins with a value from a lane, or from a dial.
    fn write(&mut self, parameter: crate::ir::ParameterId, automated: bool, value: f32) {
        use crate::render::{EventEnvelope, EventPayload, TimedEvent};
        let slot = self.plan.resolve_parameter(SUBJECT, parameter).unwrap();
        let value = crate::quantities::ParameterValue::new(value).unwrap();
        let payload = if automated {
            EventPayload::SetParameter { slot, value }
        } else {
            EventPayload::SetSetting { slot, value }
        };
        let envelope = EventEnvelope::new(
            self.renderer.epoch(),
            self.renderer.clock(),
            crate::time::TimeSource::Compiled,
        );
        let mut block = [0.0; 128];
        let output = AudioBlockMut::new(&mut block, 64, ChannelLayout::Stereo).unwrap();
        let events = [TimedEvent::new(envelope, payload)];
        self.renderer
            .render(output, TimedEvents::new(&events))
            .unwrap();
    }

    /// A dial in the hand.
    fn hold(&mut self, parameter: crate::ir::ParameterId, value: Option<f32>) {
        let value = value.map(|value| crate::quantities::ParameterValue::new(value).unwrap());
        let mut taken = false;
        let count = count_allocs(|| taken = self.renderer.hold_setting(SUBJECT, parameter, value));
        assert!(taken && count == 0);
    }

    fn start(ir: &GraphIr) -> Self {
        Self::start_with(ir, &config())
    }

    fn start_with(ir: &GraphIr, config: &RenderConfig) -> Self {
        let plan = Arc::new(compile(ir, config).into_plan().unwrap());
        let anchor = StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO);
        let (_, renderer) = StreamControl::open_shared(Arc::clone(&plan), anchor).unwrap();
        Self { plan, renderer }
    }

    fn update(&self, ir: &GraphIr) -> Result<SettingsUpdate, SettingsRefusal> {
        SettingsUpdate::prepare(&self.plan, ir, &config())
    }

    fn change(&mut self, ir: &GraphIr) {
        let mut update = self.update(ir).unwrap();
        self.renderer.adopt_settings(&mut update).unwrap();
        self.plan = Arc::clone(update.plan());
    }

    /// Both sides of `quanta` quanta.
    fn render(&mut self, quanta: usize) -> Vec<f32> {
        let mut heard = Vec::new();
        for _ in 0..quanta {
            let mut block = [0.0; 128];
            let output = AudioBlockMut::new(&mut block, 64, ChannelLayout::Stereo).unwrap();
            // For a module that plays what comes from outside.
            let output = output.with_input(&[0.25; 128]).unwrap();
            self.renderer.render(output, TimedEvents::EMPTY).unwrap();
            heard.extend(block);
        }
        heard
    }
}

fn eq(mid: f32) -> IrNodeKind {
    let mut kind = every_kind()
        .into_iter()
        .find(|kind| matches!(kind, IrNodeKind::Eq { .. }))
        .unwrap();
    let IrNodeKind::Eq { settings } = &mut kind else {
        unreachable!()
    };
    settings.bands[2].frequency = Hertz::new(mid).unwrap();
    settings.bands[2].gain = Decibels::new(12.0).unwrap();
    kind
}

/// The parameter behind a setting of the equalizer.
fn eq_field(name: &str) -> crate::ir::ParameterId {
    crate::node::driven::parameter(crate::node::NodeKindId::Eq, name).unwrap()
}

fn delay(feedback: f32, mix: f32) -> IrNodeKind {
    IrNodeKind::Delay {
        sync_division: None,
        mode: crate::inserts::DelayMode::Stereo,
        settings: crate::inserts::DelaySettings {
            time_left: Seconds::new(0.05).unwrap(),
            time_right: Seconds::new(0.05).unwrap(),
            feedback: NormalizedValue::new(feedback).unwrap(),
            mix: NormalizedValue::new(mix).unwrap(),
            high_cut: crate::quantities::Hertz::AUDIBLE_MAX,
        },
    }
}

#[test]
fn a_changed_eq_frequency_reaches_the_sound_and_keeps_the_filter_memory() {
    let (before, after) = (chain(sine(), eq(440.0)), chain(sine(), eq(3000.0)));
    let mut changed = Playing::start(&before);
    let mut fresh = Playing::start(&after);
    let mut kept = Playing::start(&before);
    assert_eq!(changed.render(20), kept.render(20));
    let _ = fresh.render(20);
    changed.change(&after);
    let _ = (changed.render(200), fresh.render(200), kept.render(200));
    let (changed, fresh, kept) = (changed.render(8), fresh.render(8), kept.render(8));
    let distance = |a: &[f32], b: &[f32]| {
        let pairs = a.iter().zip(b);
        pairs.map(|(a, b)| (a - b).abs()).fold(0.0, f32::max)
    };
    assert!(distance(&changed, &fresh) < 1e-4);
    assert!(distance(&changed, &kept) > 0.1);
}

#[test]
fn an_echo_in_the_delay_line_survives_a_change() {
    let impulse = IrNodeKind::Impulse {
        position: PlanPosition::ZERO,
    };
    let mut playing = Playing::start(&chain(impulse, delay(0.5, 1.0)));
    let _ = playing.render(10);
    playing.change(&chain(impulse, delay(0.9, 1.0)));
    let heard = playing.render(120);
    let echoes: Vec<f32> = heard.iter().copied().filter(|v| v.abs() > 0.2).collect();
    // The first echo was in the line already. Later ones use the new feedback.
    assert!(echoes.len() >= 2, "{echoes:?}");
}

#[test]
fn a_value_with_a_slot_changes_in_the_slot_too() {
    let mut playing = Playing::start(&chain(sine(), delay(0.5, 0.0)));
    let after = chain(sine(), delay(0.5, 1.0));
    playing.change(&after);
    let _ = playing.render(200);
    let mut fresh = Playing::start(&after);
    let _ = fresh.render(200);
    assert_eq!(playing.render(4), fresh.render(4));
}

#[test]
fn what_a_running_state_cannot_follow_is_refused() {
    for kind in every_kind() {
        let mut other = kind;
        match &mut other {
            IrNodeKind::Wavetable { settings } => {
                settings.source =
                    crate::voice::WavetableSource::Bank(crate::voice::WavetableSelect::Digital);
            }
            IrNodeKind::RandomGates { settings } => {
                settings.seed = crate::voice::VoiceNoiseSeed::new(43);
            }
            _ => continue,
        }
        let refused = Playing::start(&beside(kind)).update(&beside(other));
        match (kind, refused) {
            (IrNodeKind::Wavetable { .. }, Err(SettingsRefusal::History(name))) => {
                assert_eq!(name.to_string(), "Wavetable");
            }
            (IrNodeKind::RandomGates { .. }, Err(SettingsRefusal::State(name))) => {
                assert_eq!(name.to_string(), "RandomGates");
            }
            (kind, outcome) => panic!("{kind:?}: {outcome:?}"),
        }
    }
}

#[test]
fn another_structure_is_refused() {
    let playing = Playing::start(&chain(sine(), eq(440.0)));
    for other in [beside(eq(440.0)), chain(sine(), delay(0.5, 0.5))] {
        let refused = playing.update(&other);
        assert!(matches!(refused, Err(SettingsRefusal::Structure)));
    }
}

#[test]
fn settings_for_an_earlier_plan_are_stale() {
    let mut playing = Playing::start(&chain(sine(), eq(440.0)));
    let mut late = playing.update(&chain(sine(), eq(500.0))).unwrap();
    playing.change(&chain(sine(), eq(600.0)));
    assert_eq!(
        playing.renderer.adopt_settings(&mut late),
        Err(StaleSettings)
    );
}

#[test]
fn the_exchange_neither_allocates_nor_frees() {
    let mut playing = Playing::start(&chain(sine(), delay(0.5, 0.2)));
    let mut update = playing.update(&chain(sine(), delay(0.6, 0.4))).unwrap();
    // The renderer then holds the last count of neither plan.
    drop(std::mem::replace(
        &mut playing.plan,
        Arc::clone(update.plan()),
    ));
    let count = count_allocs(|| playing.renderer.adopt_settings(&mut update).unwrap());
    assert_eq!(count, 0);
}

#[test]
fn only_automation_masks_a_new_setting() {
    let mix = crate::node::driven::parameter(crate::node::NodeKindId::Delay, "mix").unwrap();
    let ir = |value| moving(sine(), delay(0.5, value), &[mix]);
    let (lane, dial) = ((true, 0.25), (false, 0.9));
    // A dial that is let go leaves what the lane wrote before it.
    for (writes, heard) in [
        (&[lane][..], 0.25),
        (&[dial][..], 1.0),
        (&[lane, dial][..], 0.25),
    ] {
        let mut playing = Playing::start(&ir(0.25));
        let _ = playing.render(1);
        for (automated, value) in writes {
            playing.write(mix, *automated, *value);
        }
        playing.change(&ir(1.0));
        let mut expected = Playing::start(&ir(heard));
        let _ = (playing.render(200), expected.render(201 + writes.len()));
        assert_eq!(playing.render(4), expected.render(4));
    }
}

/// A seek to before the first point of a lane plays the setting, also after an exchange.
#[test]
fn what_a_lane_wrote_does_not_return_after_a_seek() {
    use crate::{node::*, quantities::ParameterValue, render::slot::SlotState};
    let value = |value| ParameterValue::new(value).unwrap();
    let mut slot = SlotState::prepared(
        ModulationLaw::NormalizedAdditive,
        ParameterUnit::NormalizedValue,
        value(0.25),
    );
    let _ = slot.write_override(value(0.8));
    slot.forget_override();
    let _ = slot.write_setting(value(0.25));
    slot.set_base(value(0.5));
    assert_eq!(slot.automated(), value(0.5));
}

/// A narrow and loud peak that jumps while it rings. Each place is stable by itself, and the
/// jump between them must be too.
#[test]
fn an_equalizer_whose_frequency_jumps_does_not_run_away() {
    let mut kind = eq(20.0);
    let IrNodeKind::Eq { settings } = &mut kind else {
        panic!("an equalizer");
    };
    settings.bands[2].q = crate::quantities::Resonance::new(32.0).unwrap();
    let parameter = eq_field("band_3_frequency");
    let mut playing = Playing::start(&moving(sine(), kind, &[parameter]));
    let _ = playing.render(1);
    let mut peak = 0.0_f32;
    for turn in 0..60 {
        playing.write(parameter, true, if turn % 2 == 0 { 80.0 } else { 20.0 });
        let heard = playing.render(44);
        peak = heard.iter().fold(peak, |peak, v| peak.max(v.abs()));
    }
    assert!(peak > 0.0 && peak < 8.0, "{peak}");
}

/// How far a source moves a setting is a setting too.
#[test]
fn another_depth_of_a_modulation_plays_on() {
    use crate::ir::{ModulationDepth, ModulationUnit};
    let wobbling = |depth| {
        let first = PortId::FIRST;
        let depth = ModulationDepth::new(ModulationUnit::Physical, depth).unwrap();
        GraphIr::builder()
            .node(SOURCE, sine(), ExecutionScope::Global)
            .node(WOBBLE, wobble(), ExecutionScope::Global)
            .node(SUBJECT, eq(440.0), ExecutionScope::Global)
            .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
            .connect((SOURCE, first), (SUBJECT, first), SignalDomain::Audio)
            .connect((SUBJECT, first), (OUTPUT, first), SignalDomain::Audio)
            .modulate((WOBBLE, first), (SUBJECT, eq_field("output_trim")), depth)
            .build()
            .unwrap()
    };
    let mut playing = Playing::start(&wobbling(2.0));
    let mut expected = Playing::start(&wobbling(-8.0));
    let _ = (playing.render(40), expected.render(40));
    assert_ne!(playing.render(4), expected.render(4));
    playing.change(&wobbling(-8.0));
    let _ = (playing.render(200), expected.render(200));
    assert_eq!(playing.render(4), expected.render(4));
}

/// An edge that reads what a parameter was keeps a snapshot of every row, with no script.
#[test]
fn the_snapshots_of_an_edge_are_charged() {
    use crate::{ir::parameters, report::ResourceField, script::ParameterRead};
    let trim = eq_field("output_trim");
    let first = PortId::FIRST;
    let charged = |read| {
        let ir = GraphIr::builder()
            .node(SOURCE, sine(), ExecutionScope::Global)
            .node(SUBJECT, eq(440.0), ExecutionScope::Global)
            .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
            .connect((SOURCE, first), (SUBJECT, first), SignalDomain::Audio)
            .connect((SUBJECT, first), (OUTPUT, first), SignalDomain::Audio)
            .modulate_from_parameter(
                (SOURCE, parameters::SINE_AMPLITUDE),
                read,
                (SUBJECT, trim),
                crate::ir::ModulationDepth::new(crate::ir::ModulationUnit::Physical, 0.5).unwrap(),
            )
            .build()
            .unwrap();
        let outcome = compile(&ir, &config());
        let row = outcome.report().row(ResourceField::MutableStateBytes);
        let crate::report::ResourceAmount::Bytes(bytes) = row.unwrap().requested() else {
            panic!("bytes");
        };
        let held = Playing::start(&ir).renderer.slot_bytes_held() as u64;
        (bytes.get(), held)
    };
    let (base, previous) = (
        charged(ParameterRead::Base),
        charged(ParameterRead::PreviousResolved),
    );
    assert!(previous.1 > base.1);
    assert_eq!(previous.0 - base.0, previous.1 - base.1);
}

/// A source that has not moved yet leaves the setting where it was, and so does an exchange.
#[test]
fn a_place_starts_from_the_setting_itself() {
    let mut covered = 0;
    for kind in every_kind() {
        let Some(declared) = crate::node::descriptor(kind) else {
            continue;
        };
        let controls = declared.controls.iter();
        let driven = controls.filter(|spec| spec.control.as_driven().is_some());
        let all: Vec<_> = driven.map(|spec| spec.parameter).collect();
        if all.is_empty() {
            continue;
        }
        covered += 1;
        let mut free = Playing::start(&chain(sine(), kind));
        let mut held = Playing::start(&moving(sine(), kind, &all));
        // Some settings cannot be heard here, so compare what the places start from too.
        let targets = held.plan.parameter_targets().iter();
        let places = targets.filter(|target| target.control.as_driven().is_some());
        let places: Vec<_> = places.collect();
        assert_eq!(places.len(), all.len());
        let node = held.plan.prepared_for_node(places[0].node).unwrap();
        let rate = SampleRate::new(48_000.0).unwrap();
        let values = places.iter().map(|target| (target.control, target.base));
        let moved = crate::node::driven::hot::record(node, rate, values);
        assert_eq!(moved, None, "{kind:?}");
        assert_eq!(free.render(40), held.render(40), "{kind:?}");
        held.change(&moving(sine(), kind, &all));
        assert_eq!(free.render(40), held.render(40), "{kind:?}");
    }
    assert_eq!(covered, 80);
}

/// The kind with the choices that let every setting of it be heard.
fn audible(mut kind: IrNodeKind) -> IrNodeKind {
    let (none, half, full) = (
        NormalizedValue::MIN,
        NormalizedValue::new(0.5).unwrap(),
        NormalizedValue::FULL,
    );
    match &mut kind {
        IrNodeKind::Waveshaper { settings } => {
            settings.curve = crate::inserts::WaveshaperCurve::Asymmetric;
        }
        IrNodeKind::Delay { settings, .. } => settings.feedback = half,
        IrNodeKind::Envelope {
            attack,
            decay,
            sustain,
            release,
            ..
        }
        | IrNodeKind::AuxEnvelope {
            attack,
            decay,
            sustain,
            release,
            ..
        } => {
            *sustain = half;
            for time in [attack, decay, release] {
                *time = crate::quantities::Seconds::new(0.002).unwrap();
            }
        }
        IrNodeKind::FrequencyShifter { settings } => {
            settings.shift = crate::quantities::FrequencyOffset::new(100.0).unwrap()
        }
        IrNodeKind::Limiter { settings } => settings.ceiling = Decibels::new(-24.0).unwrap(),
        IrNodeKind::ReverseGateReverb { settings } => {
            settings.trigger = crate::inserts::ReverseGateTrigger::Threshold;
            settings.window = crate::quantities::Milliseconds::new(500.0).unwrap();
        }
        IrNodeKind::PhaseVocoder { settings } => {
            settings.pitch_shift = crate::quantities::Semitones::new(5.0).unwrap();
        }
        IrNodeKind::MultimodeFilter { settings, .. } => {
            settings.model = crate::voice::FilterModel::Fluid;
        }
        IrNodeKind::Distortion { mode, .. } => *mode = crate::inserts::DistortionMode::Bitcrush,
        IrNodeKind::Compressor { settings } => settings.sidechain_enabled = true,
        IrNodeKind::AudioUtility { settings } => {
            settings.invert_left = true;
        }
        IrNodeKind::NoiseGate { settings } => {
            settings.threshold = Decibels::new(-10.0).unwrap();
            settings.hold = crate::quantities::Milliseconds::ZERO;
            settings.release = crate::quantities::Milliseconds::new(10.0).unwrap();
            settings.hysteresis = Decibels::new(4.0).unwrap();
        }
        IrNodeKind::SlewLimiter { settings } => {
            settings.rise = crate::quantities::Milliseconds::new(10.0).unwrap();
            settings.fall = crate::quantities::Milliseconds::new(120.0).unwrap();
        }
        IrNodeKind::SampleHold { settings } => {
            settings.source = crate::voice::SampleHoldSource::Noise;
        }
        IrNodeKind::Attenuverter { settings } => {
            settings.scale = crate::quantities::Gain::new(1.5).unwrap();
        }
        IrNodeKind::Eq { settings } => {
            for band in &mut settings.bands {
                band.enabled = true;
                band.shape = crate::inserts::EqShape::Bell;
                band.gain = Decibels::new(6.0).unwrap();
            }
        }
        IrNodeKind::Lfo { waveform, .. } => *waveform = crate::ir::LfoWaveform::Sine,
        IrNodeKind::AdditiveOsc { settings } => settings.tilt = none,
        IrNodeKind::BeatDetector { settings } => settings.sensitivity = full,
        IrNodeKind::DriftGenerator { settings } => settings.rate = Hertz::new(5.0).unwrap(),
        IrNodeKind::Euclidean { settings } => {
            settings.pulses = crate::voice::StepCount::new(5);
        }
        IrNodeKind::KineticModulator { settings } => {
            settings.curve = crate::voice::EasingCurve::BackOut;
        }
        IrNodeKind::MathOscillator { settings } => {
            settings.algorithm = crate::voice::MathAlgo::Vosim;
        }
        IrNodeKind::Fof { settings } => {
            settings.unison_voices = crate::voice::StepCount::new(4);
            settings.vibrato_depth = crate::quantities::PitchCents::new(50.0).unwrap();
        }
        IrNodeKind::VoiceSynth { settings } => {
            settings.unison_voices = crate::voice::StepCount::new(4);
            settings.vibrato_depth = crate::quantities::PitchCents::new(50.0).unwrap();
        }
        IrNodeKind::Oscillator { settings } => {
            settings.waveform = crate::voice::Waveform::Pulse;
            settings.unison_voices = crate::voice::OscillatorUnisonCount::new(3).unwrap();
        }
        IrNodeKind::SidOscillator { settings } => {
            settings.pulse = true;
            settings.sawtooth = false;
            settings.track_pitch = false;
            settings.seq_len = crate::voice::SidSequenceLength::try_from(16).unwrap();
            settings.seq_loop = true;
            settings.seq_freq_mask = crate::voice::SidFrequencyMask::try_from(0xFFFF).unwrap();
            settings.frequency_steps =
                [crate::voice::SidFrequencyRegister::try_from(4_000).unwrap(); 16];
            settings.waveform_steps =
                std::array::from_fn(|step| [4, 2, 1, 4][step % 4].try_into().unwrap());
            settings.freq_reg = crate::voice::SidFrequencyRegister::try_from(4_000).unwrap();
        }
        IrNodeKind::Wavetable { settings } => {
            settings.warp_mode = crate::voice::WavetableWarp::Fold;
        }
        IrNodeKind::GranularOsc { settings } => {
            settings.density = half;
            settings.grain_size = crate::quantities::Milliseconds::new(15.0).unwrap();
        }
        IrNodeKind::Mseg { settings } => {
            settings.active = crate::voice::StepCount::new(16);
            settings.sustain = crate::voice::MsegSlot::new(15).unwrap();
            for (index, segment) in settings.segments.iter_mut().enumerate() {
                segment.time = Seconds::new(0.0002).unwrap();
                segment.level = [full, half][index % 2];
            }
        }
        _ => {}
    }
    kind
}

/// The name of a kind, without what it holds.
fn module(kind: IrNodeKind) -> String {
    let text = format!("{kind:?}");
    text.split(' ').next().unwrap_or_default().to_owned()
}

/// No unit stops a slot before the setting stops.
#[test]
fn a_slot_reaches_both_ends_of_every_setting() {
    use crate::node::driven::hot::{base, record};
    let mut covered = 0;
    for kind in every_kind() {
        let Some(declared) = crate::node::descriptor(kind) else {
            continue;
        };
        for spec in declared.controls.iter() {
            if spec.control.as_driven().is_none() {
                continue;
            }
            let all = [spec.parameter];
            let playing = Playing::start(&moving(sine(), kind, &all));
            let mut targets = playing.plan.parameter_targets().iter();
            let target = targets.find(|target| target.control == spec.control);
            let node = playing
                .plan
                .prepared_for_node(target.unwrap().node)
                .unwrap();
            let rate = SampleRate::new(48_000.0).unwrap();
            for end in [-1e9, 1e9] {
                let end = crate::quantities::ParameterValue::new(end).unwrap();
                let slots = [(spec.control, end)].into_iter();
                let moved = record(node, rate, slots).unwrap_or(*node);
                let end = base(&moved, spec.control).unwrap();
                assert!(spec.default.unit().admits(end), "{kind:?} {}", spec.name);
            }
            covered += 1;
        }
    }
    assert_eq!(covered, 501);
}

/// A frequency can go above what a low sample rate holds.
#[test]
fn no_setting_runs_away_at_a_low_sample_rate() {
    let config = config_at(22_050.0);
    let mut wrong = Vec::new();
    for kind in every_kind().into_iter().map(audible) {
        // A recording plays only at its own rate.
        if matches!(
            kind,
            IrNodeKind::Sampler { .. } | IrNodeKind::NoteSampler { .. }
        ) {
            continue;
        }
        let Some(declared) = crate::node::descriptor(kind) else {
            continue;
        };
        let driven = |spec: &crate::node::ControlSpec<'_>| spec.control.as_driven().is_some();
        for spec in declared.controls.iter().filter(driven) {
            let ir = moving(sine(), kind, &[spec.parameter]);
            let mut playing = Playing::start_with(&ir, &config);
            let _ = playing.render(1);
            for end in [1e9, -1e9, 1e9] {
                playing.write(spec.parameter, true, end);
                let heard = playing.render(60);
                if !heard.iter().all(|sample| sample.abs() < 1000.0) {
                    wrong.push(format!("{} {}", module(kind), spec.name));
                    break;
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Every setting of the generated table, thrown from one end of its range to the other, while
/// notes start and while one is held.
#[test]
fn every_driven_setting_is_heard_and_never_runs_away() {
    let mut covered = 0;
    let mut wrong = Vec::new();
    for kind in every_kind().into_iter().map(audible) {
        let Some(declared) = crate::node::descriptor(kind) else {
            continue;
        };
        // Beats and notes, for those that listen for them.
        let source = match kind {
            IrNodeKind::BeatDetector { .. } | IrNodeKind::NoiseGate { .. } => sine_at(4.0),
            // A sine needs no more than the lowest order, and this one is too soft for a sync.
            IrNodeKind::Vocoder { .. } | IrNodeKind::SidOscillator { .. } => IrNodeKind::Saw {
                frequency: Hertz::A4,
                amplitude: Amplitude::UNITY,
            },
            _ => sine(),
        };
        let all: Vec<_> = (declared.controls.iter())
            .map(|spec| spec.parameter)
            .collect();
        // A clock in its input takes the swing away.
        let cables = !matches!(kind, IrNodeKind::Euclidean { .. });
        let driven = |spec: &crate::node::ControlSpec<'_>| spec.control.as_driven().is_some();
        for spec in declared.controls.iter().filter(driven) {
            covered += 1;
            let mut kind = kind;
            if let IrNodeKind::SidOscillator { settings } = &mut kind
                && ["triangle", "sawtooth", "pulse", "noise", "freq_reg"].contains(&spec.name)
            {
                // The steps have waveforms and frequencies of their own.
                settings.seq_len = crate::voice::SidSequenceLength::try_from(0).unwrap();
            }
            let mut still = Playing::start(&wired(source, kind, &all, cables));
            let mut moved = Playing::start(&wired(source, kind, &all, cables));
            let _ = (still.render(1), moved.render(1));
            let full = |name| {
                let names = ["mix", "depth", "resonance", "cutoff_mod", "envelope_amount"];
                names.contains(&name)
            };
            let gains = |name: &str| name.ends_with("_gain") || name == "sustain";
            let others = || (declared.controls.iter()).filter(|other| other.name != spec.name);
            // What a note starts reads its settings when it starts.
            let gate = others().find(|other| ["gate", "trigger"].contains(&other.name));
            for other in others() {
                let value = match other.name {
                    "sustain" if gate.is_some() => 0.5,
                    name if full(name) => 1.0,
                    name if gains(name) => 12.0,
                    "pitch" => 261.625_58,
                    "key_number" => 0.9,
                    "velocity" => 0.5,
                    "value" => 1.0,
                    _ => continue,
                };
                still.write(other.parameter, true, value);
                moved.write(other.parameter, true, value);
            }
            let _ = (still.render(1), moved.render(1));
            let (mut peak, mut distance) = (0.0_f32, 0.0_f32);
            for turn in 0..400 {
                // Also between, as both ends of a phase are the same.
                moved.write(spec.parameter, true, [1e9, -1e9, 0.5, 0.25][turn % 4]);
                let _ = still.render(1);
                for held in [0.0, 1.0] {
                    if let Some(gate) = gate
                        && turn < 100
                    {
                        still.write(gate.parameter, true, held);
                        moved.write(gate.parameter, true, held);
                    }
                    for (moved, still) in moved.render(2).iter().zip(still.render(2)) {
                        peak = peak.max(if moved.is_finite() {
                            moved.abs()
                        } else {
                            f32::MAX
                        });
                        distance = distance.max((moved - still).abs());
                    }
                }
            }
            if peak >= 1000.0 || distance == 0.0 {
                wrong.push(format!("{} {}: {peak} {distance}", module(kind), spec.name));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    assert_eq!(covered, 501);
}

#[test]
fn a_setting_has_a_place_only_where_something_moves_it() {
    let (frequency, gain) = (eq_field("band_3_frequency"), eq_field("band_3_gain"));
    let resting = Playing::start(&chain(sine(), eq(440.0)));
    let one = moving(sine(), eq(440.0), &[frequency]);
    let mut playing = Playing::start(&one);
    let places = |playing: &Playing| playing.plan.parameter_targets().len();
    assert_eq!(places(&playing), places(&resting) + 1);
    assert_eq!(resting.plan.resolve_parameter(SUBJECT, frequency), None);
    assert_eq!(playing.plan.resolve_parameter(SUBJECT, gain), None);
    let _ = playing.render(4);
    for other in [&[][..], &[gain], &[frequency, gain]] {
        let next = moving(sine(), eq(440.0), other);
        let refused = playing.update(&next).unwrap_err();
        assert!(matches!(refused, SettingsRefusal::Structure));
    }
    assert!(resting.update(&one).is_err());
    playing.change(&moving(sine(), eq(3_000.0), &[frequency]));
    let mut fresh = Playing::start(&chain(sine(), eq(3_000.0)));
    let _ = (playing.render(400), fresh.render(404));
    for (moved, fresh) in playing.render(8).iter().zip(fresh.render(8)) {
        assert!((moved - fresh).abs() < 1e-5);
    }
}

#[test]
fn an_update_serves_one_renderer() {
    let mut first = Playing::start(&chain(sine(), eq(440.0)));
    let anchor = StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO);
    let (_, mut second) = StreamControl::open_shared(Arc::clone(&first.plan), anchor).unwrap();
    let mut update = first.update(&chain(sine(), eq(500.0))).unwrap();
    first.renderer.adopt_settings(&mut update).unwrap();
    assert_eq!(second.adopt_settings(&mut update), Err(StaleSettings));
}

/// A voice module that sounds by itself or filters the sine, changed while it plays.
fn settles_as_if_fresh(before: IrNodeKind, after: IrNodeKind) {
    let mut changed = Playing::start(&chain(sine(), before));
    let mut fresh = Playing::start(&chain(sine(), after));
    let _ = (changed.render(400), fresh.render(400));
    changed.change(&chain(sine(), after));
    let _ = (changed.render(400), fresh.render(400));
    let (changed, fresh) = (changed.render(8), fresh.render(8));
    let pairs = changed.iter().zip(&fresh);
    let distance = pairs.map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
    assert!(distance < 1e-3, "{before:?} to {after:?}: {distance}");
}

#[test]
fn what_a_module_derives_from_its_settings_is_derived_again() {
    let mut covered = 0;
    for kind in every_kind() {
        let mut other = kind;
        match &mut other {
            IrNodeKind::MultimodeFilter { settings } => {
                settings.model = crate::voice::FilterModel::Karlsen;
            }
            IrNodeKind::ModalResonator { settings } => {
                settings.mix = NormalizedValue::new(0.9).unwrap();
            }
            _ => continue,
        }
        settles_as_if_fresh(kind, other);
        covered += 1;
    }
    assert_eq!(covered, 2);
}

/// What [`crate::node::same_tables`] says without filling a table must be what filling says.
#[test]
fn the_tables_are_the_same_where_the_check_says_so() {
    use crate::node::{prepare_table, same_tables};
    let mut covered = 0;
    for kind in every_kind() {
        let mut other = kind;
        match &mut other {
            IrNodeKind::Convolver { settings } => {
                settings.mix = NormalizedValue::new(0.9).unwrap();
                settings.brightness = NormalizedValue::new(0.1).unwrap();
            }
            IrNodeKind::GranularOsc { settings } => {
                settings.density = NormalizedValue::new(0.9).unwrap();
                settings.position = NormalizedValue::new(0.9).unwrap();
            }
            IrNodeKind::PadSynth { settings } => {
                settings.level = NormalizedValue::new(0.1).unwrap();
            }
            IrNodeKind::Wavetable { settings } => {
                settings.position = NormalizedValue::new(0.9).unwrap();
            }
            _ => continue,
        }
        covered += 1;
        let plans = [kind, other].map(|kind| Playing::start(&beside(kind)).plan);
        let tables = plans.each_ref().map(|plan| {
            use crate::node::kernels::PreparedNode::{Convolver, GranularOsc, PadSynth, Wavetable};
            let mut nodes = plan.prepared_nodes().iter();
            let node = nodes
                .find(|n| {
                    matches!(
                        n,
                        Convolver { .. } | GranularOsc { .. } | PadSynth { .. } | Wavetable { .. }
                    )
                })
                .unwrap();
            let table = prepare_table(node).expect("valid derived table");
            (*node, table)
        });
        assert!(same_tables(&tables[0].0, &tables[1].0), "{kind:?}");
        assert!(tables[0].1 == tables[1].1, "{kind:?}");
    }
    assert_eq!(covered, 4);
}

/// With nothing that moves the setting, and with a lane that could.
#[test]
fn a_held_dial_sounds_as_if_its_value_were_the_setting_and_lets_go() {
    let mut covered = 0;
    for kind in every_kind() {
        let Some(declared) = crate::node::descriptor(kind) else {
            continue;
        };
        let driven = |spec: &crate::node::ControlSpec<'_>| spec.control.as_driven().is_some();
        for spec in declared.controls.iter().filter(driven) {
            covered += 1;
            for lanes in [&[][..], &[spec.parameter]] {
                let ir = moving(sine(), kind, lanes);
                let mut resting = Playing::start(&ir);
                let mut playing = Playing::start(&ir);
                let step = resting.plan.step_of(SUBJECT).unwrap();
                let stored = resting.plan.prepared_nodes()[step.prepared().index()];
                let base = crate::node::driven::hot::base(&stored, spec.control).unwrap();
                playing.hold(spec.parameter, Some(base.as_f32() * 0.5 + 0.1));
                playing.hold(spec.parameter, None);
                assert_eq!(resting.render(40), playing.render(40), "{}", spec.name);
            }
        }
    }
    assert_eq!(covered, 501);

    let (before, after) = (chain(sine(), eq(440.0)), chain(sine(), eq(3000.0)));
    let mut held = Playing::start(&before);
    let mut fresh = Playing::start(&after);
    held.hold(eq_field("band_3_frequency"), Some(3000.0));
    assert_eq!(held.render(40), fresh.render(40));
    // The project takes the value, and then another that no dial holds.
    held.change(&after);
    assert_eq!(held.render(40), fresh.render(40));
    held.change(&before);
    fresh.change(&before);
    assert_eq!(held.render(40), fresh.render(40));
}

#[test]
fn two_held_dials_of_a_module_are_both_heard() {
    let (gain, frequency) = (eq_field("band_3_gain"), eq_field("band_3_frequency"));
    let mut after = eq(3000.0);
    let IrNodeKind::Eq { settings } = &mut after else {
        panic!("an equalizer");
    };
    settings.bands[2].gain = Decibels::new(-6.0).unwrap();
    let mut fresh = Playing::start(&chain(sine(), after));
    let mut held = Playing::start(&moving(sine(), eq(440.0), &[gain]));
    held.hold(frequency, Some(3000.0));
    held.hold(gain, Some(-6.0));
    assert_eq!(held.render(40), fresh.render(40));
}

#[test]
fn a_held_dial_goes_over_the_lane_until_it_is_let_go() {
    let gain = eq_field("band_3_gain");
    let ir = moving(sine(), eq(440.0), &[gain]);
    let mut lane = Playing::start(&ir);
    let mut held = Playing::start(&ir);
    let mut still = Playing::start(&ir);
    let _ = (lane.render(1), held.render(1), still.render(1));
    held.hold(gain, Some(12.0));
    still.hold(gain, Some(12.0));
    for playing in [&mut lane, &mut held] {
        playing.write(gain, true, 3.0);
    }
    let _ = still.render(1);
    assert_eq!(held.render(8), still.render(8));
    held.hold(gain, None);
    let _ = (held.render(400), lane.render(408));
    for (held, lane) in held.render(8).iter().zip(lane.render(8)) {
        assert!((held - lane).abs() < 1e-5, "{held} {lane}");
    }
}

#[test]
fn noise_gate_sine_in_hysteresis_band_stays_open_and_range_edit_preserves_state() {
    use crate::inserts::NoiseGateSettings;
    use crate::quantities::Milliseconds;

    let sine_amp = |amp: f32| IrNodeKind::Sine {
        frequency: Hertz::new(100.0).unwrap(),
        amplitude: Amplitude::new(amp).unwrap(),
    };

    for hold_ms in [0.0_f32, 15.0_f32] {
        let settings = NoiseGateSettings {
            threshold: Decibels::new(-20.0).unwrap(),
            range: Decibels::new(40.0).unwrap(),
            attack: Milliseconds::new(1.0).unwrap(),
            hold: Milliseconds::new(hold_ms).unwrap(),
            release: Milliseconds::new(10.0).unwrap(),
            hysteresis: Decibels::new(4.0).unwrap(),
            sidechain_enabled: false,
        };
        let mut playing = Playing::start(&chain(sine_amp(0.5), IrNodeKind::NoiseGate { settings }));
        let _ = playing.render(20);

        // Drop sine to -21.5 dBFS (inside [-24, -20] hysteresis band); zero crossings at 100 Hz
        // must NOT chatter the gate closed.
        let hyst_amp = 10.0_f32.powf(-21.5 / 20.0);
        playing.change(&chain(
            sine_amp(hyst_amp),
            IrNodeKind::NoiseGate { settings },
        ));
        let _ = playing.render(40);
        let tail = playing.render(40);
        let peak = tail.iter().fold(0.0_f32, |a, b| a.max(b.abs()));
        assert!(
            peak > hyst_amp * 0.85,
            "gate chattered closed in hysteresis band (hold={hold_ms} ms): peak={peak} vs amp={hyst_amp}"
        );

        // Live-changing `range` must succeed without `SettingsRefusal::State`.
        let new_range = NoiseGateSettings {
            range: Decibels::new(24.0).unwrap(),
            ..settings
        };
        playing.change(&chain(
            sine_amp(0.001),
            IrNodeKind::NoiseGate {
                settings: new_range,
            },
        ));
    }
}

#[test]
fn disabled_eq_band_and_dc_block_clear_stale_filter_state() {
    use crate::inserts::{AudioUtilitySettings, EqBandSettings, EqSettings, EqShape};
    use crate::quantities::Resonance;

    // 1. High-Q EQ band excited, disabled during silence, then re-enabled in silence -> zero ringing.
    let mut eq_on = EqSettings::default();
    eq_on.bands[2] = EqBandSettings {
        enabled: true,
        shape: EqShape::Bell,
        frequency: Hertz::new(1000.0).unwrap(),
        gain: Decibels::new(12.0).unwrap(),
        q: Resonance::new(18.0).unwrap(),
    };
    let mut eq_off = eq_on;
    eq_off.bands[2].enabled = false;
    let sine_amp = |amp: f32| IrNodeKind::Sine {
        frequency: Hertz::new(1000.0).unwrap(),
        amplitude: Amplitude::new(amp).unwrap(),
    };

    let mut eq_play = Playing::start(&chain(sine_amp(0.5), IrNodeKind::Eq { settings: eq_on }));
    let _ = eq_play.render(30);
    eq_play.change(&chain(sine_amp(0.0), IrNodeKind::Eq { settings: eq_off }));
    let _ = eq_play.render(4);
    eq_play.change(&chain(sine_amp(0.0), IrNodeKind::Eq { settings: eq_on }));
    let eq_peak = eq_play
        .render(8)
        .iter()
        .fold(0.0_f32, |a, b| a.max(b.abs()));
    assert_eq!(
        eq_peak, 0.0,
        "re-enabled EQ band leaked stale ringing: {eq_peak}"
    );

    // 2. AudioUtility DC blocker excited with DC, disabled in silence, re-enabled in silence -> zero transient.
    let dc_src = |amp: f32| IrNodeKind::Constant {
        level: Amplitude::new(amp).unwrap(),
    };
    let util = |dc_block: bool| IrNodeKind::AudioUtility {
        settings: AudioUtilitySettings {
            dc_block,
            ..Default::default()
        },
    };
    let mut dc_play = Playing::start(&chain(dc_src(0.5), util(true)));
    let _ = dc_play.render(20);
    dc_play.change(&chain(dc_src(0.0), util(false)));
    let _ = dc_play.render(2);
    dc_play.change(&chain(dc_src(0.0), util(true)));
    let dc_peak = dc_play
        .render(4)
        .iter()
        .fold(0.0_f32, |a, b| a.max(b.abs()));
    assert_eq!(
        dc_peak, 0.0,
        "re-enabled DC blocker leaked stale state transient: {dc_peak}"
    );
}

#[test]
fn cv_utilities_preserve_state_across_settings_update_and_refuse_seed_change() {
    use crate::voice::{
        ClockDividerSettings, SampleHoldMode, SampleHoldSettings, SampleHoldSource,
        SlewLimiterSettings, SlewShape, StepCount, VoiceNoiseSeed,
    };

    // 1. SlewLimiter preserves active ramp across live `fall` / `shape` changes.
    let slew_a = SlewLimiterSettings {
        rise: crate::quantities::Milliseconds::new(50.0).unwrap(),
        fall: crate::quantities::Milliseconds::new(50.0).unwrap(),
        link: false,
        shape: SlewShape::Linear,
    };
    let slew_b = SlewLimiterSettings {
        fall: crate::quantities::Milliseconds::new(200.0).unwrap(),
        ..slew_a
    };
    let mut slew_play = Playing::start(&wired(
        sine(),
        IrNodeKind::SlewLimiter { settings: slew_a },
        &[],
        true,
    ));
    let _ = slew_play.render(10);
    slew_play.change(&wired(
        sine(),
        IrNodeKind::SlewLimiter { settings: slew_b },
        &[],
        true,
    ));
    let _ = slew_play.render(4);

    // 2. SampleHold preserves held state on `slew` edit and refuses `seed` change (`State`).
    let sh_a = SampleHoldSettings {
        source: SampleHoldSource::Noise,
        mode: SampleHoldMode::SampleAndHold,
        slew: crate::quantities::Milliseconds::ZERO,
        seed: VoiceNoiseSeed::new(7),
    };
    let sh_slew = SampleHoldSettings {
        slew: crate::quantities::Milliseconds::new(15.0).unwrap(),
        ..sh_a
    };
    let sh_seed = SampleHoldSettings {
        seed: VoiceNoiseSeed::new(8),
        ..sh_a
    };
    let mut sh_play = Playing::start(&wired(
        sine(),
        IrNodeKind::SampleHold { settings: sh_a },
        &[],
        true,
    ));
    let _ = sh_play.render(10);
    sh_play.change(&wired(
        sine(),
        IrNodeKind::SampleHold { settings: sh_slew },
        &[],
        true,
    ));
    assert!(matches!(
        sh_play.update(&wired(
            sine(),
            IrNodeKind::SampleHold { settings: sh_seed },
            &[],
            true,
        )),
        Err(SettingsRefusal::State(_))
    ));

    // 3. ClockDivider preserves divider state across live `factor` / `pulse_width` edits.
    let clk_a = ClockDividerSettings {
        factor: StepCount::new(4),
        phase: StepCount::new(0),
        pulse_width: NormalizedValue::new(0.5).unwrap(),
    };
    let clk_b = ClockDividerSettings {
        factor: StepCount::new(2),
        phase: StepCount::new(1),
        pulse_width: NormalizedValue::new(0.25).unwrap(),
    };
    let mut clk_play = Playing::start(&wired(
        sine(),
        IrNodeKind::ClockDivider { settings: clk_a },
        &[],
        true,
    ));
    let _ = clk_play.render(10);
    clk_play.change(&wired(
        sine(),
        IrNodeKind::ClockDivider { settings: clk_b },
        &[],
        true,
    ));
    let _ = clk_play.render(4);
}

#[test]
fn mod_grid_control_script_resets_while_sibling_lfo_carries_over() {
    use crate::logical::{
        DerivedNodeIdentity, DerivedNodeRole, LogicalNodeIdentity, ProjectNamespace,
    };
    use crate::script::{
        CanonicalScriptIdentity, PreparedScriptSource, ProjectSeed, ScriptIdentity, ScriptStateId,
    };

    let ns = ProjectNamespace::from_bytes([0x2D; 16]);
    let lfo_id = NodeId::new(10);
    let script_id = NodeId::new(11);
    let out_id = NodeId::new(12);
    let lfo_role = DerivedNodeIdentity::new(DerivedNodeRole::ModGridModule {
        owner: LogicalNodeIdentity::new(ns, 100).unwrap(),
        track: None,
    })
    .unwrap();
    let script_canonical = CanonicalScriptIdentity::new(
        LogicalNodeIdentity::new(ns, 101).unwrap(),
        ScriptStateId::new(1),
    )
    .unwrap();

    let build = |rate_hz: f32, source: &str| {
        let prepared = PreparedScriptSource::control(source, SampleRate::DVD_QUALITY).unwrap();
        let mut ident =
            ScriptIdentity::new_canonical(script_id, script_canonical, ProjectSeed::new(1));
        let program = prepared.bind(&mut ident, &[]).unwrap();
        let mut lfo = wobble();
        if let IrNodeKind::Lfo { rate, .. } = &mut lfo {
            *rate = Hertz::new(rate_hz).unwrap();
        }
        let ir = GraphIr::builder()
            .derived_node(lfo_id, lfo_role, lfo, ExecutionScope::Global)
            .script(program, ExecutionScope::Global)
            .node(out_id, IrNodeKind::Output, ExecutionScope::Global)
            .build()
            .unwrap();
        compile(&ir, &config()).into_plan().unwrap()
    };

    let plan_a = build(2.0, "out1 = 0.25");
    let plan_b = build(3.0, "out1 = 0.75");
    let carried = super::lasting_states(&plan_a, &plan_b);
    let lfo_slot_a = plan_a.step_of(lfo_id).unwrap().node();
    let lfo_slot_b = plan_b.step_of(lfo_id).unwrap().node();
    let script_slot_a = plan_a.step_of(script_id).unwrap().node();
    let script_slot_b = plan_b.step_of(script_id).unwrap().node();

    assert!(
        carried.contains(&(lfo_slot_a, lfo_slot_b)),
        "Mod Grid LFO must carry lasting state across replacement"
    );
    assert!(
        !carried
            .iter()
            .any(|&(from, into)| from == script_slot_a || into == script_slot_b),
        "Mod Grid Control Script must start fresh on replacement (ADR-0111 exception / SOUND-INV-028)"
    );
}

#[test]
fn beat_detector_live_sensitivity_increase_opens_gate_on_sustained_signal() {
    use crate::quantities::Milliseconds;
    use crate::voice::BeatDetectorSettings;

    let build = |sensitivity: f32| {
        let one = NodeId::new(10);
        let amp_node = NodeId::new(11);
        GraphIr::builder()
            .node(
                SOURCE,
                IrNodeKind::Constant {
                    level: Amplitude::new(0.20).unwrap(),
                },
                ExecutionScope::Global,
            )
            .node(
                SUBJECT,
                IrNodeKind::BeatDetector {
                    settings: BeatDetectorSettings {
                        sensitivity: NormalizedValue::new(sensitivity).unwrap(),
                        filter_freq: Hertz::new(200.0).unwrap(),
                        hold_time: Milliseconds::new(20.0).unwrap(),
                    },
                },
                ExecutionScope::Global,
            )
            .node(
                one,
                IrNodeKind::Constant {
                    level: Amplitude::UNITY,
                },
                ExecutionScope::Global,
            )
            .node(amp_node, IrNodeKind::Amplifier, ExecutionScope::Global)
            .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
            .connect(
                (SOURCE, PortId::FIRST),
                (SUBJECT, PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (one, PortId::FIRST),
                (amp_node, PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (SUBJECT, PortId::new(1)),
                (amp_node, PortId::new(1)),
                SignalDomain::Control,
            )
            .connect(
                (amp_node, PortId::FIRST),
                (OUTPUT, PortId::FIRST),
                SignalDomain::Audio,
            )
            .build()
            .unwrap()
    };

    let mut playing = Playing::start(&build(0.0));
    let before = playing.render(32);
    assert_eq!(
        before[before.len() - 2],
        0.0,
        "gate stays closed at sensitivity 0.0 (threshold 0.60 > 0.20)"
    );
    playing.change(&build(0.5));
    let after = playing.render(4);
    assert_eq!(
        after[after.len() - 2],
        1.0,
        "raising sensitivity live to 0.5 (threshold 0.11 < 0.20) must open gate immediately"
    );
}
