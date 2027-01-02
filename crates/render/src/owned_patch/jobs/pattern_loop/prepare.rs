//! Compiles a pattern for looped playback.
use super::*;

impl PatternLoopPlayback {
    /// Prepare a pattern loop playback session covering the entire pattern at `SongTick::new(0)`.
    pub fn prepare_pattern(
        snapshot: &ProjectSnapshot,
        pattern: PatternId,
        instrument: InstrumentId,
        rate: DeviceSampleRate,
    ) -> Result<Self, JobError> {
        let pattern_length = pattern_length_of(snapshot, pattern)?;
        let window = PatternLoopWindow::full_pattern(pattern_length);
        let clock = LoopClock::prepare(snapshot, rate, SongTick::new(0), window)?;

        let instance = snapshot
            .document()
            .data()
            .instruments
            .iter()
            .find(|i| i.id == instrument)
            .ok_or_else(|| preparation(format!("Unknown instrument {}", instrument.as_u64())))?;
        let performance = &instance.performance;
        let route = GraphRoute::Loop(instance, pattern);
        let voices = route.voices();
        let range = performance.key_range;
        let transpose = performance.transpose.as_semitones();
        let (_, host, limits) = offline_export::settings(rate)?;
        let host = host
            .with_stealing_release_headroom(voices)
            .map_err(preparation)?;
        let graph = compile_route(snapshot, route, host, &limits, MixPolicy::FloatHeadroom)
            .map_err(|fault| grid_refusal::compilation(snapshot, &fault))?;
        let tuning = match graph.plan.prepared_tunings() {
            [tuning] => tuning.clone(),
            [] => {
                return Err(preparation(
                    "No tuned voice path. Connect the oscillator to the filter or amplifier and check the patch output.",
                ));
            }
            _ => {
                return Err(preparation(
                    "Multiple prepared tunings are unsupported in pattern loop playback",
                ));
            }
        };

        let mut params = LiveParameterTable::for_audition(snapshot, instance, &graph, host);
        let mut param_warning = crate::owned_patch::missing(&graph.dispositions);
        let automation = preview::Preview::prepare(
            snapshot,
            pattern,
            instance,
            &graph,
            clock.tempo(),
            &mut param_warning,
        )
        .map_err(preparation)?;
        let observation = ObservationMap::for_audition(snapshot, instance, &graph);

        let seq_source = ConnectionGeneration::issue().map_err(preparation)?;
        let monitor_source = ConnectionGeneration::issue().map_err(preparation)?;
        let midi_source = ConnectionGeneration::issue().map_err(preparation)?;
        let mut stream = LiveInputStream::prepare(
            graph.plan,
            host,
            graph.target,
            &[seq_source, monitor_source, midi_source],
            LIVE_EVENT_QUOTA,
            HOST_BYTES,
        )
        .map_err(preparation)?;
        let settings = SettingsBase::for_instrument(
            snapshot,
            instrument,
            Some(pattern),
            &stream,
            host,
            limits,
        );
        if !params.is_empty()
            && let Err(error) = stream.prepare_parameters(params.slots(), HOST_BYTES)
        {
            params.clear();
            crate::owned_patch::fault::append_warning(
                &mut param_warning,
                format!("Live controls unavailable: {error}"),
            );
        }

        let quota_cap =
            usize::try_from(LIVE_EVENT_QUOTA.get()).map_err(|_| JobError::Limit("event quota"))?;
        let pass_varying = pattern_is_pass_varying(snapshot, pattern);
        let mut player = Self {
            stream,
            settings,
            host,
            limits,
            observation,
            observers: None,
            snapshot: snapshot.clone(),
            pattern,
            instrument,
            clock,
            pass_varying,
            prepared_pass: LoopPassIndex::ZERO,
            range,
            transpose,
            tuning,
            voices,
            params,
            param_warning,
            automation,
            version: None,
            active_recording: None,
            sealed_recording: None,
            next_recording_source_gen: 1,
            seq_source,
            monitor_source,
            midi_source,
            seq_serial: EventSerial::default(),
            monitor_serial: EventSerial::default(),
            pending_outcomes: Vec::with_capacity(quota_cap),
            pending_seq_releases: Vec::new(),
            pending_monitor_releases: Vec::new(),
            overlays: BTreeMap::new(),
            intervals: Vec::new(),
            edges: Vec::new(),
            diagnostics: Vec::new(),
            chase_after_seek: false,
            chased_at: None,
            next_frame_at: SampleTime::ZERO,
            sounding_seq: Vec::new(),
            active_monitor: Vec::new(),
            controllers: Controllers::default(),
            handover: None,
            playing: true,
            faulted: false,
        };
        let initial =
            player.build_schedule(&player.snapshot, LoopPassIndex::ZERO, &player.overlays)?;
        player.install_schedule(initial);
        Ok(player)
    }
}

fn pattern_length_of(
    snapshot: &ProjectSnapshot,
    pattern_id: PatternId,
) -> Result<ClipLength, JobError> {
    snapshot
        .document()
        .data()
        .patterns
        .iter()
        .find(|p| p.id == pattern_id)
        .map(|p| p.length)
        .ok_or_else(|| preparation(format!("Unknown pattern {}", pattern_id.as_u64())))
}
