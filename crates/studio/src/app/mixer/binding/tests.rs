use super::*;

#[test]
fn mixer_batch_keeps_latest_commit_across_unrelated_publication() -> Result<(), Error> {
    use pert_ui::testing::Driver;
    let mut ui = crate::test_runtime();
    ui.set_viewport(pert_ui::Viewport::new(200., 200., 1.)?)?;
    let owner = Rc::new(RefCell::new(crate::app::arrangement_lab()?));
    let s = owner.borrow().core.snapshot();
    let t = tracks(&s).next().ok_or("track")?;
    let strip = StripId::Track(t.id);
    let field = Field::Volume(strip, t.mix.volume);
    let status = ui.signal(String::new());
    let binding = Binding::new(&mut ui, &owner, field, &status)?;
    let control = ui.mount_tree(volume(&binding))?;
    Driver::new(&mut ui).settle().map_err(|e| e.to_string())?;
    for value in [0.25, 0.75] {
        let revision = binding.parameter.snapshot().get()?.revision;
        let edit = ui.try_event(&control, |cx| binding.parameter.begin_edit(cx, revision))??;
        assert!(matches!(edit.commit(value)?, EditOutcome::Committed { .. }));
    }
    mute(&owner, strip)?;
    binding.follow(field)?;
    Driver::new(&mut ui).settle().map_err(|e| e.to_string())?;
    let after = owner.borrow().core.snapshot();
    let updated = track(&after, t.id)?;
    assert_eq!(updated.mix.volume, UnitValue::try_from(0.75)?);
    assert_ne!(updated.mix.mute, t.mix.mute);
    assert_eq!(binding.parameter.snapshot().get()?.base, 0.75);
    assert!(status.get()?.is_empty());
    Ok(())
}
