//! The owner against a mounted Tracker Lab, without a window or a transport.
use super::{
    owner::Hold,
    request::{Detail, Input, Inspect},
    *,
};
use pert_ui::{Viewport, host::HostIntegration};
use std::sync::mpsc::{Receiver, channel, sync_channel};

mod aborts;
mod limits;
mod panels;
mod refusals;
mod tracker;

type Checked<T = ()> = Result<T, Box<dyn std::error::Error>>;

struct Lab {
    ui: Runtime,
    owner: Owner,
    lease: Lease,
    timer: Receiver<Hold>,
}

impl Lab {
    fn new() -> Checked<Self> {
        let song = crate::app::tracker_lab().map_err(|e| e as Box<dyn std::error::Error>)?;
        Self::open(song, true)
    }

    fn open(song: crate::song::Song, tracker: bool) -> Checked<Self> {
        let mut ui = crate::test_runtime();
        ui.set_viewport(Viewport::new(1280., 820., 1.)?)?;
        let (app, _) = crate::app::mount_automated(&mut ui, song, None, tracker)?;
        ui.flush_windows(ui.now())?;
        let lease = Lease::new();
        let (sender, timer) = channel();
        let owner = Owner::new(app, lease.clone(), || true, sender);
        Ok(Self {
            ui,
            owner,
            lease,
            timer,
        })
    }

    /// A new session on the same window, to look at what the last one left.
    fn renew(&mut self) -> Checked {
        self.lease = Lease::new();
        let (sender, timer) = channel();
        self.timer = timer;
        let app = self.owner.app.clone();
        self.owner = Owner::new(app, self.lease.clone(), || true, sender);
        Ok(())
    }

    fn inspect(&mut self, request: Inspect) -> Checked<Value> {
        let (reply, answer) = sync_channel(1);
        self.owner
            .run(&mut self.ui, Command::Inspect(request, reply));
        answer.try_recv()?.map_err(|r| format!("{r:?}").into())
    }

    /// The only visible control with this key.
    fn control(&mut self, key: &str) -> Checked<Value> {
        let found = self.inspect(Inspect {
            key: Some(key.into()),
            detail: Detail::Full,
            ..Inspect::default()
        })?;
        assert_eq!(found["matched"], 1, "{key}: {found}");
        Ok(found["controls"][0].clone())
    }

    fn target(&mut self, key: &str) -> Checked<String> {
        let control = self.control(key)?;
        Ok(control["target"].as_str().ok_or("target")?.to_owned())
    }

    fn revision(&self) -> Checked<String> {
        Ok(self.owner.app.revision()?)
    }

    fn send(&mut self, target: &str, revision: &str, steps: Value) -> Checked<Reply> {
        let request: Input =
            serde_json::from_value(json!({"target":target,"revision":revision,"steps":steps}))?;
        let (reply, answer) = sync_channel(1);
        self.owner.run(&mut self.ui, Command::Input(request, reply));
        Ok(answer.try_recv()?)
    }

    /// Sends steps that must succeed.
    fn input(&mut self, target: &str, steps: Value) -> Checked<Value> {
        let revision = self.revision()?;
        self.send(target, &revision, steps)?
            .map_err(|r| format!("{r:?}").into())
    }

    /// Sends steps that must be refused, and returns the code.
    fn refused(&mut self, target: &str, steps: Value) -> Checked<Code> {
        let revision = self.revision()?;
        match self.send(target, &revision, steps)? {
            Ok(reply) => Err(format!("accepted: {reply}").into()),
            Err(refusal) => Ok(refusal.code),
        }
    }

    fn tracker(&mut self) -> Checked<Value> {
        Ok(self.control("note-editor")?["state"]["tracker"].clone())
    }

    /// Clicks a tab, a stripe button or another row that a control draws itself.
    fn pick(&mut self, key: &str, name: &str) -> Checked {
        let control = self.control(key)?;
        let item = control["items"]
            .as_array()
            .and_then(|items| items.iter().find(|item| item["name"] == name))
            .ok_or_else(|| format!("{name} in {key}"))?;
        let target = control["target"].as_str().ok_or("target")?;
        self.input(target, json!([{"do":"click","at":item["at"]}]))?;
        Ok(())
    }

    /// Clicks an empty cell, which also gives the editor keyboard focus.
    fn focus_tracker(&mut self) -> Checked<String> {
        let roll = self.target("note-editor")?;
        let state = self.tracker()?;
        let x = state["voices"][0]["fields_x"][0].as_f64().ok_or("x")? + 4.;
        let y = state["first_row_y"].as_f64().ok_or("y")? + 4.;
        self.input(&roll, json!([{"do":"click","at":{"x":x,"y":y}}]))?;
        Ok(roll)
    }
}

#[test]
fn activity_reads_hidden_console_without_changing_ui_or_revision() -> Checked {
    let mut lab = Lab::open(
        crate::song::Song::phrase_lab().map_err(crate::document::app_error)?,
        false,
    )?;
    let play = lab.target("play")?;
    lab.input(&play, json!([{"do":"click"}]))?;
    let (before, revision) = (lab.ui.inspect(), lab.revision()?);
    let read = |lab: &mut Lab| -> Checked<Reply> {
        let (reply, answer) = sync_channel(1);
        lab.owner.run(
            &mut lab.ui,
            Command::Activity(request::Activity::default(), reply),
        );
        Ok(answer.try_recv()?)
    };
    let page = read(&mut lab)?.map_err(|r| r.message)?;
    assert!(
        page["entries"]
            .as_array()
            .ok_or("entries")?
            .iter()
            .any(|e| e["level"] == "Error"
                && e["source"] == "Audio"
                && e["elapsed_ms"].is_u64()
                && e["message"].as_str().is_some_and(|s| !s.is_empty())),
        "{page}"
    );
    assert_eq!(lab.ui.inspect(), before);
    assert_eq!(lab.revision()?, revision);
    lab.lease.revoke();
    assert_eq!(read(&mut lab)?.unwrap_err().code, Code::Unavailable);
    Ok(())
}
