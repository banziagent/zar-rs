//! Shared import metadata, special-entry handling, and non-ZIP/7z readers.

use crate::operations::common::{ProgressReporter, copy_interruptibly};
use crate::operations::pipeline::{TreeEntry, TreeEntryKind};
use crate::{ArchivePath, DeviceKind, EntryMetadata};
#[cfg(target_os = "wasi")]
use flate2::read::MultiGzDecoder;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::fs::{File, OpenOptions};
use std::io::{self, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use tempfile::TempDir;
use zeroize::Zeroizing;

pub(super) const MAX_IMPORTED_LINK_DATA: u64 = 16 * 1024;
pub(super) const TAR_READ_BUFFER_SIZE: usize = 1024 * 1024;
pub(super) const TAR_COPY_BUFFER_SIZE: u64 = 128 * 1024;
#[cfg(not(target_arch = "wasm32"))]
const MAX_DECODER_MEMORY_BYTES: usize = 1024 * 1024 * 1024;

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn decoder_worker_count() -> usize {
    crate::operations::common::compression_worker_count(
        crate::operations::common::CREATE_BLOCK_SIZE,
    )
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn decoder_memory_limit() -> u64 {
    let budget = crate::operations::common::available_memory_bytes()
        .saturating_mul(crate::operations::common::DEFAULT_MEMORY_BUDGET_PERCENT)
        / 100;
    u64::try_from(budget.min(MAX_DECODER_MEMORY_BYTES)).unwrap_or(u64::MAX)
}

/// Passwords for encrypted ZIP, 7z, and RAR source archives, keyed by input path.
///
/// Keys must match source paths passed to create/add or the archive path being extracted.
/// ZIP and RAR passwords are passed as bytes; 7z passwords must contain valid UTF-8 text.
#[derive(Default)]
pub struct InputArchivePasswords {
    entries: HashMap<PathBuf, Zeroizing<Vec<u8>>>,
}

impl InputArchivePasswords {
    /// Associates a source archive path with its password.
    pub fn insert(&mut self, path: impl Into<PathBuf>, password: impl AsRef<[u8]>) {
        self.entries
            .insert(path.into(), Zeroizing::new(password.as_ref().to_vec()));
    }

    /// Returns the password associated with a source archive path.
    pub fn get(&self, path: &Path) -> Option<&[u8]> {
        self.entries.get(path).map(|password| password.as_slice())
    }
}

impl fmt::Debug for InputArchivePasswords {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("InputArchivePasswords")
            .field("entry_count", &self.entries.len())
            .finish()
    }
}

pub(in crate::operations) struct ScannedInputs {
    pub entries: Vec<TreeEntry>,
    pub warnings: Vec<String>,
    pub(super) _temporary_dirs: Vec<TempDir>,
}

#[derive(Debug)]
pub(in crate::operations) struct TarImportMetadata {
    pub(super) entries: HashMap<String, EntryMetadata>,
    pub(super) warnings: Vec<String>,
    pub(super) special_entries: Vec<TreeEntry>,
    pub(super) tree_entries: Vec<TreeEntry>,
}

impl TarImportMetadata {
    pub(in crate::operations) fn apply_to_tree_entries(
        mut self,
        entries: &mut Vec<TreeEntry>,
    ) -> Vec<String> {
        for entry in entries.iter_mut() {
            if let Some(metadata) = self.entries.remove(&entry.archive_path) {
                entry.modified_unix_millis = metadata.modified_unix_millis;
                entry.created_unix_millis = metadata.created_unix_millis;
                entry.accessed_unix_millis = metadata.accessed_unix_millis;
                entry.archive_metadata = Some(metadata);
            }
        }
        entries.extend(self.special_entries);
        self.warnings
    }

    pub(in crate::operations) fn into_tree_entries(mut self) -> (Vec<TreeEntry>, Vec<String>) {
        let mut entries = std::mem::take(&mut self.tree_entries);
        let warnings = self.apply_to_tree_entries(&mut entries);
        (entries, warnings)
    }
}

pub(super) type PaxRecord = (String, Vec<u8>);
pub(super) type TarPaxReparsePoint = (u32, Vec<u8>, bool);

#[derive(Clone, Copy)]
pub(in crate::operations) enum ImportArchiveKind {
    Zip,
    SevenZip,
    Rar,
    Iso,
    Tar,
    TarBzip2,
    TarGz,
    TarXz,
    TarLzma,
    TarZstd,
    Bzip2,
    Gzip,
    Xz,
    Zstd,
}

pub(super) struct InterruptibleIsoReader<'a, 'b> {
    pub(super) file: File,
    pub(super) progress: &'a ProgressReporter<'b>,
}

impl Read for InterruptibleIsoReader<'_, '_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.progress.is_cancelled() {
            return Err(io::Error::other("operation cancelled"));
        }
        self.file.read(buf)
    }
}

impl Seek for InterruptibleIsoReader<'_, '_> {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.progress.check_cancelled()?;
        self.file.seek(position)
    }
}

pub(in crate::operations) fn extract_iso(
    source: &Path,
    destination: &Path,
    progress: &ProgressReporter<'_>,
) -> Result<(), Box<dyn std::error::Error>> {
    progress.check_cancelled()?;
    let reader = InterruptibleIsoReader {
        file: File::open(source)?,
        progress,
    };
    let options = libmkiso::IsoReadOptions {
        namespace: libmkiso::IsoNamespace::PreferRockRidge,
        ..Default::default()
    };
    let iso = libmkiso::IsoReader::open_with_options(reader, options)?;
    let (mut reader, index) = iso.into_parts();
    for (entry, extents) in index.entries.iter().zip(&index.extents) {
        progress.check_cancelled()?;
        if entry.link_target.is_some() {
            return Err(format!("ISO symbolic links are not supported: {:?}", entry.name).into());
        }
        if let Some(metadata) = &entry.unix {
            let file_type = metadata.mode & 0o170000;
            let expected = if entry.directory { 0o040000 } else { 0o100000 };
            if file_type != 0 && file_type != expected {
                return Err(
                    format!("ISO special entries are not supported: {:?}", entry.name).into(),
                );
            }
        }
        let archive_path = ArchivePath::new(entry.name.clone())
            .map_err(|error| format!("invalid ISO entry path {:?}: {error}", entry.name))?;
        let output_path = destination.join(archive_path.as_str());
        if entry.directory {
            std::fs::create_dir_all(&output_path)?;
            continue;
        }
        let parent = output_path
            .parent()
            .ok_or("ISO entry has no parent directory")?;
        std::fs::create_dir_all(parent)?;
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&output_path)?;
        let mut total = 0_u64;
        for extent in extents {
            reader.seek(SeekFrom::Start(extent.offset))?;
            let copied =
                copy_interruptibly(&mut (&mut reader).take(extent.size), &mut output, progress)?;
            if copied != extent.size {
                return Err(format!("truncated ISO entry: {:?}", entry.name).into());
            }
            total = total.checked_add(copied).ok_or("ISO entry size overflow")?;
        }
        if total != entry.size {
            return Err(format!("ISO entry size mismatch: {:?}", entry.name).into());
        }
    }
    Ok(())
}

