//! Reads route slots.
use super::*;

/// The slot and the role of a matrix field, `slots/3/source`.
pub(super) fn slot_field(key: &str) -> Option<(usize, &str)> {
    let mut parts = key.strip_prefix("slots/")?.splitn(2, '/');
    let slot = parts.next()?.parse().ok()?;
    Some((slot, parts.next()?))
}

/// The controls of one slot.
pub(super) struct Slot<'a> {
    pub(super) source: &'a Part,
    pub(super) destination: &'a Part,
    pub(super) amount: &'a Part,
    pub(super) enabled: &'a Part,
}

impl<'a> Slot<'a> {
    pub(super) fn find(parts: &'a [Part], slot: usize) -> Option<Self> {
        let part = |role: &str| {
            let name = format!("slots/{slot}/{role}");
            parts.iter().find(|part| part.name == name)
        };
        Some(Self {
            source: part("source")?,
            destination: part("destination")?,
            amount: part("amount")?,
            enabled: part("enabled")?,
        })
    }

    /// A field's committed native token, or none when the field is not a
    /// choice.
    pub(super) fn token(part: &Part) -> Result<Option<ReadSignal<String>>, Error> {
        match &part.control {
            Control::Choice { choice, .. } => Ok(Some(
                choice
                    .parameter
                    .snapshot()
                    .map(|state| state.base.as_str().to_owned())?,
            )),
            _ => Ok(None),
        }
    }
}
