//! What the instrument is called and how it looks.
use super::*;

pub(super) struct Identity {
    pub(super) name: Setting<String>,
    pub(super) description: Setting<String>,
    pub(super) category: Setting<InstrumentCategory>,
    pub(super) color: Setting<Color>,
    pub(super) uncolored: Setting<bool>,
}

impl Identity {
    pub(super) fn new(ui: &mut Runtime, e: &Rc<Edit>, i: &InstrumentInstance) -> Self {
        Self {
            name: Setting::new(
                ui,
                e,
                i,
                |i| i.name.clone(),
                |_, i, v| Ok(set(i, P::Name(v))),
            ),
            description: Setting::new(
                ui,
                e,
                i,
                |i| i.description.clone(),
                |_, i, v| Ok(set(i, P::Description(v))),
            ),
            category: Setting::new(
                ui,
                e,
                i,
                |i| i.category,
                |_, i, v| Ok(set(i, P::Category(v))),
            ),
            color: Setting::new(
                ui,
                e,
                i,
                |i| {
                    let [r, g, b, a] = i.color.map_or(UNCOLORED, ProjectColor::as_rgba);
                    Color::from_srgb8(r, g, b, a)
                },
                |_, i, v| Ok(set(i, P::Color(Some(ProjectColor::new(v.to_srgb8()))))),
            ),
            uncolored: Setting::new(
                ui,
                e,
                i,
                |i| i.color.is_none(),
                |_, i, _| Ok(set(i, P::Color(None))),
            ),
        }
    }

    /// The controls in the order they follow the project.
    pub(super) fn controls(&self) -> [&dyn Follow; 5] {
        [
            &self.name,
            &self.description,
            &self.category,
            &self.color,
            &self.uncolored,
        ]
    }
}
