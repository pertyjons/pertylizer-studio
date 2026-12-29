//! What Studio tells beside pert-ui's own tools. These run on the UI thread.
use super::{
    activity, layout,
    measure::{self, Taken},
    playback,
};
use crate::app::Automation;
use pert_ui::{ApplicationError, Runtime, RuntimeError};
use pert_ui_mcp::ApplicationTool;
use schemars::JsonSchema;
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;
use std::cell::RefCell;

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Activity {
    /// Omit or pass zero for a fresh snapshot. Continue with next_offset.
    #[serde(default)]
    pub offset: usize,
}

/// Takes no arguments.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Nothing {}

/// A read-only tool whose schema is that of the arguments it takes.
fn reading<T: DeserializeOwned + JsonSchema>(
    name: &str,
    description: &str,
    run: impl Fn(&mut Runtime, T) -> Result<Value, RuntimeError> + 'static,
) -> ApplicationTool {
    ApplicationTool::new(name, description, move |ui, arguments| {
        run(
            ui,
            serde_json::from_value(arguments).map_err(ApplicationError::new)?,
        )
    })
    .input_schema(schemars::schema_for!(T).to_value())
    .read_only(true)
}

pub(super) fn refuse<T>(message: impl Into<String>) -> Result<T, RuntimeError> {
    Err(ApplicationError::from(message.into()).into())
}

pub(super) fn all(app: &Automation, taken: &Taken) -> Vec<ApplicationTool> {
    let (console, played, shown) = (app.clone(), app.clone(), app.clone());
    let snapshot = RefCell::new(activity::Snapshot::default());
    let taken = taken.clone();
    vec![
        reading(
            "studio_activity",
            "Read Studio console activity across projects, newest first, even when hidden, paused or filtered. Returns elapsed_ms, source, level and message. Pass next_offset for the next page of the same snapshot. Omit offset to refresh. Join consecutive message parts while continued is true.",
            move |_, request: Activity| {
                if request.offset == 0 {
                    snapshot.replace(activity::Snapshot::new(console.activity()?));
                }
                snapshot.borrow().page(request.offset)
            },
        ),
        reading(
            "studio_playback",
            "Tell how long the latest playback took to render, block by block, while it plays or after it ended. Percent compares with block_ms, the time a block plays. blocks_too_slow counts blocks that took longer than that, which a queue can hide. missing_frames counts what the audio device lacked, and is null in a muted session. percent_99_of_100 is null above 200.",
            move |_, _: Nothing| match played.playback()? {
                Some(latest) => Ok(playback::describe(latest)),
                None => refuse("Nothing has played. Start playback first"),
            },
        ),
        reading(
            measure::NAME,
            "Measure the audio that Analyze shows: the frozen or inspected interval, or up to the last four seconds while playing. Open Analyze before playback starts, or use Render bars there to get the same bars every time. Returns levels, clipped samples, jumps in the waveform, offset, stereo, loudness, onsets, pitch, octave bands, spectrum peaks and a level curve. Set compare to get the change from pinned capture A. If both show the same bars or note, it includes whether they are identical and the level of their difference. Set save to also get a WAV file. Files share the limit of 16 with ui_capture.",
            move |_, request| measure::take(&shown, &taken, request),
        ),
        reading(
            "studio_layout_check",
            "List controls that are cut off where no scrolling can show the rest, and texts that end in an ellipsis for lack of room. ui_check finds overlaps and other mistakes. It covers what is mounted now, so open each view, tool window and dialog first.",
            |ui, _: Nothing| Ok(layout::describe(&ui.inspect().components)),
        ),
    ]
}
