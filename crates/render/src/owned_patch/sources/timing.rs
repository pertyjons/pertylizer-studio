//! Tempo and note timing sites.
use super::*;
use perty_project::note_grid::NoteGridConfig;

type NativeTimingSite = (NoteId, GraphId, NodeId);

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
    let mut changes = Vec::new();
    for change in &transport.tempo_changes {
        let at = MusicalTick::new(change.at.as_u64());
        let bpm = checked(Bpm::new(change.bpm.as_f64()))?;
        changes.push(match change.shape {
            TempoShape::Step => TempoChange::step(at, bpm),
            TempoShape::LinearPeriod => TempoChange::ramp(at, bpm),
        });
    }
    let mut bars = Vec::new();
    for change in transport.meter_points() {
        let meter = change.meter;
        let quarters =
            f64::from(meter.numerator.as_u16()) * 4.0 / f64::from(meter.denominator.as_u16());
        bars.push(BarChange {
            at: MusicalTick::new(change.at.as_u64()),
            length: checked(BarBeats::new(quarters))?,
        });
    }
    let map = checked(TempoMap::new(
        checked(Bpm::new(transport.default_tempo.as_f64()))?,
        &changes,
        host.capabilities().sample_rate(),
    ))?;
    checked(map.with_bars(bars))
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
) -> Result<BTreeSet<NativeTimingSite>> {
    let mut sites = BTreeSet::new();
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
                sites.insert((source.note, graph_id, *node));
            }
        }
    }
    Ok(sites)
}

fn is_timing_site(config: &NoteGridConfig) -> bool {
    matches!(
        config,
        NoteGridConfig::Delay { .. } | NoteGridConfig::Ratchet { .. }
    )
}
