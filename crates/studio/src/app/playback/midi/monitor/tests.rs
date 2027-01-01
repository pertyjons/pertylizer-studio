use super::*;
use perty_project::sampling::UnitValue;

#[test]
fn old_releases_and_events_after_failure_go_back_to_audition() -> Result<(), crate::document::Error>
{
    let snapshot = crate::app::tracker_lab()?.core.snapshot();
    let data = snapshot.document().data();
    let id = data.patterns[0].id;
    let sequence = sequence::Sequence::new(
        crate::app::phrase::Bar::read(&snapshot, id)?,
        snapshot.revision(),
        None,
        Default::default(),
    );
    let p = Arc::new(Press {
        missing_at_press: FrameCount::ZERO,
        output: None,
        source: Source::Pattern(data.instruments[0].id, MidiNote::C4, sequence),
        keys: Default::default(),
        revision: snapshot.revision(),
        controls: live_edit::Lane::default(),
        latch: false,
        release: AtomicBool::new(false),
        stop: AtomicBool::new(false),
        load: Default::default(),
    });
    let target = Destination::default();
    let mut monitor = Monitor::default();
    let pedal = Message::Control(
        MidiChannel::new(1)?,
        CaptureSourceEvent::SustainPedal { pressed: true },
    );
    assert_eq!(monitor.deliver(&target, pedal)?, None);
    let channel = MidiChannel::CH1;
    let bend = |data2| {
        Message::Control(
            channel,
            CaptureSourceEvent::UnsupportedMidi {
                status: 0xe0,
                data1: 0,
                data2,
            },
        )
    };
    assert_eq!(monitor.deliver(&target, bend(127))?, None);
    let edge = |velocity| {
        Message::Key(KeyEdge {
            channel,
            key: MidiNote::C4,
            velocity,
        })
    };
    target.update(&p, &snapshot);
    let Source::Pattern(_, _, sequence) = &p.source else {
        panic!("pattern")
    };
    assert_eq!(sequence.drain()?, 1);
    assert_eq!(monitor.deliver(&target, bend(64))?, Some("MIDI controller"));
    assert_eq!(
        target.controls(),
        [MidiExpression::from_bytes([0xe0, 0, 64]).unwrap()]
    );
    sequence.monitor.reset_expression();
    sequence.drain()?;
    target.resume();
    assert_eq!(sequence.drain()?, 1);
    let release = edge(None);
    assert_eq!(monitor.deliver(&target, release)?, None);
    let key = edge(Some(NoteVelocity::new(UnitValue::MAX)));
    assert!(monitor.deliver(&target, key)?.is_some());

    assert!(target.pedal(channel));
    let reset = Message::Control(
        channel,
        CaptureSourceEvent::UnsupportedMidi {
            status: 0xb0,
            data1: 121,
            data2: 0,
        },
    );
    assert_eq!(monitor.deliver(&target, reset)?, Some("MIDI controller"));
    assert!(!target.pedal(channel));
    assert!(target.controls().is_empty());
    p.stop.store(true, Ordering::Release);
    assert_eq!(monitor.deliver(&target, key)?, None);
    Ok(())
}
