//! Attaches, revokes and ends the single session.
use super::*;

pub(super) struct ActiveSession {
    handle: SessionHandle,
    pub(super) grants: ServiceGrants,
    pub(super) next_request_serial: u64,
    /// Fixed stall start instant plus the front reply ID that stalled (if any).
    /// When a reply stalled, the stall clears only on complete handoff of that reply in
    /// [`LocalServiceHost::ack_reply_delivered`], never on partial progress (`MCP-INV-003`).
    pub(super) output_stalled: Option<(MonotonicInstant, Option<RequestId>)>,
    pub(super) staging: Option<(RequestId, Box<ServiceRequest>)>,
    pub(super) queue: VecDeque<QueuedRequest>,
    pub(super) replies: VecDeque<DeliveredReply>,
}

pub(super) enum SessionState {
    NeverAttached,
    Attached(Box<ActiveSession>),
    Disconnected,
}

impl<P> LocalServiceHost<P> {
    /// Attach the sole local client session with explicit operator-selected `grants`
    /// (`MCP-INV-001`).
    ///
    /// - Refuses a second attachment while a client is attached WITHOUT disturbing the
    ///   incumbent session (`ServiceError::ClientAlreadyAttached`).
    /// - Refuses re-attachment after disconnect (`ServiceError::SessionLifetimeEnded`:
    ///   one stdio lifetime per host process).
    pub fn attach(&mut self, grants: ServiceGrants) -> Result<SessionHandle, ServiceError> {
        match &self.state {
            SessionState::Attached(_) => {
                self.counters.refused = self.counters.refused.saturating_add(1);
                return Err(ServiceError::ClientAlreadyAttached);
            }
            SessionState::Disconnected => {
                self.counters.refused = self.counters.refused.saturating_add(1);
                return Err(ServiceError::SessionLifetimeEnded);
            }
            SessionState::NeverAttached => {}
        }
        let handle = SessionHandle::new(self.host_id, 1);
        self.state = SessionState::Attached(Box::new(ActiveSession {
            handle,
            grants,
            next_request_serial: 0,
            output_stalled: None,
            staging: None,
            queue: VecDeque::with_capacity(self.limits.slots.get()),
            replies: VecDeque::with_capacity(self.limits.slots.get()),
        }));
        Ok(handle)
    }

    /// Revoke grants on the live session by intersecting with `remaining_mask` (`MCP-INV-002`).
    /// Serialized with subsequent dispatch and commit checks.
    pub fn revoke_grants(&mut self, remaining_mask: ServiceGrants) -> Result<(), ServiceError> {
        let SessionState::Attached(session) = &mut self.state else {
            return Err(ServiceError::SessionInvalid);
        };
        session.grants = session.grants.restrict(remaining_mask);
        Ok(())
    }

    /// Independent monotonic timer wake checking whether a stalled outbound writer has
    /// exceeded the fixed `stall_timeout` (`MCP-INV-003`). Disconnects permanently on expiry.
    pub fn check_stall_expiry(&mut self, now: MonotonicInstant) -> Result<(), ServiceError> {
        let expired = match &self.state {
            SessionState::Attached(session) => session.output_stalled.is_some_and(|(start, _)| {
                now.saturating_elapsed_ms(start) >= self.limits.stall_timeout.as_millis()
            }),
            SessionState::NeverAttached | SessionState::Disconnected => {
                return Err(ServiceError::SessionInvalid);
            }
        };
        if expired {
            self.teardown_session();
            return Err(ServiceError::StallTimeoutDisconnected);
        }
        Ok(())
    }

    /// Observe outbound writer backpressure or resumption (`MCP-INV-003`).
    ///
    /// - ALWAYS checks an existing stall deadline BEFORE accepting either `stalled == true`
    ///   or `stalled == false`, so a late recovery after expiry still disconnects.
    /// - On the first incomplete write (`stalled == true`), records `now` as the fixed stall
    ///   start instant along with the currently front outbound reply ID (if any) and pauses
    ///   admission. Subsequent calls NEVER reset the fixed deadline.
    /// - If a reply was stalled, clearing `stalled == false` does NOT reset the deadline or
    ///   resume admission until that reply completes via [`Self::ack_reply_delivered`].
    pub fn set_output_stalled(
        &mut self,
        stalled: bool,
        now: MonotonicInstant,
    ) -> Result<(), ServiceError> {
        self.check_stall_expiry(now)?;
        let SessionState::Attached(session) = &mut self.state else {
            return Err(ServiceError::SessionInvalid);
        };
        if stalled {
            let front_id = session.replies.front().map(|r| r.request_id);
            let _ = session.output_stalled.get_or_insert((now, front_id));
        } else {
            let still_awaiting_stalled_reply =
                session.output_stalled.is_some_and(|(_, stalled_id)| {
                    stalled_id.is_some_and(|id| {
                        session
                            .replies
                            .front()
                            .is_some_and(|front| front.request_id == id)
                    })
                });
            if !still_awaiting_stalled_reply {
                session.output_stalled = None;
                self.try_promote_staged();
            }
        }
        Ok(())
    }

    /// Independently report pipe hangup even while reads and admission are paused
    /// (`MCP-INV-003`). Permanently tears down the session, abandoning any staged frame,
    /// cancelling admitted-but-unstarted work, and preserving the owner's document.
    pub fn observe_peer_hangup(&mut self) {
        if matches!(self.state, SessionState::Attached(_)) {
            self.teardown_session();
        }
    }

    /// Explicit client disconnect (`MCP-INV-001`, `MCP-INV-004`).
    pub fn disconnect(&mut self, handle: SessionHandle) -> Result<(), ServiceError> {
        self.validate_session(handle)?;
        self.teardown_session();
        Ok(())
    }

    pub(super) fn validate_session(&self, handle: SessionHandle) -> Result<(), ServiceError> {
        match &self.state {
            SessionState::Attached(session) if session.handle == handle => Ok(()),
            _ => Err(ServiceError::SessionInvalid),
        }
    }

    fn teardown_session(&mut self) {
        let prev = std::mem::replace(&mut self.state, SessionState::Disconnected);
        if let SessionState::Attached(session) = prev {
            if session.staging.is_some() {
                self.counters.abandoned_staging = self.counters.abandoned_staging.saturating_add(1);
            }
            let mut pending_unstarted = 0u64;
            let mut unsent_from_queue = 0u64;
            for item in &session.queue {
                match item.state {
                    QueuedState::Pending(_) | QueuedState::CancelRequested => {
                        pending_unstarted = pending_unstarted.saturating_add(1);
                    }
                    QueuedState::PreDenied(_) => {
                        unsent_from_queue = unsent_from_queue.saturating_add(1);
                    }
                }
            }
            self.counters.cancelled = self.counters.cancelled.saturating_add(pending_unstarted);
            let unsent_replies = u64::try_from(session.replies.len()).unwrap_or(u64::MAX);
            self.counters.undelivered_outcomes = self
                .counters
                .undelivered_outcomes
                .saturating_add(unsent_replies)
                .saturating_add(unsent_from_queue);
            let uncertain = u64::try_from(
                session
                    .replies
                    .iter()
                    .filter(|reply| reply.committed)
                    .count(),
            )
            .unwrap_or(u64::MAX);
            self.uncertain_commits = self.uncertain_commits.saturating_add(uncertain);
        }
        // `MCP-INV-004` & `JOB-INV-015`: NEVER save, discard, or undo `self.owner`, and
        // NEVER cancel, forget, or evict admitted background jobs in `self.jobs` on disconnect!
    }
}
