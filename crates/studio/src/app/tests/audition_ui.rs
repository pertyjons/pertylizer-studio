mod active_instrument;
mod cutoff;
mod held_keys;
mod interval_grid;
mod linked_clips;
mod looping;
mod meter;
mod mixer;
mod module_inspector;
mod music;
mod note_labs;
mod phrase_edits;
mod removals;
mod sections;
mod settings;
mod song_playback;
mod tempo;
use super::*;
use crate::{document::app_error, song::Song};
use std::time::{Duration, Instant};

struct Lab {
    ui: Runtime,
    session: Rc<Session>,
    root: WidgetId,
    commands: commands::Commands,
}
impl Lab {
    fn open(connected: bool) -> Result<Self, Box<dyn std::error::Error>> {
        let mut song = Song::connection_lab().map_err(app_error)?;
        if connected {
            let cable = song.case.take().ok_or("cable")?.cable;
            song.connect(cable).map_err(app_error)?;
        }
        Self::mount(song)
    }

    fn mount(song: Song) -> Result<Self, Box<dyn std::error::Error>> {
        Self::mount_at(song, None)
    }

    fn mount_at(song: Song, path: Option<PathBuf>) -> Result<Self, Box<dyn std::error::Error>> {
        let mut ui = crate::test_runtime();
        ui.set_viewport(Viewport::new(1280., 820., 1.)?)?;
        let commands = commands::Commands::new(&mut ui)?;
        let root = mount_with_commands(
            &mut ui,
            Rc::new(std::cell::RefCell::new(song)),
            path,
            None,
            "test".into(),
            commands.clone(),
            None,
        )?;
        Driver::new(&mut ui).settle()?;
        let session = commands.session()?;
        Ok(Self {
            ui,
            session,
            root,
            commands,
        })
    }
    fn click(&mut self, key: &str) -> TestResult {
        let button = self.ui.find_descendant(&self.root, key)?.ok_or("control")?;
        unfold(&mut self.ui, &button)?;
        Driver::new(&mut self.ui).click(&button)?;
        Driver::new(&mut self.ui).settle()?;
        Ok(())
    }
    /// Chooses Piano Roll or Tracker in an editor's toolbar.
    fn edit_as(&mut self, editor: &str, name: &str) -> TestResult {
        let key = format!("{editor}-editors");
        let choice = self
            .ui
            .find_descendant(&self.root, &key)?
            .ok_or("editors")?;
        let mut driver = Driver::new(&mut self.ui);
        let items = driver.semantics(&choice)?.items;
        let segment = items
            .into_iter()
            .find(|item| item.name.as_deref() == Some(name));
        let [x, y, w, h] = segment.and_then(|item| item.bounds).ok_or("segment")?;
        driver.click_at(pert_ui::Rect::new(x, y, w, h)?.center())?;
        driver.settle()?;
        Ok(())
    }
    fn press(&mut self) -> TestResult {
        let keys = self
            .ui
            .find_descendant(&self.root, "piano-keys")?
            .ok_or("keyboard")?;
        let r = self.ui.bounds(&keys)?.ok_or("bounds")?;
        let keyboard = ui_pilot::inspect(&self.ui, &keys)?;
        let Some(pert_ui::InspectValue::List(notes)) =
            keyboard.details.properties.get("white_keys_midi")
        else {
            return Err("Missing keyboard notes".into());
        };
        let index = notes
            .iter()
            .position(|note| *note == pert_ui::InspectValue::Number(69.))
            .ok_or("A4 is off screen")?;
        let fraction =
            (f32::from(u16::try_from(index)?) + 0.5) / f32::from(u16::try_from(notes.len())?);
        let point = Point::new(r.x() + fraction * r.width(), r.y() + r.height() * 0.8)?;
        pointer(
            &mut self.ui,
            point,
            PointerKind::Press(PointerButton::Primary),
        )?;
        assert_eq!(self.session.audition.held().ok_or("held")?.1.as_u8(), 69);
        Ok(())
    }
    fn up(&mut self) -> TestResult {
        pointer(
            &mut self.ui,
            Point::new(20., 20.)?,
            PointerKind::Release(PointerButton::Primary),
        )
    }
    fn wait(&mut self, text: &str) -> TestResult {
        self.wait_for(text, |_, status| status.contains(text))
    }
    /// Waits until the sound follows the project as it is now.
    fn wait_settings(&mut self) -> TestResult {
        let revision = self.revision().ordinal().as_u64();
        self.wait(&format!("Settings · revision {revision}"))
    }
    fn wait_for(&mut self, text: &str, ready: impl Fn(&Session, &str) -> bool) -> TestResult {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            Driver::new(&mut self.ui).settle()?;
            let status = self.session.audition.status().get()?;
            if ready(&self.session, &status.to_string()) {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(format!("waiting for {text}, got {status}").into());
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    fn latch(&mut self) -> TestResult {
        self.click("keyboard-hold")?;
        self.press()?;
        self.up()?;
        self.wait("Rendering")?;
        assert!(self.session.audition.held().is_some());
        Ok(())
    }
    fn stopped(&self) -> TestResult {
        assert_eq!(self.session.audition.held(), None);
        assert!(!self.session.audition.hold().get()?);
        Ok(())
    }
}

fn replace_document(lab: &mut Lab) -> TestResult {
    let close = lab
        .session
        .owner
        .borrow()
        .core
        .close_intent()
        .map_err(app_error)?;
    let next = Song::connection_lab().map_err(app_error)?;
    mount_with_commands(
        &mut lab.ui,
        Rc::new(std::cell::RefCell::new(next)),
        None,
        None,
        "replacement".into(),
        lab.commands.clone(),
        Some((&lab.root, close)),
    )?;
    Driver::new(&mut lab.ui).settle()?;
    Ok(())
}

impl Lab {
    fn cutoff(&self, value: &str) -> TestResult {
        let mut song = self.session.owner.borrow_mut();
        let revision = song.core.snapshot().revision();
        song.write_field_json(
            revision.expected(),
            perty_project::identity::NodeId::try_from(43)?,
            "/cutoff",
            value,
        )
        .map_err(app_error)?;
        Ok(())
    }
}

impl Lab {
    fn drag_cutoff(&mut self, offset: f32) -> Result<Point, Box<dyn std::error::Error>> {
        let card = self
            .ui
            .find_descendant(&self.root, "node-43")?
            .ok_or("filter")?;
        let knob = within(&self.ui, &card, "cutoff", "knob")?.ok_or("knob")?;
        let r = self.ui.bounds(&knob)?.ok_or("bounds")?;
        let start = r.center();
        let end = start.offset(0., offset)?;
        pointer(
            &mut self.ui,
            start,
            PointerKind::Press(PointerButton::Primary),
        )?;
        pointer(&mut self.ui, end, PointerKind::Move)?;
        self.wait("preview · Node")?;
        Ok(end)
    }

    fn revision(&self) -> perty_project::authoring::revision::ProjectRevision {
        self.session.owner.borrow().core.snapshot().revision()
    }
}

impl Lab {
    fn snapshot(&self) -> perty_project::authoring::revision::ProjectSnapshot {
        self.session.owner.borrow().core.snapshot()
    }

    fn history(&mut self, chord: pert_ui::KeyChord) -> TestResult {
        let before = self.revision();
        let mut driver = Driver::new(&mut self.ui);
        driver.chord(chord, KeyCode::KeyZ)?;
        driver.settle()?;
        assert_ne!(
            self.revision(),
            before,
            "{}",
            self.session.nav.status.get()?
        );
        Ok(())
    }

    fn audio(&self) -> Result<Vec<f32>, Box<dyn std::error::Error>> {
        let mut voice = crate::audition_tests::prepare(&self.snapshot()).map_err(app_error)?;
        let mut pcm = vec![0.; 4096];
        voice.press()?;
        for block in pcm.as_chunks_mut::<512>().0 {
            voice.render(block)?;
        }
        assert!(pcm.iter().any(|v| v.abs() > 0.001));
        Ok(pcm)
    }
}

fn arranged_audio(lab: &Lab) -> Result<Vec<u8>, crate::document::Error> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("song.ptz.zip");
    crate::audition_tests::save_fixture(&lab.snapshot(), &path)?;
    let output = dir.path().join("song.wav");
    crate::cli::render_file(
        &path,
        &output,
        perty_core::units::DeviceSampleRate::DVD_QUALITY,
        perty_project::automation::SongTick::new(4 * crate::app::phrase::BAR.as_u64()),
    )?;
    let bytes = std::fs::read(output)?;
    wav_pcm(&bytes)
}

fn wav_pcm(bytes: &[u8]) -> Result<Vec<u8>, crate::document::Error> {
    // The Studio export uses a 40-byte WAVEFORMATEXTENSIBLE fmt chunk.
    let (header, pcm) = bytes.split_at_checked(68).ok_or("short WAV")?;
    assert_eq!(&header[..4], b"RIFF");
    assert_eq!(&header[8..16], b"WAVEfmt ");
    assert_eq!(&header[16..20], &40u32.to_le_bytes());
    assert_eq!(&header[20..24], &[0xfe, 0xff, 2, 0]);
    assert_eq!(&header[24..28], &48000u32.to_le_bytes());
    assert_eq!(&header[32..36], &[8, 0, 32, 0]);
    assert_eq!(
        &header[44..60],
        &[3, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113]
    );
    assert_eq!(&header[60..64], b"data");
    assert_eq!(&header[64..68], &u32::try_from(pcm.len())?.to_le_bytes());
    Ok(pcm.to_vec())
}
