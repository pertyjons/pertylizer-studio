//! Every fate of an unconfirmed edit when a new plan is installed.
use super::{play::arranged, play::node, play::waveform, play::write, *};
use crate::{app::playback::worker::transport::edits::LiveParameters, document::Error};
use live_edit::{Edit, Lane, Phase, PublicationId};
use perty_project::graph::NodeDefinition;

type TestResult = Result<(), Error>;

#[derive(Clone, Copy, PartialEq)]
enum Refusal {
    /// The value or target does not fit the plan.
    Value,
    /// The renderer cannot go on.
    Fatal,
}

/// A plan whose answers a test decides.
#[derive(Default)]
struct Plan {
    missing: bool,
    applied: Option<UpdateVersion>,
    refusal: Option<Refusal>,
    set: Vec<f32>,
}

impl LiveParameters for Plan {
    fn has_target(&self, _: &LiveParameterTarget) -> bool {
        !self.missing
    }

    fn applied(&self, _: &LiveParameterTarget) -> Option<UpdateVersion> {
        self.applied
    }

    fn set(
        &mut self,
        _: &LiveParameterTarget,
        value: ParameterValue,
    ) -> Result<UpdateVersion, JobError> {
        match self.refusal {
            None => {
                self.set.push(value.as_f32());
                UpdateVersion::new(9).map_err(|_| JobError::State)
            }
            Some(Refusal::Value) => Err(JobError::Execution {
                stage: perty_render::owned_patch::jobs::JobStage::Rendering,
                message: "refused".into(),
            }),
            Some(Refusal::Fatal) => Err(JobError::Limit("versions")),
        }
    }
}

struct Swap {
    before: ProjectSnapshot,
    next: ProjectSnapshot,
    later: ProjectSnapshot,
    target: LiveParameterTarget,
    lane: Lane,
}

/// A project whose cutoff becomes 1000 Hz in the plan being installed.
fn swap() -> Result<Swap, Error> {
    let mut song = arranged()?;
    let before = song.core.snapshot();
    let filter = node(&song, |d| matches!(d, NodeDefinition::Filter(_)))?;
    Ok(Swap {
        before,
        next: write(&mut song, filter, "/cutoff", "1000")?,
        later: waveform(&mut song, "Square")?,
        target: LiveParameterTarget::filter_cutoff(filter),
        lane: Lane::default(),
    })
}

struct Outcome {
    id: PublicationId,
    dismissed: bool,
    edits: Edits,
}

impl Swap {
    /// Installs `next` while one edit at 700 Hz waits at version 3.
    fn install(
        &self,
        phase: Phase,
        revision: &ProjectSnapshot,
        plan: &mut Plan,
    ) -> Result<Outcome, JobError> {
        let value = ParameterValue::new(700.0).map_err(|_| JobError::State)?;
        let publication = self.lane.publish(Edit {
            phase,
            revision: revision.revision(),
            target: self.target.clone(),
            value,
        })?;
        let id = publication.id;
        let mut edits = Edits::new(&self.before);
        edits.previews.insert(self.target.clone(), value);
        let version = UpdateVersion::new(3).map_err(|_| JobError::State)?;
        edits.in_flight.push((publication, version));
        let dismissed = edits.install(&self.next, &self.lane, plan)?;
        assert_eq!(edits.installed.revision(), self.next.revision());
        // A dismissal always reaches the UI's marker, and nothing else does.
        assert_eq!(self.lane.last_dismissed() == id, dismissed);
        Ok(Outcome {
            id,
            dismissed,
            edits,
        })
    }
}

impl Outcome {
    /// The version and value the edit now waits at.
    fn waiting(&self) -> Option<(u64, f32)> {
        assert!(self.edits.in_flight.len() <= 1);
        self.edits.in_flight.first().map(|(publication, version)| {
            assert_eq!(publication.id, self.id);
            (version.as_u64(), publication.edit.value.as_f32())
        })
    }
}

#[test]
fn an_edit_whose_target_is_gone_is_dismissed_or_settled() -> TestResult {
    for (phase, dismissed) in [
        (Phase::Preview, true),
        (Phase::Restored, true),
        (Phase::Committed, false),
    ] {
        let swap = swap()?;
        let mut plan = Plan {
            missing: true,
            ..Plan::default()
        };
        let outcome = swap.install(phase, &swap.before, &mut plan)?;
        assert_eq!(outcome.dismissed, dismissed, "{phase:?}");
        assert_eq!(outcome.waiting(), None);
        assert!(outcome.edits.previews.is_empty() && plan.set.is_empty());
    }
    Ok(())
}

