//! Read limits and failed writers.
use super::*;

#[test]
fn archive_entry_input_and_decoded_limits_are_enforced() {
    let bytes = encoded(true);
    let mut limits = ArchiveLimits::DEFAULT;
    limits.format.entries = ArchiveEntryLimit::new(1);
    assert!(matches!(
        codec::decode(&mut Cursor::new(&bytes), limits),
        Err(ArchiveError::EntryLimit)
    ));
    limits = ArchiveLimits::DEFAULT;
    limits.input_bytes = ByteLength::new(1);
    assert!(matches!(
        codec::decode(&mut Cursor::new(&bytes), limits),
        Err(ArchiveError::InputLimit)
    ));
    limits = ArchiveLimits::DEFAULT;
    limits.format.json.bytes = crate::json::CanonicalJsonBytes::new(1);
    assert!(codec::decode(&mut Cursor::new(&bytes), limits).is_err());
}

#[test]
fn refused_writer_leaves_staging_output_owned_by_its_caller() {
    let (document, assets) = fixture(false);
    let mut writer = Cursor::new(Vec::new());
    let mut limits = ArchiveLimits::DEFAULT;
    limits.input_bytes = ByteLength::new(1);
    assert!(matches!(
        codec::encode(
            &mut writer,
            &document,
            &assets,
            crate::format::PublicationId::from([7; 32]),
            limits
        ),
        Err(ArchiveError::InputLimit)
    ));
    assert!(!writer.get_ref().is_empty());
    writer.get_mut().clear();
    assert!(writer.get_ref().is_empty());
}

struct FailOnceWriter {
    output: Cursor<Vec<u8>>,
    failed: bool,
    writes_after_failure: usize,
}
impl Write for FailOnceWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if !self.failed {
            self.failed = true;
            return Err(io::Error::other("injected staging write failure"));
        }
        self.writes_after_failure += 1;
        self.output.write(bytes)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.output.flush()
    }
}
impl Seek for FailOnceWriter {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.output.seek(position)
    }
}

#[test]
fn early_writer_failure_retains_output_even_when_drop_attempts_more_writes() {
    let (document, assets) = fixture(false);
    let mut writer = FailOnceWriter {
        output: Cursor::new(Vec::new()),
        failed: false,
        writes_after_failure: 0,
    };
    assert!(
        codec::encode(
            &mut writer,
            &document,
            &assets,
            crate::format::PublicationId::from([7; 32]),
            ArchiveLimits::DEFAULT
        )
        .is_err()
    );
    assert!(writer.failed);
    assert!(writer.writes_after_failure > 0);
    writer.output.get_mut().clear();
    assert!(writer.output.get_ref().is_empty());
}