pub(crate) fn extract_rar_with_password(
    source: &Path,
    destination: &Path,
    progress: &ProgressReporter<'_>,
    password: Option<&[u8]>,
) -> Result<Vec<TreeEntry>, Box<dyn std::error::Error>> {
    progress.check_cancelled()?;
    let cancellation = rars::ReadCancellation::new();
    #[cfg(not(target_os = "wasi"))]
    let result = std::thread::scope(|scope| {
        let (finished, signal) = std::sync::mpsc::channel::<()>();
        let watcher = if progress.0.is_some() {
            let watcher_cancellation = cancellation.clone();
            Some(scope.spawn(move || {
                loop {
                    if progress.is_cancelled() {
                        watcher_cancellation.cancel();
                        break;
                    }
                    match signal.recv_timeout(std::time::Duration::from_millis(20)) {
                        Ok(()) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                    }
                }
            }))
        } else {
            None
        };
        let result = extract_rar_inner(source, destination, progress, &cancellation, password);
        drop(finished);
        if let Some(watcher) = watcher {
            watcher.join().expect("RAR cancellation watcher panicked");
        }
        result
    });
    #[cfg(target_os = "wasi")]
    let result = extract_rar_inner(source, destination, progress, &cancellation, password);
    let entries = result?;
    progress.check_cancelled()?;
    Ok(entries)
}

pub(super) fn extract_rar_inner(
    source: &Path,
    destination: &Path,
    progress: &ProgressReporter<'_>,
    cancellation: &rars::ReadCancellation,
    password: Option<&[u8]>,
) -> Result<Vec<TreeEntry>, Box<dyn std::error::Error>> {
    let options =
        rars::ArchiveReadOptions::with_optional_password(password).with_cancellation(cancellation);
    let archive = match rars::ArchiveReader::read_reader_with_options(File::open(source)?, options)
    {
        Ok(archive) => archive,
        Err(error) if error.kind() == rars::ErrorKind::PasswordRequired => {
            return Err("encrypted RAR headers require a source archive password".into());
        }
        Err(error) if error.kind() == rars::ErrorKind::BadPassword => {
            return Err("incorrect RAR password".into());
        }
        Err(error) => return Err(error.into()),
    };
    let is_volume = match &archive {
        rars::Archive::Rar13(archive) => archive.main.is_volume(),
        rars::Archive::Rar15To40(archive) => archive.main.is_volume(),
        rars::Archive::Rar50Plus(archive) => archive.main.is_volume(),
        _ => return Err("unsupported RAR archive format".into()),
    };
    if is_volume {
        return Err("multi-volume RAR archives are not supported".into());
    }
    for member in archive.members() {
        progress.check_cancelled()?;
        let meta = &member.meta;
        if meta.is_encrypted && password.is_none() {
            return Err("encrypted RAR entries require a source archive password".into());
        }
        if meta.is_split_before || meta.is_split_after {
            return Err("split RAR entries are not supported".into());
        }
        if matches!(meta.attr_source(), rars::AttrSource::Unix) {
            let file_type = meta.file_attr & 0o170000;
            if file_type != 0
                && file_type != 0o100000
                && file_type != 0o040000
                && file_type != 0o120000
                && rar_special_kind(meta.attr_source(), meta.file_attr).is_none()
            {
                return Err("unsupported Unix entry type in RAR archive".into());
            }
        }
        let name = member.decoded_name(None)?;
        rar_entry_path(&name, meta.is_directory)?;
    }
    let special_entries = std::cell::RefCell::new(Vec::new());
    let mut reparse_payloads = Vec::new();
    let mut pending_links = Vec::new();
    archive.extract_with_links(
        options,
        |entry| {
            progress.check_cancelled()?;
            let name = rars::filename::decoded_name(&entry.name, entry.name_is_unicode, None)?;
            let path = rar_entry_path(&name, entry.is_directory)?;
            if matches!(entry.attr_source, rars::AttrSource::Dos) && entry.file_attr & 0x400 != 0 {
                let payload = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
                reparse_payloads.push((
                    path,
                    std::sync::Arc::clone(&payload),
                    entry.file_attr & 0x10 != 0 || entry.is_directory,
                ));
                return Ok(Box::new(BoundedCaptureWriter(payload)));
            }
            if let Some(kind) = rar_special_kind(entry.attr_source, entry.file_attr) {
                special_entries
                    .borrow_mut()
                    .push(imported_tree_entry(path, kind, 0));
                return Ok(Box::new(io::sink()));
            }
            let output_path = destination.join(path.as_str());
            if entry.is_directory {
                std::fs::create_dir_all(&output_path)?;
                return Ok(Box::new(io::sink()));
            }
            let parent = output_path
                .parent()
                .ok_or_else(|| io::Error::other("RAR entry has no parent directory"))?;
            std::fs::create_dir_all(parent)?;
            let file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&output_path)?;
            Ok(Box::new(file))
        },
        |entry, link| {
            progress.check_cancelled()?;
            let name = rars::filename::decoded_name(&entry.name, entry.name_is_unicode, None)?;
            let path = rar_entry_path(&name, entry.is_directory)?;
            match link {
                rars::ExtractedLink::Symlink { target, directory } => {
                    let imported = if matches!(entry.attr_source, rars::AttrSource::Dos)
                        && entry.file_attr & 0x400 != 0
                    {
                        imported_reparse_point(
                            path,
                            target,
                            directory || entry.file_attr & 0x10 != 0 || entry.is_directory,
                        )
                    } else {
                        imported_symlink(path, target)
                    }
                    .map_err(|error| {
                        io::Error::new(io::ErrorKind::InvalidData, error.to_string())
                    })?;
                    special_entries.borrow_mut().push(imported);
                    Ok(())
                }
                rars::ExtractedLink::Junction { target } => {
                    let imported = imported_reparse_point(path, target, true).map_err(|error| {
                        io::Error::new(io::ErrorKind::InvalidData, error.to_string())
                    })?;
                    special_entries.borrow_mut().push(imported);
                    Ok(())
                }
                rars::ExtractedLink::HardLink { target } => {
                    pending_links.push((path, rar_entry_path(target, false)?, true));
                    Ok(())
                }
                rars::ExtractedLink::FileCopy { target } => {
                    pending_links.push((path, rar_entry_path(target, false)?, false));
                    Ok(())
                }
                _ => Err(
                    io::Error::new(io::ErrorKind::InvalidData, "unsupported RAR link type").into(),
                ),
            }
        },
    )?;
    let mut special_entries = special_entries.into_inner();
    for (path, payload, is_directory) in reparse_payloads {
        let payload = std::mem::take(
            &mut *payload
                .lock()
                .map_err(|_| io::Error::other("RAR reparse capture mutex poisoned"))?,
        );
        let imported = imported_reparse_point(path, &payload, is_directory)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error.to_string()))?;
        special_entries.push(imported);
    }
    for (path, target, is_hard_link) in pending_links {
        progress.check_cancelled()?;
        let source_path = destination.join(target.as_str());
        let output_path = destination.join(path.as_str());
        if !std::fs::symlink_metadata(&source_path)?
            .file_type()
            .is_file()
        {
            return Err(format!(
                "RAR link target is not a regular archive file: {}",
                target.as_str()
            )
            .into());
        }
        let parent = output_path
            .parent()
            .ok_or_else(|| io::Error::other("RAR link has no parent directory"))?;
        std::fs::create_dir_all(parent)?;
        if is_hard_link {
            std::fs::hard_link(source_path, output_path)?;
        } else {
            let mut input = File::open(source_path)?;
            let mut output = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(output_path)?;
            copy_interruptibly(&mut input, &mut output, progress)?;
        }
    }
    progress.check_cancelled()?;
    Ok(special_entries)
}

