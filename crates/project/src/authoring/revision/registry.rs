//! Mint and retain open-instance identities.
use super::*;

/// Trusted registry capacity or observed retained-token count, including zero.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct OpenInstanceCount(usize);
impl OpenInstanceCount {
    pub const fn new(value: usize) -> Self {
        Self(value)
    }
    pub const fn get(self) -> usize {
        self.0
    }
}

/// One Application lifetime's shared mint. Keep one registry for all its opens.
/// Successful tokens are never removed, even after every snapshot is dropped.
#[derive(Debug)]
#[must_use]
pub struct OpenInstanceRegistry {
    limit: OpenInstanceCount,
    issued: BTreeSet<OpenInstanceId>,
}
impl OpenInstanceRegistry {
    pub fn new(limit: OpenInstanceCount) -> Self {
        Self {
            limit,
            issued: BTreeSet::new(),
        }
    }
    pub fn registered_count(&self) -> OpenInstanceCount {
        OpenInstanceCount(self.issued.len())
    }
    pub(super) fn mint(
        &mut self,
        mut fill: impl FnMut(&mut [u8]) -> Result<(), getrandom::Error>,
    ) -> Result<OpenInstanceId, InstanceMintError> {
        if self.issued.len() >= self.limit.0 {
            return Err(InstanceMintError::Capacity);
        }
        for _ in 0..8 {
            let mut bytes = [0; 16];
            fill(&mut bytes)?;
            let id = OpenInstanceId(bytes);
            if self.issued.insert(id) {
                return Ok(id);
            }
        }
        Err(InstanceMintError::CollisionLimit)
    }
}
#[derive(Debug, Error)]
pub enum InstanceMintError {
    #[error("open-instance entropy is unavailable: {0}")]
    Entropy(#[from] getrandom::Error),
    #[error("all eight open-instance candidates collided with retained tokens")]
    CollisionLimit,
    #[error("the trusted retained open-instance token capacity is exhausted")]
    Capacity,
}
impl OpenInstanceRegistry {
    /// Prepare a new independent lifetime, not active-project/audio replacement.
    pub fn open(
        &mut self,
        candidate: ProjectCandidate,
        assets: CanonicalAssets,
    ) -> Result<DocumentRevisionOwner, RevisionError> {
        self.open_with(candidate, assets, getrandom::fill)
    }
    /// Trusted entropy injection; production callers must use OS randomness.
    pub fn open_with(
        &mut self,
        candidate: ProjectCandidate,
        assets: CanonicalAssets,
        fill: impl FnMut(&mut [u8]) -> Result<(), getrandom::Error>,
    ) -> Result<DocumentRevisionOwner, RevisionError> {
        self.open_prepared(InitialDocument::prepare(candidate, assets)?, fill)
    }
    pub(in super::super) fn open_prepared(
        &mut self,
        prepared: InitialDocument,
        fill: impl FnMut(&mut [u8]) -> Result<(), getrandom::Error>,
    ) -> Result<DocumentRevisionOwner, RevisionError> {
        let InitialDocument {
            content,
            script_floors,
        } = prepared;
        let owner = Arc::new(());
        let admitted_assets = content.assets.clone();
        let content = Arc::new(content);
        let instance = self.mint(fill)?;
        Ok(DocumentRevisionOwner {
            current: ProjectSnapshot {
                revision: ProjectRevision {
                    instance,
                    ordinal: RevisionOrdinal::ZERO,
                },
                content,
                owner,
            },
            script_floors,
            admitted_assets,
        })
    }
}
