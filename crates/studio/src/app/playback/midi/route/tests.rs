use super::*;

fn press(snapshot: &ProjectSnapshot, source: Source) -> Arc<Press> {
    Arc::new(Press {
        missing_at_press: FrameCount::ZERO,
        output: None,
        source,
        keys: Default::default(),
        revision: snapshot.revision(),
        controls: live_edit::Lane::default(),
        latch: false,
        release: AtomicBool::new(false),
        stop: AtomicBool::new(false),
        load: Default::default(),
    })
}

fn preview(snapshot: &ProjectSnapshot) -> Arc<Press> {
    let id = snapshot.document().data().instruments[0].id;
    let onset = (MidiChannel::CH1, MidiVelocityByte::MAX);
    press(snapshot, Source::Key(id, MidiNote::C4, Some(onset)))
}

#[test]
fn releases_belong_to_the_original_preview_and_wait_for_unisons() {
    let snapshot = crate::app::tracker_lab().unwrap().core.snapshot();
    let preview = || preview(&snapshot);
    let release_first = |keys: &mut Held| {
        let held = keys.down.0.remove(0);
        keys.release(&held);
    };
    let old = preview();
    let current = preview();
    let down = |press: &Arc<Press>, channel| Hold {
        latched: false,
        channel: MidiChannel::new(channel).unwrap(),
        key: MidiNote::C4,
        target: Arc::downgrade(press),
    };
    let mut keys = Held {
        preview: Some((Arc::downgrade(&current), MidiChannelSelection::Omni {})),
        down: Holds(vec![down(&old, 1), down(&current, 1), down(&current, 2)]),
    };
    release_first(&mut keys);
    assert!(old.released());
    assert!(!current.released());
    release_first(&mut keys);
    assert_eq!(current.keys.take().unwrap().len(), 1);
    assert!(!current.released());
    keys.clear();
    assert!(current.released());
    assert!(!current.stopped());
    assert!(!current.keys.reusable());
    let tail = preview();
    tail.release.store(true, Ordering::Release);
    keys.preview = Some((Arc::downgrade(&tail), MidiChannelSelection::Omni {}));
    assert!(keys.expression(MidiExpression::reset(MidiChannel::CH1)));
    assert!(!tail.keys.reusable());
}

#[test]
fn sustain_and_channel_mode_messages_only_release_their_own_keys() {
    let one = MidiChannel::new(1).unwrap();
    let two = MidiChannel::new(2).unwrap();
    let down = |channel, latched| Hold {
        key: MidiNote::C4,
        channel,
        latched,
        target: Default::default(),
    };
    let mut keys = Held {
        down: Holds(vec![down(one, true), down(one, false), down(two, true)]),
        ..Default::default()
    };
    keys.mode(one, Mode::Sustain(false), false);
    assert_eq!(keys.down.0.len(), 2);
    assert!(!keys.down.0[0].latched);
    keys.mode(one, Mode::Sustain(true), true);
    keys.mode(one, Mode::AllNotesOff, true);
    assert!(keys.down.0[0].latched);
    keys.mode(one, Mode::Reset, false);
    assert_eq!(keys.down.0.len(), 1);
    assert_eq!(keys.down.0[0].channel, two);
    keys.mode(two, Mode::AllSoundOff, true);
    assert!(keys.down.0.is_empty());
}

#[test]
fn a_preview_follows_a_pedal_that_moved_during_a_loop() -> Result<(), crate::document::Error> {
    let snapshot = crate::app::tracker_lab()?.core.snapshot();
    let data = snapshot.document().data();
    let channel = MidiChannel::CH1;
    let pedal = |pressed| CaptureSourceEvent::SustainPedal { pressed };
    let mode = |data1| CaptureSourceEvent::UnsupportedMidi {
        status: 0xb0,
        data1,
        data2: 0,
    };
    for down in [false, true] {
        let target = Destination::default();
        let mut monitor = monitor::Monitor::default();
        let mut keys = Held::default();
        // As the reader does: what no loop takes goes to the preview.
        let mut send = |keys: &mut Held, event| -> Result<bool, String> {
            let taken = monitor.deliver(&target, Message::Control(channel, event))?;
            if taken.is_none()
                && let Some((mode, pedal)) = target.mode(channel, event)
            {
                keys.mode(channel, mode, pedal);
            }
            Ok(taken.is_some())
        };
        assert!(!send(&mut keys, pedal(!down))?);
        let sequence = sequence::Sequence::new(
            crate::app::phrase::Bar::read(&snapshot, data.patterns[0].id)?,
            snapshot.revision(),
            None,
            Default::default(),
        );
        let source = Source::Pattern(data.instruments[0].id, MidiNote::C4, sequence);
        let playing = press(&snapshot, source);
        target.update(&playing, &snapshot);
        assert!(send(&mut keys, pedal(down))?);
        playing.stop.store(true, Ordering::Release);

        let preview = preview(&snapshot);
        keys.down.0.push(Hold {
            latched: false,
            channel,
            key: MidiNote::C4,
            target: Arc::downgrade(&preview),
        });
        assert!(!send(&mut keys, mode(123))?);
        assert_eq!(preview.released(), !down);
        assert!(!send(&mut keys, mode(120))?);
        assert!(preview.released());
        assert_eq!(target.pedal(channel), down);
        monitor.reset(&target);
        assert!(!target.pedal(channel));
    }
    Ok(())
}
