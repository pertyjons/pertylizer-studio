use super::*;
use perty_engine::midi_input::Midi1Event;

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
    assert_eq!(released.input.channel().as_u8(), 16);
    assert!(matches!(
        released.input.event(),
        Midi1Event::KeyRelease { .. }
    ));
    assert_eq!(released.counts.invalid, 2);
    assert_eq!(released.counts.unsupported, 1);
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
    assert_eq!(received.input, Midi1Input::from_bytes([0x9f, 60, 47])?);
    drop(sender);
    let loss = input.event_input()?;
    assert_eq!(loss.get_type(), EventType::PortUnsubscribed);
    assert_eq!(loss.get_data::<Connect>(), Some(reader.route));
    Ok(())
}
