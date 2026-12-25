//! Publish, read and retire the selected head and its archive.
use super::*;

impl RecoveryStore {
    pub(super) fn read_head(&self, path: &Path, claim: &LineClaim) -> Result<Head, RecoveryError> {
        let head: Head = read_json(
            &mut open_regular(&path.join("head.json"), false)?,
            "pertylizer-recovery-head",
        )?;
        head.validate(self.generation, claim.line)?;
        Ok(head)
    }
    fn write<T>(
        &self,
        path: &Path,
        stage: RecoveryWrite,
        payload: impl FnOnce(&mut File) -> Result<T, RecoveryError>,
    ) -> Result<DurableWriteOutcome<T>, RecoveryError> {
        #[cfg(test)]
        {
            atomic::write_with_directory_sync(path, payload, |file| {
                (self.sync_directory)(stage, file)
            })
        }
        #[cfg(not(test))]
        {
            let _stage = stage;
            atomic::write_durable_with(path, payload)
        }
    }
    pub(super) fn write_head(
        &self,
        path: &Path,
        previous: Option<&Head>,
        head: &Head,
    ) -> Result<(), RecoveryError> {
        match self.write(&path.join("head.json"), RecoveryWrite::Head, |file| {
            serde_json::to_writer(file, head).map_err(RecoveryError::from)
        })? {
            DurableWriteOutcome::Durable(()) => Ok(()),
            DurableWriteOutcome::ReplacedWithoutDurability { error, .. } => {
                Err(RecoveryError::UncertainHead {
                    uncertainty: Box::new(UncertainHead {
                        previous: previous.cloned().map(ObservedHead),
                        attempted: ObservedHead(head.clone()),
                    }),
                    source: error,
                })
            }
        }
    }
    pub(crate) fn observe(&self, claim: &LineClaim) -> Result<ObservedHead, RecoveryError> {
        let _operation = self.operation()?;
        let path = self.validate_claim(claim)?;
        Ok(ObservedHead(self.read_head(&path, claim)?))
    }
    pub(super) fn check_head(
        &self,
        claim: &LineClaim,
        observed: &ObservedHead,
    ) -> Result<PathBuf, RecoveryError> {
        let path = self.validate_claim(claim)?;
        if self.read_head(&path, claim)? != observed.0 {
            return Err(RecoveryError::StaleCapability);
        }
        Ok(path)
    }
    pub(super) fn archive_path(path: &Path, location: ArchiveLocation) -> PathBuf {
        path.join(format!("{}.ptz.zip", location.filename()))
    }
    pub(super) fn write_archive(
        &self,
        path: &Path,
        location: ArchiveLocation,
        document: &ProjectDocument,
        assets: &CanonicalAssets,
        capture: PublicationId,
    ) -> Result<ArchiveDigest, RecoveryError> {
        let destination = Self::archive_path(path, location);
        // Random immutable names are never deliberately reused. Existing names
        // refuse before atomic replacement, under the private cache operation lock.
        if destination.try_exists()? {
            return Err(RecoveryError::StaleCapability);
        }
        durable(self.write(&destination, RecoveryWrite::Archive, |file| {
            archive::encode(file, document, assets, capture, self.limits)?;
            digest(file)
        })?)
    }
    pub(crate) fn publish(
        &self,
        claim: &LineClaim,
        observed: &ObservedHead,
        document: &ProjectDocument,
        assets: &CanonicalAssets,
        association: Association,
    ) -> Result<ObservedHead, RecoveryError> {
        let _operation = self.operation()?;
        let path = self.check_head(claim, observed)?;
        self.publish_selected(
            claim,
            &path,
            &observed.0,
            CaptureWrite {
                order: observed.0.order.next()?,
                document,
                assets,
                association,
            },
        )
    }
    pub(super) fn publish_selected(
        &self,
        claim: &LineClaim,
        path: &Path,
        previous: &Head,
        input: CaptureWrite<'_>,
    ) -> Result<ObservedHead, RecoveryError> {
        if matches!(previous.body, HeadState::Live { .. }) {
            let _validated = self.decode_head(path, previous)?;
        }
        let capture = PublicationId::generate()?;
        let location = ArchiveLocation::generate()?;
        let mut head = Head {
            format: "pertylizer-recovery-head".into(),
            version: 1,
            cache: self.generation,
            line: claim.line,
            order: input.order,
            body: HeadState::Live {
                capture,
                location,
                digest: ArchiveDigest::from([0; 32]),
                association: input.association,
            },
        };
        head.validate(self.generation, claim.line)?;
        let digest = self.write_archive(path, location, input.document, input.assets, capture)?;
        if let HeadState::Live { digest: target, .. } = &mut head.body {
            *target = digest;
        }
        self.write_head(path, Some(previous), &head)?;
        Ok(ObservedHead(head))
    }
    pub(super) fn decode_head(
        &self,
        path: &Path,
        head: &Head,
    ) -> Result<DecodedArchive, RecoveryError> {
        let HeadState::Live {
            capture,
            location,
            digest: expected,
            ..
        } = head.body
        else {
            return Err(RecoveryError::NoCapture);
        };
        let mut file = open_regular(&Self::archive_path(path, location), false)?;
        let decoded = archive::decode(&mut file, self.limits)?;
        if digest(&mut file)? != expected
            || !matches!(&decoded, DecodedArchive::Native { publication, .. } if *publication == capture)
        {
            return Err(RecoveryError::Integrity);
        }
        Ok(decoded)
    }
    pub(crate) fn load(
        &self,
        claim: &LineClaim,
        observed: &ObservedHead,
    ) -> Result<DecodedArchive, RecoveryError> {
        let _operation = self.operation()?;
        let path = self.check_head(claim, observed)?;
        self.decode_head(&path, &observed.0)
    }
    /// Exact conditional retirement is durably published before any collection.
    pub(crate) fn retire(
        &self,
        claim: &LineClaim,
        observed: &ObservedHead,
    ) -> Result<ObservedHead, RecoveryError> {
        let _operation = self.operation()?;
        let path = self.check_head(claim, observed)?;
        // Corrupt or incomplete live captures cannot authorize destructive cleanup.
        if matches!(observed.0.body, HeadState::Live { .. }) {
            let _validated = self.decode_head(&path, &observed.0)?;
        }
        let mut retired = observed.0.clone();
        retired.order = retired.order.next()?;
        retired.body = HeadState::Retired {};
        self.write_head(&path, Some(&observed.0), &retired)?;
        Ok(ObservedHead(retired))
    }
}
