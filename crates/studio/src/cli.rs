//! Command-line flags and the native window.
use crate::{app, document, mcp, song};
use pert_ui::prelude::*;
use std::path::{Path, PathBuf};

pub(crate) fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    match args.as_slice() {
        // Before every other mode, so that no order of flags reaches one.
        args if args.iter().any(|arg| arg == "--mcp-ui") => automate(args)?,
        #[cfg(target_os = "linux")]
        [flag, rest @ ..] if flag == "--mcp-read" => {
            mcp::local::run(rest).map_err(|error| error as Box<dyn std::error::Error>)?;
        }
        [flag, project, instrument, key, output] if flag == "--audition" => {
            audition_file(
                Path::new(project),
                perty_project::identity::InstrumentId::try_from(
                    instrument
                        .to_str()
                        .ok_or("Invalid instrument ID")?
                        .parse::<u64>()?,
                )?,
                perty_core::MidiNote::new(key.to_str().ok_or("Invalid MIDI key")?.parse()?)?,
                Path::new(output),
            )
            .map_err(|error| error.to_string())?;
        }
        [flag, project, output, rate, end] if flag == "--render-wav" => {
            render_file(
                Path::new(project),
                Path::new(output),
                perty_core::DeviceSampleRate::new(
                    rate.to_str().ok_or("Invalid sample rate")?.parse()?,
                )?,
                perty_project::automation::SongTick::new(
                    end.to_str().ok_or("Invalid end tick")?.parse()?,
                ),
            )
            .map_err(|error| error as Box<dyn std::error::Error>)?;
        }
        [flag, file] if flag == "--capture" => app::capture(Path::new(file))?,
        _ => {
            let mut mcp = false;
            let mut path = None;
            let mut lab = None;
            let mut tracker = false;
            let mut iter = args.iter();
            while let Some(arg) = iter.next() {
                if arg == "--project" && path.is_none() {
                    path = Some(PathBuf::from(
                        iter.next().ok_or("Missing native project path")?,
                    ));
                } else if arg == "--mcp" && !mcp {
                    mcp = true;
                } else if let Some(create) = lab_source(arg) {
                    tracker = arg == "--tracker-lab";
                    if lab.replace(create).is_some() {
                        return Err("Select one project source.".into());
                    }
                } else {
                    return Err("Usage: pertylizer-studio [--mcp] [--project FILE.ptz.zip | --connection-lab | --phrase-lab | --tracker-lab | --arrangement-lab | --note-grid-lab | --mod-grid-lab | --note-fx-lab] | --audition PROJECT INSTRUMENT_ID MIDI_KEY OUTPUT.wav | --render-wav PROJECT OUTPUT HZ END_TICK | --capture PATH.png".into());
                }
            }
            if lab.is_some() && path.is_some() {
                return Err("Select one project source.".into());
            }
            App::new("Pertylizer Studio", move |ui| {
                let song = if let Some(path) = &path {
                    song::Song::open_native(path)
                } else if let Some(create) = lab {
                    create()
                } else {
                    song::Song::open()
                }
                .map_err(pert_ui::ApplicationError::from)?;
                let endpoint = mcp.then(|| crate::mcp::Endpoint::start(ui)).transpose()?;
                let workspace = song.core.workspace.clone();
                let preferences =
                    app::mount_native(ui, song, path.clone(), endpoint, tracker, lab.is_some())?;
                Ok((workspace, preferences))
            })
            .on_close(|ui, (workspace, preferences), window| {
                preferences.closing(ui, window);
                if *window == ui.primary_window() {
                    if !workspace.can_quit().map_err(document::app_error)? {
                        return Ok(pert_ui::NativeCloseAction::KeepOpen);
                    }
                    if preferences.audio.defer_quit() {
                        return Ok(pert_ui::NativeCloseAction::KeepOpen);
                    }
                    preferences.save(ui)?;
                }
                Ok(pert_ui::NativeCloseAction::Close)
            })
            .size(Size::from([1280, 820]))?
            .run()?;
        }
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn automate(args: &[std::ffi::OsString]) -> Result<(), Box<dyn std::error::Error>> {
    use pert_ui::host::HostIntegration;
    // Two labs, or two `--mcp-ui`, name no project source.
    let source = match args {
        [flag, source @ ..] | [source @ .., flag] if flag == "--mcp-ui" => source,
        _ => return Err(AUTOMATE.into()),
    };
    let (create, project) = match source {
        [lab] => (Some(lab_source(lab).ok_or(AUTOMATE)?), None),
        [flag, project] if flag == "--project" => (None, Some(Path::new(project))),
        _ => return Err(AUTOMATE.into()),
    };
    let tracker = args.iter().any(|arg| arg == "--tracker-lab");
    let boxed = |error: document::Error| error as Box<dyn std::error::Error>;
    let pipes = mcp::ui::Pipes::claim().map_err(boxed)?;
    // Before the start that removes what earlier sessions left.
    if let Some(original) = project {
        let recovery = document::Workspace::recovery_folder().map_err(boxed)?;
        refuse_disposable(original, &recovery).map_err(boxed)?;
    }
    let images = mcp::ui::Images::create().map_err(boxed)?;
    let prepare = |original| copy_project(original, &images);
    let copy = match project.map(prepare).transpose() {
        Ok(copy) => copy,
        Err(error) => {
            images.remove().map_err(boxed)?;
            return Err(boxed(error));
        }
    };
    let (mut pipes, shared) = (Some(pipes), images.clone());
    let outcome = App::new("Pertylizer Studio · Lab", move |ui| {
        ui.set_clipboard(crate::isolation::LabClipboard::default())?;
        let song = match (&copy, create) {
            (Some(copy), _) => song::Song::open_native(copy),
            (None, Some(create)) => create(),
            (None, None) => Err(AUTOMATE.into()),
        };
        let song = song.map_err(pert_ui::ApplicationError::from)?;
        let workspace = song.core.workspace.clone();
        let (app, preferences) = app::mount_automated(ui, song, copy.clone(), tracker)?;
        let pipes = pipes.take().ok_or(pert_ui::RuntimeError::Closed)?;
        let host = mcp::ui::Host::start(ui, app, pipes, shared.clone())?;
        Ok((host, workspace, preferences))
    })
    .on_close(|ui, (_, workspace, preferences), window| {
        preferences.closing(ui, window);
        if *window == ui.primary_window() {
            if !workspace.can_quit().map_err(document::app_error)? {
                return Ok(pert_ui::NativeCloseAction::KeepOpen);
            }
            if preferences.audio.defer_quit() {
                return Ok(pert_ui::NativeCloseAction::KeepOpen);
            }
            preferences.save(ui)?;
        }
        Ok(pert_ui::NativeCloseAction::Close)
    })
    .size(Size::from([1280, 820]))?
    .run();
    // Report the failure that ended the window before one in cleaning up.
    let removed = images.remove().map_err(boxed);
    outcome?;
    removed
}

#[cfg(not(target_os = "linux"))]
fn automate(_: &[std::ffi::OsString]) -> Result<(), Box<dyn std::error::Error>> {
    Err("--mcp-ui requires Linux".into())
}

#[cfg(target_os = "linux")]
const AUTOMATE: &str = "Usage: pertylizer-studio --mcp-ui --connection-lab | --phrase-lab | --tracker-lab | --arrangement-lab | --note-grid-lab | --mod-grid-lab | --note-fx-lab | --project FILE.ptz.zip";

/// Refuses an original in a folder that Studio itself cleans up.
#[cfg(target_os = "linux")]
fn refuse_disposable(original: &Path, recovery: &Path) -> Result<(), document::Error> {
    let original = std::fs::canonicalize(original)?;
    let file = std::fs::metadata(&original)?;
    if mcp::ui::holds(recovery, &file)? || mcp::ui::Images::sweeps(&original, &file)? {
        return Err("Studio removes files in this project's folder by itself. Copy the project to another folder first".into());
    }
    Ok(())
}

/// Copies a project into the session's directory. The lab opens the copy, so that a
/// save goes there, and is not told where the original is.
#[cfg(target_os = "linux")]
fn copy_project(original: &Path, images: &mcp::ui::Images) -> Result<PathBuf, document::Error> {
    use std::io::Read;
    let name = original
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| name.to_ascii_lowercase().ends_with(".ptz.zip"))
        .ok_or("The project to copy must be a .ptz.zip file")?;
    // The user may name a link, but opening a pipe would wait for its writer.
    let mut source = perty_files::native_project::open_regular(&std::fs::canonicalize(original)?)?;
    // The temporary directory is often in memory.
    let limit: u64 = 1024 * 1024 * 1024;
    let large = || document::Error::from(format!("The project is larger than {limit} bytes"));
    if source.metadata()?.len() > limit {
        return Err(large());
    }
    let (copy, mut target) = images.copy(name)?;
    std::io::copy(&mut source.by_ref().take(limit), &mut target)?;
    // It can have grown since.
    if source.read(&mut [0])? != 0 {
        return Err(large());
    }
    Ok(copy)
}

