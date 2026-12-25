use super::*;
use pert_ui::{Icon, Runtime, Viewport, WidgetId, testing::Driver};

type TestResult = Result<(), Box<dyn std::error::Error>>;

struct Bar {
    ui: Runtime,
    root: WidgetId,
    tempo: Signal<String>,
}

fn bar(width: f32) -> Result<Bar, Box<dyn std::error::Error>> {
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(width, 200., 1.)?)?;
    let tempo = ui.signal("120".to_owned());
    let button = |key: &str, icon| {
        action(key, icon, key.to_owned(), format!("Do {key}"), true, |_| {
            Ok(())
        })
    };
    let tools = Tools::default()
        .essential([button("first", Icon::Add)])
        .group([])
        .group(stepper(
            "tempo",
            Icon::Tune,
            tempo.read_only(),
            "999",
            "Tempo",
            [
                button("less", Icon::Remove),
                button("more-tempo", Icon::Add),
            ],
        ))
        .links([button("related", Icon::Folder)])
        .build(&ui, "tools")?;
    let root = ui.mount_tree(tools)?;
    Driver::new(&mut ui).settle()?;
    Ok(Bar { ui, root, tempo })
}

impl Bar {
    fn find(&self, key: &str) -> Result<WidgetId, Box<dyn std::error::Error>> {
        Ok(self.ui.find_descendant(&self.root, key)?.ok_or("control")?)
    }
    fn x(&self, key: &str) -> Result<(f32, f32), Box<dyn std::error::Error>> {
        let bounds = self.ui.bounds(&self.find(key)?)?.ok_or("bounds")?;
        Ok((bounds.x(), bounds.x() + bounds.width()))
    }
}

#[test]
fn groups_keep_their_order_and_links_go_to_the_far_end() -> TestResult {
    let bar = bar(600.)?;
    assert!(bar.x("first")?.1 < bar.x("less")?.0);
    assert!(bar.x("more-tempo")?.1 < bar.x("related")?.0);
    assert!(bar.x("related")?.1 > 560.);
    Ok(())
}

#[test]
fn a_changing_value_moves_nothing_and_keeps_its_name_in_the_overflow() -> TestResult {
    for width in [600., 120.] {
        let mut bar = bar(width)?;
        let before = (bar.x("tempo")?, bar.x("more-tempo")?);
        bar.tempo.set("96".into())?;
        Driver::new(&mut bar.ui).settle()?;
        assert_eq!(before, (bar.x("tempo")?, bar.x("more-tempo")?));
        let tempo = bar.find("tempo")?;
        let id = bar.ui.inspection_id(&tempo)?;
        let shown = bar.ui.inspect().components.into_iter().find(|c| c.id == id);
        let shown = shown.ok_or("tempo")?;
        assert_eq!(shown.visible, width > 200.);
        let semantics = shown.details.semantics.ok_or("semantics")?;
        assert_eq!(semantics.name.as_deref(), Some("Tempo"));
    }
    Ok(())
}

#[test]
fn a_long_name_takes_free_space_and_shortens_before_a_group_leaves() -> TestResult {
    let long = "Pattern 30 · Pattern FX → Delay and reverb return";
    let shown = |width: f32, name: &str| -> Result<_, Box<dyn std::error::Error>> {
        let mut ui = crate::test_runtime();
        ui.set_viewport(Viewport::new(width, 200., 1.)?)?;
        let name = ui.signal(name.to_owned());
        let edit = |key: &str| action(key, Icon::Add, key.to_owned(), "Edit", true, |_| Ok(()));
        let tools = Tools::default()
            .subject([edit("next"), caption("name", name.read_only())?])?
            .group([edit("edit")])
            .build(&ui, "tools")?;
        let root = ui.mount_tree(tools)?;
        Driver::new(&mut ui).settle()?;
        let bar = Bar {
            tempo: name,
            ui,
            root,
        };
        let slot = bar.x("slot")?;
        let id = bar.ui.inspection_id(&bar.find("edit")?)?;
        let components = bar.ui.inspect().components;
        let edit = components.iter().find(|c| c.id == id).ok_or("edit")?;
        Ok((slot.1 - slot.0, edit.visible))
    };
    let (short, _) = shown(1280., "Bass")?;
    assert!((short - CAPTION_WIDTH).abs() < 1., "{short}");
    let (whole, _) = shown(1280., long)?;
    assert!(whole > CAPTION_WIDTH + 50., "{whole}");
    let (cut, edit) = shown(330., long)?;
    assert!(edit && cut < whole && cut >= CAPTION_WIDTH, "{cut} {edit}");
    Ok(())
}