pub(super) struct BoundedCaptureWriter(pub(super) std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

impl io::Write for BoundedCaptureWriter {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        let mut payload = self
            .0
            .lock()
            .map_err(|_| io::Error::other("RAR reparse capture mutex poisoned"))?;
        if payload
            .len()
            .checked_add(buffer.len())
            .is_none_or(|size| size > MAX_IMPORTED_LINK_DATA as usize)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "RAR reparse data exceeds the supported size limit",
            ));
        }
        payload.extend_from_slice(buffer);
        Ok(buffer.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(super) fn rar_special_kind(source: rars::AttrSource, file_attr: u64) -> Option<TreeEntryKind> {
    if source != rars::AttrSource::Unix {
        return None;
    }
    match file_attr & 0o170000 {
        0o010000 => Some(TreeEntryKind::NamedPipe),
        0o140000 => Some(TreeEntryKind::UnixSocket),
        // RAR stores the Unix mode, but not a device's major/minor numbers.
        0o020000 => Some(TreeEntryKind::Device {
            kind: DeviceKind::Character,
            major: 0,
            minor: 0,
        }),
        0o060000 => Some(TreeEntryKind::Device {
            kind: DeviceKind::Block,
            major: 0,
            minor: 0,
        }),
        _ => None,
    }
}

pub(super) fn rar_entry_path(name: &[u8], is_directory: bool) -> Result<ArchivePath, io::Error> {
    let text = std::str::from_utf8(name)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?
        .replace('\\', "/");
    let path = if is_directory {
        text.trim_end_matches('/')
    } else {
        &text
    };
    ArchivePath::new(path.to_owned()).map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("invalid RAR entry path {text:?}: {error}"),
        )
    })
}

pub(in crate::operations) fn extract_compressed_file<R: Read>(
    mut decoder: R,
    destination: &Path,
    input: &Path,
    suffix: &str,
    progress: &ProgressReporter<'_>,
) -> Result<(), Box<dyn std::error::Error>> {
    let source_name = input
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("compressed input has no valid filename")?;
    let suffix_start = source_name
        .len()
        .checked_sub(suffix.len())
        .ok_or_else(|| format!("compressed input must have a filename before {suffix}"))?;
    let output_name = source_name
        .get(..suffix_start)
        .filter(|name| !name.is_empty())
        .filter(|_| {
            source_name
                .get(suffix_start..)
                .is_some_and(|actual| actual.eq_ignore_ascii_case(suffix))
        })
        .ok_or_else(|| format!("compressed input must have a filename before {suffix}"))?;
    let archive_path = ArchivePath::new(output_name.to_owned())
        .map_err(|error| format!("invalid compressed output path {output_name:?}: {error}"))?;
    let output_path = destination.join(archive_path.as_str());
    if let Some(parent) = output_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&output_path)?;
    copy_interruptibly(&mut decoder, &mut output, progress)?;
    Ok(())
}

pub(super) fn imported_tree_entry(path: ArchivePath, kind: TreeEntryKind, size: u64) -> TreeEntry {
    TreeEntry {
        archive_path: path.as_str().to_owned(),
        source_path: PathBuf::new(),
        kind,
        size,
        modified_unix_millis: None,
        created_unix_millis: None,
        accessed_unix_millis: None,
        archive_metadata: None,
    }
}

pub(super) fn decode_link_target(bytes: &[u8]) -> Result<String, io::Error> {
    let target = match std::str::from_utf8(bytes) {
        Ok(target) => target.to_owned(),
        Err(_) if bytes.len().is_multiple_of(2) => {
            let words = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                .collect::<Vec<_>>();
            String::from_utf16(&words)
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?
        }
        Err(error) => return Err(io::Error::new(io::ErrorKind::InvalidData, error)),
    };
    let target = target.trim_end_matches('\0');
    if target.is_empty() || target.contains('\0') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "empty or NUL-containing imported link target",
        ));
    }
    Ok(target.to_owned())
}

pub(super) fn read_imported_link_data(
    reader: &mut (impl Read + ?Sized),
    expected_size: u64,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    if expected_size > MAX_IMPORTED_LINK_DATA {
        return Err("imported link data exceeds the supported size limit".into());
    }
    let mut data = Vec::with_capacity(expected_size as usize);
    reader
        .take(MAX_IMPORTED_LINK_DATA + 1)
        .read_to_end(&mut data)?;
    if data.len() as u64 != expected_size {
        return Err(format!(
            "imported link contained {} bytes, expected {expected_size}",
            data.len()
        )
        .into());
    }
    Ok(data)
}

