//! Carries out what the picker chose, and ranks its items.
use super::*;

impl Palette {
    pub(super) fn choose(
        self: &Rc<Self>,
        cx: &mut pert_ui::EventContext,
        item: &PickItem,
    ) -> Result<PickChoice, RuntimeError> {
        if item.disabled {
            return Ok(PickChoice::Refused(
                item.detail.clone().unwrap_or_else(|| item.label.clone()),
            ));
        }
        let Some(instrument) = self
            .active
            .get()?
            .filter(|key| self.instruments.contains_key(key))
        else {
            return Ok(PickChoice::Refused("Select an instrument first".to_owned()));
        };
        let owner = self.clone();
        let kind = item.key.clone();
        let done = cx.signal(None::<Result<(), String>>);
        let pending = PickPending::new(done.read_only(), Clone::clone);
        cx.defer(move |ui| {
            done.set(Some(
                owner
                    .apply_action(ui, &instrument, Edit::Command(&kind), None)
                    .map_err(|e| e.to_string()),
            ))
        })?;
        Ok(PickChoice::Pending(pending))
    }
}

/// How well an item fits the query. A module's exact name wins.
pub(super) fn score(query: &str, item: &PickItem) -> Option<u32> {
    let Some(info) = presentation::module(&item.key) else {
        return PickMatcher::fuzzy_score(query, &item.label);
    };
    if [info.name, info.short_name, info.variant]
        .iter()
        .any(|name| name.eq_ignore_ascii_case(query.trim()))
    {
        return Some(u32::MAX);
    }
    std::iter::once(info.name)
        .chain([info.short_name, info.category.name(), info.variant])
        .chain(info.tags.iter().copied())
        .filter_map(|word| PickMatcher::fuzzy_score(query, word))
        .max()
}
