//! The Studio application. Each editor and service has its own module here.
mod analyze;
mod arrangement;
#[cfg(target_os = "linux")]
mod automation;
mod canvas_tools;
mod context;
mod curves;
mod files;
mod grids;
mod inspector;
mod keyboard;
mod mixer;
mod mount;
mod patch;
mod phrase;
mod playback;
mod preview;
mod record;
mod removal;
mod roll;
mod samples;
mod session;
mod shell;
mod start;
mod starter;
#[cfg(test)]
pub(crate) mod tests;

#[cfg(target_os = "linux")]
pub(crate) use analyze::{Interval, STEPS};
pub(crate) use arrangement::lab as arrangement_lab;
#[cfg(target_os = "linux")]
pub(crate) use automation::Automation;
pub(crate) use files::new_project::new_project;
#[cfg(target_os = "linux")]
pub(crate) use mount::mount_automated;
pub(crate) use mount::{FirstView, capture, mount_native};
#[cfg(test)]
pub(crate) use mount::{mount, mount_document, mount_tracker_lab, mount_workspace};
pub(crate) use phrase::lab as tracker_lab;
#[cfg(target_os = "linux")]
pub(crate) use playback::PlaybackReading;

use mount::{Retained, mount_with_commands};
use patch::canvas;
use pert_ui::{MenuItem, prelude::*, testing::*};
use session::{Session, SongOwner};
use shell::{commands, layout, objects, preferences, workspace};
use std::{path::PathBuf, rc::Rc};
