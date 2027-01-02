use super::*;
use crate::scripting::script_tests::{DEPTH, Project};
use pert_ui::{KeyChord, KeyCode, Runtime, Viewport, testing::Driver};
use perty_project::script_bindings::{ScriptBinding, ScriptBindingTable};
use std::cell::RefCell;

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn completion_edits_only_the_draft_and_revert_reopens_the_original() -> TestResult {
    exercise_editor(format!("{DEPTH}\nout = depth"), true)
}

#[test]
fn applying_unchanged_plain_text_preserves_crlf() -> TestResult {
    exercise_editor(format!("{DEPTH}\r\nout = depth"), false)
}

fn exercise_editor(original: String, edit: bool) -> TestResult {
    let project = Project::with(original.clone()).map_err(|e| e.to_string())?;
    let snapshot = project.song.core.snapshot();
    let chain = snapshot.document().data().master.effects.clone();
    let names = PatchNames::new(chain.nodes()).map_err(|e| e.to_string())?;
    let node = project.script;
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(420., 760., 1.)?)?;
    let icons = crate::icons::Icons::register(&ui)?;
    let generation = ui.signal(0);
    let saved = Rc::new(RefCell::new(Vec::new()));
    let received = saved.clone();
    let text = Rc::new(RefCell::new(None));
    let reported = text.clone();
    let unapplied = || {
        let text = text.borrow();
        text.as_ref().map(ReadSignal::get).unwrap().unwrap() != original
    };
    let outcome = ui.signal(String::new()).read_only();
    let session = Dynamic::new(generation.read_only(), move |cx, _| {
        let received = received.clone();
        let generation = generation.clone();
        let actions = Actions {
            apply: Rc::new(move |_, draft, bindings| {
                received.borrow_mut().push((draft, bindings));
                Ok(())
            }),
            revert: Rc::new(move |_| generation.update(|value| *value += 1)),
        };
        let container = DspContainer::Chain(&chain, perty_project::graph::DspGraphRole::Master);
        let (element, draft) =
            editor(cx, container, node, &names, &icons, &outcome, actions).unwrap();
        reported.replace(Some(draft.text));
        element
    });
    let root = ui.mount_tree(session.key("session"))?;
    Driver::new(&mut ui).settle()?;
    let find = |ui: &Runtime, key| ui.find_descendant(&root, key).unwrap().unwrap();
    let source = find(&ui, "source");
    let apply = find(&ui, "apply");
    let revert = find(&ui, "revert");
    assert!(!unapplied());
    // The source takes the room that a taller panel gives.
    let height = ui.bounds(&source)?.ok_or("bounds")?.height();
    ui.set_viewport(Viewport::new(420., 1060., 1.)?)?;
    Driver::new(&mut ui).settle()?;
    let taller = ui.bounds(&source)?.ok_or("bounds")?.height();
    assert!((taller - height - 300.).abs() < 1., "{height} {taller}");
    if !edit {
        Driver::new(&mut ui).click(&apply)?;
        assert_eq!(saved.borrow()[0].0, original);
        return Ok(());
    }
    ui.focus(&source)?;
    let mut driver = Driver::new(&mut ui);
    driver.chord(KeyChord::primary('a'), KeyCode::KeyA)?;
    driver.type_text("src cut = flt-1.cuto")?;
    assert!(unapplied());
    driver.key(KeyCode::Enter)?;
    driver.type_text("\nparam intensity = 0.5\nout = cut * inten")?;
    driver.key(KeyCode::Enter)?;
    driver.chord(KeyChord::primary('z'), KeyCode::KeyZ)?;
    driver.chord(KeyChord::primary('z').shifted(), KeyCode::KeyZ)?;
    driver.settle()?;
    assert!(saved.borrow().is_empty());
    driver.click(&apply)?;
    let expected = "src cut = flt-1.cutoff\nparam intensity = 0.5\nout = cut * intensity";
    assert_eq!(saved.borrow()[0].0, expected);
    assert_eq!(
        saved.borrow()[0].1,
        script::bound(&project.script(node).map_err(|e| e.to_string())?)
    );
    driver.click(&revert)?;
    driver.settle()?;
    let apply = find(&ui, "apply");
    Driver::new(&mut ui).click(&apply)?;
    assert_eq!(saved.borrow()[1].0, original);
    Ok(())
}

#[test]
fn a_reference_can_read_a_constant_that_is_typed() -> TestResult {
    let source = format!("{DEPTH}\nsrc fixed = lfo-1.out\nout = fixed * depth");
    let project = Project::with(source.clone());
    let project = project.map_err(|e| e.to_string())?;
    let snapshot = project.song.core.snapshot();
    let mut chain = snapshot.document().data().master.effects.clone();
    let selector = script::check(perty_script::completion::Dialect::Control, &source)
        .references
        .remove(0);
    let constant =
        |value: f32| ScriptBindingConstant::try_from(value).map(ScriptBindingTarget::Constant);
    for entry in &mut chain.effects {
        if let NodeDefinition::Script(script) = &mut entry.node.definition {
            let row = ScriptBinding {
                selector: selector.clone(),
                target: constant(0.25)?,
            };
            *script = script.with_bindings(ScriptBindingTable::new(vec![row])?);
        }
    }
    let names = PatchNames::new(chain.nodes()).map_err(|e| e.to_string())?;
    let node = project.script;
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(420., 760., 1.)?)?;
    let icons = crate::icons::Icons::register(&ui)?;
    let saved = Rc::new(RefCell::new(None));
    let received = saved.clone();
    let shown = ui.signal(());
    let outcome = ui.signal(String::new()).read_only();
    let session = Dynamic::new(shown.read_only(), move |cx, _| {
        let received = received.clone();
        let actions = Actions {
            apply: Rc::new(move |_, _, bindings| {
                received.replace(Some(bindings));
                Ok(())
            }),
            revert: Rc::new(|_| Ok(())),
        };
        let container = DspContainer::Chain(&chain, perty_project::graph::DspGraphRole::Master);
        editor(cx, container, node, &names, &icons, &outcome, actions)
            .unwrap()
            .0
    });
    let root = ui.mount_tree(session.key("session"))?;
    Driver::new(&mut ui).settle()?;
    let field = ui.find_descendant(&root, "constant")?.ok_or("field")?;
    ui.focus(&field)?;
    let mut driver = Driver::new(&mut ui);
    driver.type_text("0.7")?;
    driver.key(KeyCode::Enter)?;
    driver.settle()?;
    let apply = ui.find_descendant(&root, "apply")?.ok_or("apply")?;
    Driver::new(&mut ui).click(&apply)?;
    let typed = Bindings::from([(selector, constant(0.7)?)]);
    assert_eq!(saved.borrow().as_ref(), Some(&typed));
    Ok(())
}
