//! Decides how a document change reaches a running loop.
use super::*;
use perty_project::{document::MasterBus, graph::GraphDefinition};

/// Classification of a snapshot edit relative to an active pattern loop session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatternUpdateClassification {
    /// Only editor metadata (e.g., `SetNoteLane`, `row_grid`) or unrelated project entities
    /// changed. Clock and playback continue untouched.
    EditorOnly,
    /// Notes, order, length or random draws of the playing pattern changed while tempo and instrument
    /// remained identical.
    PatternNotesChanged { length_changed: bool },
    /// Transport tempo, instrument patch, assets, document instance, or pattern existence
    /// changed; requires full recompilation.
    RequiresRecompile { reason: &'static str },
}

fn referenced_note_graphs(pattern: &Pattern) -> BTreeSet<GraphId> {
    let mut ids = BTreeSet::new();
    if let Some(id) = pattern.note_graph {
        ids.insert(id);
    }
    for note in &pattern.notes {
        if let Some(id) = note.note_graph {
            ids.insert(id);
        }
    }
    ids
}

pub(super) fn pattern_is_pass_varying(snapshot: &ProjectSnapshot, pattern_id: PatternId) -> bool {
    let data = snapshot.document().data();
    let Some(pattern) = data.patterns.iter().find(|p| p.id == pattern_id) else {
        return false;
    };
    if pattern.notes.iter().any(|note| {
        note.expression
            .as_ref()
            .is_some_and(|expr| expr.probability.is_some())
    }) {
        return true;
    }
    let graphs = referenced_note_graphs(pattern);
    for graph_id in graphs {
        if let Some(graph) = data.note_graphs.iter().find(|g| g.id == graph_id)
            && graph
                .nodes
                .iter()
                .any(|node| matches!(node.config, NoteGridConfig::Script { .. }))
        {
            return true;
        }
    }
    false
}

