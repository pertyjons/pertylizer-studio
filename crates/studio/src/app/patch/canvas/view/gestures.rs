//! Modules moved and cables drawn on the canvas.
use super::*;

impl Palette {
    /// Saves moved modules and connects drawn cables, on every instrument's canvas.
    pub(super) fn follow_gestures(self: &Rc<Self>) {
        for (key, instrument) in &self.instruments {
            let owner = Rc::downgrade(self);
            let instrument_key = key.clone();
            instrument.memory.on_move(move |_| {
                let owner = owner.upgrade().ok_or(RuntimeError::Unmounted)?;
                match owner.save_positions(&instrument_key) {
                    Ok(()) => Ok(()),
                    Err(error) => owner
                        .action_status
                        .set(format!("Could not save module positions. {error}")),
                }
            });
            let owner = Rc::downgrade(self);
            let instrument_key = key.clone();
            instrument.memory.on_connect(move |ui, cable| {
                let owner = owner.upgrade().ok_or(RuntimeError::Unmounted)?;
                let result = cable.map_err(Error::from).and_then(|cable| {
                    owner.apply_action(ui, &instrument_key, Edit::Connect(cable), None)
                });
                owner.action_status.set(match result {
                    Ok(()) => "Connected".to_owned(),
                    Err(e) => e.to_string(),
                })
            });
        }
    }
}
