use super::*;
use perty_project::document::TrackSendBinding;

#[test]
fn replacing_a_route_rejects_the_edit_and_sharing_its_channel_does_not() -> Result<(), Error> {
    let owner = Rc::new(RefCell::new(crate::app::arrangement_lab()?));
    let before = owner.borrow().core.snapshot();
    let mut ids = tracks(&before);
    let first = ids.next().ok_or("track")?;
    let second = ids.next().ok_or("other")?;
    owner.borrow_mut().apply(returns::draft(&before, None)?)?;
    let bus = owner.borrow().core.snapshot().document().data().returns[0].id;
    let route = Route(StripId::Track(first.id), bus);
    let rows = vec![TrackSendBinding {
        target: bus,
        level: UnitValue::MAX,
        enabled: true,
        pre_fader: false,
    }];
    owner.borrow_mut().apply(route.0.set_sends(rows.clone()))?;
    let revision = owner.borrow().core.snapshot().revision();
    owner.borrow_mut().apply(route.0.set_sends(Vec::new()))?;
    owner.borrow_mut().apply(route.0.set_sends(rows.clone()))?;
    assert!(route.save(&owner, revision, 0.25).is_err());
    let other = Route(StripId::Track(second.id), bus);
    owner.borrow_mut().apply(other.0.set_sends(rows))?;
    owner
        .borrow_mut()
        .apply(Op::Track(TrackEdit::BindInstrument {
            track: second.id,
            instrument: first.instrument,
        }))?;
    let revision = owner.borrow().core.snapshot().revision();
    route.save(&owner, revision, 0.25)?;
    let s = owner.borrow().core.snapshot();
    assert_eq!(route.0.sends(&s)?[0].level, UnitValue::try_from(0.25)?);
    assert_eq!(other.0.sends(&s)?[0].level, UnitValue::MAX);
    Ok(())
}
