//! The order in which waiting reports take room in the UI mailbox.
use super::{super::replacement::Refusal, *};
use pert_ui::{Capacity, testing::Driver};
use std::{cell::RefCell, rc::Rc};

fn name(event: &Event) -> &'static str {
    match event {
        Event::ArrangementUpdated(..) => "updated",
        Event::ArrangementLiveRejected(_) => "rejected",
        Event::ArrangementWarning(..) => "warning",
        Event::Applied => "applied",
        Event::Underrun(_) => "underrun",
        _ => "other",
    }
}

#[test]
fn waiting_reports_keep_their_priority_and_survive_a_full_mailbox()
-> Result<(), Box<dyn std::error::Error>> {
    let song = crate::song::Song::connection_lab().map_err(crate::document::app_error)?;
    let snapshot = song.core.snapshot();
    let press = Arc::new(Press {
        missing_at_press: FrameCount::ZERO,
        keys: Default::default(),
        output: None,
        source: Source::Arrangement {
            repeat: AtomicBool::new(false),
            seek: Mutex::new(None),
            region: Default::default(),
            updates: Arc::new(ArrangementUpdates::new(snapshot.revision())),
        },
        revision: snapshot.revision(),
        controls: live_edit::Lane::default(),
        latch: false,
        release: AtomicBool::new(false),
        stop: AtomicBool::new(false),
        load: Default::default(),
    });
    let mut ui = crate::test_runtime();
    let seen = Rc::new(RefCell::new(Vec::new()));
    let received = seen.clone();
    let reports = ui.mailbox(Capacity::new(1)?, move |_, report: Report| {
        received.borrow_mut().push(name(&report.event));
        Ok(())
    })?;
    let sender = reports.sender();
    let refusal = |reason: &str| Refusal {
        revision: snapshot.revision(),
        reason: reason.into(),
    };
    let mut waiting = PendingNotifications::default();
    // An installed plan answers the rejection and the warning before it.
    waiting.set_rejected(snapshot.revision());
    waiting.set_warning(refusal("old"));
    waiting.set_updated(Event::ArrangementUpdated(
        snapshot.clone(),
        Default::default(),
        vec![],
    ));
    assert!(waiting.rejected.is_none() && waiting.warning.is_none());
    waiting.set_underrun(UnderrunReport {
        missing: FrameCount::ZERO,
        active: None,
    });
    waiting.applied = true;
    waiting.set_warning(refusal("new"));
    waiting.set_rejected(snapshot.revision());
    for delivered in 1..=5 {
        // One report fits. The rest wait for the next flush.
        assert!(waiting.try_flush(&sender, &press));
        Driver::new(&mut ui).settle()?;
        assert_eq!(seen.borrow().len(), delivered);
    }
    assert!(waiting.try_flush(&sender, &press));
    Driver::new(&mut ui).settle()?;
    assert_eq!(
        *seen.borrow(),
        ["updated", "rejected", "warning", "applied", "underrun"]
    );
    drop(reports);
    waiting.set_warning(refusal("late"));
    assert!(!waiting.try_flush(&sender, &press));
    Ok(())
}

#[test]
fn an_installed_plan_keeps_the_warning_about_a_later_edit() -> Result<(), Box<dyn std::error::Error>>
{
    let mut song = crate::song::Song::connection_lab().map_err(crate::document::app_error)?;
    let installed = song.core.snapshot();
    let draft = crate::app::mixer::returns::draft(&installed, Some(("reverb", "Room")));
    song.apply(draft.map_err(crate::document::app_error)?)
        .map_err(crate::document::app_error)?;
    let later = song.core.snapshot().revision();
    assert!(later.ordinal() > installed.revision().ordinal());
    // An older failure does not replace a newer one, in either order.
    for order in [[installed.revision(), later], [later, installed.revision()]] {
        let mut waiting = PendingNotifications::default();
        for revision in order {
            waiting.set_warning(Refusal {
                revision,
                reason: "no route".into(),
            });
        }
        assert_eq!(waiting.warning.map(|warning| warning.revision), Some(later));
    }
    for (revision, kept) in [(installed.revision(), false), (later, true)] {
        let mut waiting = PendingNotifications::default();
        waiting.set_warning(Refusal {
            revision,
            reason: "no route".into(),
        });
        waiting.set_updated(Event::ArrangementUpdated(
            installed.clone(),
            Default::default(),
            vec![],
        ));
        assert_eq!(waiting.warning.is_some(), kept);
        assert!(waiting.has_outcome());
    }
    Ok(())
}

#[test]
fn every_outcome_of_an_edit_is_waited_for() -> Result<(), Box<dyn std::error::Error>> {
    let song = crate::song::Song::connection_lab().map_err(crate::document::app_error)?;
    let revision = song.core.snapshot().revision();
    let applied = PendingNotifications {
        applied: true,
        ..Default::default()
    };
    assert!(applied.has_outcome());
    let mut waiting = PendingNotifications::default();
    assert!(!waiting.has_outcome());
    waiting.set_rejected(revision);
    assert!(waiting.has_outcome());
    Ok(())
}
