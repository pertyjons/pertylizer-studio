use crate::document::Error;
use pert_ui::{KeyCode, Runtime, testing::Driver};

pub(crate) fn save_and_reopen(ui: &mut Runtime, root: &pert_ui::WidgetId) -> Result<(), Error> {
    // Drive File > Save, including its asynchronous directory listing.
    let open_menu = |ui: &mut Runtime, item: &str| -> Result<(), Error> {
        let mut driver = Driver::new(ui);
        for key in [KeyCode::F10, KeyCode::ArrowDown] {
            driver.key(key).map_err(|e| e.to_string())?;
        }
        driver.settle().map_err(|e| e.to_string())?;
        let menu = ui.focused().ok_or("File menu has no focus")?;
        let mut driver = Driver::new(ui);
        let row = driver
            .semantics(&menu)
            .map_err(|e| e.to_string())?
            .items
            .iter()
            .position(|row| row.name.as_deref() == Some(item))
            .ok_or_else(|| format!("Missing File menu item {item}"))?;
        driver.key(KeyCode::Home).map_err(|e| e.to_string())?;
        for _ in 0..row {
            driver.key(KeyCode::ArrowDown).map_err(|e| e.to_string())?;
        }
        driver.key(KeyCode::Enter).map_err(|e| e.to_string())?;
        driver.settle().map_err(|e| e.to_string())?;
        Ok(())
    };
    open_menu(ui, "Save…")?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        ui.flush(ui.now())?;
        let button = ui.find_descendant(root, "accept")?;
        if let Some(button) = button
            && !Driver::new(ui)
                .semantics(&button)
                .map_err(|e| e.to_string())?
                .disabled
        {
            Driver::new(ui).click(&button).map_err(|e| e.to_string())?;
            Driver::new(ui).settle().map_err(|e| e.to_string())?;
            break;
        }
        if std::time::Instant::now() >= deadline {
            return Err("Save dialog did not offer a destination".into());
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    open_menu(ui, "Open…")?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        ui.flush(ui.now())?;
        if let Some(entries) = ui.find_descendant(root, "entries")?
            && let Some(row) = ui.children(&entries)?.into_iter().next()
        {
            let mut driver = Driver::new(ui);
            driver.click(&row).map_err(|e| e.to_string())?;
            let accept = ui.find_descendant(root, "accept")?.ok_or("Open button")?;
            let mut driver = Driver::new(ui);
            if !driver
                .semantics(&accept)
                .map_err(|e| e.to_string())?
                .disabled
            {
                driver.click(&accept).map_err(|e| e.to_string())?;
                driver.settle().map_err(|e| e.to_string())?;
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
