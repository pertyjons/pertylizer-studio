use super::*;

fn note(kind: EventType, channel: u8, velocity: u8) -> Event<'static> {
    Event::new(
        kind,
        &EvNote {
            channel,
            note: 60,
            velocity,
            ..EvNote::default()
        },
    )
}

#[test]
fn invalid_notes_and_clock_do_not_create_activity() {
    let mut counts = Counts::default();
    for event in [
        note(EventType::Noteon, 16, 10),
        note(EventType::Noteon, 0, 128),
        Event::new(
            EventType::Clock,
            &alsa::seq::EvQueueControl {
                queue: 0,
                value: (),
            },
        ),
    ] {
        assert!(decode(&event, &mut counts).is_none());
    }
    let released = decode(&note(EventType::Noteon, 15, 0), &mut counts).unwrap();
    assert_eq!(
        released,
        Message::Key(KeyEdge {
            channel: MidiChannel::MAX,
            key: MidiNote::C4,
            velocity: None,
        })
    );
    assert_eq!(counts.invalid, 2);
    assert_eq!(counts.unsupported, 1);
}

#[test]
#[ignore = "requires a running ALSA sequencer"]
fn virtual_sender_disappears_while_a_note_is_down() -> Result<(), Box<dyn std::error::Error>> {
    let sender = Seq::open(None, None, true)?;
    let address = Addr {
        client: sender.client_id()?,
        port: sender.create_simple_port(
            c"Studio test",
            PortCap::READ | PortCap::SUBS_READ,
            PortType::MIDI_GENERIC,
        )?,
    };
    let port = ports()?
        .into_iter()
        .find(|p| p.address == address)
        .ok_or("missing port")?;
    let reader = Reader::open(&port)?;
    let mut message = note(EventType::Noteon, 15, 47);
    message.set_source(address.port);
    message.set_subs();
    message.set_direct();
    sender.event_output_direct(&mut message)?;
    let mut input = reader.seq.input();
    let received = decode(&input.event_input()?, &mut Counts::default()).ok_or("missing key")?;
    assert_eq!(
        received,
        Message::Key(KeyEdge {
            channel: MidiChannel::MAX,
            key: MidiNote::C4,
            velocity: Some(NoteVelocity::new(UnitValue::try_from(47. / 127.)?)),
        })
    );
    drop(sender);
    let loss = input.event_input()?;
    assert_eq!(loss.get_type(), EventType::PortUnsubscribed);
    assert_eq!(loss.get_data::<Connect>(), Some(reader.route));
    Ok(())
}

#[test]
fn controllers_preserve_channel_and_reach_the_recording_guard() {
    let message = |kind, param, value| {
        control(&Event::new(
            kind,
            &EvCtrl {
                channel: 14,
                param,
                value,
            },
        ))
    };
    let channel = MidiChannel::new(15).unwrap();
    assert_eq!(
        message(EventType::Controller, 64, 64),
        Some(Message::Control(
            channel,
            CaptureSourceEvent::SustainPedal { pressed: true }
        ))
    );
    for (kind, param, value, status, data1, data2) in [
        (EventType::Pitchbend, 0, 0, 0xee, 0, 64),
        (EventType::Controller, 1, 55, 0xbe, 1, 55),
        (EventType::Chanpress, 0, 19, 0xde, 19, 0),
    ] {
        assert_eq!(
            message(kind, param, value),
            Some(Message::Control(
                channel,
                CaptureSourceEvent::UnsupportedMidi {
                    status,
                    data1,
                    data2
                }
            ))
        );
    }
    assert!(message(EventType::Pitchbend, 0, 8192).is_none());
    assert!(message(EventType::Controller, 128, 1).is_none());
}
