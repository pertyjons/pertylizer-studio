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
        if shown.lane().is_some() && !matches!(shown.owner, Owner::Pattern(_)) {
            let project = shown.owner != Owner::Project;
            let scope = self.project.clone();
            let label = if project {
                "Master & returns"
            } else {
                "Track lanes"
            };
            items.push(MenuItem::separator());
            items.push(MenuItem::new("scope", label, move |_| scope.set(project)));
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
        let (offered, kept): (Vec<_>, Vec<_>) =
            (section.choices.iter()).partition(|choice| choice.refusal.is_none());
        let mut items = self.choice_items(revision, &offered, shown, true);
        for (refusal, open) in [
            (Refusal::Pitch, false),
            // A lane for something silent can be drawn before it plays.
            (Refusal::Silent, true),
            // Its clips can be given a module afterwards.
            (Refusal::Unbound, true),
        ] {
            // Only a lane from elsewhere can have another reason.
            let refused: Vec<_> = (kept.iter().copied())
                .filter(|choice| choice.refusal == Some(refusal))
                .collect();
            if refused.is_empty() {
                continue;
            }
            if !items.is_empty() {
                items.push(MenuItem::separator());
            }
            let key = format!("reason-{refusal:?}");
            items.push(MenuItem::new(key, refusal.text(), |_| Ok(())).disabled());
            items.extend(self.choice_items(revision, &refused, shown, open));
        }
        items
    }

    /// An item for each choice. Those of one entry of a list share a submenu.
    fn choice_items(
        &self,
        revision: ProjectRevision,
        choices: &[&Choice],
        shown: &Shown,
        open: bool,
    ) -> Vec<MenuItem> {
        let mut items = Vec::new();
        for group in choices.chunk_by(|a, b| a.group.is_some() && a.group == b.group) {
            let members = group.iter().map(|choice| {
                let used = shown.lanes.iter().any(|lane| lane.target == choice.target);
                let item = self.target_item(revision, choice, shown.owner, used);
                if open { item } else { item.disabled() }
            });
            match group {
                [first, ..] if let Some(name) = &first.group => items.push(MenuItem::submenu(
                    format!("{}-group", first.key),
                    name.clone(),
                    members.collect(),
                )),
                _ => items.extend(members),
            }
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
        MenuItem::new(&choice.key, label, move |cx| {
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
            curves.open(cx, created)
        })
        .enabled(!used)
    }
}
