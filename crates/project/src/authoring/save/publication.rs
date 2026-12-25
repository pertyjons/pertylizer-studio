use super::*;

impl<B: SaveBackend> SaveHost<B> {
    pub(super) fn receipt<T>(&self) -> HostResult<Vec<RecoveryCleanup<B::Error>>, B> {
        let mut receipts = Vec::new();
        receipts.try_reserve_exact(self.recovery.len())?;
        if bytes::<T>(1)?.add(bytes::<RecoveryCleanup<B::Error>>(receipts.capacity())?)?
            > self.limits.receipt_storage
        {
            return Err(SaveError::Capacity);
        }
        Ok(receipts)
    }
    /// Resolve exactly the front request. Every failure returns its admitted ID
    /// and removes that failed request; no silent retry or replacement capture.
    pub fn publish_next(
        &mut self,
        id: &SaveSessionId,
    ) -> Result<Option<SavePublication<B::Error>>, SaveFailure<B::Error>> {
        let index = self.session_index(id).map_err(|cause| SaveFailure {
            request: None,
            cause,
        })?;
        let pending = self
            .sessions
            .get_mut(index)
            .and_then(|s| s.queue.pop_front());
        let Some(pending) = pending else {
            return Ok(None);
        };
        let request = pending.id.clone();
        self.publish_request(index, pending)
            .map(Some)
            .map_err(|cause| SaveFailure {
                request: Some(request),
                cause,
            })
    }
    fn publish_request(
        &mut self,
        index: usize,
        pending: PendingSave,
    ) -> HostResult<SavePublication<B::Error>, B> {
        if matches!(pending.intent, SaveIntent::Autosave) {
            return self.publish_autosave(index, pending);
        }
        let mut cleanup = self.receipt::<SavePublication<B::Error>>()?;
        let requested = match &pending.intent {
            SaveIntent::Save => self
                .sessions
                .get(index)
                .and_then(|s| s.state.as_ref())
                .and_then(|s| s.active.as_ref())
                .ok_or(SaveError::MissingDestination)?,
            SaveIntent::SaveAs(path)
            | SaveIntent::ExportCopy(path)
            | SaveIntent::ExportPortable(path, _) => path,
            SaveIntent::Autosave => return Err(SaveError::MissingDestination),
        };
        let target = self
            .backend
            .normalize_destination(&pending.capture, requested)
            .map_err(SaveError::Backend)?;
        let export = matches!(
            pending.intent,
            SaveIntent::ExportCopy(_) | SaveIntent::ExportPortable(_, _)
        );
        self.check_destination(&target, Some(index), export)?;
        let receipt_storage = bytes::<SavePublication<B::Error>>(1)?
            .add(bytes::<RecoveryCleanup<B::Error>>(cleanup.capacity())?)?
            .add(target.storage()?)?;
        if receipt_storage > self.limits.receipt_storage {
            return Err(SaveError::Capacity);
        }
        let replacement = if export {
            None
        } else {
            Some(target.try_clone()?)
        };
        self.check_destination(&target, Some(index), export)?;
        // Include every newly discovered recovery row in the prospective total.
        if let Some(path) = &replacement {
            self.check_extra(path.storage()?)?;
        }
        // Resolve active aliases before the filesystem cut: replacement may
        // change inode identity, and no fallible probe may follow that cut.
        let replaces_active = if let Some(active) = self
            .sessions
            .get(index)
            .and_then(|slot| slot.state.as_ref())
            .and_then(|state| state.active.as_ref())
        {
            self.backend
                .same_destination(&target, active)
                .map_err(SaveError::Backend)?
        } else {
            false
        };
        let ledger = &self.sessions[index]
            .state
            .as_ref()
            .ok_or(SaveError::ExpiredSession)?
            .uncertain_destinations;
        let prior = ledger.iter().position(|(path, _)| path == &target);
        // Preflight space for either outcome before the irreversible write.
        // On refusal the old ledger and all its witnesses stay usable.
        let mut expanded = None;
        if !export && prior.is_none() && ledger.len() == ledger.capacity() {
            let count = ledger.len().checked_add(1).ok_or(SaveError::Capacity)?;
            let mut next = Vec::new();
            next.try_reserve_exact(count)?;
            self.check_extra(
                bytes::<(SavePath, Option<crate::format::PublicationId>)>(
                    next.capacity() - ledger.capacity(),
                )?
                .add(target.storage()?)?,
            )?;
            expanded = Some(next);
        }
        let state = self
            .sessions
            .get_mut(index)
            .and_then(|s| s.state.as_mut())
            .ok_or(SaveError::ExpiredSession)?;
        let mut redactions = Vec::new();
        let outcome = if let SaveIntent::ExportPortable(_, policy) = pending.intent {
            let snapshot = pending.capture.snapshot();
            let image = crate::sampling::prepare_portable_project(
                snapshot.document().candidate(),
                snapshot.assets(),
                policy,
                self.limits.capture_storage,
            )
            .map_err(|error| SaveError::Portable(Box::new(error)))?;
            if receipt_storage.add(image.redaction_backing()?)? > self.limits.receipt_storage {
                return Err(SaveError::Capacity);
            }
            let outcome = self
                .backend
                .write_portable(&target, &image)
                .map_err(SaveError::Backend)?
                .ok_or(SaveError::PortableUnavailable)?;
            redactions = image.into_redactions();
            outcome
        } else {
            let witness = if !export && let Some(index) = prior {
                DestinationWitness::Active(state.uncertain_destinations[index].1)
            } else if !export && state.active.as_ref() == Some(&target) {
                DestinationWitness::Active(state.saved_publication.or_else(|| {
                    (state.saved_marker_validity == SavedMarkerValidity::NoMarker)
                        .then_some(state.recovery_base_publication)
                        .flatten()
                }))
            } else {
                DestinationWitness::Other
            };
            self.backend
                .write_project(&target, &pending.capture, witness)
                .map_err(SaveError::Backend)?
        };
        let publication = match outcome {
            ProjectWriteOutcome::Durable { publication } => publication,
            ProjectWriteOutcome::ReplacedWithoutDurability {
                publication,
                source,
            } => {
                if replaces_active {
                    if state.saved.is_some() {
                        state.saved_marker_validity = SavedMarkerValidity::Invalidated;
                    }
                    state.saved_publication = None;
                }
                if let Some(path) = replacement {
                    if let Some(index) = prior {
                        state.uncertain_destinations[index].1 = publication;
                    } else {
                        if let Some(mut next) = expanded {
                            next.append(&mut state.uncertain_destinations);
                            state.uncertain_destinations = next;
                        }
                        state.uncertain_destinations.push((path, publication));
                    }
                }
                return Err(SaveError::ReplacedWithoutDurability {
                    destination: target,
                    source,
                });
            }
        };
        let revision = pending.capture.snapshot().revision();
        let state_id = pending.capture.history_state();
        if !export {
            state.active = replacement;
            state.saved = Some((state_id, revision));
            state.saved_marker_validity = SavedMarkerValidity::Current;
            if let Some(index) = prior {
                let _confirmed = state.uncertain_destinations.swap_remove(index);
            }
            state.saved_publication = publication;
            state.recovery_base_publication = publication;
            let owner = pending.id.session.ordinal;
            for row in self.recovery.iter_mut().flatten() {
                if row.owner == Some(owner) && row.present {
                    row.retiring = true;
                }
            }
            for row in self.recovery.iter_mut().flatten() {
                if row.owner == Some(owner) && row.retiring {
                    let id = RecoveryId {
                        root: Arc::clone(&self.root),
                        incarnation: row.incarnation,
                    };
                    cleanup.push(Self::retire_row(&mut self.backend, row, id));
                }
            }
        }
        Ok(SavePublication {
            request: pending.id,
            revision,
            history_state: state_id,
            redactions,
            kind: if let SaveIntent::ExportPortable(_, policy) = pending.intent {
                SavePublicationKind::Portable(policy)
            } else if export {
                SavePublicationKind::ExportCopy
            } else {
                SavePublicationKind::Manual
            },
            destination: Some(target),
            publication,
            cleanup,
        })
    }
    fn publish_autosave(
        &mut self,
        index: usize,
        pending: PendingSave,
    ) -> HostResult<SavePublication<B::Error>, B> {
        if self.offer.is_some() {
            return Err(SaveError::RecoveryOfferPending);
        }
        let mut cleanup = self.receipt::<SavePublication<B::Error>>()?;
        let owner = pending.id.session.ordinal;
        let row_index = self.ensure_session_recovery(owner)?;
        let incarnation = self.next_recovery()?;
        let state = self
            .sessions
            .get(index)
            .and_then(|s| s.state.as_ref())
            .ok_or(SaveError::ExpiredSession)?;
        let row = self
            .recovery
            .get_mut(row_index)
            .and_then(Option::as_mut)
            .ok_or(SaveError::ExpiredRecovery)?;
        if row.inspection {
            return Err(SaveError::RecoveryUnavailable);
        }
        let result = self
            .backend
            .write_recovery(
                &row.line,
                row.head.as_ref(),
                state.active.as_ref(),
                state.recovery_base_publication,
                &pending.capture,
            )
            .map_err(SaveError::Backend)?;
        let superseded = row.retiring.then(|| RecoveryId {
            root: Arc::clone(&self.root),
            incarnation: row.incarnation,
        });
        let incomplete = match result {
            RecoveryMutation::Durable(head) => {
                row.head = Some(head);
                None
            }
            RecoveryMutation::Uncertain { head, error } => {
                row.head = Some(head);
                Some(SaveError::RecoveryUncertain {
                    source: error,
                    superseded: superseded.clone(),
                })
            }
            RecoveryMutation::CleanupPending { head, error } => {
                row.head = Some(head);
                Some(SaveError::RecoveryCleanupPending {
                    source: error,
                    superseded: superseded.clone(),
                })
            }
        };
        if row.retiring {
            cleanup.push(RecoveryCleanup::Superseded(RecoveryId {
                root: Arc::clone(&self.root),
                incarnation: row.incarnation,
            }));
        }
        row.incarnation = incarnation;
        row.retiring = false;
        row.present = true;
        self.last_recovery = incarnation;
        if let Some(error) = incomplete {
            return Err(error);
        }
        Ok(SavePublication {
            request: pending.id,
            revision: pending.capture.snapshot().revision(),
            history_state: pending.capture.history_state(),
            kind: SavePublicationKind::Autosave,
            redactions: Vec::new(),
            destination: None,
            publication: None,
            cleanup,
        })
    }
}
