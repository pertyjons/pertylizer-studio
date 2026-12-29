//! What Studio tells beside pert-ui's own tools. They read on the UI thread.
use super::{activity, capture::Images, layout, measure, playback};
use crate::app::Automation;
use pert_ui::{Runtime, RuntimeError};
use pert_ui_mcp::{ApplicationTool, ToolFailure};
use schemars::JsonSchema;
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;
use std::cell::RefCell;

/// Arguments that a client can put right by reading the message.
pub(super) const INVALID: &str = "invalid_arguments";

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

pub(super) fn schema<T: JsonSchema>() -> Value {
    schemars::schema_for!(T).to_value()
}

pub(super) fn read<T: DeserializeOwned>(arguments: Value) -> Result<T, ToolFailure> {
    serde_json::from_value(arguments).map_err(|error| ToolFailure::new(INVALID, error.to_string()))
}

/// A read-only tool whose schema is that of the arguments it takes.
fn reading<T: DeserializeOwned + JsonSchema>(
    name: &str,
    description: &str,
    run: impl Fn(&mut Runtime, T) -> Result<Value, RuntimeError> + 'static,
) -> ApplicationTool {
    ApplicationTool::new(name, description, move |ui, arguments| {
        run(ui, read(arguments)?)
    })
    .input_schema(schema::<T>())
    .read_only(true)
}

pub(super) fn all(app: &Automation, images: &Images) -> Vec<ApplicationTool> {
    let (console, played) = (app.clone(), app.clone());
    let snapshot = RefCell::new(activity::Snapshot::default());
    vec![
        reading(
            "studio_activity",
            "Read Studio console activity across projects, newest first, even when hidden, paused or filtered. Returns elapsed_ms, source, level and message. Pass next_offset for the next page of the same snapshot. Omit offset to refresh. Join consecutive message parts while continued is true.",
            move |_, request: Activity| {
                if request.offset == 0 {
                    snapshot.replace(activity::Snapshot::new(console.activity()?));
                }
                Ok(snapshot.borrow().page(request.offset)?)
            },
        ),
        reading(
            "studio_playback",
            "Tell how long the latest playback took to render, block by block, while it plays or after it ended. Percent compares with block_ms, the time a block plays. blocks_too_slow counts blocks that took longer than that, which a queue can hide. missing_frames counts what the audio device lacked, and is null in a muted session. percent_99_of_100 is null above 200.",
            move |_, _: Nothing| match played.playback()? {
                Some(latest) => Ok(playback::describe(latest)),
                None => {
                    let message = "Nothing has played. Start playback first";
                    Err(ToolFailure::new("no_playback", message).into())
                }
            },
        ),
        measure::tool(app.clone(), images.clone()),
        reading(
            "studio_layout_check",
            "List controls that are cut off where no scrolling can show the rest, and texts that end in an ellipsis for lack of room. ui_check finds overlaps and other mistakes. It covers what is mounted now, so open each view, tool window and dialog first.",
            |ui, _: Nothing| Ok(layout::describe(&ui.inspect().components)),
        ),
    ]
}