/// Classify whether a transition from `before` to `after` is editor-only (no clock reset),
/// a live note/Note Grid edit, or requires recompiling the playing pattern loop.
#[must_use]
pub fn classify_pattern_update(
    before: &ProjectSnapshot,
    after: &ProjectSnapshot,
    pattern_id: PatternId,
    instrument_id: InstrumentId,
) -> PatternUpdateClassification {
    classify_update(
        before,
        after,
        pattern_id,
        instrument_id,
        InstrumentUpdates::Snapshot,
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum InstrumentUpdates {
    Snapshot,
    LiveLane,
}

/// Whether the program of a loop on `instrument` holds the project seed, so that a new
/// seed needs a new program.
#[must_use]
pub fn instrument_compiles_seed(snapshot: &ProjectSnapshot, instrument: InstrumentId) -> bool {
    let data = snapshot.document().data();
    let playing = data.instruments.iter().find(|i| i.id == instrument);
    playing
        .into_iter()
        .flat_map(|i| [&i.patch.graph, &i.channel.inserts])
        .chain([&data.master.effects])
        .any(has_script)
}

fn has_script(graph: &GraphDefinition) -> bool {
    use perty_project::graph::NodeDefinition;
    graph.nodes.iter().any(|node| match &node.definition {
        NodeDefinition::Script(_) => true,
        NodeDefinition::ModMatrix(matrix) => {
            matrix.slots().iter().any(|slot| slot.script.is_some())
        }
        _ => false,
    })
}

// The host checks target availability and submits live values. Independently
// require all graph structure, performance settings and non-live fields to match.
fn live_instrument_change(
    before: &perty_project::document::InstrumentInstance,
    after: &perty_project::document::InstrumentInstance,
    snapshot: &ProjectSnapshot,
) -> bool {
    let mut candidate = before.clone();
    candidate.name.clone_from(&after.name);
    candidate.description.clone_from(&after.description);
    candidate.category = after.category;
    candidate.color = after.color;
    candidate.trim = after.trim;
    candidate.patch.metadata.clone_from(&after.patch.metadata);
    candidate.patch.output_trim = after.patch.output_trim;
    candidate.channel.mix.volume = after.channel.mix.volume;
    candidate.channel.mix.pan = after.channel.mix.pan;
    take_live_nodes(&mut candidate.patch.graph, &after.patch.graph, snapshot)
        && take_live_nodes(
            &mut candidate.channel.inserts,
            &after.channel.inserts,
            snapshot,
        )
        && &candidate == after
}

/// As [`live_instrument_change`], for the master bus that the loop plays through.
fn live_master_change(before: &MasterBus, after: &MasterBus, snapshot: &ProjectSnapshot) -> bool {
    let mut candidate = before.clone();
    candidate.volume = after.volume;
    take_live_nodes(&mut candidate.effects, &after.effects, snapshot) && &candidate == after
}

/// Copies the values that the live lane carries, or refuses a Script it cannot set.
fn take_live_nodes(
    old: &mut GraphDefinition,
    new: &GraphDefinition,
    snapshot: &ProjectSnapshot,
) -> bool {
    use perty_project::graph::NodeDefinition::*;
    for (old, new) in old.nodes.iter_mut().zip(&new.nodes) {
        old.description.clone_from(&new.description);
        match (&mut old.definition, &new.definition) {
            (Filter(l), Filter(r)) => {
                l.cutoff = r.cutoff;
                l.resonance = r.resonance;
            }
            (Oscillator(l), Oscillator(r)) => {
                l.level = r.level;
            }
            (Amplifier(l), Amplifier(r)) => {
                l.level = r.level;
                l.pan = r.pan;
            }
            (Lfo(l), Lfo(r)) => {
                l.rate = r.rate;
                l.depth = r.depth;
            }
            (Envelope(l), Envelope(r)) => {
                l.attack = r.attack;
                l.decay = r.decay;
                l.sustain = r.sustain;
                l.release = r.release;
                l.velocity_sensitivity = r.velocity_sensitivity;
            }
            (Sampler(l), Sampler(r)) => {
                l.level = r.level;
                l.velocity_sensitivity = r.velocity_sensitivity;
            }
            (Distortion(l), Distortion(r)) => {
                l.drive = r.drive;
                l.tone = r.tone;
                l.mix = r.mix;
            }
            (Delay(l), Delay(r)) => {
                l.time_left = r.time_left;
                l.time_right = r.time_right;
                l.feedback = r.feedback;
                l.mix = r.mix;
                l.high_cut_position = r.high_cut_position;
            }
            (SpectralBlur(l), SpectralBlur(r)) => {
                l.freeze = r.freeze;
            }
            (GranularFx(l), GranularFx(r)) => {
                l.freeze = r.freeze;
            }
            (Script(l), Script(r)) if l != r => {
                if l.parameter_state()
                    .values()
                    .iter()
                    .any(|entry| r.parameter_state().value(entry.id).is_none())
                {
                    return false;
                }
                let Some((_, _, owner)) =
                    perty_project::authoring::parameter_fields::nodes(snapshot.document())
                        .find(|(_, id, _)| *id == old.id)
                else {
                    return false;
                };
                let Ok(fields) = owner.descriptors() else {
                    return false;
                };
                for entry in r.parameter_state().values() {
                    if l.parameter_state().value(entry.id) == Some(entry.value) {
                        continue;
                    }
                    let path = format!("/parameters/{}", entry.id.as_u16());
                    if !fields.iter().any(|d| {
                        d["path"].as_str() == Some(path.as_str())
                            && d["playback_diagnostic"].is_null()
                    }) {
                        return false;
                    }
                }
                if let Ok(updated) = l.with_values(r.parameter_state().values().to_vec()) {
                    *l = updated;
                }
            }
            _ => {}
        }
    }
    true
}

pub(super) fn classify_update(
    before: &ProjectSnapshot,
    after: &ProjectSnapshot,
    pattern_id: PatternId,
    instrument_id: InstrumentId,
    instrument_updates: InstrumentUpdates,
) -> PatternUpdateClassification {
    if before.revision().instance() != after.revision().instance() {
        return PatternUpdateClassification::RequiresRecompile {
            reason: "document instance changed",
        };
    }
    if !before
        .assets()
        .iter()
        .map(|a| (a.id(), a.encoding()))
        .eq(after.assets().iter().map(|a| (a.id(), a.encoding())))
    {
        return PatternUpdateClassification::RequiresRecompile {
            reason: "project assets changed",
        };
    }
    let old_doc = before.document().data();
    let new_doc = after.document().data();
    if old_doc.transport != new_doc.transport {
        return PatternUpdateClassification::RequiresRecompile {
            reason: "project transport or tempo changed",
        };
    }
    let Some(old_inst) = old_doc.instruments.iter().find(|i| i.id == instrument_id) else {
        return PatternUpdateClassification::RequiresRecompile {
            reason: "playing instrument missing in base snapshot",
        };
    };
    let Some(new_inst) = new_doc.instruments.iter().find(|i| i.id == instrument_id) else {
        return PatternUpdateClassification::RequiresRecompile {
            reason: "playing instrument removed",
        };
    };
    if old_inst != new_inst
        && (instrument_updates == InstrumentUpdates::Snapshot
            || !live_instrument_change(old_inst, new_inst, after))
    {
        return PatternUpdateClassification::RequiresRecompile {
            reason: "playing instrument definition changed",
        };
    }
    // Compare every document field consumed by `GraphRoute::Audition` compilation,
    // including the master bus (`master.volume`, `master.effects`, `master.effect_order`).
    // Referenced `note_graphs` are checked below so live Note Grid edits hot-update mid-pass
    // without resetting the loop clock. Tracks, return buses, placements, unrelated note
    // graphs, and arrangement automation are outside single-instrument pattern audition.
    // Notes draw from the project seed for each pass, so a new one only needs a new
    // schedule. A Script has the seed in its compiled program.
    let seed_changed = old_doc.effective_seed() != new_doc.effective_seed();
    if seed_changed && instrument_compiles_seed(after, instrument_id) {
        return PatternUpdateClassification::RequiresRecompile {
            reason: "project seed changed for a Script",
        };
    }
    if old_doc.default_glide != new_doc.default_glide
        || old_doc.default_tuning != new_doc.default_tuning
        || old_doc.tunings != new_doc.tunings
        || old_doc.sampling != new_doc.sampling
        || old_doc.mod_grids != new_doc.mod_grids
        || (old_doc.master != new_doc.master
            && (instrument_updates == InstrumentUpdates::Snapshot
                || !live_master_change(&old_doc.master, &new_doc.master, after)))
    {
        return PatternUpdateClassification::RequiresRecompile {
            reason: "master bus, tuning, sampling, default glide, or mod grids changed",
        };
    }
    let Some(old_pat) = old_doc.patterns.iter().find(|p| p.id == pattern_id) else {
        return PatternUpdateClassification::RequiresRecompile {
            reason: "playing pattern missing in base snapshot",
        };
    };
    let Some(new_pat) = new_doc.patterns.iter().find(|p| p.id == pattern_id) else {
        return PatternUpdateClassification::RequiresRecompile {
            reason: "playing pattern removed",
        };
    };
    let length_changed = old_pat.length != new_pat.length;
    if length_changed
        || seed_changed
        || old_pat.notes != new_pat.notes
        || old_pat.note_order != new_pat.note_order
        || old_pat.note_graph != new_pat.note_graph
    {
        return PatternUpdateClassification::PatternNotesChanged { length_changed };
    }
    let mut referenced = referenced_note_graphs(old_pat);
    referenced.extend(referenced_note_graphs(new_pat));
    for graph_id in referenced {
        let old_graph = old_doc.note_graphs.iter().find(|g| g.id == graph_id);
        let new_graph = new_doc.note_graphs.iter().find(|g| g.id == graph_id);
        if old_graph != new_graph {
            return PatternUpdateClassification::PatternNotesChanged {
                length_changed: false,
            };
        }
    }
    PatternUpdateClassification::EditorOnly
}
