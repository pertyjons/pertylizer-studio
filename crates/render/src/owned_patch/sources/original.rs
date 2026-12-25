//! Frozen source assembly/tempo from a8349f31; imports/caller/visibility adapters only.
use super::*;
fn tempo(
    snapshot: &ProjectSnapshot,
    host: HostProfile,
    limit: NoteClockSegmentCount,
) -> Result<TempoMap> {
    checked(perty_script::validate_portable_note_environment())?;
    let transport = &snapshot.document().data().transport;
    let baseline = usize::from(
        transport
            .tempo_changes
            .first()
            .map(|change| change.at.as_u64())
            != Some(0),
    );
    let required = transport
        .tempo_changes
        .len()
        .checked_add(baseline)
        .ok_or(Fault::Overflow("tempo segments"))?;
    if required > limit.get() {
        return Err(Fault::ClockSegments {
            required: NoteClockSegmentCount::new(required),
            limit,
        });
    }
    let changes: Vec<_> = transport
        .tempo_changes
        .iter()
        .map(|change| {
            let at = MusicalTick::new(change.at.as_u64());
            let bpm = checked(Bpm::new(change.bpm.as_f64()))?;
            Ok(match change.shape {
                TempoShape::Step => TempoChange::step(at, bpm),
                TempoShape::LinearPeriod => TempoChange::ramp(at, bpm),
            })
        })
        .collect::<Result<_>>()?;
    checked(TempoMap::new(
        checked(Bpm::new(transport.default_tempo.as_f64()))?,
        &changes,
        host.capabilities().sample_rate(),
    ))
}

pub(crate) fn compile_original(
    snapshot: &ProjectSnapshot,
    requests: &[PlacementSourceRequest],
    host: HostProfile,
    limits: NativeLimits,
    policy: MixPolicy,
    ownership: VoiceOwnership,
) -> Result<NativeProgram> {
    let binding = binding(snapshot, requests, &limits)?;
    let timing_quote = TimingSiteStorageQuote::for_requests(snapshot, requests, &limits)?;
    let mut graph = lower_graph(snapshot, &binding, host, &limits, policy, ownership)?;
    let map = tempo(snapshot, host, limits.clock)?;
    let mut contexts = Vec::new();
    let mut native_timing_sites =
        NativeSet::prepare(timing_quote.global_entries(), "global timing sites")?;
    let mut inputs = Vec::new();
    let mut work = 0_usize;
    let mut material = 0_usize;
    let mut raw = 0_usize;
    for request in requests {
        let placed = source_placement(snapshot, request)?;
        let source = snapshot
            .prepare_placement_source(*request, limits.source, limits.clock)
            .map_err(|source| Fault::Source {
                placement: request.placement(),
                source,
            })?;
        let local_sites = note_timing_sites(snapshot, placed, &limits)?;
        for site in local_sites.iter() {
            native_timing_sites.insert(*site)?;
        }
        // A single local set is live during each merge. Destroy it before the
        // next request, as the quote uses the largest local backing, not a sum.
        drop(local_sites);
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
        graph
            .dispositions
            .push(Disposition::V1InertPlacementGain(placed.id));
        contexts.push(context);
        for body in bodies {
            let payload = NativeIntent::prepare(body, placed, binding.instance, graph.target)?;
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
    let notes = admit_projected_notes(&graph.plan, projection, limits.notes)?;
    graph
        .dispositions
        .push(Disposition::NativeConfiguredNoteResources);
    graph.dispositions.extend(
        native_timing_sites
            .iter()
            .copied()
            .map(|(note, graph, node)| Disposition::NativeNoteScopeTiming { note, graph, node }),
    );
    Ok(NativeProgram {
        snapshot: snapshot.clone(),
        plan: std::sync::Arc::new(graph.plan),
        #[cfg(feature = "mixed-source-rehearsal")]
        target: Some(graph.target),
        notes,
        contexts,
        authored: graph.authored,
        derived: graph.derived,
        lowered_nodes: graph.lowered_nodes,
        lowered_edges: graph.lowered_edges,
        modulations: graph.modulations,
        dispositions: graph.dispositions,
    })
}
