//! Independent canonical effect census. Intent declarations are checked against
//! observed typed records and never count as evidence that a change occurred.
use super::*;

pub(super) struct ObservedChanges {
    pub affected: Vec<AffectedReference>,
}
fn failure() -> OperationDiagnostic {
    diagnostic(
        DiagnosticCode::InternalFailure,
        DiagnosticPath::Candidate,
        "canonical typed changes disagree with declared operation effects",
    )
}
pub(super) fn detect(
    old: &ProjectDocument,
    new: &ProjectDocument,
    created: &[EntityIdentity],
    touched: &BTreeSet<EditedEntity>,
) -> Result<ObservedChanges, OperationDiagnostic> {
    let old_ids: BTreeSet<_> = old
        .identity_table()
        .map_err(|_| failure())?
        .identities()
        .collect();
    let new_ids: BTreeSet<_> = new
        .identity_table()
        .map_err(|_| failure())?
        .identities()
        .collect();
    let additions: BTreeSet<_> = new_ids.difference(&old_ids).copied().collect();
    let declared: BTreeSet<_> = created.iter().copied().collect();
    if declared.len() != created.len() || declared != additions {
        return Err(failure());
    }
    let old = old.data();
    let new = new.data();
    let census: BTreeSet<_> = entities(old).union(&entities(new)).copied().collect();
    let changes: BTreeSet<_> = census.into_iter().filter(|e| e.changed(old, new)).collect();
    let expected: BTreeSet<_> = touched
        .iter()
        .filter(|e| e.changed(old, new))
        .copied()
        .collect();
    if changes != expected || !unchanged_remainder(old, new) {
        return Err(failure());
    }
    // Nested declarations (Script states and editor groups) are covered by
    // their complete typed node/layout records, and independently by the census.
    let mut affected: BTreeSet<_> = changes.iter().map(|e| e.reference()).collect();
    affected.extend(additions.into_iter().map(AffectedReference::Entity));
    affected.extend(
        old_ids
            .difference(&new_ids)
            .copied()
            .map(AffectedReference::Entity),
    );
    Ok(ObservedChanges {
        affected: affected.into_iter().collect(),
    })
}

pub(super) fn entities(data: &ProjectCandidate) -> BTreeSet<EditedEntity> {
    let mut all = BTreeSet::from([
        EditedEntity::ProjectEditor,
        EditedEntity::Song,
        EditedEntity::Seed,
    ]);
    for graph in data.dsp_patch_graphs() {
        all.insert(EditedEntity::Graph(graph.id));
        all.extend(graph.nodes.iter().map(|n| EditedEntity::Node(n.id)));
        all.extend(graph.edges.iter().map(|e| EditedEntity::Edge(e.id)));
    }
    for (chain, _) in data.dsp_effect_chains() {
        all.insert(EditedEntity::Graph(chain.id));
        all.extend(chain.nodes().map(|n| EditedEntity::Node(n.id)));
    }
    for grid in &data.mod_grids {
        all.insert(EditedEntity::Graph(grid.data().id));
        all.extend(grid.data().edges.iter().map(|e| EditedEntity::Edge(e.id)));
        all.extend(grid.data().nodes.iter().map(|n| EditedEntity::Node(n.id)));
    }
    for grid in &data.note_graphs {
        all.insert(EditedEntity::Graph(grid.id));
        all.extend(grid.edges.iter().map(|e| EditedEntity::Edge(e.id)));
        all.extend(grid.nodes.iter().map(|n| EditedEntity::Node(n.id)));
    }
    for instance in &data.instruments {
        all.extend([
            EditedEntity::Instrument(instance.id),
            EditedEntity::Patch(instance.patch.id),
            EditedEntity::Channel(instance.channel.id),
        ]);
    }
    all.insert(EditedEntity::Bus(data.master.id));
    all.extend(data.returns.iter().map(|b| EditedEntity::Bus(b.id)));
    for track in &data.tracks {
        all.insert(EditedEntity::Track(track.id()));
        let lanes = match track {
            Track::Instrument(t) => &t.automation,
            Track::Automation(t) => &t.automation,
        };
        all.extend(lanes.iter().map(|l| EditedEntity::Lane(l.id)));
    }
    all.extend(data.automation.iter().map(|l| EditedEntity::Lane(l.id)));
    all.extend(
        data.placements
            .iter()
            .map(|p| EditedEntity::Placement(p.id())),
    );
    all.extend((data.transport.sections.iter()).map(|section| EditedEntity::Section(section.id)));
    for pattern in &data.patterns {
        all.insert(EditedEntity::Pattern(pattern.id));
        all.extend(pattern.notes.iter().map(|n| EditedEntity::Note(n.id)));
        all.extend(pattern.automation.iter().map(|l| EditedEntity::Lane(l.id)));
    }
    for clip in &data.automation_clips {
        all.insert(EditedEntity::Clip(clip.id));
        all.extend(clip.lanes.iter().map(|l| EditedEntity::Lane(l.id)));
    }
    all.extend(
        data.sampling
            .samples()
            .iter()
            .map(|s| EditedEntity::Sample(s.id())),
    );
    for map in data.sampling.maps() {
        all.insert(EditedEntity::SampleMap(map.id()));
        all.extend(map.zones().iter().map(|z| EditedEntity::SampleZone(z.id())));
    }
    all.extend(
        data.editor
            .layouts
            .iter()
            .map(|l| EditedEntity::Layout(l.id)),
    );
    all.extend(
        data.editor
            .layouts
            .iter()
            .flat_map(|l| l.groups.iter().map(|g| EditedEntity::Group(g.id))),
    );
    all
}

