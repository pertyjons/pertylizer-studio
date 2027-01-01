use super::*;
use pert_ui::{Button, Runtime, host::HostIntegration, prelude::*};

impl Automation {
    /// Opens a project as File → Open does once a file is chosen.
    pub(crate) fn open(
        &self,
        ui: &mut Runtime,
        path: std::path::PathBuf,
    ) -> Result<(), RuntimeError> {
        let opener = self.0.session()?.opener.clone();
        let revision = opener.revision();
        let button = Button::new("Open", move |cx| {
            opener.open(
                cx,
                crate::app::files::Source::File(path.clone()),
                Some(revision),
            )
        });
        let root = ui.mount_tree(button.key("open-in-test"))?;
        ui.flush_windows(ui.now())?;
        pert_ui::testing::Driver::new(ui)
            .click(&root)
            .map_err(|error| pert_ui::ApplicationError::from(error.to_string()))?;
        ui.flush_windows(ui.now())?;
        Ok(())
    }
}
