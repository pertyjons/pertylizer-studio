//! Editing a return's chain and its sends from the inspector, by hand.
use super::returns::{buses, page, pick, press, within_mix};
use super::*;
use perty_project::{
    authoring::{operations::ProjectOperation as Op, presentation::module_type},
    identity::NodeId,
};

type Checked<T> = Result<T, Box<dyn std::error::Error>>;

/// A song with a clip and one return with a reverb, whose inspector shows `tab`.
fn with_return(tab: &str) -> Checked<(Lab, StripId)> {
    let mut lab = Lab::mount(arrangement::lab().map_err(app_error)?)?;
    lab.ui.set_viewport(Viewport::new(1920., 1000., 1.)?)?;
    place(&mut lab, 0.5)?;
    show(&mut lab, Workspace::Mixer)?;
    pick(&mut lab, "add-return", 0)?;
    let stripe = within_mix(&lab, "stripe-right")?;
    let bounds = lab.ui.bounds(&stripe)?.ok_or("stripe bounds")?;
    Driver::new(&mut lab.ui).click_at(Point::new(bounds.x() + 12., bounds.y() + 12.)?)?;
    Driver::new(&mut lab.ui).settle()?;
    page(&mut lab, tab)?;
    let strip = StripId::Return(buses(&lab)[0].id);
    Ok((lab, strip))
}

fn chain(lab: &Lab) -> Checked<Vec<(NodeId, &'static str)>> {
    let bus = &buses(lab)[0];
    bus.effects
        .nodes()
        .map(|node| {
            let module = module_type(&node.definition)?;
            Ok((node.id, module.ok_or("type")?.variant))
        })
        .collect()
}

pub(super) fn add(lab: &mut Lab, name: &str) -> TestResult {
    press(lab, "add-effect")?;
    let mut driver = Driver::new(&mut lab.ui);
    driver.type_text(name)?;
    driver.settle()?;
    driver.key(KeyCode::Enter)?;
    driver.settle()?;
    Ok(())
}

fn on_row(lab: &mut Lab, node: NodeId, key: &str) -> TestResult {
    let row = within_mix(lab, &format!("effect-row-{}", node.as_u64()))?;
    let button = (lab.ui.find_descendant(&row, key)?).ok_or("row button")?;
    let mut driver = Driver::new(&mut lab.ui);
    driver.click(&button)?;
    driver.settle()?;
    Ok(())
}

/// The rows from top to bottom, as they are drawn.
fn drawn(lab: &Lab) -> Checked<Vec<NodeId>> {
    let ids: Vec<_> = chain(lab)?.into_iter().map(|(id, _)| id).collect();
    drawn_in(lab, &ids)
}

pub(super) fn drawn_in(lab: &Lab, ids: &[NodeId]) -> Checked<Vec<NodeId>> {
    let mut rows = Vec::new();
    for id in ids {
        let row = within_mix(lab, &format!("effect-row-{}", id.as_u64()))?;
        rows.push((lab.ui.bounds(&row)?.ok_or("row bounds")?.y(), *id));
    }
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    Ok(rows.into_iter().map(|(_, id)| id).collect())
}

fn value(lab: &Lab, node: NodeId, path: &str) -> Checked<f64> {
    let field = lab.session.owner.borrow().read_field(node, path);
    let field = field.map_err(app_error)?;
    Ok(field["native_value"].as_f64().ok_or("number")?)
}

#[test]
fn a_returns_chain_is_edited_and_undone_on_its_page() -> TestResult {
    let (mut lab, _) = with_return("effects")?;
    let start = lab.snapshot().document().data().returns.clone();
    let reverb = chain(&lab)?[0].0;
    add(&mut lab, "Tilt")?;
    let [_, (tilt, "tilt_eq")] = chain(&lab)?[..] else {
        return Err(format!("chain {:?}", chain(&lab)?).into());
    };
    assert_eq!(drawn(&lab)?, [reverb, tilt]);
    add(&mut lab, "Chorus")?;
    assert_eq!(chain(&lab)?.len(), 3, "a second effect in a row");
    lab.history(pert_ui::KeyChord::primary('z'))?;
    on_row(&mut lab, tilt, "up")?;
    assert_eq!(chain(&lab)?[0].0, tilt);
    assert_eq!(drawn(&lab)?, [tilt, reverb]);
    // The first effect cannot move further.
    let before = lab.revision();
    on_row(&mut lab, tilt, "up")?;
    assert_eq!(lab.revision(), before);
    on_row(&mut lab, reverb, "remove")?;
    assert_eq!(chain(&lab)?, [(tilt, "tilt_eq")]);
    assert_eq!(drawn(&lab)?, [tilt]);
    assert_eq!(browsed(&mut lab, &[reverb, tilt])?, [tilt]);

    for _ in 0..3 {
        lab.history(pert_ui::KeyChord::primary('z'))?;
        Driver::new(&mut lab.ui).settle()?;
    }
    assert_eq!(lab.snapshot().document().data().returns, start);
    assert_eq!(drawn(&lab)?, [reverb]);
    Ok(())
}

