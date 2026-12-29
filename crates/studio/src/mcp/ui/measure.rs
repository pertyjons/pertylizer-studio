//! `studio_measure`: the UI thread hands over the audio, and the numbers are worked
//! out on the thread of the call, so that the window goes on.
use super::{
    capture::{self, Encoded, Images},
    tools::{self, INVALID, read},
};
use crate::app::{Automation, Interval, STEPS};
use pert_ui::RuntimeError;
use pert_ui_mcp::{ApplicationTool, ToolFailure, ToolWork, WorkStatus};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Measure {
    /// Steps in the level curve, from 1 to 200. The default is 100.
    #[schemars(range(min = 1, max = 200))]
    pub steps: Option<usize>,
    /// Also compare with capture A, which Pin A in Analyze keeps.
    #[serde(default)]
    pub compare: bool,
    /// Also save the audio as a stereo 32-bit float WAV and return its path.
    #[serde(default)]
    pub save: bool,
}

pub(super) fn tool(app: Automation, images: Images) -> ApplicationTool {
    ApplicationTool::with_work(
        "studio_measure",
        "Measure the audio that Analyze shows: the frozen or inspected interval, or up to the last four seconds while playing. Open Analyze before playback starts, or use Render bars there to get the same bars every time. Returns levels, clipped samples, jumps in the waveform, offset, stereo, loudness, onsets, pitch, octave bands, spectrum peaks and a level curve. Set compare to get the change from pinned capture A. If both show the same bars or note, it includes whether they are identical and the level of their difference. Set save to also get a WAV file. Files share the limit of 16 with ui_capture.",
        move |_, arguments| {
            let work = Work::take(&app, read(arguments)?)?;
            let images = images.clone();
            Ok(ToolWork::new(move |status| work.run(&images, status)))
        },
    )
    .input_schema(tools::schema::<Measure>())
    .read_only(true)
}

/// Audio to measure, and what was asked about it.
struct Work {
    interval: Interval,
    steps: usize,
    request: Measure,
}

impl Work {
    fn take(app: &Automation, request: Measure) -> Result<Self, RuntimeError> {
        let steps = request.steps.unwrap_or(100);
        if !(1..=STEPS).contains(&steps) {
            let message = format!("steps must be from 1 to {STEPS}");
            return Err(ToolFailure::new(INVALID, message).into());
        }
        let interval = app.interval()?.ok_or_else(|| {
            ToolFailure::new(
                "no_audio",
                "Analyze has no audio. Open it, then play something",
            )
        })?;
        if request.compare && !interval.has_reference() {
            let message = "Analyze has no capture A. Press Pin A first";
            return Err(ToolFailure::new("no_capture_a", message).into());
        }
        Ok(Self {
            interval,
            steps,
            request,
        })
    }

    fn run(self, images: &Images, status: &WorkStatus) -> Result<Value, RuntimeError> {
        let Self {
            interval,
            steps,
            request,
        } = self;
        if request.save {
            images.check()?;
            capture::check_bytes("sound", interval.wav_bytes())?;
        }
        let mut reply = interval
            .measure(steps, request.compare)
            .map_err(|error| ToolFailure::new("measure_failed", error.to_string()))?;
        if request.save {
            let wav = interval.wav();
            let wav = wav.map_err(|error| ToolFailure::new(capture::FAILED, error.to_string()))?;
            let sound = Encoded::sound(wav)?;
            reply["path"] = json!(images.write(&sound, || !status.is_cancelled())?);
        }
        Ok(reply)
    }
}
