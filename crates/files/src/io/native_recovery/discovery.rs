//! Incremental line discovery and claims.
use super::*;

impl RecoveryStore {
    /// Discovery is incremental: callers admit each result against their own
    /// catalogue grant without allocating a vector proportional to cache size.
    /// The operation lock is released between entries, so callers can claim a
    /// line before advancing. Each step revalidates the retained cache identity.
    pub(crate) fn lines(&self) -> Result<RecoveryLines, RecoveryError> {
        let _operation = self.operation()?;
        Ok(RecoveryLines {
            store: Self {
                root: self.root.clone(),
                generation: self.generation,
                coordination: self.coordination.try_clone()?,
                limits: self.limits,
                #[cfg(test)]
                sync_directory: self.sync_directory,
            },
            entries: fs::read_dir(&self.root)?,
            stopped: false,
        })
    }

    #[cfg(test)]
    pub(crate) fn claim(
        &self,
        line: RecoveryLineId,
    ) -> Result<(LineClaim, ObservedHead), RecoveryError> {
        let (claim, head) = self.claim_for_inspection(line)?;
        Ok((claim, head?))
    }

    #[cfg(test)]
    pub(super) fn claim_for_inspection(
        &self,
        line: RecoveryLineId,
    ) -> Result<InspectedLine, RecoveryError> {
        self.claim_available(line)?.ok_or(RecoveryError::Busy)
    }

    pub(super) fn claim_available(
        &self,
        line: RecoveryLineId,
    ) -> Result<Option<InspectedLine>, RecoveryError> {
        let _operation = self.operation()?;
        let path = self.line_path(line);
        directory(&path)?;
        let file = regular(&path.join("line.lock"))?;
        let file = match lock(file) {
            Ok(claim) => claim,
            Err(RecoveryError::Busy) => return Ok(None),
            Err(error) => return Err(error),
        };
        let claim = LineClaim {
            cache: self.generation,
            line,
            lock: file,
        };
        let head = (|| {
            let head = self.read_head(&path, &claim)?;
            if matches!(head.body, HeadState::Live { .. }) {
                let _validated = self.decode_head(&path, &head)?;
            }
            Ok(ObservedHead(head))
        })();
        Ok(Some((claim, head)))
    }
}

pub(super) type InspectedLine = (LineClaim, Result<ObservedHead, RecoveryError>);
pub(crate) struct RecoveryLines {
    store: RecoveryStore,
    entries: fs::ReadDir,
    stopped: bool,
}
impl Iterator for RecoveryLines {
    type Item = Result<RecoveryLineId, RecoveryError>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.stopped {
            return None;
        }
        let _operation = match self.store.operation() {
            Ok(operation) => operation,
            Err(error) => {
                self.stopped = true;
                return Some(Err(error));
            }
        };
        loop {
            let entry = match self.entries.next() {
                Some(Ok(entry)) => entry,
                Some(Err(error)) => return Some(Err(error.into())),
                None => {
                    self.stopped = true;
                    return None;
                }
            };
            if entry.file_name() == "coordination.lock" {
                continue;
            }
            let parsed = entry
                .file_name()
                .to_str()
                .and_then(|name| RecoveryLineId::parse(name).ok());
            return Some((|| match parsed {
                Some(line) if entry.file_type()?.is_dir() => Ok(line),
                _ => Err(RecoveryError::NonRegular(entry.path())),
            })());
        }
    }
}
