use super::common::{
    EncodingOptions, MAX_CREATE_BLOCK_SIZE, MIN_CREATE_BLOCK_SIZE, commit_metadata,
    parse_compression_level,
};
use super::info::group_size_metadata;
use super::pipeline::{EncryptionContext, encode_block};
use crate::{
    ArchivePath, CommitHeader, CommitValidationLimits, ContentAead, EncryptionDescriptor,
    EncryptionScope, FileEntry, HEADER_OFFSET_SIZE, HeaderBlockIndexEntry, HeaderFrame,
    LogicalHeader, Toc, TocChange, UNENCRYPTED_DESCRIPTOR, ValidatedHeader, generate_dek,
    generate_nonce, wrap_dek_with_password,
};
use std::collections::{BTreeSet, HashMap};
use std::io::{self, Read, Seek, SeekFrom, Write};
use xxhash_rust::xxh3::Xxh3;
use zeroize::Zeroizing;

/// Maximum uncompressed size of one transport block.
pub const COMPRESSED_STREAM_BLOCK_SIZE: usize = 1024 * 1024;
const MAX_COMPRESSED_STREAM_PAYLOAD: usize = 2 * COMPRESSED_STREAM_BLOCK_SIZE;

/// Identifies a block within one transfer direction across reconnections.
///
/// Stream IDs are generated from 128 random bits, so collisions are possible
/// but extremely unlikely. A block ID must not be reused for different data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct StreamBlockId {
    /// Randomly generated identifier for the transfer direction.
    pub stream_id: [u8; 16],
    /// Zero-based index of the block within that direction.
    pub block_index: u32,
}

/// A bidirectional stream of bounded, checksummed ZAR blocks.
///
/// Writes are buffered across calls and compressed into blocks; call `flush`
/// before waiting for a peer or handing off the underlying stream. Reads
/// reject uncompressed, out-of-order, oversized, or damaged blocks. This
/// provides integrity checking, not authentication or encryption. Each
/// direction uses its own random stream ID and supports at most 2^32 blocks.
/// The legacy format does not provide stream IDs.
#[derive(Debug)]
pub struct CompressedStream<S> {
    inner: S,
    pending: Vec<u8>,
    decoded: Vec<u8>,
    decoded_position: usize,
    identified: bool,
    write_stream_id: Option<[u8; 16]>,
    read_stream_id: Option<[u8; 16]>,
    next_write_index: u64,
    next_read_index: u64,
    last_written_block: Option<StreamBlockId>,
    current_read_block: Option<StreamBlockId>,
    last_read_block: Option<StreamBlockId>,
    read_failed: bool,
    write_failed: bool,
}

impl<S> CompressedStream<S> {
    /// Wraps a readable and/or writable stream.
    pub fn new(inner: S) -> Self {
        Self {
            inner,
            pending: Vec::new(),
            decoded: Vec::new(),
            decoded_position: 0,
            identified: true,
            write_stream_id: None,
            read_stream_id: None,
            next_write_index: 0,
            next_read_index: 0,
            last_written_block: None,
            current_read_block: None,
            last_read_block: None,
            read_failed: false,
            write_failed: false,
        }
    }

    /// Wraps the legacy transport format, which has no globally unique block IDs.
    pub fn new_legacy(inner: S) -> Self {
        let mut stream = Self::new(inner);
        stream.identified = false;
        stream
    }

    /// Restarts identified directions at the specified next block boundaries.
    ///
    /// Callers must replay the same block contents and boundaries for the same
    /// IDs, and discard any partially delivered block before resuming. They
    /// must coordinate checkpoints and acknowledgements with their peer; this
    /// method does not reconnect or retransmit automatically.
    pub fn resume(
        inner: S,
        next_write: Option<StreamBlockId>,
        next_read: Option<StreamBlockId>,
    ) -> Self {
        let mut stream = Self::new(inner);
        if let Some(id) = next_write {
            stream.write_stream_id = Some(id.stream_id);
            stream.next_write_index = u64::from(id.block_index);
        }
        if let Some(id) = next_read {
            stream.read_stream_id = Some(id.stream_id);
            stream.next_read_index = u64::from(id.block_index);
        }
        stream
    }

    /// Returns the last block fully written to the underlying stream, if identified.
    /// This does not imply that the peer received or committed it.
    pub fn last_written_block(&self) -> Option<StreamBlockId> {
        self.last_written_block
    }

