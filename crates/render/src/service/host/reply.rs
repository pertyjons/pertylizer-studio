//! Hands out replies and confirms delivery.
use super::*;

impl<P> LocalServiceHost<P> {
    /// Inspect the next completed reply in strict FIFO owner order WITHOUT releasing its
    /// slot reservation or promoting staged work (`MCP-INV-003`). Call
    /// [`Self::ack_reply_delivered`] only after complete OS write handoff.
    pub fn peek_next_reply(
        &self,
        handle: SessionHandle,
    ) -> Result<Option<&DeliveredReply>, ServiceError> {
        self.validate_session(handle)?;
        let SessionState::Attached(session) = &self.state else {
            return Err(ServiceError::SessionInvalid);
        };
        Ok(session.replies.front())
    }

    /// Confirm complete OS handoff of the front reply, releasing its FIFO slot reservation
    /// and promoting any staged request once capacity and stall clear (`MCP-INV-003`).
    ///
    /// Checks stall expiry against `now` FIRST so an expired writer cannot acknowledge late.
    pub fn ack_reply_delivered(
        &mut self,
        handle: SessionHandle,
        request_id: RequestId,
        now: MonotonicInstant,
    ) -> Result<DeliveredReply, ServiceError> {
        self.validate_session(handle)?;
        self.check_stall_expiry(now)?;
        let delivered = {
            let SessionState::Attached(session) = &mut self.state else {
                return Err(ServiceError::SessionInvalid);
            };
            let Some(front) = session.replies.front() else {
                return Err(ServiceError::UnexpectedReplyAck);
            };
            if front.request_id != request_id {
                return Err(ServiceError::UnexpectedReplyAck);
            }
            let Some(popped) = session.replies.pop_front() else {
                return Err(ServiceError::UnexpectedReplyAck);
            };
            if session
                .output_stalled
                .is_some_and(|(_, stalled_id)| stalled_id == Some(request_id))
            {
                session.output_stalled = None;
            }
            popped
        };
        self.try_promote_staged();
        Ok(delivered)
    }
}
