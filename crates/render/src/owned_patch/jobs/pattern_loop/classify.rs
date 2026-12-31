//! Decides how a document change reaches a running loop.
use super::*;
use crate::owned_patch::settings::take_instrument_settings;
use perty_project::graph::GraphDefinition;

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
    let mut candidate = old_inst.clone();
    take_instrument_settings(&mut candidate, new_inst);
    if &candidate != new_inst {
        return PatternUpdateClassification::RequiresRecompile {
            reason: "the performance settings of the instrument changed",
        };
    }
    // Compare every document field consumed by `GraphRoute::Audition` compilation, except
    // the settings of the instrument, the master bus and the Mod Grids: the loop exchanges
    // those by itself.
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
    {
        return PatternUpdateClassification::RequiresRecompile {
            reason: "tuning, sampling or default glide changed",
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

/// Whether the sound of a loop on `instrument` was set in another way.
pub(super) fn settings_changed(
    before: &ProjectSnapshot,
    after: &ProjectSnapshot,
    instrument: InstrumentId,
) -> bool {
    let (old, new) = (before.document().data(), after.document().data());
    let mut pairs = old.instruments.iter().zip(&new.instruments);
    pairs.any(|(old, new)| old.id == instrument && old != new)
        || old.instruments.len() != new.instruments.len()
        || old.master != new.master
        || old.mod_grids != new.mod_grids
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