    /// Returns the last block fully delivered to the reader, if identified.
    pub fn last_read_block(&self) -> Option<StreamBlockId> {
        self.last_read_block
    }

    /// Returns the identity of the next write, including a failed partial write.
    pub fn next_write_block(&self) -> Option<StreamBlockId> {
        Some(StreamBlockId {
            stream_id: self.write_stream_id?,
            block_index: u32::try_from(self.next_write_index).ok()?,
        })
    }
}

impl<S: Write> CompressedStream<S> {
    fn write_block(&mut self) -> io::Result<()> {
        if self.pending.is_empty() {
            return Ok(());
        }
        let block_index = u32::try_from(self.next_write_index)
            .map_err(|_| io::Error::other("transport block index exhausted"))?;
        let mut contents = Vec::new();
        let id = if self.identified {
            let stream_id = match self.write_stream_id {
                Some(id) => id,
                None => {
                    let mut id = [0; 16];
                    getrandom::fill(&mut id)
                        .map_err(|error| io::Error::other(error.to_string()))?;
                    self.write_stream_id = Some(id);
                    id
                }
            };
            contents.extend_from_slice(&stream_id);
            Some(StreamBlockId {
                stream_id,
                block_index,
            })
        } else {
            None
        };
        contents.extend_from_slice(&self.pending);
        let frame = crate::BlockFrame::from_uncompressed_compressed(
            block_index,
            &contents,
            EncodingOptions::default().compression_level,
        )
        .map_err(io::Error::other)?;
        if let Err(error) = frame.write_to(&mut self.inner) {
            self.write_failed = true;
            return Err(io::Error::other(error));
        }
        self.pending.clear();
        self.last_written_block = id;
        self.next_write_index += 1;
        Ok(())
    }

    /// Flushes pending data and returns the underlying stream.
    ///
    /// Any decoded bytes not yet read from this wrapper are discarded.
    pub fn finish(mut self) -> io::Result<S> {
        self.flush()?;
        Ok(self.inner)
    }
}

impl<S: Write> Write for CompressedStream<S> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.write_failed {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "transport write failed; resume on a new stream",
            ));
        }
        if !bytes.is_empty() && self.next_write_index > u64::from(u32::MAX) {
            return Err(io::Error::other("transport block index exhausted"));
        }
        let count = bytes
            .len()
            .min(COMPRESSED_STREAM_BLOCK_SIZE - self.pending.len());
        self.pending.extend_from_slice(&bytes[..count]);
        if self.pending.len() == COMPRESSED_STREAM_BLOCK_SIZE {
            self.write_block()?;
        }
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.write_failed {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "transport write failed; resume on a new stream",
            ));
        }
        self.write_block()?;
        if let Err(error) = self.inner.flush() {
            self.write_failed = true;
            return Err(error);
        }
        Ok(())
    }
}

impl<S: Read> Read for CompressedStream<S> {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        if output.is_empty() {
            return Ok(0);
        }
        if self.read_failed {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "transport read failed; resume on a new stream",
            ));
        }
        if self.decoded_position == self.decoded.len() {
            let mut first = [0_u8; 1];
            if self.inner.read(&mut first)? == 0 {
                return Ok(0);
            }
            let result = (|| -> io::Result<()> {
                let mut input = first.as_slice().chain(&mut self.inner);
                let frame = crate::BlockFrame::read_from(&mut input, MAX_COMPRESSED_STREAM_PAYLOAD)
                    .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
                if frame.flags != 0 || u64::from(frame.block_index) != self.next_read_index {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "invalid transport block",
                    ));
                }
                let decoded = frame
                    .uncompressed_at_most(
                        COMPRESSED_STREAM_BLOCK_SIZE + if self.identified { 16 } else { 0 },
                    )
                    .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
                if self.identified {
                    if decoded.len() <= 16 {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "missing transport block identity or data",
                        ));
                    }
                    let mut stream_id = [0; 16];
                    stream_id.copy_from_slice(&decoded[..16]);
                    if self
                        .read_stream_id
                        .is_some_and(|expected| expected != stream_id)
                    {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "transport stream identity changed",
                        ));
                    }
                    self.read_stream_id = Some(stream_id);
                    self.current_read_block = Some(StreamBlockId {
                        stream_id,
                        block_index: frame.block_index,
                    });
                }
                if decoded.is_empty() {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "empty transport block",
                    ));
                }
                self.decoded = decoded;
                self.decoded_position = if self.identified { 16 } else { 0 };
                self.next_read_index += 1;
                Ok(())
            })();
            if let Err(error) = result {
                self.read_failed = true;
                return Err(error);
            }
        }
        let count = output.len().min(self.decoded.len() - self.decoded_position);
        output[..count]
            .copy_from_slice(&self.decoded[self.decoded_position..self.decoded_position + count]);
        self.decoded_position += count;
        if self.decoded_position == self.decoded.len() {
            self.last_read_block = self.current_read_block.take();
        }
        Ok(count)
    }
}

