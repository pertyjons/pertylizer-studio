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

#[cfg(test)]
pub(super) fn live_cutoff(
    slot: perty_engine::plan::ParameterSlot,
    rate: perty_engine::plan::ControlRate,
    mut note_targets: impl Iterator<Item = perty_engine::plan::ParameterSlot>,
    mut note_magnitudes: impl Iterator<Item = perty_engine::plan::ParameterSlot>,
) -> bool {
    rate == perty_engine::plan::ControlRate::Quantum
        && !note_targets.any(|target| target == slot)
        && !note_magnitudes.any(|target| target == slot)
}

impl Audition {
    /// Does not inspect track assignments or require patterns or placements.
    /// Each requested filter is resolved against this plan before the first note.
    pub fn prepare(
        snapshot: &ProjectSnapshot,
        instrument: InstrumentId,
        key: MidiNote,
        rate: DeviceSampleRate,
        controls: CutoffControls,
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
            CutoffControls::Available,
            HOST_BYTES,
        )?;
        Ok(audition.observation.resolve(target).is_some())
    }

    pub(super) fn prepare_with_control_budget(
        snapshot: &ProjectSnapshot,
        instrument: InstrumentId,
        key: Option<MidiNote>,
        rate: DeviceSampleRate,
        controls: CutoffControls,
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
        let voices = route
            .voices(VoiceOwnership::Exclusive)
            .map_err(preparation)?;
        let range = performance.key_range;
        let transpose = performance.transpose.as_semitones();
        let requested = key
            .map(|note| mapped_key(note, range, transpose))
            .transpose()?;
        let (_, host, limits) = offline_export::audition_settings(rate)?;
        let host = host
            .with_stealing_release_headroom(voices)
            .map_err(preparation)?;
        let graph = compile_route(
            snapshot,
            route,
            host,
            &limits,
            MixPolicy::FloatHeadroom,
            VoiceOwnership::Exclusive,
        )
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
        let source = SimulatedNoteInput::new(
            EndpointId::new("Studio patch preview".into()).map_err(preparation)?,
            InputLimits {
                cells: InputCapacity::new(KEYS.get()).map_err(preparation)?,
                bytes: PreparedBytes::measured(65536),
            },
        )
        .map_err(preparation)?
        .begin()
        .map_err(preparation)?;
        let max_slots = usize::try_from(
            host.limits()
                .events()
                .shares()
                .session_event_share()
                .get()
                .saturating_sub(1),
        )
        .unwrap_or(0);
        let (mut params, mut unavailable) = match controls {
            CutoffControls::Disabled => (LiveParameterTable::empty(rate), None),
            CutoffControls::Available => {
                let (table, mut missing) = LiveParameterTable::for_audition(
                    snapshot,
                    instance,
                    &graph,
                    rate,
                    None,
                    Some(max_slots),
                );
                let warning = (!missing.is_empty()).then(|| {
                    missing.sort_unstable();
                    format!(
                        "Live cutoff unavailable for filter IDs {}",
                        missing
                            .iter()
                            .map(|id| id.as_u64().to_string())
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                });
                (table, warning)
            }
            CutoffControls::Required(node) => {
                let (table, missing) = LiveParameterTable::for_audition(
                    snapshot,
                    instance,
                    &graph,
                    rate,
                    Some(node),
                    Some(max_slots),
                );
                if !missing.is_empty() {
                    return Err(preparation("Filter cutoff unavailable in this patch"));
                }
                if table.is_empty() {
                    return Err(preparation("Cutoff target must be an instrument filter"));
                }
                (table, None)
            }
        };
        let plan = graph.plan.clone();
        let samplers = samplers::resolve(snapshot, instance, &graph, host)?;
        let observation = ObservationMap::for_audition(snapshot, instance, &graph);
        let mut stream =
            LiveInputStream::prepare(graph.plan, host, graph.target, &[source], KEYS, HOST_BYTES)
                .map_err(preparation)?;
        if !params.is_empty() {
            // This atomic admission also checks the strict session share and total host bytes.
            if let Err(error) = stream.prepare_parameters(params.slots(), control_budget) {
                if controls != CutoffControls::Available {
                    return Err(preparation(error));
                }
                params.clear();
                unavailable = Some(format!("All live cutoffs unavailable: {error}"));
            }
        }
        Ok(Self {
            stream,
            plan,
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
            chord: Vec::new(),
            waiting: VecDeque::new(),
            extras: Vec::new(),
            chorded: false,
        })
    }
}
