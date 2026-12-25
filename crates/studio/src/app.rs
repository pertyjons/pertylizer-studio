//! The Studio application. Each editor and service has its own module here.
mod analyze;
mod arrangement;
mod context;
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
mod roll;
mod samples;
mod session;
mod shell;
#[cfg(test)]
pub(crate) mod tests;

pub(crate) use arrangement::lab as arrangement_lab;
pub(crate) use mount::{capture, mount_native};
#[cfg(test)]
pub(crate) use mount::{mount, mount_document, mount_tracker_lab, mount_workspace};
pub(crate) use phrase::lab as tracker_lab;

use mount::{Retained, mount_with_commands};
use patch::canvas;
use pert_ui::{MenuItem, prelude::*, testing::*};
use session::{Session, SongOwner};
use shell::{commands, layout, objects, preferences, workspace};
use std::{path::PathBuf, rc::Rc};
