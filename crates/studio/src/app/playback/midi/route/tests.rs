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
                Some((MidiChannel::CH1, MidiVelocityByte::MAX)),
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
        latched: false,
        channel: MidiChannel::new(channel).unwrap(),
        key: MidiNote::C4,
        target: Arc::downgrade(press),
    };
    let mut keys = Held {
        preview: Arc::downgrade(&current),
        down: vec![down(&old, 1), down(&current, 1), down(&current, 2)],
        ..Default::default()
    };
    keys.release(0);
    assert!(old.released());
    assert!(!current.released());
    keys.release(0);
    assert_eq!(current.keys.take().unwrap().len(), 1);
    assert!(!current.released());
    keys.clear();
    assert!(current.released());
    assert!(!current.stopped());
    assert!(!current.keys.reusable());
    let tail = preview();
    tail.release.store(true, Ordering::Release);
    keys.preview = Arc::downgrade(&tail);
    assert!(keys.expression(MidiExpression::reset(MidiChannel::CH1)));
    assert!(!tail.keys.reusable());
}

#[test]
fn sustain_and_channel_mode_messages_only_release_their_own_keys() {
    let one = MidiChannel::new(1).unwrap();
    let two = MidiChannel::new(2).unwrap();
    let down = |channel, latched| Down {
        key: MidiNote::C4,
        channel,
        latched,
        target: Default::default(),
    };
    let mut keys = Held {
        down: vec![down(one, true), down(one, false), down(two, true)],
        pedals: BTreeSet::from([one, two]),
        ..Default::default()
    };
    keys.mode(one, Mode::Sustain(false));
    assert_eq!(keys.down.len(), 2);
    assert!(!keys.down[0].latched);
    keys.mode(one, Mode::Sustain(true));
    keys.mode(one, Mode::AllNotesOff);
    assert!(keys.down[0].latched);
    keys.mode(one, Mode::Reset);
    assert_eq!(keys.down.len(), 1);
    assert_eq!(keys.down[0].channel, two);
    keys.mode(two, Mode::AllSoundOff);
    assert!(keys.down.is_empty());
    assert!(keys.pedals.contains(&two));
    keys.clear();
    assert!(keys.pedals.is_empty());
}
