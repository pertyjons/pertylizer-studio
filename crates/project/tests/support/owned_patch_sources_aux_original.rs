//! Frozen source assembly from 3ece7c2d through frozen auxiliary graph construction.
use super::super::graph_aux_original::lower_graph_original_aux as lower_graph;
use super::*;
pub(in super::super) fn compile_original_aux(
    snapshot: &ProjectSnapshot,
    requests: &[PlacementSourceRequest],
    host: HostProfile,
    limits: NativeLimits,
    policy: MixPolicy,
    ownership: VoiceOwnership,
) -> Result<NativeProgram> {
    let binding = binding(snapshot, requests, &limits)?;
    let timing_quote = TimingSiteStorageQuote::for_requests(snapshot, requests, &limits)?;
    let source_quote = SourceAssemblyStorageQuote::for_binding(
        snapshot,
        &binding,
        requests,
        &limits,
        timing_quote,
        ownership,
    )?;
    let mut graph = lower_graph(snapshot, &binding, host, &limits, policy, ownership)?;
    source_quote.validate_plan(&graph.plan)?;
    let map = tempo(snapshot, host, limits.clock)?;
    let mut contexts = source_storage::reserve(source_quote.context_entries(), "source contexts")?;
    let mut native_timing_sites =
        NativeSet::prepare(timing_quote.global_entries(), "global timing sites")?;
    let mut inputs = source_storage::reserve(source_quote.input_entries(), "source inputs")?;
    let mut dispositions =
        source_storage::reserve(source_quote.disposition_entries(), "source dispositions")?;
    for disposition in std::mem::take(&mut graph.dispositions) {
        source_storage::push(&mut dispositions, disposition, "source dispositions")?;
    }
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
        source_storage::push(
            &mut dispositions,
            Disposition::V1InertPlacementGain(placed.id),
            "source dispositions",
        )?;
        source_storage::push(&mut contexts, context, "source contexts")?;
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
            source_storage::push(&mut inputs, input, "source inputs")?;
        }
    }
    let projection = project_intervals(map, inputs, limits.projection)?;
    let notes = admit_projected_notes(&graph.plan, projection, limits.notes)?;
    source_storage::push(
        &mut dispositions,
        Disposition::NativeConfiguredNoteResources,
        "source dispositions",
    )?;
    for (note, graph, node) in native_timing_sites.iter().copied() {
        source_storage::push(
            &mut dispositions,
            Disposition::NativeNoteScopeTiming { note, graph, node },
            "source dispositions",
        )?;
    }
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
        dispositions,
    })
}