#[cfg(all(test, feature = "foreign-archives", feature = "encryption"))]
mod tests {
    use super::*;

    struct FailingWriter {
        fail_write: bool,
        fail_flush: bool,
    }

    impl Write for FailingWriter {
        fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
            if self.fail_write {
                Err(io::Error::other("write failed"))
            } else {
                Ok(buffer.len())
            }
        }

        fn flush(&mut self) -> io::Result<()> {
            if self.fail_flush {
                Err(io::Error::other("flush failed"))
            } else {
                Ok(())
            }
        }
    }

    #[test]
    fn write_and_flush_failures_latch_the_writer() {
        let mut stream = CompressedStream::new(FailingWriter {
            fail_write: true,
            fail_flush: false,
        });
        stream.write_all(b"data").unwrap();
        assert!(
            stream
                .flush()
                .unwrap_err()
                .to_string()
                .contains("write failed")
        );
        assert_eq!(
            stream.write(b"more").unwrap_err().kind(),
            io::ErrorKind::BrokenPipe
        );
        assert_eq!(
            stream.flush().unwrap_err().kind(),
            io::ErrorKind::BrokenPipe
        );

        let mut stream = CompressedStream::new(FailingWriter {
            fail_write: false,
            fail_flush: true,
        });
        stream.write_all(b"data").unwrap();
        assert!(
            stream
                .flush()
                .unwrap_err()
                .to_string()
                .contains("flush failed")
        );
        assert_eq!(
            stream.write(b"more").unwrap_err().kind(),
            io::ErrorKind::BrokenPipe
        );
    }

    #[test]
    fn exhausted_write_index_is_rejected_before_and_during_flush() {
        let mut stream = CompressedStream::new(Vec::new());
        stream.next_write_index = u64::from(u32::MAX) + 1;
        assert!(
            stream
                .write(b"data")
                .unwrap_err()
                .to_string()
                .contains("exhausted")
        );

        let mut stream = CompressedStream::new(Vec::new());
        stream.pending.extend_from_slice(b"data");
        stream.next_write_index = u64::from(u32::MAX) + 1;
        assert!(
            stream
                .flush()
                .unwrap_err()
                .to_string()
                .contains("exhausted")
        );
    }

    #[test]
    fn legacy_empty_block_is_rejected_and_read_error_is_latched() {
        let frame = crate::BlockFrame::from_uncompressed_compressed(0, b"", 3).unwrap();
        let mut encoded = Vec::new();
        frame.write_to(&mut encoded).unwrap();
        let mut stream = CompressedStream::new_legacy(io::Cursor::new(encoded));
        let mut output = [0; 1];
        assert_eq!(stream.read(&mut []).unwrap(), 0);
        assert_eq!(
            stream.read(&mut output).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert_eq!(
            stream.read(&mut output).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );

        let mut stream = CompressedStream::new_legacy(io::Cursor::new(Vec::<u8>::new()));
        assert_eq!(stream.read(&mut output).unwrap(), 0);
    }
}

/// A regular file to add to a new archive. The reader is consumed to EOF.
pub struct StreamInput<'a> {
    pub path: &'a str,
    pub reader: &'a mut dyn Read,
}

/// Optional password encryption for a streamed archive.
#[derive(Clone, Copy)]
pub struct StreamEncryption<'a> {
    pub password: &'a [u8],
    pub algorithm: ContentAead,
    pub scope: EncryptionScope,
}

