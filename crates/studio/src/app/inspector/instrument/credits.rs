//! The patch's own description and author.
use super::*;

pub(super) struct Credits {
    pub(super) patch_name: Setting<String>,
    pub(super) patch_version: Setting<String>,
    pub(super) patch_author: Setting<String>,
    pub(super) patch_tags: Setting<String>,
    pub(super) patch_description: Setting<String>,
    pub(super) patch_notes: Setting<String>,
}

impl Credits {
    pub(super) fn new(ui: &mut Runtime, e: &Rc<Edit>, i: &InstrumentInstance) -> Self {
        Self {
            patch_name: Setting::new(
                ui,
                e,
                i,
                |i| i.patch.metadata.name.clone(),
                |_, i, v| Ok(credit(i, |m| m.name = v)),
            ),
            patch_version: Setting::new(
                ui,
                e,
                i,
                |i| i.patch.metadata.version.clone(),
                |_, i, v| Ok(credit(i, |m| m.version = v)),
            ),
            patch_author: Setting::new(
                ui,
                e,
                i,
                |i| {
                    let author = i.patch.metadata.author.as_ref();
                    author.map(|a| a.name.clone()).unwrap_or_default()
                },
                |_, i, v| {
                    Ok(credit(i, |m| match &mut m.author {
                        Some(author) => author.name = v,
                        None => {
                            m.author = Some(Author {
                                name: v,
                                email: String::new(),
                                website: String::new(),
                                license: String::new(),
                            });
                        }
                    }))
                },
            ),
            patch_tags: Setting::new(
                ui,
                e,
                i,
                |i| i.patch.metadata.tags.join(", "),
                |_, i, v| Ok(credit(i, |m| m.tags = tags(&v))),
            ),
            patch_description: Setting::new(
                ui,
                e,
                i,
                |i| i.patch.metadata.description.clone().unwrap_or_default(),
                |_, i, v| Ok(credit(i, |m| m.description = optional(v))),
            ),
            patch_notes: Setting::new(
                ui,
                e,
                i,
                |i| i.patch.metadata.notes.clone().unwrap_or_default(),
                |_, i, v| Ok(credit(i, |m| m.notes = optional(v))),
            ),
        }
    }

    /// The controls in the order they follow the project.
    pub(super) fn controls(&self) -> [&dyn Follow; 6] {
        [
            &self.patch_name,
            &self.patch_version,
            &self.patch_author,
            &self.patch_tags,
            &self.patch_description,
            &self.patch_notes,
        ]
    }
}
