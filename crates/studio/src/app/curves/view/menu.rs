//! The menu that adds a lane.
use super::*;

impl Curves {
    pub(super) fn add_lane(
        &self,
        ui: &impl StateOwner,
        revision: ProjectRevision,
        sections: &[Section],
        shown: &Shown,
    ) -> Result<Element, Error> {
        let mut items: Vec<_> = sections
            .iter()
            .map(|section| {
                let items = self.section_items(revision, section, shown);
                MenuItem::submenu(&section.key, section.label.clone(), items)
            })
            .collect();
        if items.is_empty() {
            let text = "This track plays no instrument";
            items.push(MenuItem::new("nothing", text, |_| Ok(())).disabled());
        }
        Ok(toolbar::explained(
            "add-lane",
            Menu::new(ui, "Add lane", items)?,
            "Choose a parameter to change over time",
        ))
    }

    /// The parameters of one section. Those that a lane cannot have come last, under
    /// the reason.
    fn section_items(
        &self,
        revision: ProjectRevision,
        section: &Section,
        shown: &Shown,
    ) -> Vec<MenuItem> {
        if let Some(note) = section.note {
            return vec![MenuItem::new("note", note, |_| Ok(())).disabled()];
        }
        let mut items = Vec::new();
        // A lane for something silent can be drawn before it plays.
        let mut refused = [
            (Refusal::Shared, false, Vec::new()),
            (Refusal::Pitch, false, Vec::new()),
            (Refusal::Silent, true, Vec::new()),
            // Its clips can be given a module afterwards.
            (Refusal::Unbound, true, Vec::new()),
        ];
        for choice in &section.choices {
            let used = shown.lanes.iter().any(|lane| lane.target == choice.target);
            let item = self.target_item(revision, choice, shown.owner, used);
            let Some(refusal) = choice.refusal else {
                items.push(item);
                continue;
            };
            // Only a lane from elsewhere can have another reason.
            let group = (refused.iter_mut()).find(|(reason, ..)| *reason == refusal);
            if let Some((_, open, group)) = group {
                group.push(if *open { item } else { item.disabled() });
            }
        }
        for (refusal, _, refused) in refused {
            if refused.is_empty() {
                continue;
            }
            if !items.is_empty() {
                items.push(MenuItem::separator());
            }
            let key = format!("reason-{refusal:?}");
            items.push(MenuItem::new(key, refusal.text(), |_| Ok(())).disabled());
            items.extend(refused);
        }
        items
    }

    fn target_item(
        &self,
        revision: ProjectRevision,
        choice: &Choice,
        owner: Owner,
        used: bool,
    ) -> MenuItem {
        let (curves, target) = (self.clone(), choice.target.clone());
        let label = if used {
            format!("{} · has a lane", choice.label)
        } else {
            choice.label.clone()
        };
        MenuItem::new(&choice.key, label, move |_| {
            let before = curves.snapshot();
            let known = owner.lanes(before.document().data()).unwrap_or_default();
            if !curves.save(revision, |s| {
                owner.create(s.document().data(), target.clone())
            })? {
                return Ok(());
            }
            let after = curves.snapshot();
            let lanes = owner.lanes(after.document().data()).unwrap_or_default();
            let created = (lanes.iter())
                .find(|lane| !known.iter().any(|old| old.id == lane.id))
                .map(|lane| lane.id);
            curves.lane.set(created)
        })
        .enabled(!used)
    }
}