pub(super) fn imported_reparse_point(
    path: ArchivePath,
    payload: &[u8],
    is_directory: bool,
) -> Result<TreeEntry, Box<dyn std::error::Error>> {
    let (tag, data) = if payload.len() >= 8 {
        let tag = u32::from_le_bytes(payload[..4].try_into().expect("fixed slice"));
        let data_length = u16::from_le_bytes(payload[4..6].try_into().expect("fixed slice"));
        if payload.len() == 8 + data_length as usize {
            let data = &payload[8..];
            crate::windows_reparse::validate(tag, data)?;
            (tag, data.to_vec())
        } else {
            let target = decode_link_target(payload)?;
            let tag = if is_directory {
                crate::windows_reparse::MOUNT_POINT_TAG
            } else {
                crate::windows_reparse::SYMLINK_TAG
            };
            (
                tag,
                crate::windows_reparse::payload_from_target(tag, &target)?,
            )
        }
    } else {
        let target = decode_link_target(payload)?;
        let tag = if is_directory {
            crate::windows_reparse::MOUNT_POINT_TAG
        } else {
            crate::windows_reparse::SYMLINK_TAG
        };
        (
            tag,
            crate::windows_reparse::payload_from_target(tag, &target)?,
        )
    };
    let is_directory = tag == crate::windows_reparse::MOUNT_POINT_TAG || is_directory;
    Ok(imported_tree_entry(
        path,
        TreeEntryKind::WindowsReparsePoint {
            tag,
            data,
            is_directory,
        },
        payload.len() as u64,
    ))
}

pub(super) fn imported_symlink(
    path: ArchivePath,
    payload: &[u8],
) -> Result<TreeEntry, Box<dyn std::error::Error>> {
    let target = decode_link_target(payload)?;
    Ok(imported_tree_entry(
        path,
        TreeEntryKind::Symlink { target },
        payload.len() as u64,
    ))
}

#[derive(Clone, Copy)]
pub(super) enum ImportedUnixSpecialKind {
    NamedPipe,
    UnixSocket,
    CharacterDevice,
    BlockDevice,
}

pub(super) fn unix_special_entry_kind(mode: u32) -> Option<ImportedUnixSpecialKind> {
    match mode & 0o170000 {
        0o010000 => Some(ImportedUnixSpecialKind::NamedPipe),
        0o140000 => Some(ImportedUnixSpecialKind::UnixSocket),
        0o020000 => Some(ImportedUnixSpecialKind::CharacterDevice),
        0o060000 => Some(ImportedUnixSpecialKind::BlockDevice),
        _ => None,
    }
}

pub(super) fn imported_unix_special_entry(
    path: ArchivePath,
    kind: ImportedUnixSpecialKind,
    payload: &[u8],
) -> Result<TreeEntry, Box<dyn std::error::Error>> {
    let kind = match kind {
        ImportedUnixSpecialKind::NamedPipe if payload.is_empty() => TreeEntryKind::NamedPipe,
        ImportedUnixSpecialKind::UnixSocket if payload.is_empty() => TreeEntryKind::UnixSocket,
        ImportedUnixSpecialKind::CharacterDevice | ImportedUnixSpecialKind::BlockDevice
            if payload.len() == 8 =>
        {
            let major = u32::from_le_bytes(payload[..4].try_into().expect("fixed slice"));
            let minor = u32::from_le_bytes(payload[4..].try_into().expect("fixed slice"));
            TreeEntryKind::Device {
                kind: if matches!(kind, ImportedUnixSpecialKind::CharacterDevice) {
                    DeviceKind::Character
                } else {
                    DeviceKind::Block
                },
                major,
                minor,
            }
        }
        _ => return Err("invalid ZIP/7z Unix special-entry payload".into()),
    };
    Ok(imported_tree_entry(path, kind, 0))
}

pub(super) fn ensure_cached_directory(
    path: &Path,
    created_directories: &mut HashSet<PathBuf>,
) -> io::Result<()> {
    if created_directories.contains(path) {
        return Ok(());
    }
    std::fs::create_dir_all(path)?;
    for ancestor in path.ancestors() {
        created_directories.insert(ancestor.to_path_buf());
    }
    Ok(())
}

pub(super) fn copy_tar_entry<R: Read, W: Write>(
    reader: &mut R,
    writer: &mut W,
    size: u64,
    progress: &ProgressReporter<'_>,
    buffer: &mut [u8],
) -> io::Result<u64> {
    if buffer.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "TAR copy buffer must not be empty",
        ));
    }
    let mut copied = 0_u64;
    while copied < size {
        progress.check_cancelled()?;
        let request = (size - copied).min(buffer.len() as u64) as usize;
        let count = reader.read(&mut buffer[..request])?;
        if count == 0 {
            break;
        }
        writer.write_all(&buffer[..count])?;
        copied += count as u64;
    }
    Ok(copied)
}

