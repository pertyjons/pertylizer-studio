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
        latched: false,
        channel: MidiChannel::new(channel).unwrap(),
        key: MidiNote::C4,
        target: Arc::downgrade(press),
    };
    let mut keys = Held(
        vec![down(&old, 1), down(&current, 1), down(&current, 2)],
        BTreeSet::new(),
    );
    keys.release(0);
    assert!(old.released());
    assert!(!current.released());
    keys.release(0);
    assert!(current.keys.take().unwrap().is_empty());
    assert!(!current.released());
    keys.clear();
    assert!(current.released());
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
    let mut keys = Held(
        vec![down(one, true), down(one, false), down(two, true)],
        BTreeSet::from([one, two]),
    );
    keys.mode(one, Mode::Sustain(false));
    assert_eq!(keys.0.len(), 2);
    assert!(!keys.0[0].latched);
    keys.mode(one, Mode::Sustain(true));
    keys.mode(one, Mode::AllNotesOff);
    assert!(keys.0[0].latched);
    keys.mode(one, Mode::Reset);
    assert_eq!(keys.0.len(), 1);
    assert_eq!(keys.0[0].channel, two);
    keys.mode(two, Mode::AllSoundOff);
    assert!(keys.0.is_empty());
    assert!(keys.1.contains(&two));
    keys.clear();
    assert!(keys.1.is_empty());
}
