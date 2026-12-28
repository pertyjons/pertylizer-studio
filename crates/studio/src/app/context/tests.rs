use super::*;
#[test]
fn pin_uses_ids_and_unpin_resumes_the_last_eligible_choice()
-> Result<(), Box<dyn std::error::Error>> {
    let ui = crate::test_runtime();
    let a = InstrumentId::try_from(23)?;
    let b = InstrumentId::try_from(25)?;
    let context = Instruments::new(
        &ui,
        [(a, "Bass".into()), (b, "Bass".into())].into(),
        Some(a),
    );
    let target = context.target();
    context.set_pinned(true)?;
    context.choose(Some(&Instruments::key(b)))?;
    assert_eq!(target.get()?, Some(a));
    for key in [
        None,
        Some("category-1"),
        Some("instrument-99"),
        Some("instrument-023"),
    ] {
        context.choose(key)?;
        assert_eq!(context.resolve(key), None);
    }
    context.set_pinned(false)?;
    assert_eq!(target.get()?, Some(b));
    let empty = Instruments::new(&ui, BTreeMap::new(), Some(a));
    empty.set_pinned(true)?;
    assert_eq!(
        (empty.target().get()?, empty.pinned().get()?),
        (None, false)
    );
    Ok(())
}
