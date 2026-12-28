use super::*;

pub(super) fn group(key: &str, title: &'static str, rows: Vec<Element>) -> Element {
    let rows = std::iter::once(Label::new(title).key("title")).chain(rows);
    Group::new(Column::new(rows).gap(4).align(Align::Stretch).key("rows"))
        .padding(5)
        .key(key.to_owned())
}
pub(super) fn hint(key: &str, text: &'static str) -> Element {
    Label::new(text)
        .style(TextStyle::Caption)
        .key(key.to_owned())
}
pub(super) fn line(
    key: &str,
    label: &'static str,
    value: Signal<String>,
) -> Result<Element, Error> {
    Ok(Grid::new(
        [Track::fixed(78.into()), Track::weighted(1.)?],
        [
            Label::new(label).key(format!("{key}-title")),
            named(label, TextField::new(value).key(key.to_owned())),
        ],
    )?
    .align(Align::Stretch)
    .key(format!("{key}-row")))
}

impl State {
    fn play(
        &self,
        editor: &Editor,
        settings: SampleZoneSettings,
        shape: PcmShape,
        repeat: bool,
    ) -> Result<(), Error> {
        let region = self.selected()?;
        let root = settings.root_key();
        let looping = repeat.then(|| SampleLoop::new(region, SampleFrameLength::new(0)));
        let defaults = SampleDefaults::new(Some(root), Some(region), looping)?;
        editor.listen(Preview::new(
            self.id,
            library::settings(defaults, shape)?,
            root,
        ))
    }
}

impl Editor {
    pub(super) fn wave_toolbar(
        self: &Rc<Self>,
        state: &State,
        settings: SampleZoneSettings,
        shape: PcmShape,
    ) -> Vec<Element> {
        let play = state.clone();
        let repeat = state.clone();
        let plus = state.clone();
        let minus = state.clone();
        let fit = state.clone();
        vec![
            toolbar::primary(
                "wave-play",
                Icon::PlayArrow,
                "Play selection",
                "Play the selected frames once",
                self.run(move |e, _| play.play(e, settings, shape, false)),
            ),
            toolbar::primary(
                "wave-repeat",
                Icon::Repeat,
                "Loop selection",
                "Repeat the selection until Stop",
                self.run(move |e, _| repeat.play(e, settings, shape, true)),
            ),
            toolbar::action(
                "wave-out",
                Icon::Remove,
                "Zoom out",
                "Show more time around the selection",
                true,
                self.run(move |_, _| minus.zoom(false)),
            ),
            self.button("wave-fit", "Fit", "Show the entire sample", move |_, _| {
                fit.view(fit.full)
            }),
            toolbar::action(
                "wave-in",
                Icon::Add,
                "Zoom in",
                "Zoom toward the middle of the selection",
                true,
                self.run(move |_, _| plus.zoom(true)),
            ),
        ]
    }

    pub(super) fn selection_group(
        self: &Rc<Self>,
        state: &State,
        settings: SampleZoneSettings,
        shape: PcmShape,
    ) -> Result<Element, Error> {
        let range = &state.range;
        let play = state.clone();
        let all = state.clone();
        let length = ReadSignal::combine((&range.start, &range.end), move |(start, end)| {
            match (start.parse::<u64>(), end.parse::<u64>()) {
                (Ok(a), Ok(b)) if a < b && b <= shape.frames().as_u64() => {
                    format!("Length   {} frames", b - a)
                }
                _ => "Invalid range".to_owned(),
            }
        })?;
        Ok(group(
            "selection-group",
            "Selection",
            vec![
                Label::new(length)
                    .style(TextStyle::Caption)
                    .key("selection-length"),
                line("crop-start", "Start", range.start.clone())?,
                line("crop-end", "End (excl.)", range.end.clone())?,
                Grid::new(
                    [Track::weighted(1.)?, Track::fixed(88.into())],
                    [
                        self.button(
                            "preview-range",
                            "Audition range",
                            "Play the selected frames once",
                            move |e, _| play.play(e, settings, shape, false),
                        ),
                        self.button(
                            "select-all",
                            "Select all",
                            "Select and fit the whole sample",
                            move |_, _| {
                                all.range.show(all.full)?;
                                all.view(all.full)
                            },
                        ),
                    ],
                )?
                .gap(4)
                .align(Align::Stretch)
                .key("selection-actions"),
                self.snap_button(state.id, range.clone()),
            ],
        ))
    }

    pub(super) fn process_group(self: &Rc<Self>, state: &State) -> Result<Element, Error> {
        let actions = Grid::new(
            [Track::weighted(1.)?; 3],
            self.processing(state.id, &state.range),
        )?
        .gap(4)
        .align(Align::Stretch)
        .key("operations");
        Ok(group(
            "process-group",
            "Process",
            vec![
                hint("process-title", "Creates a new sample and map."),
                actions,
            ],
        ))
    }

