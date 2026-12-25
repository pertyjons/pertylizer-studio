//! Admits and executes requests.
use super::*;

pub(super) enum QueuedState {
    Pending(Box<ServiceRequest>),
    PreDenied(ServiceError),
    CancelRequested,
}

pub(super) struct QueuedRequest {
    pub(super) request_id: RequestId,
    pub(super) state: QueuedState,
}

fn record_error_counter(counters: &mut ServiceCounters, error: &ServiceError) {
    match error {
        ServiceError::Denied(_)
        | ServiceError::HeadlessMutationsDisabled
        | ServiceError::UnsupportedOperation(_) => {
            counters.denied = counters.denied.saturating_add(1);
        }
        ServiceError::StaleRevision { .. } => {
            counters.stale = counters.stale.saturating_add(1);
        }
        ServiceError::Cancelled => {
            // Cancelled counter is incremented once at owner confirmation or teardown.
        }
        _ => {
            counters.refused = counters.refused.saturating_add(1);
        }
    }
}

fn bound_error_outcome(
    error: ServiceError,
    max_reply_bytes: usize,
    counters: &mut ServiceCounters,
) -> ServiceError {
    record_error_counter(counters, &error);
    let bytes = error.estimated_bytes();
    if bytes > max_reply_bytes {
        ServiceError::ReplyTooLarge {
            bytes,
            limit: max_reply_bytes,
        }
    } else {
        error
    }
}

fn authorize_request(
    request: &ServiceRequest,
    grants: ServiceGrants,
    custody: HeadlessCustodyMode,
    jobs_enabled: bool,
) -> Result<(), ServiceError> {
    if request.is_job_request() && !jobs_enabled {
        return Err(ServiceError::UnsupportedOperation(
            "background jobs are disabled on this host until qualified",
        ));
    }
    if request.requires_qualified_custody() && custody == HeadlessCustodyMode::ReadOnly {
        return Err(ServiceError::HeadlessMutationsDisabled);
    }
    request.authorize(grants)
}

impl<P> LocalServiceHost<P> {
    /// Admit a request into the bounded 32-slot FIFO, reserving both request and reply
    /// custody together in strict FIFO order (`MCP-INV-003`).
    ///
    /// - Rejects invalid/foreign/disconnected `SessionHandle` (`MCP-INV-001`).
    /// - Rejects requests exceeding `max_request_bytes` (`MCP-INV-003`).
    /// - When all slots are occupied OR output is stalled, pauses admission and parks at
    ///   most ONE request in the single staging buffer (`SubmitOutcome::Staged`). A further
    ///   submit while the staging buffer is already occupied returns
    ///   `Err(ServiceError::AdmissionPaused)` without disconnecting or losing state.
    pub fn submit(
        &mut self,
        handle: SessionHandle,
        request: ServiceRequest,
    ) -> Result<SubmitOutcome, ServiceError> {
        self.validate_session(handle)?;
        if let Err(err) = request.check_within_bytes(self.limits.max_request_bytes.get()) {
            self.counters.refused = self.counters.refused.saturating_add(1);
            return Err(err);
        }
        let max_slots = self.limits.slots.get();
        let custody = self.limits.custody;
        let jobs_enabled = self.jobs.is_some();
        let max_reply = self.limits.max_reply_bytes.get();
        let SessionState::Attached(session) = &mut self.state else {
            return Err(ServiceError::SessionInvalid);
        };
        let Some(next_serial) = session.next_request_serial.checked_add(1) else {
            self.counters.refused = self.counters.refused.saturating_add(1);
            return Err(ServiceError::IdentityExhausted);
        };
        let request_id = RequestId::try_new(next_serial)?;

        let occupied = session.queue.len() + session.replies.len();
        let paused = occupied >= max_slots || session.output_stalled.is_some();
        if paused {
            if session.staging.is_some() {
                self.counters.refused = self.counters.refused.saturating_add(1);
                return Err(ServiceError::AdmissionPaused);
            }
            session.next_request_serial = next_serial;
            session.staging = Some((request_id, Box::new(request)));
            return Ok(SubmitOutcome::Staged { request_id });
        }

        // Reserve request + reply slot atomically in strict FIFO order (`MCP-INV-003`).
        session.next_request_serial = next_serial;
        let state = match authorize_request(&request, session.grants, custody, jobs_enabled) {
            Ok(()) => QueuedState::Pending(Box::new(request)),
            Err(denial) => {
                let bounded = bound_error_outcome(denial, max_reply, &mut self.counters);
                QueuedState::PreDenied(bounded)
            }
        };
        session.queue.push_back(QueuedRequest { request_id, state });
        self.counters.admitted = self.counters.admitted.saturating_add(1);
        Ok(SubmitOutcome::Admitted { request_id })
    }

