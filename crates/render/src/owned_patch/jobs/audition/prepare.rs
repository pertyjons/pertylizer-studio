//! Compiles one instrument for audition.
use super::*;

pub(super) fn mapped_key(
    key: MidiNote,
    range: KeyRange,
    transpose: Semitones,
) -> Result<MidiNote, JobError> {
    if !range.holds(key) {
        return Err(preparation("Key outside instrument range"));
    }
    sources::transpose_note(key, transpose)
        .ok_or_else(|| preparation("Transposed key outside MIDI range"))
}

pub(super) fn check_pitch(
    tuning: &perty_engine::tuning::PreparedTuning,
    key: MidiNote,
    rate: DeviceSampleRate,
) -> Result<(), JobError> {
    if tuning.frequency_of(key).as_f32() >= rate.as_f32() / 2.0 {
        return Err(preparation("Tuned key reaches or exceeds Nyquist"));
    }
    Ok(())
}

impl Audition {
    /// Does not inspect track assignments or require patterns or placements.
    pub fn prepare(
        snapshot: &ProjectSnapshot,
        instrument: InstrumentId,
        key: MidiNote,
        rate: DeviceSampleRate,
        controls: LiveControls,
    ) -> Result<Self, JobError> {
        Self::prepare_with_control_budget(
            snapshot,
            instrument,
            Some(key),
            rate,
            controls,
            HOST_BYTES,
        )
    }

    /// Cold preflight for an authored observer edit. Compile once, choosing a
    /// playable key from the instrument's own range. Never start the stream.
    pub fn probe_observation(
        snapshot: &ProjectSnapshot,
        instrument: InstrumentId,
        rate: DeviceSampleRate,
        target: &super::super::observation::ObservationTarget,
    ) -> Result<bool, JobError> {
        let audition = Self::prepare_with_control_budget(
            snapshot,
            instrument,
            None,
            rate,
            LiveControls::On,
            HOST_BYTES,
        )?;
        Ok(audition.observation.resolve(target).is_some())
    }

    pub(super) fn prepare_with_control_budget(
        snapshot: &ProjectSnapshot,
        instrument: InstrumentId,
        key: Option<MidiNote>,
        rate: DeviceSampleRate,
        controls: LiveControls,
        control_budget: PreparedBytes,
    ) -> Result<Self, JobError> {
        let instance = snapshot
            .document()
            .data()
            .instruments
            .iter()
            .find(|instance| instance.id == instrument)
            .ok_or_else(|| preparation(format!("Unknown instrument {}", instrument.as_u64())))?;
        let performance = &instance.performance;
        let route = GraphRoute::Audition(instance);
        let voices = route.voices();
        let range = performance.key_range;
        let transpose = performance.transpose.as_semitones();
        let requested = key
            .map(|note| mapped_key(note, range, transpose))
            .transpose()?;
        let (_, host, limits) = offline_export::settings(rate)?;
        let host = host
            .with_stealing_release_headroom(voices)
            .map_err(preparation)?;
        let graph = compile_route(snapshot, route, host, &limits, MixPolicy::FloatHeadroom)
            .map_err(|fault| grid_refusal::compilation(snapshot, &fault))?;
        let tuning = match graph.plan.prepared_tunings() {
            [tuning] => tuning,
            [] => {
                return Err(preparation(
                    "No tuned voice path. Connect the oscillator to the filter or amplifier and check the patch output.",
                ));
            }
            _ => {
                return Err(preparation(
                    "Multiple prepared tunings are unsupported in preview",
                ));
            }
        };
        let tuning = tuning.clone();
        let key = if let Some(key) = requested {
            check_pitch(&tuning, key, rate)?;
            key
        } else {
            (range.low().as_u8()..=range.high().as_u8())
                .filter_map(|raw| MidiNote::new(raw).ok())
                .filter_map(|note| mapped_key(note, range, transpose).ok())
                .find(|&key| check_pitch(&tuning, key, rate).is_ok())
                .ok_or_else(|| preparation("No playable key in the instrument range"))?
        };
        let source = ConnectionGeneration::issue().map_err(preparation)?;
        let mut params = match controls {
            LiveControls::Off => LiveParameterTable::default(),
            LiveControls::On => LiveParameterTable::for_audition(snapshot, instance, &graph, host),
        };
        let samplers = samplers::resolve(snapshot, instance, &graph, host)?;
        let mut unavailable = missing(&graph.dispositions);
        let observation = ObservationMap::for_audition(snapshot, instance, &graph);
        let mut stream =
            LiveInputStream::prepare(graph.plan, host, graph.target, &[source], KEYS, HOST_BYTES)
                .map_err(preparation)?;
        let settings =
            SettingsBase::for_instrument(snapshot, instrument, None, &stream, host, limits);
        if !params.is_empty() {
            // This atomic admission also checks the strict session share and total host bytes.
            if let Err(error) = stream.prepare_parameters(params.slots(), control_budget) {
                params.clear();
                crate::owned_patch::fault::append_warning(
                    &mut unavailable,
                    format!("Live controls unavailable: {error}"),
                );
            }
        }
        Ok(Self {
            stream,
            settings,
            handover: None,
            instrument,
            host,
            observation,
            samplers,
            observers: None,
            source,
            key,
            range,
            transpose,
            tuning,
            rate,
            voices,
            params,
            unavailable,
            version: None,
            last: None,
            edges: Vec::new(),
            onset: None,
            release: None,
            held: false,
            channel: MidiChannel::CH1,
            velocity: MidiVelocityByte::MAX,
            controllers: Controllers::default(),
            chord: Vec::new(),
            waiting: VecDeque::new(),
            extras: Vec::new(),
            chorded: false,
        })
    }
}
