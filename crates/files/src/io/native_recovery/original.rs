//! Classify the original file named by a recovery capture.
use super::*;

impl RecoveryStore {
    /// Classification is not destination authority. A consumer must repeat this
    /// at acceptance, then apply ordinary active-path ownership admission.
    pub(crate) fn inspect_original(
        &self,
        claim: &LineClaim,
        observed: &ObservedHead,
    ) -> Result<Eligibility, RecoveryError> {
        let _operation = self.operation()?;
        let path = self.check_head(claim, observed)?;
        let _capture = self.decode_head(&path, &observed.0)?;
        let HeadState::Live { association, .. } = &observed.0.body else {
            return Err(RecoveryError::NoCapture);
        };
        let Association::Saved { original, base } = association else {
            return Ok(Eligibility::Untitled);
        };
        let classify = || -> Result<Eligibility, RecoveryError> {
            // Resolve policy before opening any original archive bytes. The operation
            // lock also validates this cache's retained generation and identity.
            let reserved = NativeRecoveryRoot::new(self.root.clone())?;
            match reserved.admit(original) {
                Ok(()) => {}
                Err(RecoveryRootError::Reserved(_)) => {
                    return Ok(Eligibility::Detached(Detachment::ReservedPath));
                }
                Err(error) => return Err(error.into()),
            }
            let mut file = open_regular(original, false)?;
            // The pre-open name check is insufficient if a parent changed.
            // Linux exposes the opened handle's actual name; refusal to resolve
            // it is a detached diagnostic, never a manual-file witness. Multiple
            // hard links cannot identify one qualified original namespace.
            if let Some(reason) = inspect_original_handle(&file, &reserved)? {
                return Ok(Eligibility::Detached(reason));
            }
            Ok(match archive::decode(&mut file, self.limits)? {
                DecodedArchive::Native { publication, .. } if publication == *base => {
                    Eligibility::MatchingManual {
                        original: original.clone(),
                        publication,
                    }
                }
                DecodedArchive::Native { .. } => {
                    Eligibility::Detached(Detachment::DifferentPublication)
                }
                DecodedArchive::Legacy { .. } => Eligibility::Detached(Detachment::NotNative),
            })
        };
        Ok(match classify() {
            Ok(result) => result,
            Err(error) => Eligibility::Detached(Detachment::Unreadable(error)),
        })
    }
}
