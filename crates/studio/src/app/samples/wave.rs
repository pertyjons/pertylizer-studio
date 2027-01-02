//! Waveform and its editable, non-persisted view of the current selection.
mod controls;
mod plot;
use super::*;
use fields::RangeFields;
use loops::LoopFields;
use pert_ui::{
    Align, Grid, Group, ScrollAxes, SplitAxis, SplitPane, SplitSizing, TextStyle, Track,
};
use pert_ui_extras::plot::{PlotData, PlotSeriesId};
use perty_project::assets::CanonicalAssetLease;
use perty_project::assets::PcmShape;

#[derive(Clone)]
pub(super) struct State {
    id: SampleId,
    range: RangeFields,
    window: Signal<(SampleRegion, PlotData)>,
    pcm: CanonicalAssetLease,
    series: PlotSeriesId,
    overview: PlotData,
    full: SampleRegion,
}

impl State {
    fn new(
        ui: &Runtime,
        id: SampleId,
        region: SampleRegion,
        shape: PcmShape,
        pcm: CanonicalAssetLease,
    ) -> Result<Self, Error> {
        let full = SampleRegion::new(
            SampleFrame::new(0),
            SampleFrame::new(shape.frames().as_u64()),
        )?;
        let series = PlotSeriesId::new();
        let data = plot::data(&pcm, full, &series)?;
        Ok(Self {
            id,
            range: RangeFields {
                start: ui.signal(region.start().as_u64().to_string()),
                end: ui.signal(region.end().as_u64().to_string()),
            },
            overview: data.clone(),
            window: ui.signal((full, data)),
            full,
            pcm,
            series,
        })
    }

    fn selected(&self) -> Result<SampleRegion, Error> {
        let range = self
            .range
            .read()
            .map_err(|_| "Enter whole frames with Start before End")?;
        if !self.full.contains(range) {
            return Err("End exceeds the sample length".into());
        }
        Ok(range)
    }

    fn view(&self, window: SampleRegion) -> Result<(), Error> {
        if self.window.get()?.0 != window {
            self.window
                .set((window, plot::data(&self.pcm, window, &self.series)?))?;
        }
        Ok(())
    }
    fn zoom(&self, inward: bool) -> Result<(), Error> {
        let selected = self.selected()?;
        let current = self.window.get()?.0.length().as_u64();
        let limit = self.full.length().as_u64();
        let length = if inward {
            current.div_ceil(2)
        } else {
            current.saturating_mul(2).min(limit)
        };
        let mid = selected.start().as_u64().midpoint(selected.end().as_u64());
        let start = mid.saturating_sub(length / 2).min(limit - length);
        self.view(SampleRegion::new(
            SampleFrame::new(start),
            SampleFrame::new(start + length),
        )?)?;
        Ok(())
    }
}

impl Editor {
    pub(super) fn waveform(
        self: &Rc<Self>,
        ui: &Runtime,
        snap: &ProjectSnapshot,
        s: &SampleAsset,
        tools: &mut Actions,
    ) -> Result<Element, Error> {
        let pcm = snap.assets().lease(s.pcm(), AssetEncoding::PcmF32LeV1)?;
        let shape = pcm.asset().pcm_shape().ok_or("Missing PCM")?;
        let defaults = s.defaults();
        let settings = library::settings(defaults, shape)?;
        let id = s.id();
        let state = match self.wave_state.borrow().as_ref() {
            Some(state) if state.id == id && state.pcm.asset().id() == pcm.asset().id() => {
                state.clone()
            }
            _ => State::new(ui, id, settings.region(), shape, pcm)?,
        };
        self.wave_state.replace(Some(state.clone()));
        let mut defaults_rows = vec![
            Label::new(format!(
                "{} Hz · {} ch\n{} frames · {:.3} s",
                shape.rate().as_device_rate().as_u32(),
                shape.channels().as_u32(),
                shape.frames().as_u64(),
                browser::catalog::duration(shape)
            ))
            .style(TextStyle::Caption)
            .key("format"),
        ];
        let root = ui.signal(
            defaults
                .root_key()
                .map(|n| n.as_u8().to_string())
                .unwrap_or_default(),
        );
        defaults_rows.push(controls::line("root", "Root · MIDI", root.clone())?);
        defaults_rows.push(controls::hint("hint", "Used by new zones"));
        self.zone_links(snap, id, &mut defaults_rows);
        let (loop_group, fields) = self.loop_group(ui, &state, settings, defaults, root)?;
        let groups = [
            self.selection_group(&state, settings, shape)?,
            self.process_group(&state)?,
            loop_group,
            controls::group("defaults", "Defaults", defaults_rows),
        ];
        let grid = Grid::new(
            [
                Track::weighted(192.)?,
                Track::weighted(241.)?,
                Track::weighted(481.)?,
                Track::weighted(137.)?,
            ],
            groups,
        )?
        .align(Align::Stretch)
        .gap(4)
        .key("wave-groups");
        let body_content: Element = if self
            .slice_draft
            .get()?
            .is_some_and(|draft| draft.sample() == id)
        {
            Column::new([self.slice_marker_bar(id), grid])
                .gap(6)
                .align(Align::Stretch)
                .key("wave-groups-with-slices")
        } else {
            grid
        };
        let body = Container::new(body_content)
            .padding(4)
            .size_limits(pert_ui::SizeLimits::at_least(pert_ui::Size::from([980, 0])))
            .key("wave-controls");
        let scroll = ScrollArea::new(body)
            .axes(ScrollAxes::Both)
            .key("wave-scroll");
        tools.waveform = self.wave_toolbar(&state, settings, shape);
        let top = plot::wave(
            self.clone(),
            s,
            state,
            fields.bounds,
            shape,
            self.playback.sample_head(),
        )?;
        tools.analyze = Some(self.analyze(
            "Analyze sample",
            "Open Analyze with the whole unprocessed sample",
            move || Ok(AnalysisSource::Raw(id)),
        ));
        tools.controls.push(toolbar::primary(
            "listen",
            Icon::PlayArrow,
            "Audition",
            "Play the sample at its root key",
            self.run(move |e, _| e.listen(Preview::new(id, settings, settings.root_key()))),
        ));
        Ok(SplitPane::new(SplitAxis::TopBottom, top, scroll)
            .sizing(SplitSizing::CONTENT_SECOND)
            .key("wave-split"))
    }

    fn zone_links(self: &Rc<Self>, snap: &ProjectSnapshot, id: SampleId, rows: &mut Vec<Element>) {
        let mut used = false;
        for map in snap.document().data().sampling.maps() {
            for zone in map.zones().iter().filter(|z| z.sample() == id) {
                used = true;
                rows.push(self.select(
                    &format!("used-{}-{}", map.id().as_u64(), zone.id().as_u64()),
                    format!("Zone #{}", zone.id().as_u64()),
                    format!("Open {} at this zone", map.name()),
                    Selection {
                        mapping: true,
                        empty_hit: false,
                        map: Some(map.id()),
                        zone: Some(zone.id()),
                        sample: Some(id),
                    },
                ));
            }
        }
        if !used {
            rows.push(Label::new("No sample maps use this sample").key("unmapped"));
        }
    }
}