/// Creates a single-commit ZAR archive from regular-file readers.
///
/// `archive` must be empty and support writing at seeked positions (not append
/// mode). Files are read sequentially in bounded blocks; this API does not
/// deduplicate or preserve filesystem metadata. An error may leave a partial
/// archive in the destination. The caller is responsible for flushing it.
pub fn create_archive_from_readers(
    archive: &mut (impl Write + Seek),
    inputs: &mut [StreamInput<'_>],
    options: EncodingOptions,
    encryption: Option<StreamEncryption<'_>>,
) -> Result<(), Box<dyn std::error::Error>> {
    create_archive_from_readers_with_metadata(archive, inputs, &[], &[], options, encryption)
}

/// Creates a single-commit archive with explicit directories and entry metadata.
pub fn create_archive_from_readers_with_metadata(
    archive: &mut (impl Write + Seek),
    inputs: &mut [StreamInput<'_>],
    directories: &[ArchivePath],
    entry_metadata: &[crate::EntryMetadata],
    options: EncodingOptions,
    encryption: Option<StreamEncryption<'_>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let entries: Vec<_> = directories
        .iter()
        .cloned()
        .map(|path| TocChange::PutDirectory { path })
        .collect();
    create_archive_from_readers_with_entries(
        archive,
        inputs,
        &entries,
        entry_metadata,
        options,
        encryption,
    )
}

/// Creates a single-commit archive with non-file entries and entry metadata.
///
/// `entries` may contain directory, symbolic link, hard-link, reparse point,
/// named pipe, Unix socket, and device additions. Hard links must target a
/// regular file provided by `inputs` or a prior hard-link entry. Paths must be
/// unique across all inputs and entries.
pub fn create_archive_from_readers_with_entries(
    archive: &mut (impl Write + Seek),
    inputs: &mut [StreamInput<'_>],
    entries: &[TocChange],
    entry_metadata: &[crate::EntryMetadata],
    options: EncodingOptions,
    encryption: Option<StreamEncryption<'_>>,
) -> Result<(), Box<dyn std::error::Error>> {
    if !(MIN_CREATE_BLOCK_SIZE..=MAX_CREATE_BLOCK_SIZE).contains(&options.block_size) {
        return Err("invalid streaming block size".into());
    }
    parse_compression_level(&options.compression_level.to_string())?;
    let mut paths = Vec::with_capacity(inputs.len());
    let mut seen = BTreeSet::new();
    for input in inputs.iter() {
        let path = ArchivePath::new(input.path)?;
        if !seen.insert(path.clone()) {
            return Err(format!("duplicate archive path: {path}").into());
        }
        paths.push(path);
    }
    let mut check_toc = Toc::default();
    let mut placeholder = paths
        .iter()
        .map(|path| {
            Ok(TocChange::PutFile {
                path: path.clone(),
                entry: FileEntry::new(0, Vec::new())?,
            })
        })
        .collect::<Result<Vec<_>, crate::TocError>>()?;
    for entry in entries {
        let path = match entry {
            TocChange::PutDirectory { path }
            | TocChange::PutSymlink { path, .. }
            | TocChange::PutHardLink { path, .. }
            | TocChange::PutWindowsReparsePoint { path, .. }
            | TocChange::PutNamedPipe { path }
            | TocChange::PutUnixSocket { path }
            | TocChange::PutDevice { path, .. } => path,
            _ => return Err("stream entries must be non-file additions".into()),
        };
        if !seen.insert(path.clone()) {
            return Err(format!("duplicate archive path: {path}").into());
        }
        if let TocChange::PutHardLink { target, .. } = entry
            && !seen.contains(target)
        {
            return Err(format!("hard-link target is not an earlier input: {target}").into());
        }
        placeholder.push(entry.clone());
    }
    check_toc.apply_archive_commit(1_u32.to_le_bytes(), &placeholder)?;
    let mut metadata_paths = BTreeSet::new();
    for entry in entry_metadata {
        if !seen.contains(&entry.path) || !metadata_paths.insert(entry.path.clone()) {
            return Err("entry metadata must identify a unique input path".into());
        }
    }

    if archive.seek(SeekFrom::End(0))? != 0 {
        return Err("streaming archive destination must be empty".into());
    }
    archive.seek(SeekFrom::Start(0))?;
    crate::write_container_magic(archive)?;
    archive.write_all(&0_u64.to_le_bytes())?;
    archive.write_all(&0_u64.to_le_bytes())?;

    let cid = 1_u32.to_le_bytes();
    let (descriptor_bytes, dek, scope, data_encryption) = match encryption {
        Some(encryption) => {
            let dek = Zeroizing::new(generate_dek()?);
            let descriptor = EncryptionDescriptor::Password {
                scope: encryption.scope,
                algorithm: encryption.algorithm,
                nonce: generate_nonce()?,
                key_wrap: wrap_dek_with_password(
                    encryption.password,
                    &dek,
                    encryption.algorithm,
                    65_536,
                    3,
                    1,
                )?,
            };
            let data_encryption = matches!(
                encryption.scope,
                EncryptionScope::Data | EncryptionScope::HeaderAndData
            )
            .then(|| {
                EncryptionContext::new(
                    Zeroizing::new(*dek),
                    CommitHeader::new(0, cid, 0, 0).expect("valid commit identity"),
                    encryption.algorithm,
                )
            });
            (
                descriptor.encode()?,
                Some(dek),
                Some(encryption.scope),
                data_encryption,
            )
        }
        None => (UNENCRYPTED_DESCRIPTOR.to_vec(), None, None, None),
    };

    let limits = CommitValidationLimits::default();
    let mut changes = Vec::with_capacity(inputs.len());
    let mut block_index = Vec::new();
    let mut block_sizes = HashMap::new();
    let mut buffer = vec![0_u8; options.block_size];
    let mut data_size = 0_u64;
    for (input, path) in inputs.iter_mut().zip(paths) {
        let mut size = 0_u64;
        let mut indices = Vec::new();
        let mut checksum = Xxh3::new();
        loop {
            let mut filled = 0;
            while filled < buffer.len() {
                match input.reader.read(&mut buffer[filled..]) {
                    Ok(0) => break,
                    Ok(count) => filled += count,
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                    Err(error) => return Err(error.into()),
                }
            }
            if filled == 0 {
                break;
            }
            if block_index.len() as u64 >= limits.max_blocks {
                return Err("archive exceeds the block limit".into());
            }
            let index = u32::try_from(block_index.len())?;
            let bytes = &buffer[..filled];
            size = size
                .checked_add(filled as u64)
                .ok_or("file size overflow")?;
            checksum.update(bytes);
            let frame = encode_block(
                index,
                bytes,
                options.compression_level,
                false,
                data_encryption.as_ref(),
            )?;
            let encoded_size = u64::try_from(frame.write_to_counted(archive)?)?;
            block_index.push(HeaderBlockIndexEntry {
                index,
                offset: data_size,
                encoded_size,
            });
            data_size = data_size
                .checked_add(encoded_size)
                .ok_or("archive size overflow")?;
            block_sizes.insert(index, frame.payload.len() as u64);
            indices.push(index);
        }
        let mut entry = FileEntry::new(size, indices)?;
        if size != 0 {
            entry = entry.with_checksum(checksum.digest());
        }
        changes.push(TocChange::PutFile { path, entry });
    }

    changes.extend_from_slice(entries);
    let logical = LogicalHeader::with_block_size(changes, options.block_size as u32)
        .with_block_index(block_index)
        .with_entry_metadata(entry_metadata.to_vec());
    let mut metadata = group_size_metadata(&logical, &block_sizes)?;
    metadata.extend(commit_metadata(None)?);
    let descriptor_bytes = crate::commit_name::descriptor_with_name(&descriptor_bytes, &metadata)?;
    let header_bytes = logical.with_metadata(metadata).encode()?;
    let build_header = |commit_header| {
        if matches!(
            scope,
            Some(EncryptionScope::Header | EncryptionScope::HeaderAndData)
        ) {
            HeaderFrame::from_uncompressed_encrypted(
                commit_header,
                &header_bytes,
                descriptor_bytes.clone(),
                options.compression_level,
                dek.as_deref().expect("encrypted header has a key"),
            )
        } else {
            HeaderFrame::from_uncompressed(
                commit_header,
                &header_bytes,
                descriptor_bytes.clone(),
                options.compression_level,
            )
        }
    };
    let provisional = build_header(CommitHeader::new(0, cid, data_size, 0)?)?;
    let header_size = u32::try_from(provisional.encoded_size()?)?;
    let header = build_header(CommitHeader::new(0, cid, data_size, header_size)?)?;
    ValidatedHeader::from_header_frame(header.clone(), limits, dek.as_deref())?;
    let header_offset = crate::CONTAINER_HEADER_SIZE
        .checked_add(HEADER_OFFSET_SIZE)
        .and_then(|offset| offset.checked_add(data_size))
        .ok_or("archive size overflow")?;
    header.write_to(archive)?;
    archive.write_all(&header_offset.to_le_bytes())?;
    let end = archive.stream_position()?;
    archive.seek(SeekFrom::Start(4))?;
    archive.write_all(&header_offset.to_le_bytes())?;
    if archive.stream_position()? != crate::CONTAINER_HEADER_SIZE {
        return Err("archive destination did not write at the requested position".into());
    }
    archive.seek(SeekFrom::Start(end))?;
    Ok(())
}
