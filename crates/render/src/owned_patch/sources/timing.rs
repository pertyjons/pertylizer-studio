//! Tempo and note timing sites.
use super::*;

pub(in super::super) fn tempo(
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
    let mut changes = source_storage::reserve(
        source_storage::SourceStorageEntries::new(transport.tempo_changes.len()),
        "tempo changes",
    )?;
    for change in &transport.tempo_changes {
        let at = MusicalTick::new(change.at.as_u64());
        let bpm = checked(Bpm::new(change.bpm.as_f64()))?;
        let change = match change.shape {
            TempoShape::Step => TempoChange::step(at, bpm),
            TempoShape::LinearPeriod => TempoChange::ramp(at, bpm),
        };
        source_storage::push(&mut changes, change, "tempo changes")?;
    }
    checked(TempoMap::new(
        checked(Bpm::new(transport.default_tempo.as_f64()))?,
        &changes,
        host.capabilities().sample_rate(),
    ))
}

pub(super) fn accumulate(total: &mut usize, amount: usize, field: &'static str) -> Result<()> {
    *total = total.checked_add(amount).ok_or(Fault::Overflow(field))?;
    Ok(())
}

// Conservative admitted-site metadata, not a claim that every site emitted an event.
pub(super) fn note_timing_sites(
    snapshot: &ProjectSnapshot,
    placed: &PatternPlacement,
    limits: &NativeLimits,
) -> Result<NativeSet<NativeTimingSite>> {
    let entries = TimingSiteStorageQuote::placement_entries(snapshot, placed, limits)?;
    let mut sites = NativeSet::prepare(entries, "placement timing sites")?;
    let data = snapshot.document().data();
    let pattern = checked(
        snapshot
            .document()
            .analyze_pattern_note_graph(placed.pattern, limits.source.graph),
    )?;
    for source in pattern.seeded_sources() {
        let Some(graph_id) = source.note_graph else {
            continue;
        };
        let graph = data
            .note_graphs
            .iter()
            .find(|g| g.id == graph_id)
            .ok_or_else(|| unsupported(graph_id, "note graph"))?;
        let analysis = checked(
            snapshot
                .document()
                .analyze_note_graph(graph_id, limits.source.graph),
        )?;
        for node in analysis.stream_spine() {
            let config = graph
                .nodes
                .iter()
                .find(|n| n.id == *node)
                .ok_or_else(|| unsupported(*node, "note graph node"))?;
            if is_timing_site(&config.config) {
                sites.insert((source.note, graph_id, *node))?;
            }
        }
    }
    Ok(sites)
}