    /// Request cancellation of an admitted-but-unstarted queued request (`MCP-INV-003`,
    /// `MCP-INV-004`).
    ///
    /// - Does NOT consume or peek inside an unadmitted staging frame (in-band cancels cannot
    ///   be read behind paused reads under `MCP-INV-003`).
    /// - Does NOT report cancellation as finalized until the owner confirms it during
    ///   [`Self::dispatch_next`] in strict FIFO order (`CancelOutcome::CancelRequested`).
    /// - Cannot revoke work that has already executed or committed on the owner.
    pub fn cancel(
        &mut self,
        handle: SessionHandle,
        request_id: RequestId,
    ) -> Result<CancelOutcome, ServiceError> {
        self.validate_session(handle)?;
        let SessionState::Attached(session) = &mut self.state else {
            return Err(ServiceError::SessionInvalid);
        };
        if let Some(item) = session
            .queue
            .iter_mut()
            .find(|item| item.request_id == request_id)
            && matches!(item.state, QueuedState::Pending(_))
        {
            item.state = QueuedState::CancelRequested;
            return Ok(CancelOutcome::CancelRequested);
        }
        Ok(CancelOutcome::AlreadyCompletedOrUnknown)
    }

    /// Dispatch and execute the next single FIFO item on the sole document owner
    /// (`MCP-INV-002`, `MCP-INV-003`). Never blocks on the outbound writer; rechecks
    /// grants, custody mode, and reply byte budgets immediately before owner effects.
    pub fn dispatch_next(&mut self) -> Result<Option<RequestId>, ServiceError> {
        let (request_id, queued_state, grants) = {
            let SessionState::Attached(session) = &mut self.state else {
                return Ok(None);
            };
            let Some(item) = session.queue.pop_front() else {
                return Ok(None);
            };
            (item.request_id, item.state, session.grants)
        };

        let max_reply = self.limits.max_reply_bytes.get();
        let (outcome, committed) = match queued_state {
            QueuedState::PreDenied(denial) => (Err(denial), false),
            QueuedState::CancelRequested => {
                // Owner confirms cancellation here in strict FIFO order (`MCP-INV-004`).
                self.counters.cancelled = self.counters.cancelled.saturating_add(1);
                let err =
                    bound_error_outcome(ServiceError::Cancelled, max_reply, &mut self.counters);
                (Err(err), false)
            }
            QueuedState::Pending(request) => {
                // Re-authorize immediately before touching the owner (`MCP-INV-002`).
                match authorize_request(&request, grants, self.limits.custody, self.jobs.is_some())
                {
                    Err(denial) => {
                        let err = bound_error_outcome(denial, max_reply, &mut self.counters);
                        (Err(err), false)
                    }
                    Ok(()) => {
                        // `MCP-INV-003` & `JOB-INV-012`: reserve worst-case receipt AND
                        // terminal result reply sizes BEFORE any side-effectful operation
                        // (document edit, job submission, cancel, or forget) so a committed
                        // effect or completed job can never become unretrievable with
                        // `ReplyTooLarge`.
                        let worst_case_receipt = request
                            .worst_case_reply_bytes()
                            .max(request.worst_case_result_reply_bytes());
                        if request.has_side_effects() && worst_case_receipt > max_reply {
                            let err = ServiceError::ReplyTooLarge {
                                bytes: worst_case_receipt,
                                limit: max_reply,
                            };
                            record_error_counter(&mut self.counters, &err);
                            (Err(err), false)
                        } else {
                            let exec = execute_on_owner(
                                &mut self.owner,
                                self.jobs.as_mut(),
                                *request,
                                grants,
                                max_reply,
                            );
                            if exec.committed {
                                self.counters.committed = self.counters.committed.saturating_add(1);
                            }
                            match exec.outcome {
                                Ok(response) => {
                                    let bytes = response.estimated_bytes();
                                    if bytes > max_reply {
                                        self.counters.refused =
                                            self.counters.refused.saturating_add(1);
                                        (
                                            Err(ServiceError::ReplyTooLarge {
                                                bytes,
                                                limit: max_reply,
                                            }),
                                            exec.committed,
                                        )
                                    } else {
                                        (Ok(response), exec.committed)
                                    }
                                }
                                Err(err) => {
                                    let bounded =
                                        bound_error_outcome(err, max_reply, &mut self.counters);
                                    (Err(bounded), exec.committed)
                                }
                            }
                        }
                    }
                }
            }
        };

        if let SessionState::Attached(session) = &mut self.state {
            session.replies.push_back(DeliveredReply {
                request_id,
                outcome,
                committed,
            });
        }
        Ok(Some(request_id))
    }

    pub(super) fn try_promote_staged(&mut self) {
        let max_slots = self.limits.slots.get();
        let custody = self.limits.custody;
        let jobs_enabled = self.jobs.is_some();
        let max_reply = self.limits.max_reply_bytes.get();
        let SessionState::Attached(session) = &mut self.state else {
            return;
        };
        if session.output_stalled.is_some() {
            return;
        }
        let occupied = session.queue.len() + session.replies.len();
        if occupied >= max_slots {
            return;
        }
        let Some((request_id, request)) = session.staging.take() else {
            return;
        };
        let state = match authorize_request(&request, session.grants, custody, jobs_enabled) {
            Ok(()) => QueuedState::Pending(request),
            Err(denial) => {
                let bounded = bound_error_outcome(denial, max_reply, &mut self.counters);
                QueuedState::PreDenied(bounded)
            }
        };
        session.queue.push_back(QueuedRequest { request_id, state });
        self.counters.admitted = self.counters.admitted.saturating_add(1);
    }
}