fn lab_source(arg: &std::ffi::OsStr) -> Option<fn() -> Result<song::Song, document::Error>> {
    match arg.to_str() {
        Some("--connection-lab") => Some(song::Song::connection_lab),
        Some("--tracker-lab") => Some(app::tracker_lab),
        Some("--phrase-lab") => Some(song::Song::phrase_lab),
        Some("--arrangement-lab") => Some(app::arrangement_lab),
        Some("--note-grid-lab") => Some(song::Song::note_grid_lab),
        Some("--mod-grid-lab") => Some(song::Song::mod_grid_lab),
        Some("--note-fx-lab") => Some(song::Song::note_fx_lab),
        _ => None,
    }
}

pub(crate) fn audition_file(
    project: &Path,
    instrument: perty_project::identity::InstrumentId,
    key: perty_core::MidiNote,
    output: &Path,
) -> Result<(), document::Error> {
    use perty_render::owned_patch::jobs::audition::{Audition, CutoffControls};
    let song = song::Song::open_native(project)?;
    let snapshot = song.core.snapshot();
    let preview = Audition::prepare(
        &snapshot,
        instrument,
        key,
        perty_core::DeviceSampleRate::DVD_QUALITY,
        CutoffControls::Disabled,
    )?;
    let voices = preview.voices();
    let destination = std::path::absolute(output)?;
    let directory = destination.parent().ok_or("Invalid audition destination")?;
    let mut temporary = tempfile::NamedTempFile::new_in(directory)?;
    preview.write_note(std::io::BufWriter::new(temporary.as_file_mut()))?;
    temporary.as_file().sync_all()?;
    temporary.persist_noclobber(&destination)?;
    println!(
        "Instrument {} · MIDI {} · {} preview voices · no track mix · {}",
        instrument.as_u64(),
        key.as_u8(),
        voices.get(),
        destination.display()
    );
    Ok(())
}

pub(crate) fn render_file(
    project: &Path,
    output: &Path,
    rate: perty_core::DeviceSampleRate,
    end_tick: perty_project::automation::SongTick,
) -> Result<(), document::Error> {
    use perty_project::authoring::jobs::JobState;
    let song = song::Song::open_native(project)?;
    let _job = song.core.render_wav(
        output,
        song.core.snapshot().revision().expected(),
        rate,
        end_tick,
    )?;
    // Wait for worker retirement so a slow render cannot lose publication
    // or temporary-file diagnostics to an arbitrary wall-clock timeout.
    loop {
        let observed = song.core.workspace.render_status()?;
        if observed.joined {
            let message = song.core.workspace.render_report()?;
            if observed.state != JobState::Succeeded {
                return Err(message.into());
            }
            println!("{message}");
            song.core.workspace.forget_render()?;
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

#[cfg(test)]
mod tests;
