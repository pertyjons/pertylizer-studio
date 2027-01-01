use super::*;

#[test]
fn releases_belong_to_the_original_preview_and_wait_for_unisons() {
    let snapshot = crate::app::tracker_lab().unwrap().core.snapshot();
    let preview = || {
        Arc::new(Press {
            missing_at_press: FrameCount::ZERO,
            output: None,
            source: Source::Key(
                snapshot.document().data().instruments[0].id,
                MidiNote::C4,
                Some(MidiVelocityByte::MAX),
            ),
            keys: Default::default(),
            revision: snapshot.revision(),
            controls: live_edit::Lane::default(),
            latch: false,
            release: AtomicBool::new(false),
            stop: AtomicBool::new(false),
            load: Default::default(),
        })
    };
    let old = preview();
    let current = preview();
    let down = |press: &Arc<Press>, channel| Down {
        channel: MidiChannel::new(channel).unwrap(),
        key: MidiNote::C4,
        target: Arc::downgrade(press),
    };
    let mut keys = Held(vec![down(&old, 1), down(&current, 1), down(&current, 2)]);
    keys.release(0);
    assert!(old.released());
    assert!(!current.released());
    keys.release(0);
    assert!(current.keys.take().unwrap().is_empty());
    assert!(!current.released());
    keys.clear();
    assert!(current.released());
}
