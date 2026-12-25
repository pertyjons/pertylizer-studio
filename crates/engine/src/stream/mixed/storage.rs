//! Opening construction and retained views; inline parent headers remain separate.
use super::*;
use crate::{
    compile::storage::{
        PreparationEntries, PreparationStage, PreparationStorageError, StorageContext,
    },
    identity::{IdentitySplitError, IdentitySplitStorageQuote},
    quantities::PreparedBytes,
    render::storage::RendererStorageQuote,
};
pub(super) const STORAGE: StorageContext = StorageContext::new(PreparationStage::MixedStream);
fn compile_storage(error: PreparationStorageError) -> MixedStreamOpenError {
    MixedStreamOpenError::Compile(error.into())
}
pub(super) fn split_error(error: IdentitySplitError) -> MixedStreamOpenError {
    match error {
        IdentitySplitError::Partition => MixedStreamOpenError::Partition,
        IdentitySplitError::Storage(error) => {
            MixedStreamOpenError::Compile(IdentityError::Storage(error).into())
        }
    }
}
pub(super) fn controller_views() -> usize {
    if cfg!(any(
        all(test, feature = "simulated-ingress"),
        feature = "mixed-transfer-rehearsal"
    )) {
        2
    } else {
        0
    }
}
/// New construction backing and retained owner components at mixed open. Every
/// partition/controller/policy/plan alias pays in full. The original input stream
/// is charged once. Inline owner headers and later activation are separate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct MixedStreamStorageQuote {
    pub(super) identity: IdentitySplitStorageQuote,
    tokens: PreparationEntries,
    construction: PreparedBytes,
    retained: PreparedBytes,
    retained_new: PreparedBytes,
}
impl MixedStreamStorageQuote {
    /// Pure borrowed inspection: no epoch, identity, renderer or buffer is created.
    /// This quote is a backing bound and does not grant a mixed runtime activation.
    pub fn for_binding(binding: &MixedTargetAdmission) -> Result<Self, MixedStreamOpenError> {
        let identity = IdentitySplitStorageQuote::for_plan(binding.plan()).map_err(split_error)?;
        let renderer = RendererStorageQuote::for_plan(binding.plan())?;
        let tokens = PreparationEntries::new(binding.spans().0.indices().len());
        let arrays = Self::token_backing(tokens).map_err(compile_storage)?;
        let add = |a, b| STORAGE.add(a, b).map_err(compile_storage);
        let retained_new = add(
            add(
                renderer.retained_backing_bound(),
                identity.retained_backing_bound(),
            )?,
            arrays,
        )?;
        // Each return Box may coexist with prepared renderer/minters before unwinding.
        let construction = add(
            add(
                add(
                    renderer.construction_backing_bound(),
                    identity.construction_backing_bound(),
                )?,
                arrays,
            )?,
            STORAGE
                .bytes::<(MixedStreamOpenError, MixedTargetAdmission)>(1)
                .map_err(compile_storage)?,
        )?;
        let mut retained = add(
            retained_new,
            binding
                .compiled_slots_backing_bytes()
                .map_err(compile_storage)?,
        )?;
        let plan_view = binding
            .plan()
            .retained_view_backing_bytes()
            .map_err(compile_storage)?;
        for _ in 0..2 {
            retained = add(retained, plan_view)?;
        }
        retained = add(
            retained,
            input_backing(binding.stream()).map_err(compile_storage)?,
        )?;
        let partition = binding
            .instance_partition()
            .retained_view_backing_bytes()
            .map_err(compile_storage)?;
        for _ in 0..3 {
            retained = add(retained, partition)?;
        }
        for _ in 0..controller_views() {
            retained = add(
                retained,
                binding
                    .controller_view_backing_bytes()
                    .map_err(compile_storage)?,
            )?;
        }
        Ok(Self {
            identity,
            tokens,
            construction,
            retained,
            retained_new,
        })
    }
    fn token_backing(tokens: PreparationEntries) -> Result<PreparedBytes, PreparationStorageError> {
        STORAGE.add(
            STORAGE.bytes::<MixedCompiledTokenState>(tokens.get())?,
            STORAGE.bytes::<Option<crate::identity::EndedNote>>(tokens.get())?,
        )
    }
    /// Additional allocation bound; existing binding backing remains a separate charge.
    pub const fn construction_backing_bound(self) -> PreparedBytes {
        self.construction
    }
    /// New renderer backing (excluding plan/partition views), both source owners
    /// and the two token arrays. Immutable policy aliases are charged in full.
    pub const fn retained_new_backing_bound(self) -> PreparedBytes {
        self.retained_new
    }
    /// Complete retained opening components, with the exclusions in the type docs.
    pub const fn retained_backing_bound(self) -> PreparedBytes {
        self.retained
    }
    pub(super) fn prepare_tokens(self) -> Result<TokenBuffers, PreparationStorageError> {
        Ok(TokenBuffers {
            ended: STORAGE.filled(self.tokens.get(), None, "mixed compiled ends")?,
            tokens: STORAGE.filled(
                self.tokens.get(),
                MixedCompiledTokenState::Free,
                "mixed compiled tokens",
            )?,
        })
    }
}
pub(super) struct TokenBuffers {
    pub(super) ended: Vec<Option<crate::identity::EndedNote>>,
    pub(super) tokens: Vec<MixedCompiledTokenState>,
}
impl MixedStreamControl {
    /// Actual retained opening views, including the complete plan and original
    /// input stream. The inline parent header and later candidates are separate.
    pub fn retained_backing_bytes(&self) -> Result<PreparedBytes, CompileError> {
        let mut bytes = self.partition.retained_view_backing_bytes()?;
        bytes = STORAGE.add(bytes, self.plan.retained_view_backing_bytes()?)?;
        bytes = STORAGE.add(bytes, input_backing(&self.stream)?)?;
        bytes = STORAGE.add(
            bytes,
            STORAGE.bytes::<NoteSlot>(self.compiled_slots.capacity())?,
        )?;
        #[cfg(any(
            all(test, feature = "simulated-ingress"),
            feature = "mixed-transfer-rehearsal"
        ))]
        {
            bytes = STORAGE.add(
                bytes,
                crate::host::mixed_targets::storage_controller_view_bytes(&self.controllers)?,
            )?;
        }
        Ok(bytes)
    }
}
impl MixedStreamAudio {
    /// Actual renderer, source owners, token buffers and complete binding views.
    /// The renderer includes its complete plan view; inline parent headers are separate.
    pub fn retained_backing_bytes(&self) -> Result<PreparedBytes, CompileError> {
        let mut bytes = self.renderer.retained_backing_bytes()?;
        for term in [
            self.compiled_minter
                .retained_backing_bytes()
                .map_err(IdentityError::from)?,
            self.live_minter
                .retained_backing_bytes()
                .map_err(IdentityError::from)?,
            STORAGE.bytes::<MixedCompiledTokenState>(self.compiled_tokens.capacity())?,
            STORAGE.bytes::<Option<crate::identity::EndedNote>>(self.compiled_ended.capacity())?,
            self.partition.retained_view_backing_bytes()?,
        ] {
            bytes = STORAGE.add(bytes, term)?;
        }
        #[cfg(any(
            all(test, feature = "simulated-ingress"),
            feature = "mixed-transfer-rehearsal"
        ))]
        {
            bytes = STORAGE.add(
                bytes,
                crate::host::mixed_targets::storage_controller_view_bytes(&self.controllers)?,
            )?;
        }
        Ok(bytes)
    }
}

fn input_backing(input: &MixedCompiledInput) -> Result<PreparedBytes, PreparationStorageError> {
    use crate::schedule::ScheduleStorageError;
    input.retained_backing_bytes().map_err(|error| match error {
        ScheduleStorageError::Layout => PreparationStorageError::Layout {
            stage: PreparationStage::MixedStream,
        },
        ScheduleStorageError::Allocation(role) => PreparationStorageError::Allocation {
            stage: PreparationStage::MixedStream,
            role,
        },
        ScheduleStorageError::Capacity(role) => STORAGE.capacity(role),
    })
}
