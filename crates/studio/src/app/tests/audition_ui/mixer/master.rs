//! The master as a strip that can be selected.
use super::effects::{add, drawn_in, said};
use super::returns::{inspector, page, press, within_mix};
use super::*;
use crate::app::objects::Object;
use perty_project::authoring::operations::ProjectOperation as Op;

type Checked<T> = Result<T, Box<dyn std::error::Error>>;

fn opened() -> Checked<(Lab, Object)> {
    let mut lab = Lab::mount(arrangement::lab().map_err(app_error)?)?;
    lab.ui.set_viewport(Viewport::new(1920., 1000., 1.)?)?;
    place(&mut lab, 0.5)?;
    show(&mut lab, Workspace::Mixer)?;
    inspector(&mut lab)?;
    Ok((lab, Object::Master))
}

fn select(lab: &mut Lab) -> TestResult {
    let _caption = lab.session.nav.objects.select(Object::Master)?;
    Driver::new(&mut lab.ui).settle()?;
    Ok(())
}

fn effects(lab: &Lab) -> Vec<perty_project::identity::NodeId> {
    lab.snapshot()
        .document()
        .data()
        .master
        .effects
        .nodes()
        .map(|node| node.id)
        .collect()
}

#[test]
fn the_master_is_selected_in_every_way() -> TestResult {
    let (mut lab, master) = opened()?;
    let selected = |lab: &Lab| lab.session.nav.objects.current(Workspace::Mixer);
    let first = selected(&lab)?;
    assert_ne!(first, Some(master));
    let before = lab.revision();
    // From its own strip, back with the step button and forward again.
    let strip = within_mix(&lab, "select-master")?;
    let name = (lab.ui.find_descendant(&strip, "name")?).ok_or("name")?;
    Driver::new(&mut lab.ui).click(&name)?;
    Driver::new(&mut lab.ui).settle()?;
    assert_eq!(selected(&lab)?, Some(master));
    let _inspector = within_mix(&lab, "master-inspector")?;
    press(&mut lab, "previous-object")?;
    assert_ne!(selected(&lab)?, Some(master));
    press(&mut lab, "next-object")?;
    assert_eq!(selected(&lab)?, Some(master));
    assert_eq!(lab.revision(), before, "selecting is no edit");
    // Nothing treats it as a return.
    assert_eq!(lab.session.nav.objects.strip()?.get()?, None);
    let remove = within_mix(&lab, "remove-strip")?;
    assert!(Driver::new(&mut lab.ui).semantics(&remove)?.disabled);
    Ok(())
}

#[test]
fn an_effect_on_the_master_is_heard_and_undone() -> TestResult {
    let (mut lab, master) = opened()?;
    let peak = |lab: &Lab| -> Checked<f32> {
        let audio = arranged_audio(lab).map_err(app_error)?;
        Ok(samples(&audio).fold(0., |most, s| most.max(s.abs())))
    };
    let loud = peak(&lab)?;
    select(&mut lab)?;
    page(&mut lab, "effects")?;
    add(&mut lab, "Limiter")?;
    let limiter = *effects(&lab).first().ok_or("limiter")?;
    assert_eq!(drawn_in(&lab, &[limiter])?, [limiter]);
    let expected = lab.revision().expected();
    let quiet = (loud * 0.25).log10() * 20.;
    (lab.session.owner.borrow_mut())
        .write_module_field(expected, limiter, "/ceiling", &quiet.to_string())
        .map_err(app_error)?;
    let limited = peak(&lab)?;
    assert!(limited < loud * 0.3, "{limited} of {loud}");
    for _ in 0..2 {
        lab.history(pert_ui::KeyChord::primary('z'))?;
    }
    assert!(effects(&lab).is_empty());
    let selected = lab.session.nav.objects.current(Workspace::Mixer)?;
    assert_eq!(selected, Some(master), "undo keeps the master selected");
    let _empty = within_mix(&lab, "no-effects")?;
    assert_eq!(said(&mut lab, "mix-status").unwrap_or_default(), "");
    Ok(())
}

/// An automation track has no strip, so the step buttons pass it.
#[test]
fn stepping_passes_an_automation_track() -> TestResult {
    use perty_project::authoring::operations::CreateTrack;
    let (mut lab, master) = opened()?;
    let snapshot = lab.snapshot();
    let tracks = &snapshot.document().data().tracks;
    let last = tracks.last().ok_or("track")?.id();
    let Track::Instrument(first) = &tracks[0] else {
        return Err("instrument track".into());
    };
    let create = Op::CreateTrack(CreateTrack::Automation {
        metadata: first.metadata.clone(),
        enabled: true,
        target: None,
    });
    (lab.session.owner.borrow_mut().apply(create)).map_err(app_error)?;
    Driver::new(&mut lab.ui).settle()?;
    select(&mut lab)?;
    press(&mut lab, "previous-object")?;
    let selected = |lab: &Lab| lab.session.nav.objects.current(Workspace::Mixer);
    assert_eq!(selected(&lab)?, Some(Object::Track(last)));
    press(&mut lab, "next-object")?;
    assert_eq!(selected(&lab)?, Some(master));
    Ok(())
}