#[test]
fn an_older_restore_takes_the_value_of_the_new_plan() -> TestResult {
    let swap = swap()?;
    // Even when the renderer has already applied the older value.
    let mut plan = Plan {
        applied: UpdateVersion::new(3).ok(),
        ..Plan::default()
    };
    let outcome = swap.install(Phase::Restored, &swap.before, &mut plan)?;
    assert!(!outcome.dismissed);
    assert_eq!(outcome.waiting(), Some((9, 1000.0)));
    assert_eq!(
        outcome.edits.in_flight[0].0.edit.revision,
        swap.next.revision()
    );
    assert_eq!(plan.set, [1000.0]);
    // A restore from the installed revision keeps its own value.
    let mut plan = Plan::default();
    let outcome = swap.install(Phase::Restored, &swap.next, &mut plan)?;
    assert_eq!(outcome.waiting(), Some((9, 700.0)));
    Ok(())
}

#[test]
fn a_restore_without_a_value_in_the_new_project_is_dismissed() -> TestResult {
    let mut swap = swap()?;
    let LiveParameterTarget::FilterCutoff(node) = swap.target else {
        return Err("target".into());
    };
    swap.target = LiveParameterTarget::NodeField {
        node,
        path: "/no-such-field".into(),
    };
    let mut plan = Plan::default();
    let outcome = swap.install(Phase::Restored, &swap.before, &mut plan)?;
    assert!(outcome.dismissed && outcome.edits.previews.is_empty());
    assert_eq!(outcome.waiting(), None);
    assert!(plan.set.is_empty());
    Ok(())
}

#[test]
fn an_applied_edit_keeps_its_version_until_it_is_confirmed() -> TestResult {
    for phase in [Phase::Preview, Phase::Committed] {
        let swap = swap()?;
        let mut plan = Plan {
            applied: UpdateVersion::new(3).ok(),
            ..Plan::default()
        };
        let outcome = swap.install(phase, &swap.before, &mut plan)?;
        assert!(!outcome.dismissed);
        assert_eq!(outcome.waiting(), Some((3, 700.0)));
        assert!(plan.set.is_empty());
    }
    Ok(())
}

#[test]
fn a_commit_the_new_plan_contains_is_settled_and_a_later_one_is_sent() -> TestResult {
    let swap = swap()?;
    for revision in [&swap.before, &swap.next] {
        let mut plan = Plan::default();
        let outcome = swap.install(Phase::Committed, revision, &mut plan)?;
        assert!(!outcome.dismissed && plan.set.is_empty());
        assert_eq!(outcome.waiting(), None);
    }
    let mut plan = Plan::default();
    let outcome = swap.install(Phase::Committed, &swap.later, &mut plan)?;
    assert!(!outcome.dismissed);
    assert_eq!(outcome.waiting(), Some((9, 700.0)));
    Ok(())
}

#[test]
fn an_unconfirmed_preview_is_sent_to_the_new_plan() -> TestResult {
    let swap = swap()?;
    let mut plan = Plan {
        // An older edit of the same parameter.
        applied: UpdateVersion::new(2).ok(),
        ..Plan::default()
    };
    let outcome = swap.install(Phase::Preview, &swap.before, &mut plan)?;
    assert!(!outcome.dismissed);
    assert_eq!(outcome.waiting(), Some((9, 700.0)));
    assert_eq!(outcome.edits.previews.len(), 1);
    Ok(())
}

#[test]
fn a_refused_value_ends_its_gesture_and_playback_goes_on() -> TestResult {
    for (phase, older, dismissed) in [
        (Phase::Preview, true, true),
        (Phase::Restored, true, true),
        (Phase::Restored, false, true),
        (Phase::Committed, false, false),
    ] {
        let swap = swap()?;
        let revision = if older { &swap.before } else { &swap.later };
        let mut plan = Plan {
            refusal: Some(Refusal::Value),
            ..Plan::default()
        };
        let outcome = swap.install(phase, revision, &mut plan)?;
        assert_eq!(outcome.dismissed, dismissed, "{phase:?}");
        assert_eq!(outcome.waiting(), None);
        assert!(outcome.edits.previews.is_empty());
    }
    Ok(())
}

#[test]
fn a_renderer_that_cannot_go_on_ends_playback() -> TestResult {
    for phase in [Phase::Preview, Phase::Restored] {
        let swap = swap()?;
        let mut plan = Plan {
            refusal: Some(Refusal::Fatal),
            ..Plan::default()
        };
        let refused = swap.install(phase, &swap.before, &mut plan);
        assert!(matches!(refused, Err(JobError::Limit("versions"))));
    }
    Ok(())
}
