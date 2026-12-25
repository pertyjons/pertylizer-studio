//! Bounded single-member decoding with exact compressed-stream closure.
use super::{ArchiveError, directory::Entry};
use crate::format::ByteLength;
use flate2::{Decompress, FlushDecompress, Status};
use std::io::{self, Read, Seek, SeekFrom};

pub(super) fn decode<R: Read + Seek, T>(
    reader: &mut R,
    entry: &Entry,
    action: impl FnOnce(&mut dyn Read) -> Result<T, ArchiveError>,
) -> Result<T, ArchiveError> {
    if entry.flags & 1 != 0 || ![0, 8].contains(&entry.method) {
        return Err(ArchiveError::Member(
            String::from_utf8_lossy(&entry.name).into_owned(),
        ));
    }
    reader.seek(SeekFrom::Start(entry.data.get()))?;
    action(&mut Member {
        source: reader,
        entry,
        remaining: entry.compressed,
        input: [0; 8192],
        start: 0,
        end: 0,
        decoder: None,
        checksum: crc32fast::Hasher::new(),
        decoded: ByteLength::new(0),
        finished: false,
    })
}

// No destructor reads the source, including on refusal or unwinding. The
// decompressor is initialized on the first read, after quota admission.
struct Member<'a, R> {
    source: &'a mut R,
    entry: &'a Entry,
    remaining: ByteLength,
    input: [u8; 8192],
    start: usize,
    end: usize,
    decoder: Option<Decompress>,
    checksum: crc32fast::Hasher,
    decoded: ByteLength,
    finished: bool,
}
fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}
impl<R: Read> Member<'_, R> {
    fn refill(&mut self) -> io::Result<()> {
        if self.start != self.end || self.remaining.get() == 0 {
            return Ok(());
        }
        let capacity = u64::try_from(self.input.len())
            .map_err(|_| invalid("compressed buffer length overflow"))?;
        let count = usize::try_from(self.remaining.get().min(capacity))
            .map_err(|_| invalid("compressed read length overflow"))?;
        let read = self.source.read(&mut self.input[..count])?;
        if read > count {
            return Err(invalid("compressed reader returned an impossible count"));
        }
        if read == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "short compressed member",
            ));
        }
        self.remaining = ByteLength::new(
            self.remaining.get()
                - u64::try_from(read).map_err(|_| invalid("compressed read count overflow"))?,
        );
        self.start = 0;
        self.end = read;
        Ok(())
    }
    fn account(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.decoded = ByteLength::new(
            self.decoded
                .get()
                .checked_add(
                    u64::try_from(bytes.len()).map_err(|_| invalid("decoded count overflow"))?,
                )
                .ok_or_else(|| invalid("decoded size overflow"))?,
        );
        if self.decoded.get() > self.entry.decoded.get() {
            return Err(invalid("decoded member exceeds declared length"));
        }
        self.checksum.update(bytes);
        Ok(())
    }
    fn finish(&mut self) -> io::Result<()> {
        if self.remaining.get() != 0 || self.start != self.end {
            return Err(invalid("bytes after compressed stream end"));
        }
        if self.decoded != self.entry.decoded || self.checksum.clone().finalize() != self.entry.crc
        {
            return Err(invalid("member length or CRC mismatch"));
        }
        self.finished = true;
        Ok(())
    }
}
impl<R: Read> Read for Member<'_, R> {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        if output.is_empty() || self.finished {
            return Ok(0);
        }
        loop {
            self.refill()?;
            if self.entry.method == 0 {
                let count = output.len().min(self.end - self.start);
                output[..count].copy_from_slice(&self.input[self.start..self.start + count]);
                self.start += count;
                self.account(&output[..count])?;
                if self.start == self.end && self.remaining.get() == 0 {
                    self.finish()?;
                }
                return Ok(count);
            }
            let decoder = self.decoder.get_or_insert_with(|| Decompress::new(false));
            let before_in = decoder.total_in();
            let before_out = decoder.total_out();
            let status = decoder
                .decompress(
                    &self.input[self.start..self.end],
                    output,
                    FlushDecompress::None,
                )
                .map_err(io::Error::other)?;
            let consumed = usize::try_from(decoder.total_in() - before_in)
                .map_err(|_| invalid("compressed count overflow"))?;
            let produced = usize::try_from(decoder.total_out() - before_out)
                .map_err(|_| invalid("decoded count overflow"))?;
            self.start += consumed;
            self.account(&output[..produced])?;
            if status == Status::StreamEnd {
                self.finish()?;
                return Ok(produced);
            }
            if produced != 0 {
                return Ok(produced);
            }
            if consumed == 0 {
                return Err(invalid("truncated or stalled DEFLATE stream"));
            }
        }
    }
}
