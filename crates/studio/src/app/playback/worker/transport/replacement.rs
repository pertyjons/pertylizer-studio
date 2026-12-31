//! Follows a compiled arrangement from its arrival until the running plan takes it.
use super::*;
use perty_project::authoring::revision::{ProjectRevision, RevisionOrdinal};

/// An edit that cannot play, and why.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Refusal {
    pub(super) revision: ProjectRevision,
    pub(super) reason: String,
}

/// Whether the renderer accepted what it was offered.
pub(super) enum Offer {
    Queued,
    Busy(Compiled),
}

/// A compiled project waiting for the renderer to accept it.
struct Waiting {
    snapshot: ProjectSnapshot,
    program: Compiled,
    retries: u8,
    observation: Option<Box<AnalysisPlan>>,
}

struct Queued {
    snapshot: ProjectSnapshot,
    retries: u8,
    observation: Option<Box<AnalysisPlan>>,
}

/// Which edits have been taken in, and how often the renderer refused each.
pub(super) struct Replacement {
    waiting: Option<Waiting>,
    /// The project behind the plan the renderer is about to fade in.
    queued: Option<Queued>,
    /// Retried on the next block if the analysis worker is reading the handoff.
    pending: Option<Box<AnalysisPlan>>,
    /// The refused revision sent back to the compiler and its count so far.
    retry: Option<(RevisionOrdinal, u8)>,
    highest_handled: RevisionOrdinal,
    /// The project behind the running plan. It needs no second plan.
    running: RevisionOrdinal,
}

fn ordinal(snapshot: &ProjectSnapshot) -> RevisionOrdinal {
    snapshot.revision().ordinal()
}

fn pending(revision: ProjectRevision, reason: impl std::fmt::Display) -> Refusal {
    Refusal {
        revision,
        reason: format!("Edit pending · {reason}"),
    }
}

impl Replacement {
    pub(super) fn new(running: &ProjectSnapshot) -> Self {
        Self {
            waiting: None,
            queued: None,
            pending: None,
            retry: None,
            highest_handled: ordinal(running),
            running: ordinal(running),
        }
    }

    /// Takes in a compiled candidate unless a newer edit is known. Returns why a
    /// candidate that failed to compile cannot be played.
    pub(super) fn arrive(
        &mut self,
        candidate: CompiledCandidate,
        updates: &ArrangementUpdates,
    ) -> Option<Refusal> {
        let CompiledCandidate {
            snapshot,
            outcome,
            observation,
        } = candidate;
        let ordinal = ordinal(&snapshot);
        if ordinal < self.highest_handled
            || ordinal <= self.running
            || updates.has_newer(snapshot.revision())
        {
            return None;
        }
        self.highest_handled = ordinal;
        let retries = match self.retry.take() {
            Some((refused, count)) if refused == ordinal => count,
            _ => 0,
        };
        match outcome {
            Ok(program) => {
                self.waiting = Some(Waiting {
                    snapshot,
                    observation,
                    program,
                    retries,
                });
                None
            }
            Err(reason) => {
                self.waiting = None;
                Some(pending(snapshot.revision(), reason))
            }
        }
    }

    /// Offers the waiting plan to the renderer while no other plan is queued. A
    /// busy renderer hands it back for the next block. A plan that a newer edit
    /// has superseded is dropped.
    pub(super) fn submit(
        &mut self,
        updates: &ArrangementUpdates,
        replace: impl FnOnce(Compiled) -> Result<Offer, JobError>,
    ) -> Option<Refusal> {
        if self.queued.is_some() {
            return None;
        }
        let Waiting {
            snapshot,
            program,
            observation,
            retries,
        } = self.waiting.take()?;
        // The same project can have been compiled twice.
        if updates.has_newer(snapshot.revision()) || ordinal(&snapshot) <= self.running {
            return None;
        }
        match replace(program) {
            Ok(Offer::Queued) => {
                self.queued = Some(Queued {
                    snapshot,
                    retries,
                    observation,
                });
                None
            }
            Ok(Offer::Busy(program)) => {
                self.waiting = Some(Waiting {
                    snapshot,
                    observation,
                    program,
                    retries,
                });
                None
            }
            Err(error) => Some(pending(snapshot.revision(), error)),
        }
    }

    /// The project whose plan has just been faded in.
    pub(super) fn installed(&mut self) -> Option<ProjectSnapshot> {
        let Queued {
            snapshot,
            observation,
            ..
        } = self.queued.take()?;
        // New settings keep the plan that the analysis reads, or has yet to read.
        if observation.is_some() {
            self.pending = observation;
        }
        self.running = ordinal(&snapshot);
        if self
            .retry
            .is_some_and(|(refused, _)| refused == ordinal(&snapshot))
        {
            self.retry = None;
        }
        Some(snapshot)
    }

    pub(super) fn observe(&mut self, clock: &AnalysisClock) {
        clock.replacement(&mut self.pending);
    }

    /// Sends a refused project back to the compiler a bounded number of times,
    /// unless a newer one waits there. Returns a warning when it gives up.
    pub(super) fn refused(
        &mut self,
        updates: &ArrangementUpdates,
    ) -> Result<Option<Refusal>, JobError> {
        let Some(Queued {
            snapshot, retries, ..
        }) = self.queued.take()
        else {
            return Ok(None);
        };
        if updates.has_newer(snapshot.revision()) {
            // The newer edit has its own outcome.
            return Ok(None);
        }
        if retries >= MAX_REFUSED_RETRIES {
            return Ok(Some(Refusal {
                revision: snapshot.revision(),
                reason: "Edit could not be applied to running arrangement".into(),
            }));
        }
        let ordinal = ordinal(&snapshot);
        if updates.push_if_latest(snapshot)? {
            self.retry = Some((ordinal, retries.saturating_add(1)));
        }
        Ok(None)
    }
}