#[test]
fn an_undone_value_reaches_the_same_controls() -> TestResult {
    let (mut lab, _) = with_return("effects")?;
    let reverb = chain(&lab)?[0].0;
    let controls = within_mix(&lab, "effect-controls")?;
    let content = lab.ui.children(&controls)?;
    let before = value(&lab, reverb, "/mix")?;
    let expected = lab.revision().expected();
    let dial = |lab: &mut Lab| -> Checked<String> {
        let controls = within_mix(lab, "effect-controls")?;
        let mix = (lab.ui.find_descendant(&controls, "mix")?).ok_or("mix")?;
        let dial = lab.ui.find_descendant(&mix, "value")?.unwrap_or(mix);
        Ok(format!(
            "{:?}",
            Driver::new(&mut lab.ui).semantics(&dial)?.value
        ))
    };
    let start = dial(&mut lab)?;
    let write = |song: &mut Song| {
        song.write_module_field(expected, reverb, "/mix", "0.25")
            .map(|_| ())
    };
    write(&mut lab.session.owner.borrow_mut()).map_err(app_error)?;
    Driver::new(&mut lab.ui).settle()?;
    // The page follows after the frame that shows the revision.
    Driver::new(&mut lab.ui).settle()?;
    assert_ne!(value(&lab, reverb, "/mix")?, before);
    assert_ne!(dial(&mut lab)?, start, "the dial shows the new value");
    lab.history(pert_ui::KeyChord::primary('z'))?;
    Driver::new(&mut lab.ui).settle()?;
    assert_eq!(value(&lab, reverb, "/mix")?, before);
    Driver::new(&mut lab.ui).settle()?;
    assert_eq!(dial(&mut lab)?, start);
    let again = within_mix(&lab, "effect-controls")?;
    assert_eq!(lab.ui.children(&again)?, content, "the controls stay");
    Ok(())
}

/// Those of `nodes` that the project's parameter browser lists under the return.
fn browsed(lab: &mut Lab, nodes: &[NodeId]) -> Checked<Vec<NodeId>> {
    // Its rows exist only while it shows.
    (lab.session.nav).show(&mut lab.ui, Editor::Parameters, Visit::Open)?;
    Driver::new(&mut lab.ui).settle()?;
    let host = (lab.ui.find_descendant(&lab.root, "parameter-host")?).ok_or("browser")?;
    let mut found = Vec::new();
    for node in nodes {
        // The row and its content share the key.
        match lab
            .ui
            .find_descendant(&host, &format!("node-{}", node.as_u64()))
        {
            Ok(None) => {}
            Ok(Some(_)) | Err(RuntimeError::AmbiguousKey(_)) => found.push(*node),
            Err(error) => return Err(error.into()),
        }
    }
    show(lab, Workspace::Mixer)?;
    Ok(found)
}

pub(super) fn said(lab: &mut Lab, key: &str) -> Checked<String> {
    let line = (lab.ui.find_descendant(&lab.root, key)?).ok_or("status line")?;
    let name = Driver::new(&mut lab.ui).semantics(&line)?.name;
    Ok(name.map(|name| name.to_string()).unwrap_or_default())
}