pub(in crate::operations) fn extract_tar<R: Read>(
    source: R,
    destination: &Path,
    progress: &ProgressReporter<'_>,
) -> Result<TarImportMetadata, Box<dyn std::error::Error>> {
    let mut archive = tar::Archive::new(BufReader::with_capacity(TAR_READ_BUFFER_SIZE, source));
    let mut symbolic_links = Vec::new();
    let mut hard_links = Vec::new();
    let mut created_directories = HashSet::new();
    let mut global_pax = HashMap::new();
    let mut metadata = HashMap::new();
    let mut special_entries = Vec::new();
    let mut tree_entries = Vec::new();
    let mut unsupported_pax_fields = HashSet::new();
    let mut copy_buffer = vec![0; TAR_COPY_BUFFER_SIZE as usize];
    for result in archive.entries()? {
        progress.check_cancelled()?;
        let mut entry = result?;
        let entry_type = entry.header().entry_type();
        let records = read_pax_records(&mut entry)?;
        if entry_type.is_pax_global_extensions() {
            apply_pax_records(&mut global_pax, records);
            if global_pax.contains_key("size") {
                return Err("global PAX size overrides are not supported safely".into());
            }
            continue;
        }

        let local_path_removed = records
            .iter()
            .any(|(key, value)| key == "path" && value.is_empty());
        let local_linkpath_removed = records
            .iter()
            .any(|(key, value)| key == "linkpath" && value.is_empty());
        let mut effective_pax = global_pax.clone();
        apply_pax_records(&mut effective_pax, records);
        for key in effective_pax.keys() {
            if !is_supported_pax_field(key) {
                unsupported_pax_fields.insert(key.clone());
            }
        }
        let pax_file_type = pax_path(&effective_pax, "SCHILY.filetype")?;
        if let Some(file_type) = pax_file_type
            && !matches!(
                file_type,
                "regular"
                    | "contiguous"
                    | "symlink"
                    | "directory"
                    | "fifo"
                    | "character special"
                    | "block special"
                    | "socket"
            )
        {
            unsupported_pax_fields.insert(format!("SCHILY.filetype={file_type}"));
        }

        let entry_name = if let Some(path) = pax_path(&effective_pax, "path")? {
            path.to_owned()
        } else {
            let path = entry.path()?;
            let path = if local_path_removed && path.as_os_str().is_empty() {
                entry.header().path()?
            } else {
                path
            };
            path.to_str()
                .ok_or("TAR entry path is not valid UTF-8")?
                .to_owned()
        };
        if entry_name.is_empty() {
            return Err("TAR entry path is empty".into());
        }
        let special_kind = tar_special_entry_kind(&entry, pax_file_type, &effective_pax)?;
        let reparse_point = tar_pax_reparse_point(
            &effective_pax,
            entry_type.is_dir() || pax_file_type == Some("directory"),
        )?;
        let is_directory = entry_type.is_dir() || pax_file_type == Some("directory");
        let is_file = entry_type.is_file()
            || entry_type.is_contiguous()
            || matches!(pax_file_type, Some("regular" | "contiguous"));
        let is_symlink = entry_type.is_symlink() || pax_file_type == Some("symlink");
        let is_hard_link = entry_type.is_hard_link();
        let archive_path = tar_archive_path(&entry_name, is_directory)?;

        if special_kind.is_none()
            && reparse_point.is_none()
            && !is_directory
            && !is_file
            && !is_symlink
            && !is_hard_link
        {
            return Err(format!("unsupported TAR entry type: {entry_name:?}").into());
        }

        let Some(archive_path) = archive_path else {
            continue;
        };
        let entry_metadata = tar_entry_metadata(
            &entry,
            &archive_path,
            &effective_pax,
            &mut unsupported_pax_fields,
        )?;
        let destination_path = destination.join(archive_path.as_str());

        if let Some((tag, data, is_directory)) = reparse_point {
            if entry.size() != 0 {
                return Err(format!(
                    "TAR reparse point {entry_name:?} has nonzero data size {}",
                    entry.size()
                )
                .into());
            }
            let parent = destination_path
                .parent()
                .ok_or("TAR reparse point has no parent directory")?;
            ensure_cached_directory(parent, &mut created_directories)?;
            metadata.insert(archive_path.as_str().to_owned(), entry_metadata.clone());
            special_entries.push(TreeEntry {
                archive_path: archive_path.as_str().to_owned(),
                source_path: destination_path,
                kind: TreeEntryKind::WindowsReparsePoint {
                    tag,
                    data,
                    is_directory,
                },
                size: 0,
                modified_unix_millis: entry_metadata.modified_unix_millis,
                created_unix_millis: entry_metadata.created_unix_millis,
                accessed_unix_millis: entry_metadata.accessed_unix_millis,
                archive_metadata: Some(entry_metadata),
            });
            continue;
        }

        if entry_type.is_symlink() || pax_file_type == Some("symlink") {
            let target = match pax_path(&effective_pax, "linkpath")? {
                Some(target) => target.to_owned(),
                None => tar_link_name(&entry, local_linkpath_removed, "symbolic")?,
            };
            if target.is_empty() || target.as_bytes().contains(&0) {
                return Err("TAR symbolic-link target is empty or contains NUL".into());
            }
            tree_entries.push(TreeEntry {
                archive_path: archive_path.as_str().to_owned(),
                source_path: destination_path.clone(),
                kind: TreeEntryKind::Symlink {
                    target: target.clone(),
                },
                size: 0,
                modified_unix_millis: entry_metadata.modified_unix_millis,
                created_unix_millis: entry_metadata.created_unix_millis,
                accessed_unix_millis: entry_metadata.accessed_unix_millis,
                archive_metadata: None,
            });
            symbolic_links.push((destination_path, target, entry_name));
            metadata.insert(archive_path.as_str().to_owned(), entry_metadata);
            continue;
        }
        if is_hard_link {
            let target = match pax_path(&effective_pax, "linkpath")? {
                Some(target) => target.to_owned(),
                None => tar_link_name(&entry, local_linkpath_removed, "hard")?,
            };
            if target.as_bytes().contains(&0) {
                return Err("TAR hard-link target contains NUL".into());
            }
            let target_path =
                tar_archive_path(&target, false)?.ok_or("TAR hard link has an empty target")?;
            let tree_entry = TreeEntry {
                archive_path: archive_path.as_str().to_owned(),
                source_path: destination_path.clone(),
                kind: TreeEntryKind::File,
                size: 0,
                modified_unix_millis: entry_metadata.modified_unix_millis,
                created_unix_millis: entry_metadata.created_unix_millis,
                accessed_unix_millis: entry_metadata.accessed_unix_millis,
                archive_metadata: None,
            };
            hard_links.push((
                destination_path,
                destination.join(target_path.as_str()),
                entry_name,
                tree_entry,
            ));
            metadata.insert(archive_path.as_str().to_owned(), entry_metadata);
            continue;
        }

        if let Some(kind) = special_kind {
            if entry.size() != 0 {
                return Err(format!(
                    "TAR special entry {entry_name:?} has nonzero data size {}",
                    entry.size()
                )
                .into());
            }
            let parent = destination_path
                .parent()
                .ok_or("TAR special entry has no parent directory")?;
            ensure_cached_directory(parent, &mut created_directories)?;
            metadata.insert(archive_path.as_str().to_owned(), entry_metadata.clone());
            special_entries.push(TreeEntry {
                archive_path: archive_path.as_str().to_owned(),
                source_path: destination_path,
                kind,
                size: 0,
                modified_unix_millis: entry_metadata.modified_unix_millis,
                created_unix_millis: entry_metadata.created_unix_millis,
                accessed_unix_millis: entry_metadata.accessed_unix_millis,
                archive_metadata: Some(entry_metadata),
            });
            continue;
        }

        if is_directory {
            ensure_cached_directory(&destination_path, &mut created_directories)?;
            tree_entries.push(TreeEntry {
                archive_path: archive_path.as_str().to_owned(),
                source_path: destination_path.clone(),
                kind: TreeEntryKind::Directory,
                size: 0,
                modified_unix_millis: entry_metadata.modified_unix_millis,
                created_unix_millis: entry_metadata.created_unix_millis,
                accessed_unix_millis: entry_metadata.accessed_unix_millis,
                archive_metadata: None,
            });
            metadata.insert(archive_path.as_str().to_owned(), entry_metadata);
            continue;
        }

        let parent = destination_path
            .parent()
            .ok_or("TAR entry has no parent directory")?;
        ensure_cached_directory(parent, &mut created_directories)?;
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&destination_path)
            .map_err(|error| {
                format!(
                    "cannot create TAR entry {entry_name:?} without overwriting another entry: {error}"
                )
            })?;
        let entry_size = entry.size();
        let copied = copy_tar_entry(
            &mut entry,
            &mut output,
            entry_size,
            progress,
            &mut copy_buffer,
        )?;
        if copied != entry_size {
            return Err(format!(
                "TAR entry {entry_name:?} contained {copied} bytes, expected {}",
                entry_size
            )
            .into());
        }
        tree_entries.push(TreeEntry {
            archive_path: archive_path.as_str().to_owned(),
            source_path: destination_path.clone(),
            kind: TreeEntryKind::File,
            size: entry_size,
            modified_unix_millis: entry_metadata.modified_unix_millis,
            created_unix_millis: entry_metadata.created_unix_millis,
            accessed_unix_millis: entry_metadata.accessed_unix_millis,
            archive_metadata: None,
        });
        metadata.insert(archive_path.as_str().to_owned(), entry_metadata);
    }

    while !hard_links.is_empty() {
        progress.check_cancelled()?;
        let mut unresolved = Vec::new();
        let mut linked_any = false;
        for (link_path, target_path, entry_name, mut tree_entry) in hard_links {
            match std::fs::symlink_metadata(&target_path) {
                Ok(metadata) if metadata.file_type().is_file() => {
                    ensure_tar_parent_directories(destination, &link_path)?;
                    std::fs::hard_link(&target_path, &link_path).map_err(|error| {
                        format!(
                            "cannot create TAR hard link {entry_name:?} without overwriting another entry: {error}"
                        )
                    })?;
                    tree_entry.size = metadata.len();
                    tree_entries.push(tree_entry);
                    linked_any = true;
                }
                Ok(_) => {
                    return Err(format!(
                        "TAR hard-link target is not a regular file: {}",
                        target_path.display()
                    )
                    .into());
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    unresolved.push((link_path, target_path, entry_name, tree_entry));
                }
                Err(error) => return Err(error.into()),
            }
        }
        if !unresolved.is_empty() && !linked_any {
            let (_, target_path, entry_name, _) = &unresolved[0];
            return Err(format!(
                "TAR hard link {entry_name:?} has no regular-file target: {}",
                target_path.display()
            )
            .into());
        }
        hard_links = unresolved;
    }

    symbolic_links.sort_by_key(|(link_path, _, _)| link_path.components().count());
    for (link_path, target, entry_name) in symbolic_links {
        progress.check_cancelled()?;
        ensure_tar_parent_directories(destination, &link_path)?;
        create_tar_symlink(&target, &link_path)
            .map_err(|error| format!("cannot create TAR symbolic link {entry_name:?}: {error}"))?;
    }

    let mut warnings = unsupported_pax_fields
        .into_iter()
        .map(|key| {
            format!("warning: TAR PAX field {key:?} is not represented in the current ZAR format")
        })
        .collect::<Vec<_>>();
    warnings.sort();
    let tree_entries = complete_external_tree_entries(destination, tree_entries, &special_entries);
    Ok(TarImportMetadata {
        entries: metadata,
        warnings,
        special_entries,
        tree_entries,
    })
}

