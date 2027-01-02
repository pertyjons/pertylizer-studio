//! Delete an entity and everything it owns.
use super::*;

pub(in super::super) fn delete(
    candidate: &mut ProjectCandidate,
    base: &ProjectDocument,
    edit: DeleteEntity,
    touched: &mut BTreeSet<EditedEntity>,
) -> Result<(), EditError> {
    match edit {
        DeleteEntity::Instrument(id) => {
            if !base.data().instruments.iter().any(|i| i.id == id) {
                return Err(EditError::Missing(EntityIdentity::of(id)));
            }
            let instrument = candidate
                .instruments
                .iter()
                .find(|i| i.id == id)
                .ok_or(EditError::Missing(EntityIdentity::of(id)))?;
            touched.extend([
                EditedEntity::Instrument(id),
                EditedEntity::Patch(instrument.patch.id),
                EditedEntity::Channel(instrument.channel.id),
            ]);
            let patch = &instrument.patch.graph;
            touched.insert(EditedEntity::Graph(patch.id));
            touched.extend(patch.nodes.iter().map(|n| EditedEntity::Node(n.id)));
            touched.extend(patch.edges.iter().map(|e| EditedEntity::Edge(e.id)));
            let inserts = &instrument.channel.inserts;
            touched.insert(EditedEntity::Graph(inserts.id));
            touched.extend(inserts.nodes().map(|n| EditedEntity::Node(n.id)));
            candidate.instruments.retain(|i| i.id != id);
        }
        DeleteEntity::Pattern(id) => {
            if !base.data().patterns.iter().any(|p| p.id == id) {
                return Err(EditError::Missing(EntityIdentity::of(id)));
            }
            let pattern = candidate
                .patterns
                .iter()
                .find(|p| p.id == id)
                .ok_or(EditError::Missing(EntityIdentity::of(id)))?;
            touched.insert(EditedEntity::Pattern(id));
            touched.extend(pattern.notes.iter().map(|n| EditedEntity::Note(n.id)));
            touched.extend(pattern.automation.iter().map(|l| EditedEntity::Lane(l.id)));
            candidate.patterns.retain(|p| p.id != id);
        }
        DeleteEntity::Note { pattern, note } => {
            if !base
                .data()
                .patterns
                .iter()
                .any(|p| p.id == pattern && p.notes.iter().any(|n| n.id == note))
            {
                return Err(EditError::Missing(EntityIdentity::of(note)));
            }
            let pattern = candidate
                .patterns
                .iter_mut()
                .find(|p| p.id == pattern)
                .ok_or(EditError::Missing(EntityIdentity::of(pattern)))?;
            if !pattern.notes.iter().any(|n| n.id == note) {
                return Err(EditError::Missing(EntityIdentity::of(note)));
            }
            pattern.notes.retain(|n| n.id != note);
            pattern.note_order.retain(|id| *id != note);
            touched.extend([EditedEntity::Note(note), EditedEntity::Pattern(pattern.id)]);
        }
        DeleteEntity::EditorLayout(id) => {
            if !base.data().editor.layouts.iter().any(|l| l.id == id) {
                return Err(EditError::Missing(EntityIdentity::of(id)));
            }
            let layout = candidate
                .editor
                .layouts
                .iter()
                .find(|l| l.id == id)
                .ok_or(EditError::Missing(EntityIdentity::of(id)))?;
            touched.insert(EditedEntity::Layout(id));
            touched.extend(layout.groups.iter().map(|g| EditedEntity::Group(g.id)));
            candidate.editor.layouts.retain(|l| l.id != id);
        }

        DeleteEntity::Sample(id) => {
            if !base.data().sampling.samples().iter().any(|s| s.id() == id)
                || !candidate.sampling.samples().iter().any(|s| s.id() == id)
            {
                return Err(EditError::Missing(EntityIdentity::of(id)));
            }
            candidate.sampling = crate::sampling::SamplingData::new(
                candidate
                    .sampling
                    .samples()
                    .iter()
                    .filter(|s| s.id() != id)
                    .cloned()
                    .collect(),
                candidate.sampling.maps().to_vec(),
            )
            .map_err(|_| EditError::Invalid("invalid sample deletion"))?;
            touched.insert(EditedEntity::Sample(id));
        }
        DeleteEntity::SampleMap(id) => {
            if !base.data().sampling.maps().iter().any(|m| m.id() == id) {
                return Err(EditError::Missing(EntityIdentity::of(id)));
            }
            let map = candidate
                .sampling
                .maps()
                .iter()
                .find(|m| m.id() == id)
                .ok_or(EditError::Missing(EntityIdentity::of(id)))?;
            touched.extend(map.zones().iter().map(|z| EditedEntity::SampleZone(z.id())));
            candidate.sampling = crate::sampling::SamplingData::new(
                candidate.sampling.samples().to_vec(),
                candidate
                    .sampling
                    .maps()
                    .iter()
                    .filter(|m| m.id() != id)
                    .cloned()
                    .collect(),
            )
            .map_err(|_| EditError::Invalid("invalid sample map deletion"))?;
            touched.insert(EditedEntity::SampleMap(id));
        }

        DeleteEntity::Track(id) => {
            require_track(base.data(), id)?;
            let track = require_track(candidate, id)?;
            for lane in track_lanes(track) {
                touched.insert(EditedEntity::Lane(lane.id));
            }
            candidate.tracks.retain(|value| value.id() != id);
            touched.insert(EditedEntity::Track(id));
        }
        DeleteEntity::Return(id) => {
            routing::require_return(base.data(), id)?;
            let bus = candidate
                .returns
                .iter()
                .find(|bus| bus.id == id)
                .ok_or(EditError::Missing(EntityIdentity::of(id)))?;
            let chain = &bus.effects;
            touched.extend([EditedEntity::Bus(id), EditedEntity::Graph(chain.id)]);
            touched.extend(chain.nodes().map(|n| EditedEntity::Node(n.id)));
            candidate.returns.retain(|bus| bus.id != id);
        }
        DeleteEntity::Placement(id) => {
            if !base.data().placements.iter().any(|p| p.id() == id)
                || !candidate.placements.iter().any(|p| p.id() == id)
            {
                return Err(EditError::Missing(EntityIdentity::of(id)));
            }
            candidate.placements.retain(|p| p.id() != id);
            touched.insert(EditedEntity::Placement(id));
        }
        DeleteEntity::Section(id) => {
            require_section(base.data(), id)?;
            require_section(candidate, id)?;
            candidate.transport.sections.retain(|s| s.id != id);
            touched.insert(EditedEntity::Section(id));
        }
        DeleteEntity::Node { graph, node } => {
            require_node(base.data(), graph, node)?;
            require_node(candidate, graph, node)?;
            if let Some(patch) = candidate.dsp_patch_graphs_mut().find(|g| g.id == graph) {
                patch.nodes.retain(|n| n.id != node);
            } else if let Some(chain) = candidate.dsp_effect_chains_mut().find(|c| c.id == graph) {
                chain.effects.retain(|e| e.node.id != node);
            } else {
                return Err(EditError::Missing(EntityIdentity::of(graph)));
            }
            touched.insert(EditedEntity::Node(node));
            touched.insert(EditedEntity::Graph(graph));
        }
        DeleteEntity::Edge { graph, edge } => {
            require_edge(base.data(), graph, edge)?;
            require_edge(candidate, graph, edge)?;
            graph_mut(candidate, graph)?.edges.retain(|e| e.id != edge);
            touched.insert(EditedEntity::Edge(edge));
            touched.insert(EditedEntity::Graph(graph));
        }
        DeleteEntity::AutomationLane { owner, lane } => {
            automation::delete(candidate, base, owner, lane, touched)?;
        }
    }
    Ok(())
}
