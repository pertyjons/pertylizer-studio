//! Writes a file that must not be there yet.
use std::{
    fs::File,
    io::{BufWriter, Write},
    path::Path,
};

/// The file appears when it is complete, and never replaces another.
pub(crate) fn write<E: From<std::io::Error>>(
    path: &Path,
    content: impl FnOnce(&mut BufWriter<&mut File>) -> Result<(), E>,
) -> Result<(), E> {
    let folder = path
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    #[cfg_attr(not(unix), expect(unused_mut))]
    let mut builder = tempfile::Builder::new();
    // Temporary files are private by default. This one becomes an ordinary file.
    #[cfg(unix)]
    let _builder = builder.permissions(std::os::unix::fs::PermissionsExt::from_mode(0o666));
    let mut temporary = builder.tempfile_in(folder)?;
    let mut writer = BufWriter::new(temporary.as_file_mut());
    content(&mut writer)?;
    writer.flush()?;
    drop(writer);
    temporary.as_file().sync_all()?;
    temporary
        .persist_noclobber(path)
        .map_err(std::io::Error::from)?;
    Ok(())
}
