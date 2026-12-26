//! The UI tools. They run on the SDK thread and wait for the UI thread.
use super::{
    Code, Lease, Refusal, Reply, capture,
    owner::Command,
    request::{Activity, Capture, Check, Input, Inspect, Measure, Playback},
};
use crate::app::STEPS;
use pert_ui::{UiSender, WaitError};
use rmcp::{
    ErrorData, RoleServer, ServerHandler,
    handler::server::{router::tool::ToolRouter, tool::ToolCallContext, wrapper::Parameters},
    model::{
        CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
        ServerCapabilities, ServerConfig,
    },
    service::RequestContext,
    tool, tool_handler, tool_router,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    sync::mpsc::{RecvTimeoutError, SyncSender, sync_channel},
    time::{Duration, Instant},
};

/// How often a waiting request looks for the end of its session.
const WATCH: Duration = Duration::from_millis(50);

pub(super) struct Server {
    commands: UiSender<Command>,
    lease: Lease,
    images: capture::Images,
    tools: ToolRouter<Self>,
}

impl Server {
    pub(super) fn new(commands: UiSender<Command>, lease: Lease, images: capture::Images) -> Self {
        Self {
            commands,
            lease,
            images,
            tools: Self::tool_router(),
        }
    }

    /// Runs one command on the UI thread. The pump ends a request that takes
    /// too long, which revokes the lease and so also ends the wait here.
    fn ask<T>(
        &self,
        command: impl FnOnce(SyncSender<Result<T, Refusal>>) -> Command,
    ) -> Result<T, Refusal> {
        self.ask_until(None, command)
    }

    fn ask_until<T>(
        &self,
        end: Option<Instant>,
        command: impl FnOnce(SyncSender<Result<T, Refusal>>) -> Command,
    ) -> Result<T, Refusal> {
        let gone = |message: &str| Refusal::new(Code::Unavailable, message);
        let (reply, answer) = sync_channel(1);
        self.commands
            .send(command(reply))
            .map_err(|_| gone("The Studio window is busy or closed"))?;
        loop {
            match answer.recv_timeout(WATCH) {
                Ok(result) => return result,
                Err(RecvTimeoutError::Timeout) => self.current(end)?,
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(gone("The Studio window closed"));
                }
            }
        }
    }

    /// Refuses to go on after the session or the time for a capture ended.
    fn current(&self, end: Option<Instant>) -> Result<(), Refusal> {
        if !self.lease.held() {
            return Err(Refusal::new(Code::Unavailable, "The session ended"));
        }
        if end.is_some_and(|end| Instant::now() >= end) {
            let message = "The file was not ready in time";
            return Err(Refusal::new(Code::CaptureFailed, message));
        }
        Ok(())
    }

    fn capture(&self, request: Capture) -> Reply {
        let failed = |message: String| Refusal::new(Code::CaptureFailed, message);
        let deadline = Instant::now() + capture::TIME;
        let end = Some(deadline);
        self.images.check()?;
        let shot = self.ask_until(end, |reply| Command::Capture(request, deadline, reply))?;
        let drawn = loop {
            match shot.drawing.wait_timeout(WATCH) {
                Ok(reply) => break reply.value.map_err(|error| failed(error.to_string()))?,
                Err(WaitError::Timeout) => self.current(end)?,
                Err(error) => return Err(failed(error.to_string())),
            }
        };
        let (width, height) = (drawn.image.width(), drawn.image.height());
        self.current(end)?;
        let path = self
            .images
            .save(drawn.image, deadline, self.lease.clone())?;
        // An image the client never hears of is removed again.
        let after = self
            .ask_until(end, Command::Revision)
            .and_then(|after| self.current(end).map(|()| after))
            .inspect_err(|_| self.images.discard(&path))?;
        Ok(json!({
            "path": path,
            "width": width,
            "height": height,
            "scale": drawn.scale,
            "revision_before": shot.revision,
            "revision_after": after,
        }))
    }
}

impl Server {
    fn measure(&self, request: &Measure) -> Reply {
        let failed = |error: Box<dyn std::error::Error>| {
            Refusal::new(Code::CaptureFailed, error.to_string())
        };
        let steps = request.steps.unwrap_or(100);
        if !(1..=STEPS).contains(&steps) {
            let message = format!("steps must be from 1 to {STEPS}");
            return Err(Refusal::new(Code::InvalidRequest, message));
        }
        if request.save {
            self.images.check()?;
        }
        let interval = self.ask(Command::Interval)?;
        if request.compare && !interval.has_reference() {
            let message = "Analyze has no capture A. Press Pin A first";
            return Err(Refusal::new(Code::TargetUnavailable, message));
        }
        let mut reply = interval.measure(steps, request.compare).map_err(failed)?;
        if request.save {
            capture::check_bytes("sound", interval.wav_bytes())?;
            let end = Instant::now() + capture::TIME;
            let sound = move || capture::Encoded::sound(interval.wav().map_err(failed)?);
            let path = self.images.store(sound, end, self.lease.clone())?;
            // A file the client never hears of is removed again.
            self.current(Some(end))
                .inspect_err(|_| self.images.discard(&path))?;
            reply["path"] = json!(path);
        }
        Ok(reply)
    }
}

