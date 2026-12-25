//! Core compiler backing from the actual snapshot before native graph/IR buffers exist.
//! Canonical/source/PCM/IR/header and later host ownership remain separate charges.
use super::*;
use perty_engine::{
    compile::storage::{
        NativeCompilationStorageQuote, NativeCompilationStorageShape, NativeSamplerStorageShape,
        PreparationEntries,
    },
    quantities::SamplerZoneCount,
};
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct NativeCoreStorageQuote {
    core: NativeCompilationStorageQuote,
}
impl NativeCoreStorageQuote {
    pub(super) const fn from_project(core: NativeCompilationStorageQuote) -> Self {
        Self { core }
    }
    pub(super) fn for_binding<'a>(
        snapshot: &ProjectSnapshot,
        route: impl Into<GraphRoute<'a>>,
        graph: NativeGraphArrayStorageQuote,
        ownership: VoiceOwnership,
    ) -> Result<Self> {
        let route = route.into();
        let authored = route.voices(ownership)?;
        let producers = ownership.producer_shape(authored);
        let identities = producers
            .ranges()
            .iter()
            .try_fold(0_u32, |n, r| n.checked_add(r.get()))
            .ok_or(Fault::Overflow("native Core identity count"))?;
        // The IR renders once even without note identities. A mismatching mixed total
        // retains its existing later declarations refusal; no compiler buffers exist here.
        let voices = VoiceCount::measured(identities.max(1));
        let mut samplers = 0_usize;
        let mut zones = 0_usize;
        for node in &route.instance().patch.graph.nodes {
            if let NodeDefinition::Sampler(sampler) = &node.definition {
                samplers = samplers
                    .checked_add(1)
                    .ok_or(Fault::Overflow("native Core samplers"))?;
                if let Some(map) = snapshot
                    .document()
                    .data()
                    .sampling
                    .maps()
                    .iter()
                    .find(|m| m.id() == sampler.map)
                {
                    zones = zones.max(map.zones().len());
                }
            }
        }
        let ir_shape = graph.ir_quote().shape();
        let shape = NativeCompilationStorageShape::new(
            ir_shape,
            voices,
            PreparationEntries::new(producers.ranges().len()),
            // VoiceOwnership::declarations currently emits no authored-source declarations.
            PreparationEntries::new(0),
            NativeSamplerStorageShape::new(
                PreparationEntries::new(samplers),
                SamplerZoneCount::measured(
                    u32::try_from(zones).map_err(|_| Fault::Overflow("native Core zones"))?,
                ),
            ),
        );
        #[cfg(test)]
        let shape = hooks::shape(shape);
        let core = if ir_shape.scripts.get() > 0 {
            NativeCompilationStorageQuote::for_script_shape(shape)?
        } else {
            NativeCompilationStorageQuote::for_shape(shape)?
        };
        Ok(Self { core })
    }
    pub const fn construction_backing_bound(self) -> PreparedBytes {
        self.core.construction_backing_bound()
    }
    pub const fn retained_backing_bound(self) -> PreparedBytes {
        self.core.retained_backing_bound()
    }
    pub const fn shape(self) -> NativeCompilationStorageShape {
        self.core.shape()
    }
    pub(super) fn check_graph(self, ir: &GraphIr) -> Result<()> {
        if self.core.shape().ir().scripts.get() > 0 {
            self.core.check_graph_allowing_scripts(ir)?;
        } else {
            self.core.check_graph(ir)?;
        }
        #[cfg(test)]
        {
            // Independent borrowed-IR composition checks every native graph the test
            // corpus actually constructs, after the production capacity/scope guard.
            let actual = perty_engine::compile::storage::CompilationStorageQuote::for_graph(ir)?;
            assert!(
                self.construction_backing_bound().get()
                    >= actual.construction_backing_bound().get()
            );
            assert!(self.retained_backing_bound().get() >= actual.retained_backing_bound().get());
        }
        Ok(())
    }
}
#[cfg(test)]
pub(super) mod hooks {
    use super::*;
    use std::cell::Cell;
    thread_local! {
        static OVERRIDE:Cell<Option<NativeCompilationStorageShape>>=const{Cell::new(None)};
        static PARENT:Cell<bool>=const{Cell::new(false)};
        static ENTRIES:Cell<usize>=const{Cell::new(0)};
    }
    pub(super) fn shape(actual: NativeCompilationStorageShape) -> NativeCompilationStorageShape {
        OVERRIDE.with(|v| v.get().unwrap_or(actual))
    }
    pub(in super::super) fn parent() -> bool {
        PARENT.with(Cell::get)
    }
    pub(in super::super) fn core_entry() {
        ENTRIES.with(|v| v.set(v.get() + 1));
    }
    struct Reset {
        shape: Option<NativeCompilationStorageShape>,
        parent: bool,
        entries: usize,
    }
    impl Drop for Reset {
        fn drop(&mut self) {
            OVERRIDE.with(|v| v.set(self.shape));
            PARENT.with(|v| v.set(self.parent));
            ENTRIES.with(|v| v.set(self.entries));
        }
    }
    pub(in super::super) fn with<T>(
        shape: Option<NativeCompilationStorageShape>,
        parent: bool,
        body: impl FnOnce() -> T,
    ) -> (T, usize) {
        let _reset = Reset {
            shape: OVERRIDE.with(|v| v.replace(shape)),
            parent: PARENT.with(|v| v.replace(parent)),
            entries: ENTRIES.with(|v| v.replace(0)),
        };
        let result = body();
        let entries = ENTRIES.with(Cell::get);
        (result, entries)
    }
}
#[cfg(test)]
#[path = "../../../project/tests/support/owned_patch_core_storage_tests.rs"]
mod tests;