pub(in crate::operations) fn complete_external_tree_entries(
    destination: &Path,
    entries: Vec<TreeEntry>,
    special_entries: &[TreeEntry],
) -> Vec<TreeEntry> {
    let mut by_path = std::collections::BTreeMap::new();
    for entry in entries.iter().chain(special_entries) {
        let mut parent = entry
            .archive_path
            .rsplit_once('/')
            .map(|(parent, _)| parent);
        while let Some(path) = parent {
            by_path.entry(path.to_owned()).or_insert_with(|| TreeEntry {
                archive_path: path.to_owned(),
                source_path: destination.join(path),
                kind: TreeEntryKind::Directory,
                size: 0,
                modified_unix_millis: None,
                created_unix_millis: None,
                accessed_unix_millis: None,
                archive_metadata: None,
            });
            parent = path.rsplit_once('/').map(|(parent, _)| parent);
        }
    }
    for entry in entries {
        by_path.insert(entry.archive_path.clone(), entry);
    }
    by_path.into_values().collect()
}

pub(super) fn read_pax_records<R: Read>(
    entry: &mut tar::Entry<'_, R>,
) -> Result<Vec<PaxRecord>, Box<dyn std::error::Error>> {
    let Some(extensions) = entry.pax_extensions()? else {
        return Ok(Vec::new());
    };
    extensions
        .map(|extension| {
            let extension = extension?;
            Ok((
                extension.key()?.to_owned(),
                extension.value_bytes().to_vec(),
            ))
        })
        .collect()
}

pub(super) fn apply_pax_records(
    pax: &mut HashMap<String, Vec<u8>>,
    records: Vec<(String, Vec<u8>)>,
) {
    for (key, value) in records {
        if value.is_empty() {
            pax.remove(&key);
        } else {
            pax.insert(key, value);
        }
    }
}

pub(super) fn pax_path<'a>(
    pax: &'a HashMap<String, Vec<u8>>,
    key: &str,
) -> Result<Option<&'a str>, Box<dyn std::error::Error>> {
    pax.get(key)
        .map(|value| std::str::from_utf8(value))
        .transpose()
        .map_err(Into::into)
}

pub(super) fn tar_link_name<R: Read>(
    entry: &tar::Entry<'_, R>,
    local_linkpath_removed: bool,
    link_kind: &str,
) -> Result<String, Box<dyn std::error::Error>> {
    let target = entry
        .link_name()?
        .ok_or_else(|| format!("TAR {link_kind} link has no target"))?;
    let target = if local_linkpath_removed && target.as_os_str().is_empty() {
        entry
            .header()
            .link_name()?
            .ok_or_else(|| format!("TAR {link_kind} link has no target"))?
    } else {
        target
    };
    target
        .to_str()
        .map(str::to_owned)
        .ok_or_else(|| format!("TAR {link_kind}-link target is not valid UTF-8").into())
}

pub(super) fn is_supported_pax_field(key: &str) -> bool {
    matches!(
        key,
        "path"
            | "linkpath"
            | "size"
            | "uid"
            | "gid"
            | "uname"
            | "gname"
            | "SCHILY.filetype"
            | "SCHILY.devmajor"
            | "SCHILY.devminor"
            | "mtime"
            | "atime"
            | "SCHILY.mode"
            | "LIBARCHIVE.creationtime"
            | "ZAR.reparse_tag"
            | "ZAR.reparse_data"
    )
}

pub(super) fn tar_special_entry_kind<R: Read>(
    entry: &tar::Entry<'_, R>,
    pax_file_type: Option<&str>,
    pax: &HashMap<String, Vec<u8>>,
) -> Result<Option<TreeEntryKind>, Box<dyn std::error::Error>> {
    let entry_type = entry.header().entry_type();
    if pax_file_type == Some("socket") {
        return Ok(Some(TreeEntryKind::UnixSocket));
    }
    if pax_file_type == Some("fifo") || entry_type.is_fifo() {
        return Ok(Some(TreeEntryKind::NamedPipe));
    }

    let device_kind =
        if pax_file_type == Some("character special") || entry_type.is_character_special() {
            Some(DeviceKind::Character)
        } else if pax_file_type == Some("block special") || entry_type.is_block_special() {
            Some(DeviceKind::Block)
        } else {
            None
        };
    let Some(kind) = device_kind else {
        return Ok(None);
    };

    let major = tar_pax_device_number(pax, "SCHILY.devmajor")?
        .or(entry.header().device_major()?)
        .ok_or("TAR device entry has no major number")?;
    let minor = tar_pax_device_number(pax, "SCHILY.devminor")?
        .or(entry.header().device_minor()?)
        .ok_or("TAR device entry has no minor number")?;
    Ok(Some(TreeEntryKind::Device { kind, major, minor }))
}

