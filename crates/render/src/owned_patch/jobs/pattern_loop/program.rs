//! A pattern compiled for looped playback.
use super::*;

/// Off-audio compiled pattern loop replacement candidate that can be built on a background
/// thread and handed to [`PatternLoopPlayback::replace_running_compiled`] without stalling
/// paced audio production.
#[must_use]
pub struct PreparedPatternLoopProgram {
    pub(super) snapshot: ProjectSnapshot,
    pub(super) pattern: PatternId,
    pub(super) instrument: InstrumentId,
    pub(super) rate: DeviceSampleRate,
    pub(super) anchor: SongTick,
    pub(super) window: PatternLoopWindow,
    pub(super) tracks_full_pattern: bool,
    pub(super) clock: LoopClock,
    pub(super) plan: CompiledPlan,
    pub(super) target: NoteSlot,
    pub(super) host: HostProfile,
    pub(super) limits: NativeLimits,
    pub(super) observation: ObservationMap,
    pub(super) range: KeyRange,
    pub(super) transpose: Semitones,
    pub(super) tuning: perty_engine::tuning::PreparedTuning,
    pub(super) voices: VoiceCount,
    pub(super) params: LiveParameterTable,
    pub(super) param_warning: Option<String>,
    pub(super) controls: CutoffControls,
}

impl PreparedPatternLoopProgram {
    /// Compile `snapshot` off-audio for `pattern` and `instrument` at `rate` without
    /// touching any active playback session.
    pub fn compile(
        snapshot: &ProjectSnapshot,
        pattern: PatternId,
        instrument: InstrumentId,
        rate: DeviceSampleRate,
        anchor: SongTick,
        window: Option<PatternLoopWindow>,
        controls: CutoffControls,
    ) -> Result<Box<Self>, JobError> {
        let pattern_length = pattern_length_of(snapshot, pattern)?;
        let (resolved_window, tracks_full_pattern) = match window {
            Some(explicit) => (explicit, false),
            None => (PatternLoopWindow::full_pattern(pattern_length), true),
        };
        let clock = LoopClock::prepare(snapshot, rate, anchor, resolved_window)?;

        let instance = snapshot
            .document()
            .data()
            .instruments
            .iter()
            .find(|i| i.id == instrument)
            .ok_or_else(|| preparation(format!("Unknown instrument {}", instrument.as_u64())))?;
        let performance = &instance.performance;
        let route = GraphRoute::Audition(instance);
        let voices = route
            .voices(VoiceOwnership::Exclusive)
            .map_err(preparation)?;
        let range = performance.key_range;
        let transpose = performance.transpose.as_semitones();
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

        let max_slots = usize::try_from(
            host.limits()
                .events()
                .shares()
                .session_event_share()
                .get()
                .saturating_sub(1),
        )
        .unwrap_or(0);
        let (params, param_warning) = match controls {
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
                if !missing.is_empty() || table.is_empty() {
                    return Err(preparation("Required filter cutoff unavailable in patch"));
                }
                (table, None)
            }
        };

        let observation = ObservationMap::for_audition(snapshot, instance, &graph);
        Ok(Box::new(Self {
            snapshot: snapshot.clone(),
            pattern,
            instrument,
            rate,
            anchor,
            window: resolved_window,
            tracks_full_pattern,
            clock,
            plan: graph.plan,
            target: graph.target,
            host,
            limits,
            observation,
            range,
            transpose,
            tuning,
            voices,
            params,
            param_warning,
            controls,
        }))
    }

    #[must_use]
    pub fn plan(&self) -> &CompiledPlan {
        &self.plan
    }

    pub fn observation(&self) -> &ObservationMap {
        &self.observation
    }

    pub const fn pattern(&self) -> PatternId {
        self.pattern
    }

    pub const fn instrument(&self) -> InstrumentId {
        self.instrument
    }

    pub const fn rate(&self) -> DeviceSampleRate {
        self.rate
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
