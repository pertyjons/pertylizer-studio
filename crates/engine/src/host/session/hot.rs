//! Ordering of the commands in one block. All command ownership remains in preallocated slots.

use super::{PlaybackState, SessionCommand, SessionOutcome, SessionRuntime};
use crate::publish::ProducerClass;
use crate::quantities::EventCount;
use crate::render::{AudioBlockMut, PreparedRenderer};
use crate::schedule::ScheduledRenderError;
use crate::time::{FrameCount, PlanPosition, QUANTUM_FRAMES, SampleTime, StreamAnchor};

impl SessionRuntime {
    pub(super) fn stop_at(&mut self, at: SampleTime) -> Result<PlanPosition, ScheduledRenderError> {
        let position = match self.state {
            PlaybackState::Unavailable => {
                return Err(ScheduledRenderError::CallSpanUnrepresentable { clock: at });
            }
            PlaybackState::Stopped(position) => position,
            PlaybackState::Playing(anchor) => {
                let delta = at
                    .difference(anchor.time())
                    .map_err(|_| ScheduledRenderError::CallSpanUnrepresentable { clock: at })?;
                let frames = u64::try_from(delta.as_i64())
                    .map_err(|_| ScheduledRenderError::CallSpanUnrepresentable { clock: at })?;
                anchor
                    .position()
                    .checked_add(FrameCount::new(frames))
                    .map_err(|_| ScheduledRenderError::CallSpanUnrepresentable { clock: at })?
            }
        };
        self.state = PlaybackState::Stopped(position);
        Ok(position)
    }
    fn pending_index(&self) -> Option<usize> {
        (self.completed < self.held).then_some((self.head + self.completed) % self.slots.len())
    }

    fn following_stop(&self, at: SampleTime) -> bool {
        for offset in self.completed + 1..self.held {
            let index = (self.head + offset) % self.slots.len();
            let Some(entry) = self.slots.get(index).and_then(Option::as_ref) else {
                return false;
            };
            if entry.boundary.at != at {
                return false;
            }
            if entry.boundary.command == SessionCommand::Stop {
                return true;
            }
        }
        false
    }

    fn complete(&mut self, index: usize, outcome: SessionOutcome) {
        if let Some(entry) = self.slots.get_mut(index).and_then(Option::as_mut) {
            entry.outcome = Some(outcome);
            self.completed += 1;
        }
    }

    pub(super) fn boundary(
        &mut self,
        renderer: &mut PreparedRenderer,
    ) -> Result<(), ScheduledRenderError> {
        let at = renderer.clock();
        self.operations = EventCount::measured(0);
        while let Some(index) = self.pending_index() {
            let Some(boundary) = self
                .slots
                .get(index)
                .and_then(Option::as_ref)
                .map(|entry| entry.boundary)
            else {
                return Err(ScheduledRenderError::CallSpanUnrepresentable { clock: at });
            };
            if let Some(error) = self
                .slots
                .get(index)
                .and_then(Option::as_ref)
                .and_then(|entry| entry.delivery_error)
            {
                self.complete(index, SessionOutcome::DeliveryRefused(error));
                continue;
            }
            if boundary.at > at {
                break;
            }
            if boundary.at < at {
                return Err(ScheduledRenderError::MissedEvent {
                    event: boundary.at,
                    clock: at,
                });
            }
            match boundary.command {
                SessionCommand::Stop => {
                    let position = self.stop_at(at)?;
                    // Offer admission bounded this group, including Play catch-up.
                    self.operations = EventCount::measured(self.operations.get() + 1);
                    self.complete(index, SessionOutcome::Applied { position });
                }
                SessionCommand::Play => {
                    if self.following_stop(at) {
                        self.complete(index, SessionOutcome::Cancelled);
                        continue;
                    }
                    if let Some(expected) = self
                        .slots
                        .get(index)
                        .and_then(Option::as_ref)
                        .and_then(|entry| entry.expected_position)
                    {
                        let refusal = match self.state {
                            PlaybackState::Stopped(actual) if actual == expected => None,
                            PlaybackState::Stopped(actual) => {
                                Some(super::transfer::SessionDeliveryError::PositionChanged {
                                    actual,
                                })
                            }
                            _ => Some(super::transfer::SessionDeliveryError::NotStopped),
                        };
                        if let Some(error) = refusal {
                            self.complete(index, SessionOutcome::DeliveryRefused(error));
                            continue;
                        }
                    }
                    let candidate = self
                        .slots
                        .get_mut(index)
                        .and_then(Option::as_mut)
                        .and_then(|entry| entry.activation.take());
                    let Some(candidate) = candidate else {
                        return Err(ScheduledRenderError::CallSpanUnrepresentable { clock: at });
                    };
                    let position = candidate.position();
                    match self.scheduler.offer(renderer, candidate) {
                        Ok(()) => {
                            // Offer is immediately before the one-quantum render call.
                            // No later session action can invalidate the exchange value.
                            self.state = PlaybackState::Playing(StreamAnchor::new(at, position));
                            self.adopted_slot = Some(index);
                            break;
                        }
                        Err((candidate, error)) => {
                            if let Some(entry) = self.slots.get_mut(index).and_then(Option::as_mut)
                            {
                                entry.activation = Some(candidate);
                            }
                            self.complete(index, SessionOutcome::Refused(error));
                        }
                    }
                }
            }
        }
        Ok(())
    }