pub(super) fn tar_pax_reparse_point(
    pax: &HashMap<String, Vec<u8>>,
    entry_is_directory: bool,
) -> Result<Option<TarPaxReparsePoint>, Box<dyn std::error::Error>> {
    let Some(tag) = pax_path(pax, "ZAR.reparse_tag")? else {
        if pax.contains_key("ZAR.reparse_data") {
            return Err("TAR reparse data is missing its tag".into());
        }
        return Ok(None);
    };
    let tag = tag
        .parse::<u32>()
        .map_err(|error| format!("invalid TAR reparse tag: {error}"))?;
    let encoded = pax_path(pax, "ZAR.reparse_data")?.ok_or("TAR reparse point has no data")?;
    if !encoded.len().is_multiple_of(2) {
        return Err("TAR reparse data has invalid hexadecimal encoding".into());
    }
    let mut data = Vec::with_capacity(encoded.len() / 2);
    for pair in encoded.as_bytes().as_chunks::<2>().0 {
        let high = (pair[0] as char)
            .to_digit(16)
            .ok_or("TAR reparse data has invalid hexadecimal encoding")?;
        let low = (pair[1] as char)
            .to_digit(16)
            .ok_or("TAR reparse data has invalid hexadecimal encoding")?;
        data.push(((high << 4) | low) as u8);
    }
    crate::windows_reparse::validate(tag, &data)?;
    let is_directory = entry_is_directory || tag == crate::windows_reparse::MOUNT_POINT_TAG;
    Ok(Some((tag, data, is_directory)))
}

pub(super) fn tar_pax_device_number(
    pax: &HashMap<String, Vec<u8>>,
    key: &str,
) -> Result<Option<u32>, Box<dyn std::error::Error>> {
    let Some(value) = pax_u64(pax, key)? else {
        return Ok(None);
    };
    u32::try_from(value)
        .map(Some)
        .map_err(|_| format!("PAX {key} exceeds ZAR's 32-bit device-number limit").into())
}

pub(super) fn tar_entry_metadata<R: Read>(
    entry: &tar::Entry<'_, R>,
    path: &ArchivePath,
    pax: &HashMap<String, Vec<u8>>,
    unsupported_pax_fields: &mut HashSet<String>,
) -> Result<EntryMetadata, Box<dyn std::error::Error>> {
    if let Some(size) = pax_u64(pax, "size")?
        && size != entry.size()
    {
        return Err(format!(
            "PAX size for {path} is {size}, but the TAR reader reports {}",
            entry.size()
        )
        .into());
    }

    let uid = match pax_u64(pax, "uid")? {
        Some(uid) => pax_u32(uid, "uid", unsupported_pax_fields),
        None => entry
            .header()
            .uid()
            .ok()
            .and_then(|uid| pax_u32(uid, "uid", unsupported_pax_fields)),
    };
    let gid = match pax_u64(pax, "gid")? {
        Some(gid) => pax_u32(gid, "gid", unsupported_pax_fields),
        None => entry
            .header()
            .gid()
            .ok()
            .and_then(|gid| pax_u32(gid, "gid", unsupported_pax_fields)),
    };
    let owner_name = pax_path(pax, "uname")?
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            entry
                .header()
                .username()
                .ok()
                .flatten()
                .filter(|name| !name.is_empty())
                .map(str::to_owned)
        });
    let group_name = pax_path(pax, "gname")?
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            entry
                .header()
                .groupname()
                .ok()
                .flatten()
                .filter(|name| !name.is_empty())
                .map(str::to_owned)
        });
    let permissions = match pax_path(pax, "SCHILY.mode")? {
        Some(mode) => {
            let mode = u32::from_str_radix(mode, 8)
                .map_err(|error| format!("invalid PAX SCHILY.mode for {path}: {error}"))?;
            Some(mode & 0o7777)
        }
        None => entry.header().mode().ok().map(|mode| mode & 0o7777),
    };

    let modified_unix_millis = match pax_path(pax, "mtime")? {
        Some(mtime) => Some(parse_pax_timestamp(mtime)?),
        None => entry
            .header()
            .mtime()
            .ok()
            .and_then(|mtime| mtime.checked_mul(1000))
            .and_then(|mtime| i64::try_from(mtime).ok()),
    };
    let accessed_unix_millis = pax_path(pax, "atime")?
        .map(parse_pax_timestamp)
        .transpose()?;
    let created_unix_millis = pax_path(pax, "LIBARCHIVE.creationtime")?
        .map(parse_pax_timestamp)
        .transpose()?;

    for key in pax.keys() {
        if !is_supported_pax_field(key) {
            unsupported_pax_fields.insert(key.clone());
        }
    }

    Ok(EntryMetadata {
        path: path.clone(),
        platform: "unix".to_owned(),
        owner: uid,
        owner_name,
        group: gid,
        group_name,
        permissions,
        modified_unix_millis,
        created_unix_millis,
        accessed_unix_millis,
    })
}

pub(super) fn pax_u64(
    pax: &HashMap<String, Vec<u8>>,
    key: &str,
) -> Result<Option<u64>, Box<dyn std::error::Error>> {
    let Some(value) = pax_path(pax, key)? else {
        return Ok(None);
    };
    value
        .parse::<u64>()
        .map(Some)
        .map_err(|error| format!("invalid PAX {key}: {error}").into())
}

pub(super) fn pax_u32(
    value: u64,
    key: &str,
    unsupported_pax_fields: &mut HashSet<String>,
) -> Option<u32> {
    match u32::try_from(value) {
        Ok(value) => Some(value),
        Err(_) => {
            unsupported_pax_fields.insert(format!("{key} (value exceeds ZAR's 32-bit limit)"));
            None
        }
    }
}

