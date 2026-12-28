//! Properties of an instrument track or a return.
use super::*;
use crate::{
    app::mixer::strips::{StripId, bus},
    components::toolbar,
};
use perty_project::{
    authoring::presentation::module_type,
    document::{ReturnBus, TrackMetadata, TrackPerformanceMix},
};

impl Form {
    pub(in crate::app::roll::inspector) fn strip(
        &self,
        ui: &impl StateOwner,
        s: &ProjectSnapshot,
        id: StripId,
        mixer: &std::rc::Rc<crate::app::mixer::Mixer>,
    ) -> Result<Element, Error> {
        let data = s.document().data();
        let metadata = id.metadata(s)?;
        let mut general = self.identity(ui, metadata, id);
        let mut tabs = Vec::new();
        match id {
            StripId::Track(track) => general.insert(2, self.instrument(ui, data, track)?),
            StripId::Return(id) => tabs.push(page("effects", "Effects", effects(bus(data, id)?)?)),
        }
        tabs.insert(0, page("general", "General", vec![grid(general)]));
        tabs.insert(1, page("mix", "Mix", vec![self.mix(ui, id.mix(s)?, id)]));
        tabs.push(page("routing", "Routing", self.sends(ui, s, id, mixer)?));
        let kind = if matches!(id, StripId::Track(_)) {
            "Track"
        } else {
            "Return"
        };
        Ok(titled(
            format!("{kind} · {}", metadata.name),
            Tabs::new(tabs).key("music-tabs"),
            format!("{}-inspector-{}", id.noun(), id.number()),
        ))
    }

    fn instrument(
        &self,
        ui: &impl StateOwner,
        data: &ProjectCandidate,
        id: TrackId,
    ) -> Result<Property, Error> {
        let form = self.clone();
        let initial = track(data, id)?.instrument;
        let choice = ui.signal(initial);
        let selector = pert_ui::Select::new(
            ui,
            choice.clone(),
            data.instruments
                .iter()
                .map(|i| pert_ui::Choice::new(Some(i.id), i.name.clone())),
        )?
        .on_change(move |_, v| {
            if !form.save(|_| {
                Ok(vec![Op::Track(TrackEdit::BindInstrument {
                    track: id,
                    instrument: *v,
                })])
            })? {
                choice.set(initial)?;
            }
            Ok(())
        });
        Ok(Property::new(
            "instrument",
            "Instrument",
            toolbar::explained(
                "music-instrument",
                selector,
                "Instrument that plays the track",
            ),
        ))
    }

    fn identity(
        &self,
        ui: &impl StateOwner,
        metadata: &TrackMetadata,
        id: StripId,
    ) -> Vec<Property> {
        let [r, g, b, a] = metadata.color.as_rgba();
        let initial = pert_ui::Color::from_srgb8(r, g, b, a);
        let color = ui.signal(initial);
        let form = self.clone();
        let picker = pert_ui::ColorPicker::new(color.clone())
            .name("Color")
            .on_change(move |_, v| {
                if !form.save(|s| {
                    let mut metadata = id.metadata(s)?.clone();
                    metadata.color = perty_project::values::ProjectColor::new(v.to_srgb8());
                    Ok(vec![id.set_metadata(metadata)])
                })? {
                    color.set(initial)?;
                }
                Ok(())
            });
        vec![
            self.text(
                ui,
                "track-name",
                "Name",
                metadata.name.clone(),
                move |s, v| {
                    let mut metadata = id.metadata(s)?.clone();
                    metadata.name = v.to_owned();
                    Ok(vec![id.set_metadata(metadata)])
                },
            ),
            self.text(
                ui,
                "description",
                "Description",
                metadata.description.clone(),
                move |s, v| {
                    let mut metadata = id.metadata(s)?.clone();
                    metadata.description = v.to_owned();
                    Ok(vec![id.set_metadata(metadata)])
                },
            ),
            Property::new(
                "color",
                "Color",
                toolbar::explained("music-color", picker.into_popover(), "Choose the color"),
            ),
        ]
    }

    fn mix(&self, ui: &impl StateOwner, mix: &TrackPerformanceMix, id: StripId) -> Element {
        grid([
            self.text(
                ui,
                "volume",
                "Volume (0–1)",
                shown(mix.volume.as_normalized().as_f32()),
                move |s, v| {
                    let mut mix = id.mix(s)?.clone();
                    mix.volume = UnitValue::try_from(v.trim().parse::<f32>()?)?;
                    Ok(vec![id.set_mix(mix)])
                },
            ),
            self.text(
                ui,
                "pan",
                "Pan (−1 to 1)",
                shown(mix.pan.as_f32()),
                move |s, v| {
                    let mut mix = id.mix(s)?.clone();
                    mix.pan = Pan::try_from(v.trim().parse::<f32>()?)?;
                    Ok(vec![id.set_mix(mix)])
                },
            ),
            self.toggle(
                ui,
                "mute",
                "Silence this strip",
                "Mute",
                mix.mute,
                move |s, v| {
                    let mut mix = id.mix(s)?.clone();
                    mix.mute = v;
                    Ok(vec![id.set_mix(mix)])
                },
            ),
        ])
    }
}

/// A mix value without the digits that single precision adds, 0.02 rather
/// than 0.01999998.
fn shown(value: f32) -> String {
    ((f64::from(value) * 10_000.).round() / 10_000.).to_string()
}

/// The effects in the order the sound passes them.
fn effects(bus: &ReturnBus) -> Result<Vec<Element>, Error> {
    let mut rows = Vec::new();
    for id in &bus.effect_order {
        if let Some(node) = bus.effects.nodes.iter().find(|node| node.id == *id) {
            let name = module_type(&node.definition)?.map_or("Effect", |module| module.name);
            rows.push(Label::new(name).key(format!("effect-{}", id.as_u64())));
        }
    }
    if rows.is_empty() {
        rows.push(Label::new("No effects. The sound passes unchanged.").key("no-effects"));
    }
    Ok(rows)
}
