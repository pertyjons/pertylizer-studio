//! Test interactions with the outer stripe, even when an editor has its own.
use pert_ui::{prelude::*, testing::Driver};

pub(crate) fn stripe(ui: &Runtime, root: &WidgetId) -> Result<WidgetId, RuntimeError> {
    let layout = ui
        .find_descendant(root, "global-tools-layout")?
        .ok_or(RuntimeError::Unmounted)?;
    for child in ui.children(&layout)? {
        if ui.key(&child)? == "stripe-bottom" {
            return Ok(child);
        }
    }
    Err(RuntimeError::Unmounted)
}

pub(crate) fn click(
    ui: &mut Runtime,
    root: &WidgetId,
    title: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let stripe = stripe(ui, root)?;
    let mut driver = Driver::new(ui);
    let index = driver
        .semantics(&stripe)?
        .items
        .iter()
        .position(|item| {
            item.name
                .as_deref()
                .is_some_and(|name| name.starts_with(title))
        })
        .ok_or_else(|| format!("Missing global tool {title}"))?;
    driver.click_item(&stripe, index)?;
    driver.settle()?;
    Ok(())
}