    pub(super) fn loop_group(
        self: &Rc<Self>,
        ui: &Runtime,
        state: &State,
        settings: SampleZoneSettings,
        defaults: SampleDefaults,
        root: Signal<String>,
    ) -> Result<(Element, LoopFields), Error> {
        let current = defaults.loop_region();
        let region = current.map_or(settings.region(), SampleLoop::region);
        let fields = LoopFields {
            bounds: RangeFields {
                start: ui.signal(region.start().as_u64().to_string()),
                end: ui.signal(region.end().as_u64().to_string()),
            },
            fade: ui.signal(current.map_or(0, |l| l.crossfade().as_u64()).to_string()),
        };
        let mut rows = vec![
            hint("fade-hint", "Frames · use 0 fade for ping-pong"),
            Grid::new(
                [
                    Track::fixed(36.into()),
                    Track::weighted(1.)?,
                    Track::fixed(32.into()),
                    Track::weighted(1.)?,
                ],
                [
                    Label::new("Start").key("start-title"),
                    named(
                        "Loop start",
                        TextField::new(fields.bounds.start.clone()).key("start"),
                    ),
                    Label::new("End").key("end-title"),
                    named(
                        "Loop end",
                        TextField::new(fields.bounds.end.clone()).key("end"),
                    ),
                ],
            )?
            .gap(4)
            .align(Align::Stretch)
            .key("loop-bounds"),
            line("loop-fade", "Crossfade", fields.fade.clone())?,
        ];
        let mut actions = Vec::new();
        self.loop_tools(
            &mut actions,
            state.id,
            state.range.clone(),
            fields.clone(),
            None,
        );
        let id = state.id;
        for (key, label, help, enable) in [
            (
                "apply-loop",
                "Apply root + loop",
                "Save root key and loop defaults for new zones",
                true,
            ),
            (
                "disable-loop",
                "Apply root · no loop",
                "Save the root and turn off the default loop",
                false,
            ),
        ] {
            let fields = fields.clone();
            let root = root.clone();
            actions.push(self.button(key, label, help, move |e, _| {
                let text = root.get()?;
                let note = if text.is_empty() {
                    None
                } else {
                    Some(MidiNote::new(text.parse()?)?)
                };
                let looping = enable.then(|| fields.read(settings.region())).transpose()?;
                e.owner
                    .borrow_mut()
                    .apply(ProjectOperation::SetSampleDefaults {
                        sample: id,
                        defaults: SampleDefaults::new(note, defaults.crop(), looping)?,
                    })
            }));
        }
        rows.push(
            Grid::new([Track::weighted(1.)?, Track::weighted(1.24)?], actions)?
                .gap(4)
                .align(Align::Stretch)
                .key("loop-actions"),
        );
        Ok((group("loop-group", "Loop", rows), fields))
    }
}

impl Editor {
    fn processing(self: &Rc<Self>, id: SampleId, range: &RangeFields) -> Vec<Element> {
        use process::Edit;
        let mut rows = Vec::new();
        for (key, edit, help) in [
            ("crop", Edit::Crop, "Copy only the selected frames"),
            (
                "normalize",
                Edit::Normalize,
                "Set the highest channel peak to −1 dBFS with a shared gain",
            ),
            (
                "trim",
                Edit::Trim,
                "Remove leading and trailing frames below −60 dBFS",
            ),
            (
                "reverse",
                Edit::Reverse,
                "Reverse frame order while keeping channels together",
            ),
            (
                "fade-in",
                Edit::FadeIn,
                "Fade linearly from silence across the range",
            ),
            (
                "fade-out",
                Edit::FadeOut,
                "Fade linearly to silence across the range",
            ),
            ("invert", Edit::Invert, "Invert polarity on every channel"),
            ("mono", Edit::Mono, "Average all channels into one"),
            (
                "remove-dc",
                Edit::RemoveDc,
                "Remove the DC offset from each channel separately",
            ),
            (
                "de-click",
                Edit::DeClick,
                "Fade both edges over up to 2 ms to reduce clicks",
            ),
            (
                "extract-left",
                Edit::Left,
                "Copy the left channel of a stereo sample to mono",
            ),
            (
                "extract-right",
                Edit::Right,
                "Copy the right channel of a stereo sample to mono",
            ),
        ] {
            let range = range.clone();
            let label = match edit {
                Edit::Invert => "Invert",
                Edit::RemoveDc => "Zero DC",
                Edit::Left => "Left only",
                Edit::Right => "Right only",
                _ => edit.label(),
            };
            rows.push(self.button(key, label, help, move |e, snap| {
                e.import(edit.operation(snap, id, range.read()?)?)
            }));
        }
        rows
    }
}