// Strip only records covered by the census above, then compare the complete
// typed root. The song name, its tempo, its loop, sections, the seed and editor intent have their own census
// records. Grid graphs own topology and metadata. Nodes and cables have their own records.
// No serialization defines this comparison. Collection order and the uneditable
// binding-slot records of automation clips are checked
// separately before the covered collections are stripped.
fn unchanged_remainder(old: &ProjectCandidate, new: &ProjectCandidate) -> bool {
    if !stable_order(
        old.tracks.iter().map(Track::id),
        new.tracks.iter().map(Track::id),
    ) || !stable_order(
        old.instruments.iter().map(|i| i.id),
        new.instruments.iter().map(|i| i.id),
    ) || !stable_order(
        old.placements.iter().map(|p| p.id()),
        new.placements.iter().map(|p| p.id()),
    ) || !stable_order(
        old.returns.iter().map(|b| b.id),
        new.returns.iter().map(|b| b.id),
    ) || !stable_order(
        old.automation.iter().map(|l| l.id),
        new.automation.iter().map(|l| l.id),
    ) || !stable_order(
        old.editor.layouts.iter().map(|l| l.id),
        new.editor.layouts.iter().map(|l| l.id),
    ) || old.automation_clips.iter().any(|a| {
        new.automation_clips
            .iter()
            .find(|b| b.id == a.id)
            .is_some_and(|b| a.node_slots != b.node_slots)
    }) {
        return false;
    }
    let mut remainder = new.clone();
    if !stable_order(
        old.mod_grids.iter().map(|g| g.data().id),
        new.mod_grids.iter().map(|g| g.data().id),
    ) || !stable_order(
        old.note_graphs.iter().map(|g| g.id),
        new.note_graphs.iter().map(|g| g.id),
    ) {
        return false;
    }
    remainder.note_graphs.clone_from(&old.note_graphs);
    remainder.mod_grids.clone_from(&old.mod_grids);
    remainder.metadata.name = old.metadata.name.clone();
    remainder.seed = old.seed;
    remainder.transport.default_tempo = old.transport.default_tempo;
    (remainder.transport.tempo_changes).clone_from(&old.transport.tempo_changes);
    remainder.transport.default_meter = old.transport.default_meter;
    (remainder.transport.meter_changes).clone_from(&old.transport.meter_changes);
    remainder.transport.loop_region = old.transport.loop_region;
    (remainder.transport.sections).clone_from(&old.transport.sections);
    remainder.allocation = old.allocation.clone();
    remainder.sampling = old.sampling.clone();
    remainder.patterns = old.patterns.clone();
    remainder.automation_clips = old.automation_clips.clone();
    remainder.placements = old.placements.clone();
    remainder.instruments = old.instruments.clone();
    remainder.tracks = old.tracks.clone();
    remainder.master = old.master.clone();
    remainder.returns = old.returns.clone();
    remainder.automation = old.automation.clone();
    remainder.editor = old.editor.clone();
    remainder == *old
}
fn stable_order<I: Ord + Copy>(old: impl Iterator<Item = I>, new: impl Iterator<Item = I>) -> bool {
    let old: Vec<_> = old.collect();
    let new: Vec<_> = new.collect();
    let old_set: BTreeSet<_> = old.iter().copied().collect();
    let new_set: BTreeSet<_> = new.iter().copied().collect();
    let first_new = new
        .iter()
        .position(|id| !old_set.contains(id))
        .unwrap_or(new.len());
    new[first_new..].iter().all(|id| !old_set.contains(id))
        && old
            .into_iter()
            .filter(|i| new_set.contains(i))
            .eq(new.into_iter().filter(|i| old_set.contains(i)))
}
