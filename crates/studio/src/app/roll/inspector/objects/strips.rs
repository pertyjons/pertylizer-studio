//! Properties of an instrument track or a return.
use super::{modulators, *};
use crate::{
    app::{
        curves::bindings,
        mixer::{chain::ChainId, effects, strips::StripId},
    },
    components::toolbar,
};
use perty_project::document::{TrackMetadata, TrackPerformanceMix};
use perty_render::owned_patch::MixChannel;

impl Form {
    pub(in crate::app::roll::inspector) fn strip(
        &self,
        ui: &impl StateOwner,
        s: &ProjectSnapshot,
        id: StripId,
        desk: &Desk,
    ) -> Result<Element, Error> {
        let data = s.document().data();
        let metadata = id.metadata(s)?;
        let mut general = self.identity(ui, metadata, id);
        let mut tabs = Vec::new();
        match id {
            StripId::Track(track) => {
                general.insert(2, self.instrument(ui, data, track)?);
                let effects = self.inserts(ui, desk, data, track)?;
                tabs.push(page("effects", "Effects", effects));
            }
            StripId::Return(id) => {
                let chain = self.effects(ui, desk, ChainId::Return(id));
                tabs.push(page("effects", "Effects", vec![chain]));
            }
        }
        tabs.insert(0, page("general", "General", vec![grid(general)]));
        let mut mix = vec![self.mix(ui, id.mix(s)?, id)];
        mix.extend(modulators::list(s, id.channel(), desk));
        tabs.insert(1, page("mix", "Mix", mix));
        tabs.push(page(
            "routing",
            "Routing",
            self.sends(ui, s, id, &desk.mixer)?,
        ));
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

    /// The master has a gain and effects, and nothing else that can be set.
    pub(in crate::app::roll::inspector) fn master(
        &self,
        ui: &impl StateOwner,
        s: &ProjectSnapshot,
        desk: &Desk,
    ) -> Result<Element, Error> {
        let mut mix = vec![desk.mixer.master_page(desk.levels.clone())];
        mix.extend(modulators::list(s, MixChannel::Master, desk));
        let about = Label::new("Every track and return passes these before the gain.")
            .style(pert_ui::TextStyle::Caption)
            .overflow(pert_ui::TextOverflow::Wrap);
        let chain = ChainId::Master(s.document().data().master.id);
        let effects = self.effects(ui, desk, chain);
        let tabs = vec![
            page("mix", "Mix", mix),
            page("effects", "Effects", vec![about.key("effects-of"), effects]),
        ];
        Ok(titled(
            "Master".to_owned(),
            Tabs::new(tabs).key("music-tabs"),
            "master-inspector".to_owned(),
        ))
    }

    /// The effects of the instrument that a track plays.
    fn inserts(
        &self,
        ui: &impl StateOwner,
        desk: &Desk,
        data: &ProjectCandidate,
        id: TrackId,
    ) -> Result<Vec<Element>, Error> {
        let Some(instrument) = track(data, id)?.instrument else {
            let text = "Choose an instrument on the General page to give it effects.";
            return Ok(vec![Label::new(text).key("no-instrument")]);
        };
        let name = (data.instruments.iter())
            .find(|entry| entry.id == instrument)
            .map(|entry| entry.name.as_str())
            .ok_or("Instrument removed")?;
        let others: Vec<_> = (data.tracks.iter())
            .filter_map(|track| match track {
                Track::Instrument(track)
                    if track.id != id && track.instrument == Some(instrument) =>
                {
                    Some(track.metadata.name.as_str())
                }
                _ => None,
            })
            .collect();
        let mut about = format!("Effects of {name}.");
        if !others.is_empty() {
            about.push_str(&format!(" They are also heard on {}.", others.join(", ")));
        }
        about.push_str(" The track's volume, pan and mute come before them.");
        let about = Label::new(about)
            .style(pert_ui::TextStyle::Caption)
            .overflow(pert_ui::TextOverflow::Wrap);
        Ok(vec![
            about.key("effects-of"),
            self.effects(ui, desk, ChainId::Channel(instrument)),
        ])
    }

    fn effects(&self, ui: &impl StateOwner, desk: &Desk, chain: ChainId) -> Element {
        effects::page(
            ui,
            &desk.views,
            &desk.nav.icons,
            desk.levels.clone(),
            self.objects.revision(),
            &self.message,
            chain,
        )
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
            if form.save(|s| Ok(bindings::instrumented(s, id, *v)))? {
                form.missing(|clip| clip.track == id)
            } else {
                choice.set(initial)
            }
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
