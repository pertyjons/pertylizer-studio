//! Script cache backings before construction, separate from material/runtime grants.
use super::*;
use crate::note_script::InactiveNoteScript;
use perty_script::PortableCompileStorageQuote;
use std::alloc::Layout;
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
pub struct NoteScriptCacheStorageBytes(u64);
impl NoteScriptCacheStorageBytes {
    pub const fn as_u64(self) -> u64 {
        self.0
    }
    fn add(self, other: Self) -> Result<Self, NoteTransformError> {
        self.add_bytes(other.0)
    }
    fn add_bytes(self, other: u64) -> Result<Self, NoteTransformError> {
        self.0
            .checked_add(other)
            .map(Self)
            .ok_or(NoteTransformError::StorageLayout)
    }
}
fn bytes<T>(count: usize) -> Result<NoteScriptCacheStorageBytes, NoteTransformError> {
    let layout = Layout::array::<T>(count).map_err(|_| NoteTransformError::StorageLayout)?;
    u64::try_from(layout.size())
        .map(NoteScriptCacheStorageBytes)
        .map_err(|_| NoteTransformError::StorageLayout)
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct NoteScriptCacheStorageQuote {
    entries: NotePreparationEntries,
    diagnostics: NotePreparationEntries,
    construction: NoteScriptCacheStorageBytes,
    retained: NoteScriptCacheStorageBytes,
}
impl NoteScriptCacheStorageQuote {
    pub const fn program_entries(self) -> NotePreparationEntries {
        self.entries
    }
    pub const fn diagnostic_entries(self) -> NotePreparationEntries {
        self.diagnostics
    }
    pub const fn construction_backing_bound(self) -> NoteScriptCacheStorageBytes {
        self.construction
    }
    pub const fn retained_backing_bound(self) -> NoteScriptCacheStorageBytes {
        self.retained
    }
    pub(super) fn for_iter(
        document: &ProjectDocument,
        graphs: impl Iterator<Item = GraphId>,
        limits: NoteGridAnalysisLimits,
    ) -> Result<Self, ScriptedNoteTransformError> {
        let mut entries = 0usize;
        let mut diagnostics = 0usize;
        let mut construction = bytes::<u8>(0)?;
        let mut retained = bytes::<u8>(0)?;
        for graph in graphs {
            let Some(data) = document.data().note_graphs.iter().find(|g| g.id == graph) else {
                continue;
            };
            if u64::try_from(data.nodes.len()).map_err(|_| NoteTransformError::StorageLayout)?
                > u64::from(limits.nodes.get())
                || u64::try_from(data.edges.len()).map_err(|_| NoteTransformError::StorageLayout)?
                    > u64::from(limits.edges.get())
            {
                continue;
            }
            let analysis = document
                .note_graph_storage_quote(graph, limits)
                .map_err(NoteTransformError::from)?
                .peak_backing_bytes()
                .as_u64();
            construction = construction.add_bytes(analysis)?.add_bytes(analysis)?;
            for node in &data.nodes {
                let NoteGridConfig::Script { source } = &node.config else {
                    continue;
                };
                entries = entries
                    .checked_add(1)
                    .ok_or(NoteTransformError::StorageLayout)?;
                let quote = PortableCompileStorageQuote::for_source(source).map_err(|cause| {
                    ScriptedNoteTransformError::Script {
                        graph,
                        node: node.id,
                        cause: NoteScriptError::Storage(cause),
                    }
                })?;
                diagnostics = diagnostics
                    .checked_add(quote.diagnostic_slots().get())
                    .ok_or(NoteTransformError::StorageLayout)?;
                construction =
                    construction.add_bytes(quote.construction_backing_bound().as_u64())?;
                retained = retained
                    .add_bytes(quote.program_backing_bound().as_u64())?
                    .add_bytes(quote.diagnostic_backing_bound().as_u64())?;
            }
        }
        let arrays = bytes::<(NodeId, PreparedScript<'_>)>(entries)?
            .add(bytes::<NoteScriptDiagnostic>(diagnostics)?)?
            .add(bytes::<InactiveNoteScript>(entries)?)?;
        Ok(Self {
            entries: NotePreparationEntries::new(entries),
            diagnostics: NotePreparationEntries::new(diagnostics),
            construction: construction.add(arrays)?,
            retained: retained.add(arrays)?,
        })
    }
}
impl ProjectDocument {
    /// Allocation-free cache/import backing bound. Material and caller-owned graph IDs are separate.
    pub fn note_script_cache_storage_quote(
        &self,
        graphs: &[GraphId],
        limits: NoteGridAnalysisLimits,
    ) -> Result<NoteScriptCacheStorageQuote, ScriptedNoteTransformError> {
        NoteScriptCacheStorageQuote::for_iter(self, graphs.iter().copied(), limits)
    }
}
impl ScriptCache<'_> {
    pub(super) fn into_diagnostics(self) -> Result<Vec<NoteScriptDiagnostic>, NoteTransformError> {
        self.into_diagnostics_with(|count| reserve_metadata(count, "script diagnostic output"))
    }
    pub(super) fn into_diagnostics_with(
        self,
        allocate: impl FnOnce(usize) -> Result<Vec<NoteScriptDiagnostic>, NoteTransformError>,
    ) -> Result<Vec<NoteScriptDiagnostic>, NoteTransformError> {
        let count = self
            .programs
            .iter()
            .try_fold(0usize, |count, (_, script)| {
                count
                    .checked_add(script.diagnostics.len())
                    .ok_or(NoteTransformError::StorageLayout)
            })?;
        let mut out = allocate(count)?;
        if !out.is_empty() || out.capacity() != count {
            return Err(NoteTransformError::StorageCapacity(
                "script diagnostic output",
            ));
        }
        for (node, script) in self.programs.into_entries() {
            for diagnostic in script.diagnostics {
                push_metadata(
                    &mut out,
                    NoteScriptDiagnostic {
                        graph: script.graph,
                        node,
                        diagnostic,
                    },
                    "script diagnostic output",
                )?;
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests;