#[test]
fn an_edit_that_a_view_cannot_show_is_taken_back() -> TestResult {
    use crate::app::shell::views::FAIL_NEXT;
    let (mut lab, strip) = with_return("effects")?;
    let start = lab.snapshot().document().data().returns.clone();
    let depth = |lab: &Lab| lab.session.owner.borrow().core.history_position();
    let before = depth(&lab).map_err(app_error)?;
    let reverb = chain(&lab)?[0].0;
    for removal in [false, true] {
        FAIL_NEXT.set(true);
        if removal {
            press(&mut lab, "remove-strip")?;
        } else {
            add(&mut lab, "Tilt")?;
        }
        Driver::new(&mut lab.ui).settle()?;
        assert!(!FAIL_NEXT.get(), "nothing was projected");
        assert_eq!(lab.snapshot().document().data().returns, start);
        assert_eq!(depth(&lab).map_err(app_error)?, before);
        assert!(!(lab.session.owner.borrow().can_redo()).map_err(app_error)?);
        // The return is still selected, and its page works.
        assert_eq!(lab.session.nav.objects.strip()?.get()?, Some(strip));
        assert_eq!(drawn(&lab)?, [reverb]);
        assert_eq!(said(&mut lab, "mix-status")?, "A view failed");
        assert_eq!(browsed(&mut lab, &[reverb])?, [reverb]);
    }
    // An undo that fails keeps the return and its selection too.
    FAIL_NEXT.set(true);
    let mut driver = Driver::new(&mut lab.ui);
    driver.chord(pert_ui::KeyChord::primary('z'), KeyCode::KeyZ)?;
    driver.settle()?;
    assert!(!FAIL_NEXT.get(), "nothing was projected");
    assert_eq!(lab.snapshot().document().data().returns, start);
    assert_eq!(lab.session.nav.objects.strip()?.get()?, Some(strip));
    add(&mut lab, "Tilt")?;
    assert_eq!(drawn(&lab)?.len(), 2);
    Ok(())
}

#[test]
fn a_track_and_the_canvas_show_the_same_inserts() -> TestResult {
    let (mut lab, _) = with_return("effects")?;
    let s = lab.snapshot();
    let tracks = &s.document().data().tracks;
    let [first, second] = [0, 1].map(|at| tracks[at].id());
    let instrument = s.document().data().instruments[0].id;
    let inserts = |lab: &Lab| -> Vec<NodeId> {
        lab.snapshot().document().data().instruments[0]
            .channel
            .inserts
            .nodes()
            .map(|node| node.id)
            .collect()
    };
    press(&mut lab, &format!("mixer-{}", StripId::Track(first).key()))?;
    page(&mut lab, "effects")?;
    add(&mut lab, "Tilt")?;
    let tilt = *inserts(&lab).first().ok_or("insert")?;
    let card = format!("node-{}", tilt.as_u64());
    let slot = format!("slot-{}", crate::app::context::Instruments::key(instrument));
    let on_canvas = |lab: &Lab| within(&lab.ui, &lab.root, &slot, &card);
    assert!(on_canvas(&lab)?.is_some(), "the canvas has the new effect");
    lab.history(pert_ui::KeyChord::primary('z'))?;
    assert!(inserts(&lab).is_empty());
    assert!(on_canvas(&lab)?.is_none());
    let _empty = within_mix(&lab, "no-effects")?;

    // The other track plays the same instrument, so it shows the same chain.
    let bind = Op::Track(
        perty_project::authoring::operations::TrackEdit::BindInstrument {
            track: second,
            instrument: Some(instrument),
        },
    );
    (lab.session.owner.borrow_mut().apply(bind)).map_err(app_error)?;
    Driver::new(&mut lab.ui).settle()?;
    add(&mut lab, "Tilt")?;
    let shared = *inserts(&lab).first().ok_or("insert")?;
    press(&mut lab, &format!("mixer-{}", StripId::Track(second).key()))?;
    page(&mut lab, "effects")?;
    let _same = within_mix(&lab, &format!("effect-row-{}", shared.as_u64()))?;
    Ok(())
}

/// The insert that is selected on the canvas is selected again when its removal fails.
#[test]
fn a_failed_removal_keeps_the_module_selected_on_the_canvas() -> TestResult {
    use crate::app::shell::views::FAIL_NEXT;
    let (mut lab, _) = with_return("effects")?;
    let track = lab.snapshot().document().data().tracks[0].id();
    press(&mut lab, &format!("mixer-{}", StripId::Track(track).key()))?;
    page(&mut lab, "effects")?;
    add(&mut lab, "Tilt")?;
    let tilt = lab.snapshot().document().data().instruments[0]
        .channel
        .inserts
        .effects[0]
        .node
        .id;
    let module = Some(crate::views::graph::selection_key(tilt));
    let canvases = lab.session.projection.clone();
    canvases.restore_module(module.clone())?;
    Driver::new(&mut lab.ui).settle()?;
    assert_eq!(canvases.module()?, module);
    FAIL_NEXT.set(true);
    on_row(&mut lab, tilt, "remove")?;
    assert!(!FAIL_NEXT.get(), "nothing was projected");
    assert_eq!(canvases.module()?, module);
    on_row(&mut lab, tilt, "remove")?;
    assert_eq!(canvases.module()?, None);
    Ok(())
}
