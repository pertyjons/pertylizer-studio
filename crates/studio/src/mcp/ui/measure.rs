//! `studio_measure`: the UI thread hands over the audio, and the numbers are worked
//! out afterwards on the SDK thread, so that the window goes on.
use super::{
    Link, Refusal, capture,
    capture::{Encoded, Images},
    tools::refuse,
};
use crate::app::{Automation, Interval, STEPS};
use pert_ui::RuntimeError;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    sync::{Arc, Mutex, PoisonError},
    time::Instant,
};

pub(super) const NAME: &str = "studio_measure";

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

/// The audio of the call that is under way. There is one call at a time.
#[derive(Clone, Default)]
pub(super) struct Taken(Arc<Mutex<Option<Work>>>);

/// Audio to measure, and what was asked about it.
pub(super) struct Work {
    interval: Interval,
    steps: usize,
    request: Measure,
}

impl Taken {
    fn put(&self, work: Work) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(work);
    }

    pub(super) fn take(&self) -> Option<Work> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).take()
    }
}

/// Takes the audio on the UI thread. The answer is worked out by [`Work::run`].
pub(super) fn take(
    app: &Automation,
    taken: &Taken,
    request: Measure,
) -> Result<Value, RuntimeError> {
    let steps = request.steps.unwrap_or(100);
    if !(1..=STEPS).contains(&steps) {
        return refuse(format!("steps must be from 1 to {STEPS}"));
    }
    let Some(interval) = app.interval()? else {
        return refuse("Analyze has no audio. Open it, then play something");
    };
    if request.compare && !interval.has_reference() {
        return refuse("Analyze has no capture A. Press Pin A first");
    }
    taken.put(Work {
        interval,
        steps,
        request,
    });
    Ok(json!({}))
}

impl Work {
    pub(super) fn run(self, images: &Images, link: &Link) -> Result<Value, Refusal> {
        let failed =
            |error: Box<dyn std::error::Error>| Refusal::new(capture::FAILED, error.to_string());
        if self.request.save {
            images.check()?;
        }
        let mut reply = self
            .interval
            .measure(self.steps, self.request.compare)
            .map_err(failed)?;
        if self.request.save {
            capture::check_bytes("sound", self.interval.wav_bytes())?;
            let end = Instant::now() + capture::TIME;
            let sound = move || Encoded::sound(self.interval.wav().map_err(failed)?);
            reply["path"] = json!(images.store(sound, end, link.clone())?);
        }
        Ok(reply)
    }
}
