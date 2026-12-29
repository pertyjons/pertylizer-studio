//! The tools against a mounted lab, without a window or a transport.
use super::*;
use pert_ui::{Viewport, host::HostIntegration};
use pert_ui_mcp::{HostKind, ToolError};
use std::time::Instant;

mod aborts;
mod panels;
mod tools_of_studio;
mod tracker;

pub(super) type Checked<T = ()> = Result<T, Box<dyn std::error::Error>>;

pub(super) struct Lab {
    ui: Runtime,
    window: Window,
    pub(super) link: Link,
    app: crate::app::Automation,
    taken: measure::Taken,
}

impl Lab {
    pub(super) fn new() -> Checked<Self> {
        let song = crate::app::tracker_lab().map_err(|e| e as Box<dyn std::error::Error>)?;
        Self::open(song, true)
    }

    fn open(song: crate::song::Song, tracker: bool) -> Checked<Self> {
        let mut ui = crate::test_runtime();
        ui.set_viewport(Viewport::new(1280., 820., 1.)?)?;
        let (app, _) = crate::app::mount_automated(&mut ui, song, None, tracker)?;
        ui.flush_windows(ui.now())?;
        let taken = measure::Taken::default();
        let (window, link) = Window::open(&mut ui, app.clone(), HostKind::Headless, &taken)?;
        Ok(Self {
            ui,
            window,
            link,
            app,
            taken,
        })
    }

    /// A new client on the same window, to look at what the last one left.
    fn renew(&mut self) -> Checked {
        let app = self.app.clone();
        let (window, link) = Window::open(&mut self.ui, app, HostKind::Headless, &self.taken)?;
        (self.window, self.link) = (window, link);
        Ok(())
    }

    /// Calls a tool as the server does, and flushes as the window does.
    fn tool(&mut self, name: &str, arguments: Value) -> Checked<Result<Value, ToolError>> {
        let (ready, _answer) = tokio::sync::oneshot::channel();
        self.window.run(&mut self.ui, Command::Follow(ready));
        let Some(session) = self.link.session() else {
            return Ok(Err(ToolError::Closed));
        };
        let mut call = session.call(name, arguments);
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(15) {
            // pert-ui waits out the time of a double click before it clicks again.
            let step = Duration::from_millis(5);
            self.ui.flush_windows(self.ui.now() + step)?;
            if let Some(outcome) = call.try_result() {
                return Ok(outcome.map(|output| output.structured));
            }
            std::thread::yield_now();
        }
        Err(format!("{name} did not answer").into())
    }

    fn inspect(&mut self, mut filter: Value) -> Checked<Vec<Value>> {
        for part in ["geometry", "items", "properties"] {
            filter[part] = true.into();
        }
        let mut found = self.tool("ui_inspect", filter)??;
        whole(&mut found);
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

/// Writes 4.0 as 4, so that tests can compare counts.
fn whole(value: &mut Value) {
    match value {
        Value::Array(values) => values.iter_mut().for_each(whole),
        Value::Object(fields) => fields.values_mut().for_each(whole),
        Value::Number(number) => {
            if let Some(exact) = number.as_f64().filter(|n| n.fract() == 0.) {
                *value = json!(exact as i64);
            }
        }
        _ => {}
    }
}

/// A place in logical pixels from a control's top left corner, as `ui_input` takes it.
fn at(control: &Value, x: f64, y: f64) -> Checked<Value> {
    let [_, _, width, height]: [f64; 4] = serde_json::from_value(control["bounds"].clone())?;
    Ok(json!([x / width, y / height]))
}
