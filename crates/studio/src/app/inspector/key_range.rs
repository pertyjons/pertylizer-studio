//! Bridge the slider's single interval publication to one instrument edit.
use crate::document::app_error;
use pert_ui::{NumberFormat, StateOwner, prelude::*};
use pert_ui_extras::{RangeSlider, SliderRange};
use perty_project::sampling::KeyRange;

pub(super) fn interval(keys: KeyRange) -> Result<SliderRange, RuntimeError> {
    Ok(SliderRange::stepped(
        0,
        127,
        i32::from(keys.low().as_u8()),
        i32::from(keys.high().as_u8()),
        std::num::NonZeroU32::MIN,
    )?)
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "The private slider scale contains only whole MIDI notes 0 through 127"
)]
fn endpoints(pair: SliderRange) -> (i64, i64) {
    (pair.start() as i64, pair.end() as i64)
}

pub(super) fn slider(
    ui: &impl StateOwner,
    pair: Signal<SliderRange>,
    format: NumberFormat<i64>,
    save: impl Fn(KeyRange) -> Result<Option<KeyRange>, crate::document::Error> + 'static,
) -> Result<Element, crate::document::Error> {
    Ok(RangeSlider::new(ui, pair.clone(), "Key range")?
        .format(move |value| {
            let (low, high) = endpoints(*value);
            format!(
                "{} – {}",
                format.display_text(low),
                format.display_text(high)
            )
        })
        .on_change(move |_, written| {
            let (low, high) = endpoints(written);
            let keys = KeyRange::new(
                super::instrument::key(low).map_err(app_error)?,
                super::instrument::key(high).map_err(app_error)?,
            )
            .map_err(pert_ui::ApplicationError::new)?;
            if let Some(kept) = save(keys).map_err(app_error)? {
                pair.set(interval(kept)?)?;
            }
            Ok(())
        })
        .key("key-range"))
}
