//! Modules moved and cables drawn on the canvas.
use super::*;
use crate::components::status::Message;

impl Palette {
    /// Saves moved modules and connects drawn cables on an instrument's canvas.
    pub(in crate::app::patch::canvas) fn follow_gestures(
        self: &Rc<Self>,
        key: &str,
        instrument: &InstrumentEditor,
    ) {
        let owner = Rc::downgrade(self);
        let instrument_key = key.to_owned();
        instrument.memory.on_move(move |_| {
            let owner = owner.upgrade().ok_or(RuntimeError::Unmounted)?;
            match owner.save_positions(&instrument_key) {
                Ok(()) => Ok(()),
                Err(error) => owner.action_status.set(Message::error(format!(
                    "Could not save module positions. {error}"
                ))),
            }
        });
        let owner = Rc::downgrade(self);
        let instrument_key = key.to_owned();
        instrument.memory.on_connect(move |ui, cable| {
            let owner = owner.upgrade().ok_or(RuntimeError::Unmounted)?;
            let result = cable.map_err(Error::from).and_then(|cable| {
                owner.apply_action(ui, &instrument_key, Edit::Connect(cable), None)
            });
            owner.action_status.set(match result {
                Ok(()) => Message::info("Connected"),
                Err(e) => Message::error(e),
            })
        });
    }
}
