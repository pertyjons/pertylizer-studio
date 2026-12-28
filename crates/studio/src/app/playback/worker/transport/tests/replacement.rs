//! A compiled project's way to the renderer, without a renderer.
use super::super::replacement::Refusal;
use super::{play::arranged, play::waveform, *};
use crate::document::Error;

type TestResult = Result<(), Error>;

struct Edit {
    before: ProjectSnapshot,
    first: ProjectSnapshot,
    second: ProjectSnapshot,
    updates: ArrangementUpdates,
}

fn edited() -> Result<Edit, Error> {
    let mut song = arranged()?;
    let before = song.core.snapshot();
    Ok(Edit {
        updates: ArrangementUpdates::new(before.revision()),
        first: waveform(&mut song, "Square")?,
        second: waveform(&mut song, "Triangle")?,
        before,
    })
}

fn compiled(snapshot: &ProjectSnapshot) -> CompiledCandidate {
    CompiledCandidate {
        observation: None,
        snapshot: snapshot.clone(),
        outcome: PreparedArrangementProgram::compile(snapshot, DeviceSampleRate::DVD_QUALITY)
            .map_err(|error| error.to_string()),
    }
}

fn queue(_: Box<PreparedArrangementProgram>) -> Result<ReplaceCompiledAttempt, JobError> {
    Ok(ReplaceCompiledAttempt::Queued)
}

fn unexpected(_: Box<PreparedArrangementProgram>) -> Result<ReplaceCompiledAttempt, JobError> {
    unreachable!("nothing may be offered to the renderer")
}

#[test]
fn a_busy_renderer_gets_the_same_plan_again() -> TestResult {
    let edit = edited()?;
    let mut replacement = Replacement::new(&edit.before);
    assert_eq!(
        replacement.arrive(compiled(&edit.first), &edit.updates),
        None
    );
    for _ in 0..3 {
        let warning = replacement.submit(&edit.updates, |program| {
            Ok(ReplaceCompiledAttempt::Busy(program))
        });
        assert_eq!(warning, None);
        assert!(replacement.installed().is_none());
    }
    assert_eq!(replacement.submit(&edit.updates, queue), None);
    // Nothing more is offered while the plan is queued, even a newer one.
    assert_eq!(
        replacement.arrive(compiled(&edit.second), &edit.updates),
        None
    );
    assert_eq!(replacement.submit(&edit.updates, unexpected), None);
    let installed = replacement.installed().ok_or("installed")?;
    assert_eq!(installed.revision(), edit.first.revision());
    // The newer plan has waited and is offered next.
    assert_eq!(replacement.submit(&edit.updates, queue), None);
    let installed = replacement.installed().ok_or("installed")?;
    assert_eq!(installed.revision(), edit.second.revision());
    Ok(())
}

#[test]
fn a_project_that_plays_is_not_installed_again() -> TestResult {
    let edit = edited()?;
    let mut replacement = Replacement::new(&edit.before);
    replacement.arrive(compiled(&edit.before), &edit.updates);
    assert_eq!(replacement.submit(&edit.updates, unexpected), None);
    replacement.arrive(compiled(&edit.first), &edit.updates);
    assert_eq!(replacement.submit(&edit.updates, queue), None);
    // The second copy arrives while the first is fading in, or after it.
    replacement.arrive(compiled(&edit.first), &edit.updates);
    assert!(replacement.installed().is_some());
    assert_eq!(replacement.submit(&edit.updates, unexpected), None);
    replacement.arrive(compiled(&edit.first), &edit.updates);
    assert_eq!(replacement.submit(&edit.updates, unexpected), None);
    // A newer project is.
    replacement.arrive(compiled(&edit.second), &edit.updates);
    assert_eq!(replacement.submit(&edit.updates, queue), None);
    let installed = replacement.installed().ok_or("installed")?;
    assert_eq!(installed.revision(), edit.second.revision());
    Ok(())
}

#[test]
fn superseded_plans_are_dropped_on_arrival_and_while_waiting() -> TestResult {
    let edit = edited()?;
    let mut replacement = Replacement::new(&edit.before);
    // A newer edit arrives while the plan waits.
    replacement.arrive(compiled(&edit.first), &edit.updates);
    edit.updates.advance_synced_ordinal(edit.second.revision());
    assert_eq!(replacement.submit(&edit.updates, unexpected), None);
    // It arrives before the plan, and so does an older plan after a newer one.
    replacement.arrive(compiled(&edit.first), &edit.updates);
    assert_eq!(replacement.submit(&edit.updates, unexpected), None);
    let updates = ArrangementUpdates::new(edit.before.revision());
    replacement.arrive(compiled(&edit.second), &updates);
    replacement.arrive(compiled(&edit.first), &updates);
    assert_eq!(replacement.submit(&updates, queue), None);
    let installed = replacement.installed().ok_or("installed")?;
    assert_eq!(installed.revision(), edit.second.revision());
    Ok(())
}