    pub(super) fn retain_adopted(&mut self) {
        let Some(index) = self.adopted_slot else {
            return;
        };
        // The slot is retained throughout the call; it cannot have been collected.
        let Some(entry) = self.slots.get_mut(index).and_then(Option::as_mut) else {
            return;
        };
        if let Some(retired) = self.scheduler.take_retired() {
            let position = retired.position();
            entry.activation = Some(retired);
            entry.outcome = Some(SessionOutcome::Applied { position });
            self.completed += 1;
            self.adopted_slot = None;
        }
    }

    fn idle_quantum(
        &mut self,
        renderer: &mut PreparedRenderer,
        mut output: AudioBlockMut<'_>,
    ) -> Result<(), ScheduledRenderError> {
        let clock = renderer.clock();
        let mut publication = self
            .arbiter
            .open(clock, 1)
            .map_err(ScheduledRenderError::Publication)?;
        for _ in 0..self.operations.get() {
            if let Err(fault) = publication.charge_operation(ProducerClass::Session, clock) {
                renderer.terminal_fault(&mut output);
                return Err(ScheduledRenderError::Publication(fault));
            }
        }
        let _batch = publication.seal();
        renderer
            .render_idle(output)
            .map_err(ScheduledRenderError::Render)
    }

    pub(in crate::host) fn render_observed(
        &mut self,
        renderer: &mut PreparedRenderer,
        mut output: AudioBlockMut<'_>,
        mut observers: Option<&mut crate::observe::ObservationSubscriptions>,
    ) -> Result<(), ScheduledRenderError> {
        if let Err(error) = renderer.validate_output(&mut output) {
            self.parameters.cancel_all();
            return Err(ScheduledRenderError::Render(error));
        }
        let mut delivered = 0;
        while delivered < output.frames() {
            let carry = renderer.carry_frames();
            let frames = (output.frames() - delivered).min(if carry == 0 {
                QUANTUM_FRAMES as usize
            } else {
                carry
            });
            let Some(window) = output.window(delivered, frames) else {
                return Err(ScheduledRenderError::CallSpanUnrepresentable {
                    clock: renderer.clock(),
                });
            };
            let result = if carry != 0 {
                // No new quantum, hence no musical action or adoption on this subcall.
                renderer
                    .render_idle(window)
                    .map_err(ScheduledRenderError::Render)
            } else {
                self.boundary(renderer)?;
                let result = match self.state {
                    PlaybackState::Unavailable => {
                        Err(ScheduledRenderError::CallSpanUnrepresentable {
                            clock: renderer.clock(),
                        })
                    }
                    PlaybackState::Stopped(_) => self.idle_quantum(renderer, window),
                    PlaybackState::Playing(_) => {
                        self.scheduler.set_session_operations(self.operations);
                        self.scheduler.render_observed_with_parameters(
                            renderer,
                            &mut self.arbiter,
                            None,
                            Some(&mut self.parameters),
                            observers.as_deref_mut(),
                            window,
                        )
                    }
                };
                self.retain_adopted();
                result
            };
            if let Err(error) = result {
                self.parameters.cancel_all();
                output.silence();
                return Err(error);
            }
            delivered += frames;
        }
        Ok(())
    }
}