pub(super) fn parse_pax_timestamp(value: &str) -> Result<i64, Box<dyn std::error::Error>> {
    let (negative, value) = match value.strip_prefix('-') {
        Some(value) => (true, value),
        None => (false, value.strip_prefix('+').unwrap_or(value)),
    };
    let (seconds, fraction) = match value.split_once('.') {
        Some((seconds, fraction)) if !fraction.is_empty() => (seconds, fraction),
        Some(_) => return Err("invalid PAX timestamp fraction".into()),
        None => (value, ""),
    };
    if seconds.is_empty()
        || !seconds.bytes().all(|byte| byte.is_ascii_digit())
        || !fraction.bytes().all(|byte| byte.is_ascii_digit())
    {
        return Err("invalid PAX timestamp".into());
    }
    let seconds = seconds.parse::<i128>()?;
    let mut millis = fraction
        .bytes()
        .take(3)
        .fold(0_i128, |value, digit| value * 10 + i128::from(digit - b'0'));
    for _ in fraction.len().min(3)..3 {
        millis *= 10;
    }
    let timestamp = seconds
        .checked_mul(1000)
        .and_then(|seconds| seconds.checked_add(millis))
        .ok_or("PAX timestamp is out of range")?;
    let timestamp = if negative { -timestamp } else { timestamp };
    i64::try_from(timestamp).map_err(|_| "PAX timestamp is out of range".into())
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn open_xz_reader_with_budget(
    source: &Path,
    workers: usize,
    memory_limit: u64,
) -> Result<Box<dyn Read>, Box<dyn std::error::Error>> {
    let options = lzma_turbo::XzOptions::default()
        .with_threads(workers)
        .with_memory_limit(memory_limit);
    match lzma_turbo::XzParallelReader::with_options(File::open(source)?, options) {
        Ok(reader) => Ok(Box::new(reader)),
        Err(error) if matches!(error.kind, lzma_turbo::xz::XzErrorKind::MemoryLimit { .. }) => {
            // Parallel decoding buffers whole blocks. Keep the previous
            // streaming behavior when even one buffered worker cannot fit.
            Ok(Box::new(lzma_turbo::XzReader::new(File::open(source)?)))
        }
        Err(error) => Err(error.into()),
    }
}

pub(in crate::operations) fn open_xz_reader(
    source: &Path,
) -> Result<Box<dyn Read>, Box<dyn std::error::Error>> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        open_xz_reader_with_budget(source, decoder_worker_count(), decoder_memory_limit())
    }
    #[cfg(target_arch = "wasm32")]
    {
        Ok(Box::new(lzma_turbo::XzReader::new(File::open(source)?)))
    }
}

pub(in crate::operations) fn extract_tar_xz(
    source: &Path,
    destination: &Path,
    progress: &ProgressReporter<'_>,
) -> Result<TarImportMetadata, Box<dyn std::error::Error>> {
    let mut reader = open_xz_reader(source)?;
    let metadata = extract_tar(&mut reader, destination, progress)?;
    let mut buffer = vec![0_u8; 64 * 1024];
    loop {
        progress.check_cancelled()?;
        if reader.read(&mut buffer)? == 0 {
            break;
        }
    }
    Ok(metadata)
}

pub(in crate::operations) fn extract_tar_gzip(
    source: &Path,
    destination: &Path,
    progress: &ProgressReporter<'_>,
) -> Result<TarImportMetadata, Box<dyn std::error::Error>> {
    #[cfg(not(target_os = "wasi"))]
    {
        let decoder = rapidgzip_core::Decoder::builder()
            .decoder_threads(crate::operations::common::compression_worker_count(
                crate::operations::common::CREATE_BLOCK_SIZE,
            ))
            .build()?;
        let mut reader = decoder.open(source)?;
        let metadata = extract_tar(&mut reader, destination, progress)?;

        let mut buffer = vec![0_u8; 64 * 1024];
        loop {
            progress.check_cancelled()?;
            if reader.read(&mut buffer)? == 0 {
                break;
            }
        }
        reader.finish()?;
        Ok(metadata)
    }

    #[cfg(target_os = "wasi")]
    {
        extract_tar(
            MultiGzDecoder::new(File::open(source)?),
            destination,
            progress,
        )
    }
}

pub(super) fn ensure_tar_parent_directories(
    destination: &Path,
    entry_path: &Path,
) -> Result<(), Box<dyn std::error::Error>> {
    let parent = entry_path
        .parent()
        .ok_or("TAR entry has no parent directory")?;
    let relative_parent = parent.strip_prefix(destination)?;
    let mut current = destination.to_path_buf();
    for component in relative_parent.components() {
        let std::path::Component::Normal(name) = component else {
            return Err("invalid TAR entry parent path".into());
        };
        current.push(name);
        match std::fs::symlink_metadata(&current) {
            Ok(metadata) if metadata.is_dir() => {}
            Ok(_) => {
                return Err(
                    format!("TAR entry parent is not a directory: {}", current.display()).into(),
                );
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                std::fs::create_dir(&current)?;
            }
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

#[cfg(unix)]
pub(super) fn create_tar_symlink(target: &str, link_path: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, link_path)
}

#[cfg(windows)]
pub(super) fn create_tar_symlink(target: &str, link_path: &Path) -> io::Result<()> {
    use std::os::windows::fs::{symlink_dir, symlink_file};

    let target_path = Path::new(target);
    let resolved_target = if target_path.is_absolute() {
        target_path.to_path_buf()
    } else {
        link_path
            .parent()
            .ok_or_else(|| io::Error::other("TAR symbolic link has no parent directory"))?
            .join(target_path)
    };
    if std::fs::metadata(resolved_target).is_ok_and(|metadata| metadata.is_dir()) {
        symlink_dir(target, link_path)
    } else {
        symlink_file(target, link_path)
    }
}

#[cfg(not(any(unix, windows)))]
pub(super) fn create_tar_symlink(_target: &str, _link_path: &Path) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "symbolic links are not supported on this platform",
    ))
}

pub(super) fn tar_archive_path(
    entry_name: &str,
    is_directory: bool,
) -> Result<Option<ArchivePath>, Box<dyn std::error::Error>> {
    if entry_name.is_empty() {
        return Err("invalid TAR entry path: empty path".into());
    }

    let path = if is_directory {
        entry_name.strip_suffix('/').unwrap_or(entry_name)
    } else {
        entry_name
    };
    let mut components = Vec::new();
    for component in path.split('/') {
        match component {
            "." => {}
            ".." => {
                return Err(
                    format!("invalid TAR entry path {entry_name:?}: parent component").into(),
                );
            }
            "" => {
                return Err(
                    format!("invalid TAR entry path {entry_name:?}: empty component").into(),
                );
            }
            component => components.push(component),
        }
    }

    if components.is_empty() && is_directory && path == "." {
        return Ok(None);
    }

    let normalized_path = components.join("/");
    let archive_path = ArchivePath::new(normalized_path)
        .map_err(|error| format!("invalid TAR entry path {entry_name:?}: {error}"))?;
    Ok(Some(archive_path))
}
