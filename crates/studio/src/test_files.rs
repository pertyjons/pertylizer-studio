use crate::document::Error;
use pert_ui::{KeyCode, Runtime, testing::Driver};

pub(crate) fn save_and_reopen(ui: &mut Runtime, root: &pert_ui::WidgetId) -> Result<(), Error> {
    // Drive File > Save, including its asynchronous directory listing.
    open_menu(ui, "Save…")?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        ui.flush(ui.now())?;
        let button = accept_button(ui, root)?;
        if let Some(button) = button
            && !Driver::new(ui).semantics(&button)?.disabled
        {
            Driver::new(ui).click(&button)?;
            Driver::new(ui).settle()?;
            break;
        }
        if std::time::Instant::now() >= deadline {
            return Err("Save dialog did not offer a destination".into());
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    open_listed(ui, root, false)
}

fn open_menu(ui: &mut Runtime, item: &str) -> Result<(), Error> {
    let mut driver = Driver::new(ui);
    for key in [KeyCode::F10, KeyCode::ArrowDown] {
        driver.key(key)?;
    }
    driver.settle()?;
    let menu = ui.focused().ok_or("File menu has no focus")?;
    let mut driver = Driver::new(ui);
    let row = driver
        .semantics(&menu)?
        .items
        .iter()
        .position(|row| row.name.as_deref() == Some(item))
        .ok_or_else(|| format!("Missing File menu item {item}"))?;
    driver.key(KeyCode::Home)?;
    for _ in 0..row {
        driver.key(KeyCode::ArrowDown)?;
    }
    driver.key(KeyCode::Enter)?;
    driver.settle()?;
    Ok(())
}

/// Opens the first file that File > Open lists, with the button or a double-click.
pub(crate) fn open_listed(
    ui: &mut Runtime,
    root: &pert_ui::WidgetId,
    double: bool,
) -> Result<(), Error> {
    open_menu(ui, "Open…")?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        ui.flush(ui.now())?;
        if let Some(entries) = ui.find_descendant(root, "entries")?
            && let Some(row) = ui.children(&entries)?.into_iter().next()
        {
            let mut driver = Driver::new(ui);
            driver.click(&row)?;
            if double {
                driver.click(&row)?;
                driver.settle()?;
                break;
            }
            let accept = accept_button(ui, root)?.ok_or("Open button")?;
            let mut driver = Driver::new(ui);
            if !driver.semantics(&accept)?.disabled {
                driver.click(&accept)?;
                driver.settle()?;
                break;
            }
        }
        if std::time::Instant::now() >= deadline {
            return Err("File picker did not list the saved archive".into());
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    Ok(())
}

/// The file dialog's own button, not that of the question about unsaved work.
fn accept_button(
    ui: &Runtime,
    root: &pert_ui::WidgetId,
) -> Result<Option<pert_ui::WidgetId>, pert_ui::RuntimeError> {
    let picker = ui.find_descendant(root, "picker")?;
    picker.map_or(Ok(None), |picker| ui.find_descendant(&picker, "accept"))
}