/// Only text, because structured content would send the same JSON twice.
fn result(reply: Reply) -> CallToolResult {
    match reply {
        Ok(body) => CallToolResult::success(vec![ContentBlock::text(body.to_string())]),
        Err(refusal) => refusal.result(),
    }
}

#[tool_router]
impl Server {
    #[tool(
        description = "Read Studio console activity across projects, newest first, even when hidden, paused or filtered. Returns elapsed_ms, source, level and message. Pass next_offset for the next page of the same snapshot. Omit offset to refresh. Join consecutive message parts while continued is true.",
        annotations(read_only_hint = true)
    )]
    fn ui_activity(&self, Parameters(request): Parameters<Activity>) -> CallToolResult {
        result(self.ask(|reply| Command::Activity(request, reply)))
    }

    #[tool(
        description = "Describe the controls in the Studio lab window as JSON. Narrow with within, key, role or name. Bounds are [x, y, width, height] in logical window pixels. Use detail=full for one control's rows, help and state, such as the Tracker's cursor and cells. If truncated, ask more narrowly or pass next_offset as offset with the same revision.",
        annotations(read_only_hint = true)
    )]
    fn ui_inspect(&self, Parameters(request): Parameters<Inspect>) -> CallToolResult {
        result(self.ask(|reply| Command::Inspect(request, reply)))
    }

    #[tool(
        description = "Send pointer, key and text steps to a control in the Studio lab window. Pass the target and revision from the latest reply. Click a control before sending keys to it. Keys left down are cancelled after 60 seconds or by any refused request. The reply names who received each press.",
        annotations(read_only_hint = false, destructive_hint = false)
    )]
    fn ui_input(&self, Parameters(request): Parameters<Input>) -> CallToolResult {
        result(self.ask(|reply| Command::Input(request, reply)))
    }

    #[tool(
        description = "Save a PNG of the Studio lab window, or of one target, and return its path. At most 16 per session, and they are deleted when Studio closes. Prefer ui_inspect, and use this for what only a picture shows.",
        annotations(read_only_hint = true)
    )]
    fn ui_capture(&self, Parameters(request): Parameters<Capture>) -> CallToolResult {
        result(self.capture(request))
    }

    #[tool(
        description = "Measure the audio that Analyze shows: the frozen or inspected interval, or up to the last four seconds while playing. Open Analyze before playback starts, or use Render bars there to get the same bars every time. Returns levels, clipped samples, jumps in the waveform, offset, stereo, loudness, onsets, pitch, octave bands, spectrum peaks and a level curve. Set compare to get the change from pinned capture A. If both show the same bars or note, it includes whether they are identical and the level of their difference. Set save to also get a WAV file. Files share the limit of 16 with ui_capture.",
        annotations(read_only_hint = true)
    )]
    fn ui_measure(&self, Parameters(request): Parameters<Measure>) -> CallToolResult {
        result(self.measure(&request))
    }

    #[tool(
        description = "Check the shown layout without a picture. Lists controls that overlap, leave their parent, are cut off by a fixed size or have no area to click, and shortcuts that conflict. It covers what is mounted now, so open each view, tool window and dialog first. available is false in a release build, which has no checks. Set advisories to also list small targets, shortened texts and controls without a role.",
        annotations(read_only_hint = true)
    )]
    fn ui_check(&self, Parameters(request): Parameters<Check>) -> CallToolResult {
        result(self.ask(|reply| Command::Check(request, reply)))
    }

    #[tool(
        description = "Tell how long the latest playback took to render, block by block, while it plays or after it ended. Percent compares with block_ms, the time a block plays. blocks_too_slow counts blocks that took longer than that, which a queue can hide. missing_frames counts what the audio device lacked, and is null in a muted session. percent_99_of_100 is null above 200.",
        annotations(read_only_hint = true)
    )]
    fn ui_playback(&self, Parameters(_): Parameters<Playback>) -> CallToolResult {
        result(self.ask(Command::Playback))
    }
}

#[tool_handler(router = self.tools)]
impl ServerHandler for Server {
    /// Reads the arguments before the router does, because its refusal would
    /// carry no code and leave held input as it is.
    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let arguments = Value::Object(request.arguments.clone().unwrap_or_default());
        let unreadable = match request.name.as_ref() {
            "ui_input" => Input::deserialize(&arguments).err(),
            "ui_activity" => Activity::deserialize(&arguments).err(),
            "ui_inspect" => Inspect::deserialize(&arguments).err(),
            "ui_capture" => Capture::deserialize(&arguments).err(),
            "ui_measure" => Measure::deserialize(&arguments).err(),
            "ui_check" => Check::deserialize(&arguments).err(),
            "ui_playback" => Playback::deserialize(&arguments).err(),
            _ => None,
        };
        if let Some(error) = unreadable {
            let cause = error.to_string();
            let refused = result(if request.name == "ui_input" {
                self.ask(|reply| Command::Unreadable(cause, reply))
            } else {
                Err(Refusal::new(Code::InvalidRequest, cause))
            });
            return Ok(refused.into());
        }
        let call = ToolCallContext::new(self, request, context);
        self.tools.call(call).await
    }

    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build()).with_server_info(
            Implementation::new("pertylizer-studio-ui", env!("CARGO_PKG_VERSION")),
        )
    }
}
