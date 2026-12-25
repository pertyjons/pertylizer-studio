use super::{super::returns, *};
use crate::song::Song;
use perty_project::{authoring::operations::AtomicEdit, sampling::UnitValue};

fn send(target: BusId) -> TrackSendBinding {
    TrackSendBinding {
        target,
        level: UnitValue::MAX,
        pre_fader: true,
        enabled: true,
    }
}

fn with_returns(names: &[Option<(&str, &str)>]) -> Result<(Song, Vec<StripId>), Error> {
    let mut song = crate::app::arrangement_lab()?;
    for effect in names {
        let op = returns::draft(&song.core.snapshot(), *effect)?;
        song.apply(op)?;
    }
    let strips = all(&song.core.snapshot()).collect();
    Ok((song, strips))
}

fn bus_of(strip: StripId) -> Result<BusId, Error> {
    match strip {
        StripId::Return(id) => Ok(id),
        StripId::Track(_) => Err("not a return".into()),
    }
}

#[test]
fn returns_follow_the_tracks_and_get_their_own_names() -> Result<(), Error> {
    let reverb = Some(("reverb", "Reverb"));
    let (song, strips) = with_returns(&[reverb, reverb, Some(("delay", "Delay")), None])?;
    let s = song.core.snapshot();
    let names: Vec<_> = (strips.iter())
        .map(|strip| strip.metadata(&s).map(|data| data.name.clone()))
        .collect::<Result<_, _>>()?;
    assert_eq!(
        names,
        ["Saw", "Sine", "Reverb", "Reverb 2", "Delay", "Return"]
    );
    let effects = |at: usize| s.document().data().returns[at].effects.nodes.len();
    assert_eq!([0, 1, 2, 3].map(effects), [1, 1, 1, 0]);
    Ok(())
}

#[test]
fn a_return_is_never_offered_a_send_that_leads_back() -> Result<(), Error> {
    let (mut song, strips) = with_returns(&[None, None, None])?;
    let [track, _, a, b, c] = strips[..] else {
        return Err("strips".into());
    };
    let free = |song: &Song, strip: StripId| -> Result<Vec<_>, Error> {
        let s = song.core.snapshot();
        let free = strip.free_returns(&s)?;
        Ok(free.iter().map(|bus| StripId::Return(bus.id)).collect())
    };
    assert_eq!(free(&song, a)?, [b, c]);
    song.apply(a.set_sends(vec![send(bus_of(b)?)]))?;
    song.apply(b.set_sends(vec![send(bus_of(c)?)]))?;
    assert_eq!(free(&song, a)?, [c]);
    assert_eq!(free(&song, b)?, []);
    assert_eq!(free(&song, c)?, []);
    assert_eq!(free(&song, track)?, [a, b, c]);
    Ok(())
}

#[test]
fn removing_a_return_removes_every_send_to_it_and_nothing_else() -> Result<(), Error> {
    let (mut song, strips) = with_returns(&[None, None])?;
    let [first, second, a, b] = strips[..] else {
        return Err("strips".into());
    };
    let (gone, kept) = (bus_of(a)?, bus_of(b)?);
    song.apply(first.set_sends(vec![send(gone), send(kept)]))?;
    song.apply(b.set_sends(vec![send(gone)]))?;
    let ops = returns::removal(&song.core.snapshot(), gone)?;
    assert_eq!(ops.len(), 3, "one track, one return and the return itself");
    song.apply_all(AtomicEdit::new(ops))?;
    let s = song.core.snapshot();
    assert_eq!(all(&s).collect::<Vec<_>>(), [first, second, b]);
    assert_eq!(first.sends(&s)?, [send(kept)]);
    assert!(b.sends(&s)?.is_empty());
    assert!(returns::removal(&s, gone).is_err());
    Ok(())
}

/// The warning says what the renderer says.
#[test]
fn tracks_with_one_instrument_conflict_when_their_sends_differ() -> Result<(), Error> {
    let (mut song, strips) = with_returns(&[None])?;
    let [first, second, bus] = strips[..] else {
        return Err("strips".into());
    };
    let (StripId::Track(a), StripId::Track(b)) = (first, second) else {
        return Err("tracks".into());
    };
    let s = song.core.snapshot();
    assert!(conflicts(&s, a)?.is_empty(), "different instruments");
    let instrument = track(&s, a)?.instrument;
    song.apply(Op::Track(TrackEdit::BindInstrument {
        track: b,
        instrument,
    }))?;
    assert!(conflicts(&song.core.snapshot(), a)?.is_empty());
    for (strip, expected) in [(first, 1), (second, 0)] {
        song.apply(strip.set_sends(vec![send(bus_of(bus)?)]))?;
        let s = song.core.snapshot();
        assert_eq!(conflicts(&s, a)?.len(), expected);
        assert_eq!(conflicts(&s, b)?.len(), expected);
    }
    Ok(())
}

#[test]
fn a_return_in_use_is_kept_and_says_why() -> Result<(), Error> {
    use perty_project::document::{AudioTap, AudioTapOwner, TapPosition};
    let (mut song, strips) = with_returns(&[None])?;
    let bus = bus_of(strips[2])?;
    let instrument = song.core.snapshot().document().data().instruments[0].id;
    song.apply(Op::Routing(RoutingEdit::SetSidechain {
        instrument,
        tap: Some(AudioTap {
            owner: AudioTapOwner::Bus(bus),
            position: TapPosition::PreEffects,
        }),
    }))?;
    let ops = returns::removal(&song.core.snapshot(), bus)?;
    let error = (song.apply_all(AtomicEdit::new(ops)).err()).ok_or("removed")?;
    assert!(returns::refusal(&error).starts_with("This return is still used by"));
    assert_eq!(all(&song.core.snapshot()).count(), 3);
    Ok(())
}
