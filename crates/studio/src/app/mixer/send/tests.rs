use super::*;
use perty_project::document::TrackSendBinding;

#[test]
fn replacing_a_route_or_sharing_its_channel_rejects_the_edit() -> Result<(), Error> {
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
    let s = owner.borrow().core.snapshot();
    for send in [route, other] {
        assert!(send.save(&owner, s.revision(), 0.25).is_err());
        assert_eq!(owner.borrow().core.snapshot().revision(), s.revision());
    }
    Ok(())
}
