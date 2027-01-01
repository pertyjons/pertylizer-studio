//! User output requests. A stored choice never claims a device is available.
use perty_core::units::DeviceSampleRate;
use perty_engine::time::FrameCount;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub(in crate::app) enum Endpoint {
    #[default]
    System,
    PipeWire,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub(in crate::app) enum Rate {
    #[default]
    Auto,
    Hz48000,
    Hz44100,
    Hz96000,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub(in crate::app) enum Period {
    #[default]
    Auto,
    Frames64,
    Frames128,
    Frames256,
    Frames512,
    Frames1024,
    Frames2048,
}

impl Rate {
    pub(in crate::app) const ALL: [Self; 4] =
        [Self::Auto, Self::Hz48000, Self::Hz44100, Self::Hz96000];
    pub(in crate::app) fn value(self) -> Option<DeviceSampleRate> {
        Some(match self {
            Self::Auto => return None,
            Self::Hz48000 => DeviceSampleRate::DVD_QUALITY,
            Self::Hz44100 => DeviceSampleRate::CD_QUALITY,
            Self::Hz96000 => DeviceSampleRate::STUDIO_QUALITY,
        })
    }
    pub(in crate::app) fn label(self) -> String {
        self.value()
            .map_or_else(|| "Auto".into(), |rate| format!("{} Hz", rate.as_u32()))
    }
}
impl Period {
    pub(in crate::app) const ALL: [Self; 7] = [
        Self::Auto,
        Self::Frames64,
        Self::Frames128,
        Self::Frames256,
        Self::Frames512,
        Self::Frames1024,
        Self::Frames2048,
    ];
    pub(in crate::app) fn value(self) -> Option<FrameCount> {
        Some(FrameCount::new(match self {
            Self::Auto => return None,
            Self::Frames64 => 64,
            Self::Frames128 => 128,
            Self::Frames256 => 256,
            Self::Frames512 => 512,
            Self::Frames1024 => 1024,
            Self::Frames2048 => 2048,
        }))
    }
    pub(in crate::app) fn label(self) -> String {
        self.value()
            .map_or_else(|| "Auto".into(), |n| format!("{} frames", n.as_u64()))
    }
    /// The label with how long one buffer lasts. Auto tries 48 kHz first.
    pub(in crate::app) fn timed(self, rate: Rate) -> String {
        let Some(frames) = self.value() else {
            return self.label();
        };
        let (hertz, guess) = match rate.value() {
            Some(rate) => (rate, ""),
            None => (DeviceSampleRate::DVD_QUALITY, " at 48 kHz"),
        };
        let time = 1000. * frames.as_u64() as f64 / f64::from(hertz.as_u32());
        format!("{} · {time:.1} ms{guess}", self.label())
    }
}
impl Endpoint {
    pub(in crate::app) const ALL: [Self; 2] = [Self::System, Self::PipeWire];
    pub(in crate::app) fn label(self) -> &'static str {
        match self {
            Self::System => "System default",
            Self::PipeWire => "PipeWire",
        }
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(in crate::app) struct Output {
    pub(in crate::app) endpoint: Endpoint,
    pub(in crate::app) rate: Rate,
    pub(in crate::app) period: Period,
}
impl Output {
    pub(in crate::app) fn label(self) -> String {
        format!(
            "{} · {} · {}",
            self.endpoint.label(),
            self.rate.label(),
            self.period.label()
        )
    }
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "version", deny_unknown_fields)]
enum File {
    #[serde(rename = "1")]
    V1 { output: Output },
}

#[derive(Clone, Default)]
pub(in crate::app) struct Storage {
    pub(in crate::app) path: Option<PathBuf>,
    previous: Option<Vec<u8>>,
    pub(in crate::app) invalid: bool,
    pub(in crate::app) applied: Option<Output>,
    /// The file holds something else than what is applied.
    pub(in crate::app) session: bool,
}
impl Storage {
    /// Applies an output without writing it.
    pub(in crate::app) fn use_for_session(&mut self, output: Output) {
        self.applied = Some(output);
        self.session = self.path.is_some();
    }
    /// The file is invalid but could be read, so a copy of it can be kept.
    pub(in crate::app) fn replaceable(&self) -> bool {
        self.invalid && self.can_save()
    }
    pub(in crate::app) fn load(path: Option<PathBuf>) -> (Self, Option<String>) {
        let mut state = Self {
            path,
            applied: Some(Output::default()),
            ..Self::default()
        };
        let Some(file) = &state.path else {
            return (state, None);
        };
        let reason = match std::fs::read(file) {
            Ok(bytes) => {
                let parsed = serde_json::from_slice::<File>(&bytes);
                state.previous = Some(bytes);
                match parsed {
                    Ok(File::V1 { output }) => {
                        state.applied = Some(output);
                        return (state, None);
                    }
                    Err(e) => e.to_string(),
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (state, None),
            Err(e) => e.to_string(),
        };
        let warning = format!(
            "Cannot load {}: {reason}. Choose session settings or repair the file.",
            file.display()
        );
        state.invalid = true;
        state.applied = None;
        (state, Some(warning))
    }
    pub(in crate::app) fn reload(&mut self) -> Option<String> {
        let (mut current, warning) = Self::load(self.path.clone());
        if current.invalid && self.invalid {
            current.applied = self.applied;
            current.session = self.session;
        }
        *self = current;
        warning
    }
    pub(in crate::app) fn can_save(&self) -> bool {
        self.path.is_some() && (!self.invalid || self.previous.is_some())
    }
    pub(in crate::app) fn save(
        &mut self,
        output: Output,
        replace: bool,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let path = self.path.as_ref().ok_or("Session only")?;
        let parent = path.parent().ok_or("Missing preferences directory")?;
        std::fs::create_dir_all(parent)?;
        let bytes = serde_json::to_vec_pretty(&File::V1 { output })?;
        let mut file = tempfile::NamedTempFile::new_in(parent)?;
        use std::io::Write;
        file.write_all(&bytes)?;
        file.as_file().sync_all()?;
        if self.invalid {
            let original = self.previous.as_ref().ok_or("Unreadable settings")?;
            if !replace {
                return Err("Confirm replacement of the invalid file".into());
            }
            if std::fs::read(path)? != *original {
                return Err("Audio settings changed on disk. Retry reading before saving.".into());
            }
            let mut backup = tempfile::NamedTempFile::new_in(parent)?;
            backup.write_all(original)?;
            backup.as_file().sync_all()?;
            let target = path.with_extension("json.bak");
            if target.try_exists()? {
                let unique = backup.path().with_extension("audio.json.bak");
                backup.persist_noclobber(unique)?;
            } else {
                backup.persist_noclobber(target)?;
            }
        }
        if let Some(original) = &self.previous {
            if std::fs::read(path)? != *original {
                return Err("Audio settings changed on disk. Retry reading before saving.".into());
            }
            file.persist(path)?;
        } else {
            file.persist_noclobber(path)?;
        }
        self.previous = Some(bytes);
        self.invalid = false;
        self.applied = Some(output);
        self.session = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
