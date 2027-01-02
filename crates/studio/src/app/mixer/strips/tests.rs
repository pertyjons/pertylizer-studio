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
    let effects = |at: usize| s.document().data().returns[at].effects.effects.len();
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
    let ops = returns::removal(&song.core.snapshot(), gone).map_err(|told| told.to_string())?;
    assert_eq!(ops.len(), 3, "one track, one return and the return itself");
    song.apply_all(AtomicEdit::new(ops))?;
    let s = song.core.snapshot();
    assert_eq!(all(&s).collect::<Vec<_>>(), [first, second, b]);
    assert_eq!(first.sends(&s)?, [send(kept)]);
    assert!(b.sends(&s)?.is_empty());
    assert!(returns::removal(&s, gone).is_err());
    Ok(())
}

#[test]
fn a_return_in_use_is_kept_and_says_why() -> Result<(), Error> {
    use perty_project::document::{AudioTap, AudioTapOwner, DetectorSource, TapPosition};
    let (mut song, strips) = with_returns(&[None])?;
    let bus = bus_of(strips[2])?;
    let instrument = song.core.snapshot().document().data().instruments[0].id;
    let chain = crate::app::mixer::chain::ChainId::Channel(instrument);
    let ops = chain.read(&song.core.snapshot())?.add("compressor")?;
    song.apply_all(AtomicEdit::new(ops))?;
    let comp = song.core.snapshot().document().data().instruments[0]
        .channel
        .inserts
        .effects
        .last()
        .ok_or("comp")?
        .node
        .id;
    let source = DetectorSource::External(AudioTap {
        owner: AudioTapOwner::Bus(bus),
        position: TapPosition::PreEffects,
    });
    let revision = song.core.snapshot().revision().expected();
    song.write_field_json(
        revision,
        comp,
        "/detector_source",
        &serde_json::to_string(&source)?,
    )?;
    let error = returns::removal(&song.core.snapshot(), bus);
    let message = error.err().ok_or("removed")?;
    assert!(message.contains("This return is used by"), "{message}");
    assert_eq!(all(&song.core.snapshot()).count(), 3);
    Ok(())
}
