//! Checked ownership transfer after lowering; earlier compiler storage is separate.
use super::*;
use storage::{PreparationStage, StorageContext};
pub(super) fn prepare(
    lowered: Lowered,
    ir: &GraphIr,
    profile: &HostProfile,
    paths: crate::latency::PathLatencies,
) -> Result<CompiledPlan, CompileError> {
    let _quote = storage::PostLoweringStorageQuote::for_graph(ir)?;
    let storage = StorageContext::new(PreparationStage::Finalization);
    let mut plan = lowered.into_plan(profile, ir.declarations(), paths)?;
    let mut scripts = storage.reserve(ir.scripts().len(), "prepared Scripts")?;
    for program in ir.scripts() {
        let script = program.prepare(ir, &plan)?;
        storage.push(&mut scripts, script, "prepared Scripts")?;
    }
    plan.install_scripts(scripts);
    let predicted = ir
        .predicted_quantum_cost_ratio(profile.capabilities().sample_rate())
        .unwrap_or(profile.limits().cost().predicted_quantum_cost_ratio());
    plan.set_predicted_quantum_cost_ratio(predicted);
    Ok(plan)
}

/// Backing owned or temporarily needed by the post-lowering tail only.
/// Existing IR, lowering, report, path and renderer owners are separate charges.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct PostLoweringStorageQuote {
    construction: PreparedBytes,
    retained: PreparedBytes,
}
impl PostLoweringStorageQuote {
    pub fn for_graph(ir: &GraphIr) -> Result<Self, storage::PreparationStorageError> {
        let s = StorageContext::new(PreparationStage::Finalization);
        let d = ir.declarations();
        let mut retained = Self::declaration_backing(
            storage::PreparationEntries::new(d.note_producers.len()),
            storage::PreparationEntries::new(d.authored_sources.len()),
            storage::PreparationEntries::new(d.voice_group_grants.len()),
        )?;
        retained = s.add(
            retained,
            s.bytes::<crate::script::PreparedScript>(ir.scripts().len())?,
        )?;
        for program in ir.scripts() {
            retained = s.add(retained, program.preparation_backing_bound()?)?;
        }
        Ok(Self {
            construction: retained,
            retained,
        })
    }
    fn declaration_backing(
        producers: storage::PreparationEntries,
        authored: storage::PreparationEntries,
        voice_grants: storage::PreparationEntries,
    ) -> Result<PreparedBytes, storage::PreparationStorageError> {
        let s = StorageContext::new(PreparationStage::Finalization);
        let ordinary = s.add(
            s.add(
                s.bytes::<HeldNoteCount>(producers.get())?,
                s.bytes::<EventCount>(producers.get())?,
            )?,
            s.bytes::<crate::ir::AuthoredSourceDeclaration>(authored.get())?,
        )?;
        s.add(
            ordinary,
            s.bytes::<crate::ir::VoiceGroupGrant>(voice_grants.get())?,
        )
    }
    // Only static copied declarations. Callers must reject Scripts.
    pub(super) fn for_native_counts(
        producers: storage::PreparationEntries,
        authored: storage::PreparationEntries,
        voice_grants: storage::PreparationEntries,
    ) -> Result<Self, storage::PreparationStorageError> {
        let retained = Self::declaration_backing(producers, authored, voice_grants)?;
        Ok(Self {
            construction: retained,
            retained,
        })
    }
    pub const fn construction_backing_bound(self) -> PreparedBytes {
        self.construction
    }
    pub const fn retained_backing_bound(self) -> PreparedBytes {
        self.retained
    }
}