#[test]
fn a_failed_plan_warns_and_replaces_the_one_that_waited() -> TestResult {
    let edit = edited()?;
    let mut replacement = Replacement::new(&edit.before);
    replacement.arrive(compiled(&edit.first), &edit.updates);
    let failed = CompiledCandidate {
        observation: None,
        snapshot: edit.second.clone(),
        outcome: Err("no route".into()),
    };
    assert_eq!(
        replacement.arrive(failed, &edit.updates),
        Some(Refusal {
            revision: edit.second.revision(),
            reason: "Edit pending · no route".into(),
        })
    );
    assert_eq!(replacement.submit(&edit.updates, unexpected), None);
    // An error from the renderer drops the plan and warns as well.
    replacement.arrive(compiled(&edit.second), &edit.updates);
    let warning = replacement.submit(&edit.updates, |_| Err(JobError::State));
    let reason = format!("Edit pending · {}", JobError::State);
    let revision = edit.second.revision();
    assert_eq!(warning, Some(Refusal { revision, reason }));
    assert_eq!(replacement.submit(&edit.updates, unexpected), None);
    assert!(replacement.installed().is_none());
    Ok(())
}

#[test]
fn a_refused_plan_is_compiled_again_a_bounded_number_of_times() -> TestResult {
    let edit = edited()?;
    let sent_back = || -> Result<Option<_>, Error> {
        let mut slot = edit.updates.pending.lock().map_err(|_| "updates")?;
        Ok(slot.take().map(|snapshot| snapshot.revision()))
    };
    let mut replacement = Replacement::new(&edit.before);
    assert_eq!(replacement.refused(&edit.updates)?, None);
    for _ in 0..MAX_REFUSED_RETRIES {
        replacement.arrive(compiled(&edit.first), &edit.updates);
        assert_eq!(replacement.submit(&edit.updates, queue), None);
        assert_eq!(replacement.refused(&edit.updates)?, None);
        assert_eq!(sent_back()?, Some(edit.first.revision()));
    }
    replacement.arrive(compiled(&edit.first), &edit.updates);
    assert_eq!(replacement.submit(&edit.updates, queue), None);
    assert_eq!(
        replacement.refused(&edit.updates)?,
        Some(Refusal {
            revision: edit.first.revision(),
            reason: "Edit could not be applied to running arrangement".into(),
        })
    );
    assert_eq!(sent_back()?, None);

    // Another revision starts its own count.
    for _ in 0..MAX_REFUSED_RETRIES {
        replacement.arrive(compiled(&edit.second), &edit.updates);
        assert_eq!(replacement.submit(&edit.updates, queue), None);
        assert_eq!(replacement.refused(&edit.updates)?, None);
        assert_eq!(sent_back()?, Some(edit.second.revision()));
    }
    Ok(())
}

#[test]
fn giving_up_on_a_plan_says_nothing_once_a_newer_edit_is_known() -> TestResult {
    let edit = edited()?;
    let mut replacement = Replacement::new(&edit.before);
    for _ in 0..MAX_REFUSED_RETRIES {
        replacement.arrive(compiled(&edit.first), &edit.updates);
        assert_eq!(replacement.submit(&edit.updates, queue), None);
        assert_eq!(replacement.refused(&edit.updates)?, None);
        // The compiler takes it back.
        let sent_back = edit.updates.pending.lock().map_err(|_| "updates")?.take();
        assert!(sent_back.is_some());
    }
    replacement.arrive(compiled(&edit.first), &edit.updates);
    assert_eq!(replacement.submit(&edit.updates, queue), None);
    edit.updates.push(edit.second.clone())?;
    assert_eq!(replacement.refused(&edit.updates)?, None);
    Ok(())
}

#[test]
fn a_refused_plan_gives_way_to_a_newer_edit() -> TestResult {
    let edit = edited()?;
    let mut replacement = Replacement::new(&edit.before);
    replacement.arrive(compiled(&edit.first), &edit.updates);
    assert_eq!(replacement.submit(&edit.updates, queue), None);
    edit.updates.push(edit.second.clone())?;
    assert_eq!(replacement.refused(&edit.updates)?, None);
    let waiting = edit.updates.pending.lock().map_err(|_| "updates")?.take();
    assert_eq!(
        waiting.map(|snapshot| snapshot.revision()),
        Some(edit.second.revision())
    );
    Ok(())
}
