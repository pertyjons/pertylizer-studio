//! Read limits, partial decoding and failed writers.
use super::*;

#[test]
fn archive_directory_input_and_decoded_limits_are_enforced() {
    let bytes = encoded(true);
    let mut limits = ArchiveLimits::DEFAULT;
    limits.format.entries = ArchiveEntryLimit::new(1);
    assert!(matches!(
        codec::decode(&mut Cursor::new(&bytes), limits),
        Err(ArchiveError::EntryLimit)
    ));
    limits = ArchiveLimits::DEFAULT;
    limits.metadata_bytes = ByteLength::new(1);
    assert!(matches!(
        codec::decode(&mut Cursor::new(&bytes), limits),
        Err(ArchiveError::MetadataLimit)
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

pub(super) struct Counted<'a> {
    pub(super) cursor: Cursor<&'a [u8]>,
    pub(super) reads: &'a Cell<usize>,
    pub(super) chunk: usize,
}
impl Read for Counted<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let n = buffer.len().min(self.chunk);
        let read = self.cursor.read(&mut buffer[..n])?;
        self.reads.set(self.reads.get() + read);
        Ok(read)
    }
}
impl Seek for Counted<'_> {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.cursor.seek(position)
    }
}

#[test]
fn quota_refusal_and_partial_decode_do_not_drain_compressed_data_on_drop() {
    let bytes = encoded(false);
    let dir = directory::read(&mut Cursor::new(&bytes), ArchiveLimits::DEFAULT).unwrap();
    let entry = dir.document("project.json").unwrap();
    let reads = Cell::new(0);
    let mut reader = Counted {
        cursor: Cursor::new(&bytes),
        reads: &reads,
        chunk: 1,
    };
    let mut limits = ArchiveLimits::DEFAULT.format;
    limits.json.bytes = crate::json::CanonicalJsonBytes::new(0);
    let mut budget = crate::format::FormatReadBudget::new(limits);
    let result = member::decode(&mut reader, entry, |input| {
        budget
            .read_json(input, entry.decoded)
            .map_err(ArchiveError::from)
    });
    assert!(result.is_err());
    assert_eq!(reads.get(), 0);
    let before_drop = Cell::new(0);
    let mut budget = crate::format::FormatReadBudget::new(ArchiveLimits::DEFAULT.format);
    let result = member::decode(&mut reader, entry, |input| {
        let result = budget
            .read_json(input, ByteLength::new(1))
            .map_err(ArchiveError::from);
        before_drop.set(reads.get());
        result
    });
    assert!(result.is_err());
    assert!(u64::try_from(before_drop.get()).unwrap() < entry.compressed.get());
    assert_eq!(reads.get(), before_drop.get());
}

#[test]
fn decompressor_does_not_read_during_unwinding() {
    let bytes = encoded(false);
    let dir = directory::read(&mut Cursor::new(&bytes), ArchiveLimits::DEFAULT).unwrap();
    let entry = dir.document("project.json").unwrap();
    let reads = Cell::new(0);
    let before_drop = Cell::new(0);
    let mut reader = Counted {
        cursor: Cursor::new(&bytes),
        reads: &reads,
        chunk: 1,
    };
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _: Result<(), ArchiveError> = member::decode(&mut reader, entry, |input| {
            let mut one = [0_u8; 1];
            input.read_exact(&mut one)?;
            before_drop.set(reads.get());
            panic!("injected decoder action panic")
        });
    }));
    assert!(result.is_err());
    assert!(u64::try_from(before_drop.get()).unwrap() < entry.compressed.get());
    assert_eq!(reads.get(), before_drop.get());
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
