//! Resolve a head replacement whose durability was not confirmed.
use super::*;

impl RecoveryStore {
    pub(crate) fn publish_uncertain(
        &self,
        claim: &LineClaim,
        uncertainty: &UncertainHead,
        document: &ProjectDocument,
        assets: &CanonicalAssets,
        association: Association,
    ) -> Result<ObservedHead, RecoveryError> {
        let _operation = self.operation()?;
        let (path, current, highest) = self.check_uncertainty(claim, uncertainty)?;
        self.publish_selected(
            claim,
            &path,
            &current,
            CaptureWrite {
                order: highest.next()?,
                document,
                assets,
                association,
            },
        )
    }
    /// Inspect only the currently selected member of an uncertain replacement.
    /// A selected retirement has no capture: an older retained archive is not
    /// authority to resurrect the discarded document. This read neither proves
    /// durability nor replaces the caller's uncertainty capability.
    pub(crate) fn load_uncertain(
        &self,
        claim: &LineClaim,
        uncertainty: &UncertainHead,
    ) -> Result<DecodedArchive, RecoveryError> {
        let _operation = self.operation()?;
        let (path, selected, _) = self.check_uncertainty(claim, uncertainty)?;
        self.decode_head(&path, &selected)
    }
    /// Resolve an explicitly requested retirement after an uncertain head cut.
    /// Even a visible retired attempt is freshly written and synchronized.
    pub(crate) fn retire_uncertain(
        &self,
        claim: &LineClaim,
        uncertainty: &UncertainHead,
    ) -> Result<ObservedHead, RecoveryError> {
        let _operation = self.operation()?;
        let (path, current, highest) = self.check_uncertainty(claim, uncertainty)?;
        if matches!(current.body, HeadState::Live { .. }) {
            let _validated = self.decode_head(&path, &current)?;
        }
        let mut retired = current.clone();
        retired.order = highest.next()?;
        retired.body = HeadState::Retired {};
        self.write_head(&path, Some(&current), &retired)?;
        Ok(ObservedHead(retired))
    }
    pub(super) fn check_uncertainty(
        &self,
        claim: &LineClaim,
        uncertainty: &UncertainHead,
    ) -> Result<(PathBuf, Head, HeadOrder), RecoveryError> {
        let path = self.validate_claim(claim)?;
        uncertainty
            .attempted
            .0
            .validate(self.generation, claim.line)?;
        if let Some(previous) = &uncertainty.previous {
            previous.0.validate(self.generation, claim.line)?;
        }
        let current = self.read_head(&path, claim)?;
        if current != uncertainty.attempted.0
            && !uncertainty
                .previous
                .as_ref()
                .is_some_and(|previous| previous.0 == current)
        {
            return Err(RecoveryError::StaleCapability);
        }
        let highest = uncertainty
            .previous
            .as_ref()
            .map_or(uncertainty.attempted.0.order, |previous| {
                previous.0.order.max(uncertainty.attempted.0.order)
            });
        Ok((path, current, highest))
    }
}
