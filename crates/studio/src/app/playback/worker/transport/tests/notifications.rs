//! The order in which waiting reports take room in the UI mailbox.
use super::*;
use pert_ui::{Capacity, testing::Driver};
use std::{cell::RefCell, rc::Rc};

fn name(event: &Event) -> &'static str {
    match event {
        Event::ArrangementUpdated(..) => "updated",
        Event::ArrangementLiveRejected(_) => "rejected",
        Event::ArrangementWarning(_) => "warning",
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
    let mut waiting = PendingNotifications::default();
    // An installed plan answers the rejection and the warning before it.
    waiting.set_rejected(snapshot.revision());
    waiting.set_warning("old".into());
    waiting.set_updated(Event::ArrangementUpdated(
        snapshot.clone(),
        Default::default(),
        None,
    ));
    assert!(waiting.rejected.is_none() && waiting.warning.is_none());
    waiting.set_underrun(UnderrunReport {
        missing: FrameCount::ZERO,
        active: None,
    });
    waiting.applied = true;
    waiting.set_warning("new".into());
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
    waiting.set_warning("late".into());
    assert!(!waiting.try_flush(&sender, &press));
    Ok(())
}
