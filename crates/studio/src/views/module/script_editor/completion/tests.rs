use super::*;
use pert_ui::{Element, KeyAction, KeyCode, Runtime, Viewport};
use std::time::Duration;

#[test]
fn hints_follow_nested_arguments() {
    let text = "out = lerp(sin(1), ";
    assert_eq!(
        argument_hint(text, text.len(), Dialect::Control).as_deref(),
        Some("lerp(a, b, t) · Argument 2")
    );
    assert_eq!(
        argument_hint(text, text.find('1').unwrap(), Dialect::Control).as_deref(),
        Some("sin(x) · Argument 1")
    );
    assert!(argument_hint("# sin(", 6, Dialect::AudioStereo).is_none());
}

#[test]
fn calls_preserve_existing_arguments_and_complete_inside_words() -> Result<(), Error> {
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(420., 240., 1.)?)?;
    let doc = ui.signal(TextDocument::new("")?);
    let editor = document_editor(
        doc.clone(),
        Dialect::AudioStereo,
        Vec::new(),
        Icons::register(&ui)?,
    );
    let id = ui.mount_tree(Element::new("editor", editor))?;
    ui.flush(Duration::ZERO)?;
    ui.focus(&id)?;
    let key = |ui: &mut Runtime, key| -> Result<(), Error> {
        ui.key_input(key, KeyAction::Press)?;
        ui.key_input(key, KeyAction::Release)?;
        ui.flush(Duration::ZERO)?;
        Ok(())
    };
    ui.text_input("out = pha(1)")?;
    for _ in 0..3 {
        key(&mut ui, KeyCode::ArrowLeft)?;
    }
    ui.key_input(KeyCode::primary(), KeyAction::Press)?;
    key(&mut ui, KeyCode::Space)?;
    ui.key_input(KeyCode::primary(), KeyAction::Release)?;
    key(&mut ui, KeyCode::Enter)?;
    assert_eq!(doc.get()?.to_string(), "out = phasor(1)");
    key(&mut ui, KeyCode::End)?;
    ui.text_input(" + pha")?;
    key(&mut ui, KeyCode::Enter)?;
    ui.text_input("2")?;
    assert_eq!(doc.get()?.to_string(), "out = phasor(1) + phasor(2)");
    Ok(())
}

#[test]
fn backspace_refreshes_members_only_while_open() -> Result<(), Box<dyn std::error::Error>> {
    use pert_ui::testing::Driver;
    for (dismiss, expected) in [(false, "out.left"), (true, "out.\n")] {
        let mut ui = crate::test_runtime();
        ui.set_viewport(Viewport::new(420., 160., 1.)?)?;
        let doc = ui.signal(TextDocument::new("")?);
        let editor = document_editor(
            doc.clone(),
            Dialect::AudioStereo,
            Vec::new(),
            Icons::register(&ui)?,
        );
        let id = ui.mount_tree(Element::new("editor", editor))?;
        Driver::new(&mut ui).settle()?;
        ui.focus(&id)?;
        let mut driver = Driver::new(&mut ui);
        driver.type_text("out.r")?;
        if dismiss {
            driver.key(KeyCode::Escape)?;
        }
        driver.key(KeyCode::Backspace)?;
        driver.key(KeyCode::Enter)?;
        assert_eq!(doc.get()?.to_string(), expected);
    }
    Ok(())
}

#[test]
fn short_popup_reaches_the_last_functions() -> Result<(), Box<dyn std::error::Error>> {
    use pert_ui::testing::Driver;
    for (steps, expected) in [(8, "out = slew()"), (9, "out = sah()")] {
        let mut ui = crate::test_runtime();
        ui.set_viewport(Viewport::new(420., 100., 1.)?)?;
        let doc = ui.signal(TextDocument::new("")?);
        let editor = document_editor(
            doc.clone(),
            Dialect::AudioStereo,
            Vec::new(),
            Icons::register(&ui)?,
        )
        .completion_visible_rows(NonZeroU8::new(2).unwrap());
        let id = ui.mount_tree(Element::new("editor", editor))?;
        Driver::new(&mut ui).settle()?;
        ui.focus(&id)?;
        let mut driver = Driver::new(&mut ui);
        driver.type_text("out = s")?;
        for _ in 0..steps {
            driver.key(KeyCode::ArrowDown)?;
        }
        driver.key(KeyCode::Enter)?;
        assert_eq!(doc.get()?.to_string(), expected);
    }
    Ok(())
}

#[test]
fn exact_value_does_not_intercept_enter() -> Result<(), Error> {
    let icons = Icons::register(&crate::test_runtime())?;
    for text in ["out = in_l", "out = in"] {
        let doc = TextDocument::new(text)?;
        assert!(
            suggestions(
                &doc,
                doc.len(),
                CompletionTrigger::Word,
                Dialect::AudioStereo,
                &[],
                &icons,
            )
            .is_empty()
        );
    }
    let doc = TextDocument::new("out = in")?;
    assert_eq!(
        suggestions(
            &doc,
            doc.len(),
            CompletionTrigger::Explicit,
            Dialect::AudioStereo,
            &[],
            &icons,
        )
        .len(),
        2
    );
    Ok(())
}
