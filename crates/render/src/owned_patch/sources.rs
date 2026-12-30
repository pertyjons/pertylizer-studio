//! Full captured source bodies become projected exact notes for the real owned graph.
mod intent;
mod timing;
use super::*;
pub use intent::{NativeIntent, VoiceFilter};
use perty_engine::{
    articulation::{
        GlideInterpolation as EngineGlideInterpolation, GlideSource as EngineGlideSource,
        NoteArticulation, NoteGlideIntent, NoteVibratoIntent, VibratoShape as EngineVibratoShape,
    },
    quantities::{Hertz, MidiNote, Seconds, Semitones, Velocity},
    schedule::exact::notes::{ExactNoteTarget, ProjectedNoteIntent, admit_projected_notes},
    tempo::{
        Bpm, MusicalTick, TempoChange, TempoMap,
        projection::{IntervalProjectionInput, ProjectionInterval, project_intervals},
    },
};
use perty_project::{
    note_intervals::NoteIntervalDisposition,
    occurrence::{LocalNoteTick, LogicalNoteOccurrence},
    transport::TempoShape,
};
pub(super) use timing::tempo;
use timing::{accumulate, note_timing_sites};
#[allow(clippy::cast_possible_truncation)]
pub(super) fn transpose_note(
    note: perty_core::MidiNote,
    semitones: perty_core::Semitones,
) -> Option<perty_core::MidiNote> {
    let offset = semitones.as_f32().round();
    // No key on the MIDI keyboard can survive a larger offset.
    if !(-127.0..=127.0).contains(&offset) {
        return None;
    }
    let shifted = i16::from(note.as_u8()) + offset as i16;
    u8::try_from(shifted)
        .ok()
        .and_then(|raw| perty_core::MidiNote::new(raw).ok())
}
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub(crate) enum ArticulationMappingError {
    #[error("glide source pitch out of MIDI range after placement transpose")]
    PlacementGlidePitchOutOfRange,
    #[error("glide source pitch out of MIDI range after instrument transpose")]
    InstrumentGlidePitchOutOfRange,
    #[error(transparent)]
    Quantity(#[from] perty_core::UnitError),
    #[error(transparent)]
    Articulation(#[from] perty_engine::articulation::ArticulationError),
}

pub(crate) fn build_note_articulation(
    note: &perty_project::note_intervals::PreparedNoteInterval,
    placement_transpose: Option<perty_core::Semitones>,
    instrument_transpose: perty_core::Semitones,
) -> std::result::Result<NoteArticulation, ArticulationMappingError> {
    let glide = if let Some(authored) = note.glide() {
        let from = match authored.from {
            perty_project::notes::GlideFrom::Semitones(offset) => {
                EngineGlideSource::Relative(Semitones::new(offset.as_semitones().as_f32())?)
            }
            perty_project::notes::GlideFrom::Pitch(source_pitch) => {
                let placed_src = match placement_transpose {
                    Some(shift) => transpose_note(source_pitch, shift)
                        .ok_or(ArticulationMappingError::PlacementGlidePitchOutOfRange)?,
                    None => source_pitch,
                };
                let inst_src = transpose_note(placed_src, instrument_transpose)
                    .ok_or(ArticulationMappingError::InstrumentGlidePitchOutOfRange)?;
                EngineGlideSource::Key(MidiNote::new(inst_src.as_u8())?)
            }
        };
        let duration = Seconds::new(authored.time.as_milliseconds().as_f32() / 1000.0)?;
        let interpolation = match authored.interpolation {
            perty_project::notes::GlideInterpolation::Continuous => {
                EngineGlideInterpolation::Continuous
            }
            perty_project::notes::GlideInterpolation::Stepped => EngineGlideInterpolation::Stepped,
        };
        Some(NoteGlideIntent::new(from, duration, interpolation)?)
    } else {
        None
    };

    let vibrato = if let Some(authored) = note.vibrato() {
        let depth = Semitones::new(authored.depth.as_semitones().as_f32())?;
        let rate = Hertz::new(authored.rate.as_hertz().as_f32())?;
        let fade_in = Seconds::new(authored.delay.as_milliseconds().as_f32() / 1000.0)?;
        let shape = match authored.shape {
            perty_project::notes::VibratoShape::Sine => EngineVibratoShape::Sine,
            perty_project::notes::VibratoShape::Triangle => EngineVibratoShape::Triangle,
            perty_project::notes::VibratoShape::Square => EngineVibratoShape::Square,
            perty_project::notes::VibratoShape::Saw => EngineVibratoShape::Saw,
        };
        Some(NoteVibratoIntent::new(depth, rate, fade_in, shape)?)
    } else {
        None
    };

    Ok(NoteArticulation {
        legato: note.legato(),
        glide,
        vibrato,
        lane: NoteLane::FIRST,
    })
}

pub(super) enum InstrumentTargets {
    Single {
        instrument: InstrumentId,
        slot: NoteSlot,
    },
    Project(BTreeMap<InstrumentId, NoteSlot>),
}
impl InstrumentTargets {
    fn for_instrument(&self, instrument: InstrumentId) -> Result<NoteSlot> {
        match self {
            Self::Single {
                instrument: expected,
                slot,
            } if *expected == instrument => Ok(*slot),
            Self::Project(targets) => targets
                .get(&instrument)
                .copied()
                .ok_or_else(|| unsupported(instrument, "compiled instrument target")),
            Self::Single { .. } => Err(unsupported(
                instrument,
                "foreign compiled instrument target",
            )),
        }
    }
    #[cfg(test)]
    fn live_target(&self) -> Option<NoteSlot> {
        match self {
            Self::Single { slot, .. } => Some(*slot),
            Self::Project(_) => None,
        }
    }
}

fn placed_lane(snapshot: &ProjectSnapshot, placed: &PatternPlacement) -> Result<NoteLane> {
    let track = (snapshot.document().data().tracks.iter())
        .find_map(|track| match track {
            Track::Instrument(track) if track.id == placed.track => Some(track),
            _ => None,
        })
        .ok_or_else(|| unsupported(placed.id, "instrument track binding"))?;
    track_lane(snapshot, track)
}

/// Compiles everything that can play. An instrument or a clip that cannot is left out
/// and named in the dispositions. A project where nothing can play fails.
pub(super) fn compile(
    snapshot: &ProjectSnapshot,
    requests: &[PlacementSourceRequest],
    host: HostProfile,
    limits: NativeLimits,
    policy: MixPolicy,
) -> Result<NativeProgram> {
    let data = snapshot.document().data();
    let mut requests = requests.to_vec();
    let mut left_out = Vec::new();
    let mut first = None;
    loop {
        let (part, fault) = match compile_all(snapshot, &requests, host, limits, policy) {
            Ok(mut program) => {
                program.dispositions.extend(left_out);
                return Ok(program);
            }
            Err(Fault::Part { part, source }) => (part, source),
            Err(fault) => return Err(fault),
        };
        let before = requests.len();
        let name = match part {
            Part::Instrument(id) => {
                requests.retain(|request| {
                    !project_graph::requested_instance(snapshot, request)
                        .is_ok_and(|instrument| instrument == id)
                });
                let instrument = data.instruments.iter().find(|entry| entry.id == id);
                instrument.map_or_else(String::new, |entry| entry.name.to_string())
            }
            Part::Clip(id) => {
                requests.retain(|request| request.placement() != id);
                let pattern = data.placements.iter().find_map(|placed| match placed {
                    Placement::Pattern(placed) if placed.id == id => Some(placed.pattern),
                    _ => None,
                });
                let pattern = data.patterns.iter().find(|entry| Some(entry.id) == pattern);
                pattern.map_or_else(String::new, |entry| format!("a clip of {}", entry.name))
            }
        };
        if requests.is_empty() || requests.len() == before {
            return Err(first.unwrap_or(*fault));
        }
        note(
            &mut left_out,
            Disposition::left_out(snapshot, &name, &fault),
        );
        first.get_or_insert(*fault);
    }
}

fn compile_all(
    snapshot: &ProjectSnapshot,
    requests: &[PlacementSourceRequest],
    host: HostProfile,
    limits: NativeLimits,
    policy: MixPolicy,
) -> Result<NativeProgram> {
    check_pcm_profile(host, &limits)?;
    let bindings = compiler_bindings(snapshot, requests, &limits)?;
    let mut graph = match bindings {
        CompilerBindings::Single(binding) => lower_graph(snapshot, &binding, host, &limits, policy)
            .map_err(|fault| fault.in_part(Part::Instrument(binding.instance.id)))?
            .map_target(|slot| InstrumentTargets::Single {
                instrument: binding.instance.id,
                slot,
            }),
        CompilerBindings::Project => {
            project_graph::compile(snapshot, requests, host, &limits, policy)?
                .map_target(InstrumentTargets::Project)
        }
    };
    let map = tempo(snapshot, host, limits.clock)?;
    let mut contexts = Vec::new();
    let mut native_timing_sites = BTreeSet::new();
    let mut inputs = Vec::new();
    let mut dispositions = std::mem::take(&mut graph.dispositions);
    let mut work = 0_usize;
    let mut material = 0_usize;
    let mut raw = 0_usize;
    for request in requests {
        let placed = source_placement(snapshot, request)?;
        let instrument = project_graph::requested_instance(snapshot, request)?;
        let instance = snapshot
            .document()
            .data()
            .instruments
            .iter()
            .find(|instance| instance.id == instrument)
            .ok_or_else(|| unsupported(instrument, "source instrument"))?;
        let target = graph.target.for_instrument(instrument)?;
        let lane = placed_lane(snapshot, placed)?;
        let source = snapshot
            .prepare_placement_source(*request, limits.source, limits.clock)
            .map_err(|source| {
                let placement = request.placement();
                Fault::Source { placement, source }.in_part(Part::Clip(placement))
            })?;
        native_timing_sites.extend(
            note_timing_sites(snapshot, placed, &limits)
                .map_err(|fault| fault.in_part(Part::Clip(placed.id)))?,
        );
        let clock = checked(
            snapshot
                .document()
                .placement_clock_binding(request.placement(), request.placement_pass()),
        )?;
        let (context, bodies) = source.into_compilation_parts();
        accumulate(
            &mut raw,
            context.source().source_intent().raw().len(),
            "combined raw sources",
        )?;
        accumulate(
            &mut raw,
            context.source().source_intent().ornamented().len(),
            "combined ornamented sources",
        )?;
        if raw > limits.source.sources.get() {
            return Err(Fault::Sources {
                required: NoteSourceCount::new(raw),
                limit: limits.source.sources,
            });
        }
        accumulate(
            &mut work,
            context.source().work().get(),
            "combined source work",
        )?;
        if work > limits.source.work.get() {
            return Err(Fault::Work {
                required: NoteTransformWork::new(work),
                limit: limits.source.work,
            });
        }
        for count in [
            context.source().source_intent().raw().len(),
            context.source().source_intent().ornamented().len(),
            context.source().stream_rejections().len(),
            context.source().diagnostics().len(),
            bodies.len(),
        ] {
            accumulate(&mut material, count, "combined source material")?;
        }
        if material > limits.source.material.get() {
            return Err(Fault::Material {
                required: NoteMaterialCount::new(material),
                limit: limits.source.material,
            });
        }
        dispositions.push(Disposition::V1InertPlacementGain(placed.id));
        contexts.push(context);
        for body in bodies {
            let payload = NativeIntent::prepare(body, placed, instance, target, lane)
                .map_err(|fault| fault.in_part(Part::Clip(placed.id)))?;
            let input = match (&payload.source, payload.filter) {
                (NoteIntervalDisposition::Interval(note), None) => {
                    let tick = |local: LocalNoteTick| -> Result<MusicalTick> {
                        let absolute = checked(clock.song_tick(local))?;
                        Ok(MusicalTick::new(
                            u64::try_from(absolute.as_i128())
                                .map_err(|_| Fault::Overflow("absolute song tick"))?,
                        ))
                    };
                    let interval = checked(ProjectionInterval::new(
                        tick(note.start().as_local_tick())?,
                        tick(note.end().as_local_tick())?,
                    ))?;
                    IntervalProjectionInput::Interval { interval, payload }
                }
                _ => IntervalProjectionInput::Omitted(payload),
            };
            inputs.push(input);
        }
    }
    let projection = project_intervals(map, inputs, limits.projection)?;
    let any_mono = snapshot.document().data().instruments.iter().any(|inst| {
        matches!(
            inst.performance.allocation_mode,
            perty_project::document::AllocationMode::Mono
        )
    });
    let per_note_events = if any_mono { 4usize } else { 2usize };
    let reserved_note_events = projection
        .dispositions()
        .iter()
        .filter(|d| {
            matches!(
                d,
                perty_engine::tempo::projection::IntervalProjectionDisposition::Interval(_)
            )
        })
        .count()
        .saturating_mul(per_note_events);
    let controls = automation::collect_events(
        snapshot,
        &graph.plan,
        &graph.authored,
        &graph.derived,
        projection.tempo_map(),
        requests.iter().map(|r| r.stop()).max(),
        limits.notes.events,
        reserved_note_events,
        &mut dispositions,
    )?;
    let notes = if controls.is_empty() {
        admit_projected_notes(&graph.plan, projection, limits.notes)?
    } else {
        perty_engine::schedule::exact::notes::admit_projected_notes_with_controls(
            &graph.plan,
            projection,
            limits.notes,
            &controls,
        )?
    };
    dispositions.push(Disposition::NativeConfiguredNoteResources);
    for (note, graph, node) in native_timing_sites.iter().copied() {
        dispositions.push(Disposition::NativeNoteScopeTiming { note, graph, node });
    }
    Ok(NativeProgram {
        snapshot: snapshot.clone(),
        plan: std::sync::Arc::new(graph.plan),
        #[cfg(test)]
        target: graph.target.live_target(),
        notes,
        contexts,
        authored: graph.authored,
        derived: graph.derived,
        lowered_nodes: graph.lowered_nodes,
        lowered_edges: graph.lowered_edges,
        modulations: graph.modulations,
        dispositions,
    })
}

#[cfg(test)]
mod tests;
