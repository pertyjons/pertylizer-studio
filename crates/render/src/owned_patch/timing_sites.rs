//! Preconstruction backing bounds for two compiler scratch sets, not a program grant.
use super::*;
use perty_project::{authoring::recording::RuntimeBytes, note_grid::NoteGridConfig};

pub(super) type NativeTimingSite = (NoteId, GraphId, NodeId);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct TimingSiteStorageQuote {
    global: BindingEntries,
    local_peak: BindingEntries,
}
impl TimingSiteStorageQuote {
    pub const fn global_entries(self) -> BindingEntries {
        self.global
    }
    pub const fn local_peak_entries(self) -> BindingEntries {
        self.local_peak
    }
    /// Both backing allocations coexist during a merge. Inline headers, source
    /// analyses, output dispositions and all other compiler storage are separate.
    pub fn backing_bytes(self) -> Result<RuntimeBytes> {
        let bytes =
            |count: BindingEntries| NativeBindings::<NativeTimingSite, ()>::required_heap(count);
        bytes(self.global)?
            .as_u64()
            .checked_add(bytes(self.local_peak)?.as_u64())
            .map(RuntimeBytes::new)
            .ok_or(Fault::Overflow("timing-site backing bytes"))
    }
    pub(super) fn for_requests(
        snapshot: &ProjectSnapshot,
        requests: &[PlacementSourceRequest],
        limits: &NativeLimits,
    ) -> Result<Self> {
        let mut global = 0_usize;
        let mut local_peak = 0_usize;
        for request in requests {
            let local =
                Self::placement_entries(snapshot, source_placement(snapshot, request)?, limits)?
                    .get();
            global = global
                .checked_add(local)
                .ok_or(Fault::Overflow("global timing-site entries"))?;
            local_peak = local_peak.max(local);
        }
        let quote = Self {
            global: BindingEntries::new(global),
            local_peak: BindingEntries::new(local_peak),
        };
        let _validated = quote.backing_bytes()?;
        Ok(quote)
    }
    pub(super) fn placement_entries(
        snapshot: &ProjectSnapshot,
        placed: &PatternPlacement,
        limits: &NativeLimits,
    ) -> Result<BindingEntries> {
        let data = snapshot.document().data();
        let pattern = data
            .patterns
            .iter()
            .find(|p| p.id == placed.pattern)
            .ok_or_else(|| unsupported(placed.pattern, "source pattern"))?;
        // Successful source preparation retains all authored raw notes and
        // refuses their full count before allocation. Oversized requests never
        // reach site emission, so their quote walk can stop at that same cap.
        let nodes = usize::try_from(limits.source.graph.nodes.get())
            .map_err(|_| Fault::Overflow("timing-site graph capacity"))?;
        let mut count = 0_usize;
        for note in pattern.notes.iter().take(limits.source.sources.get()) {
            let Some(graph_id) = note.note_graph else {
                continue;
            };
            let graph = data
                .note_graphs
                .iter()
                .find(|g| g.id == graph_id)
                .ok_or_else(|| unsupported(graph_id, "note graph"))?;
            // Active analysis checks the whole graph's size against this cap.
            // Unused per-note graphs yield no sites, including oversized ones.
            let candidates = graph
                .nodes
                .iter()
                .take(nodes)
                .filter(|n| is_timing_site(&n.config))
                .count();
            count = count
                .checked_add(candidates)
                .ok_or(Fault::Overflow("placement timing-site entries"))?;
        }
        Ok(BindingEntries::new(count))
    }
}
pub(super) fn is_timing_site(config: &NoteGridConfig) -> bool {
    matches!(
        config,
        NoteGridConfig::Delay { .. } | NoteGridConfig::Ratchet { .. }
    )
}

#[cfg(test)]
mod tests;
