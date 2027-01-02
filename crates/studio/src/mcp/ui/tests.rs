//! The tools against a mounted lab, without a window or a transport.
use super::*;
use pert_ui::{Viewport, host::HostIntegration};
use pert_ui_mcp::ToolError;
use serde_json::{Value, json};
use std::time::Instant;

mod aborts;
mod panels;
mod tools_of_studio;
mod tracker;

type Checked<T = ()> = Result<T, Box<dyn std::error::Error>>;

struct Lab {
    ui: Runtime,
    host: ToolHost,
    session: Arc<ToolSession>,
    app: Automation,
    images: Images,
    _folder: tempfile::TempDir,
}

impl Lab {
    fn new() -> Checked<Self> {
        let song = crate::app::tracker_lab().map_err(|e| e as Box<dyn std::error::Error>)?;
        Self::open(song, true)
    }

    fn open(song: crate::song::Song, tracker: bool) -> Checked<Self> {
        let mut ui = crate::test_runtime();
        ui.set_viewport(Viewport::new(1280., 820., 1.)?)?;
        let view = if tracker {
            crate::app::FirstView::Tracker
        } else {
            crate::app::FirstView::Patch
        };
        let (app, _) = crate::app::mount_automated(&mut ui, song, None, view)?;
        ui.flush_windows(ui.now())?;
        let folder = tempfile::tempdir()?;
        let images = Images::create_in(folder.path()).map_err(|e| e.to_string())?;
        let host = offer(&mut ui, &app, HostKind::Headless, &images)?;
        let session = admit(&host)?;
        Ok(Self {
            ui,
            host,
            session,
            app,
            images,
            _folder: folder,
        })
    }

    /// Calls a tool as the server does, and flushes as the window does.
    fn tool(&mut self, name: &str, arguments: Value) -> Checked<Result<Value, ToolError>> {
        let mut call = self.session.call(name, arguments);
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(15) {
            // pert-ui waits out the time of a double click before it clicks again.
            // Reading takes no time, or a slow machine would finish an animation.
            let step = Duration::from_millis(if name == "ui_inspect" { 0 } else { 5 });
            self.ui.flush_windows(self.ui.now() + step)?;
            if let Some(outcome) = call.try_result() {
                return Ok(outcome.map(|output| output.structured));
            }
            std::thread::yield_now();
        }
        Err(format!("{name} did not answer").into())
    }

    /// Flushes as the window does until `done`, and gives up after `seconds`.
    #[track_caller]
    fn until(
        &mut self,
        what: &str,
        seconds: u64,
        done: impl Fn(&Self) -> Checked<bool>,
    ) -> Checked {
        let start = Instant::now();
        while !done(self)? {
            let waiting = start.elapsed() < Duration::from_secs(seconds);
            assert!(waiting, "gave up after {seconds} s: {what}");
            self.ui.flush_windows(self.ui.now())?;
            std::thread::sleep(Duration::from_millis(2));
        }
        Ok(())
    }

    fn inspect(&mut self, mut filter: Value) -> Checked<Vec<Value>> {
        for part in ["geometry", "items", "properties"] {
            filter[part] = true.into();
        }
        let found = self.tool("ui_inspect", filter)??;
        Ok(found["components"].as_array().ok_or("components")?.clone())
    }

    /// The only visible control with this key.
    fn control(&mut self, key: &str) -> Checked<Value> {
        let mut found = self.inspect(json!({"key": key}))?;
        // Another view can have one with the same key that is out of sight.
        found.retain(|control| control["placement"] != "hidden");
        let [one] = found.as_slice() else {
            return Err(format!("{key}: {found:?}").into());
        };
        Ok(one.clone())
    }

    fn revision(&self) -> Checked<String> {
        Ok(self.app.revision()?)
    }

    /// Sends steps that must succeed.
    fn input(&mut self, steps: Value) -> Checked<Value> {
        Ok(self.tool("ui_input", json!({"steps": steps}))??)
    }

    fn click(&mut self, key: &str) -> Checked<Value> {
        let id = self.control(key)?["id"].clone();
        self.input(json!([{"do":"click","id":id}]))
    }

    fn press(&mut self, key: &str) -> Checked<Value> {
        self.input(json!([{"do":"key","key":key}]))
    }

    fn tracker(&mut self) -> Checked<Value> {
        Ok(self.control("note-editor")?["properties"]["tracker"].clone())
    }

    /// Clicks a tab, a stripe button or another row that a control draws itself.
    fn pick(&mut self, key: &str, name: &str) -> Checked {
        let id = self.control(key)?["id"].clone();
        self.input(json!([{"do":"click","id":id,"item_name":name}]))?;
        Ok(())
    }

    /// Clicks an empty cell, which also gives the editor keyboard focus.
    fn focus_tracker(&mut self) -> Checked {
        let editor = self.control("note-editor")?;
        let state = &editor["properties"]["tracker"];
        let x = state["voices"][0]["fields_x"][0].as_f64().ok_or("x")? + 4.;
        let y = state["first_row_y"].as_f64().ok_or("y")? + 4.;
        self.input(json!([{"do":"click","id":editor["id"],"at":at(&editor, x, y)?}]))?;
        Ok(())
    }
}

/// A place in logical pixels from a control's top left corner, as `ui_input` takes it.
fn at(control: &Value, x: f64, y: f64) -> Checked<Value> {
    let [_, _, width, height]: [f64; 4] = serde_json::from_value(control["bounds"].clone())?;
    Ok(json!([x / width, y / height]))
}
