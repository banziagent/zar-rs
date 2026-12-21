use super::common::{Progress, ProgressReporter, copy_interruptibly};
use super::pipeline::{TreeEntry, TreeEntryKind, archive_prefix, scan_tree};
use crate::{ArchivePath, DeviceKind, EntryMetadata};
use bzip2::read::MultiBzDecoder;
use flate2::read::MultiGzDecoder;
use sevenz_turbo::{ArchiveReader, Password};
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::fs::{File, OpenOptions};
use std::io::{self, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use tempfile::TempDir;
use zeroize::Zeroizing;
use zip::ZipArchive;

const MAX_IMPORTED_LINK_DATA: u64 = 16 * 1024;
const TAR_READ_BUFFER_SIZE: usize = 1024 * 1024;
const TAR_COPY_BUFFER_SIZE: u64 = 128 * 1024;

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

pub(super) struct ScannedInputs {
    pub entries: Vec<TreeEntry>,
    pub warnings: Vec<String>,
    _temporary_dirs: Vec<TempDir>,
}

#[derive(Debug)]
pub(super) struct TarImportMetadata {
    entries: HashMap<String, EntryMetadata>,
    warnings: Vec<String>,
    special_entries: Vec<TreeEntry>,
    tree_entries: Vec<TreeEntry>,
}

impl TarImportMetadata {
    pub(super) fn apply_to_tree_entries(mut self, entries: &mut Vec<TreeEntry>) -> Vec<String> {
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

    pub(super) fn into_tree_entries(mut self) -> (Vec<TreeEntry>, Vec<String>) {
        let mut entries = std::mem::take(&mut self.tree_entries);
        let warnings = self.apply_to_tree_entries(&mut entries);
        (entries, warnings)
    }
}

type PaxRecord = (String, Vec<u8>);
type TarPaxReparsePoint = (u32, Vec<u8>, bool);

#[derive(Clone, Copy)]
pub(super) enum ImportArchiveKind {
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

/// Returns whether a path has a supported archive format for importing into ZAR.
pub fn is_supported_import_archive(path: &Path) -> bool {
    import_archive_kind(path).is_some()
}

#[cfg(test)]
pub(super) fn scan_input_paths(
    paths: &[PathBuf],
    cwd: &Path,
    temporary_parent: &Path,
    progress: Option<&dyn Progress>,
) -> Result<ScannedInputs, Box<dyn std::error::Error>> {
    scan_input_paths_with_passwords(
        paths,
        cwd,
        temporary_parent,
        progress,
        &InputArchivePasswords::default(),
    )
}

pub(super) fn scan_input_paths_with_passwords(
    paths: &[PathBuf],
    cwd: &Path,
    temporary_parent: &Path,
    progress: Option<&dyn Progress>,
    input_passwords: &InputArchivePasswords,
) -> Result<ScannedInputs, Box<dyn std::error::Error>> {
    scan_input_paths_in_folder_with_passwords(
        paths,
        cwd,
        temporary_parent,
        progress,
        None,
        input_passwords,
    )
}

pub(super) fn scan_input_paths_in_folder_with_passwords(
    paths: &[PathBuf],
    cwd: &Path,
    temporary_parent: &Path,
    progress: Option<&dyn Progress>,
    folder: Option<&ArchivePath>,
    input_passwords: &InputArchivePasswords,
) -> Result<ScannedInputs, Box<dyn std::error::Error>> {
    let mut entries = Vec::new();
    let mut warnings = Vec::new();
    let mut temporary_dirs = Vec::new();
    let mut temporary_roots = Vec::new();
    let progress = ProgressReporter::new(progress);

    for input in paths {
        progress.check_cancelled()?;
        let source = if input.is_absolute() {
            input.clone()
        } else {
            cwd.join(input)
        };
        if let Some(kind) = import_archive_kind(input).filter(|_| source.is_file()) {
            let temporary_dir = tempfile::Builder::new()
                .prefix(".zarlib-archive-import-")
                .tempdir_in(temporary_parent)?;
            let temporary_root = temporary_dir.path().canonicalize()?;
            let mut special_entries = Vec::new();
            let input_password = input_passwords.get(input);
            let tar_metadata = match kind {
                ImportArchiveKind::Zip => {
                    special_entries = extract_zip_parallel_with_password(
                        &source,
                        &temporary_root,
                        &progress,
                        input_password,
                    )?;
                    None
                }
                ImportArchiveKind::SevenZip => {
                    special_entries = extract_7z_with_password(
                        &source,
                        &temporary_root,
                        &progress,
                        input_password,
                    )?;
                    None
                }
                ImportArchiveKind::Rar => {
                    special_entries = extract_rar_with_password(
                        &source,
                        &temporary_root,
                        &progress,
                        input_password,
                    )?;
                    None
                }
                ImportArchiveKind::Iso => {
                    extract_iso(&source, &temporary_root, &progress)?;
                    None
                }
                ImportArchiveKind::Tar => Some(extract_tar(
                    File::open(&source)?,
                    &temporary_root,
                    &progress,
                )?),
                ImportArchiveKind::TarBzip2 => Some(extract_tar(
                    MultiBzDecoder::new(File::open(&source)?),
                    &temporary_root,
                    &progress,
                )?),
                ImportArchiveKind::TarGz => {
                    Some(extract_tar_gzip(&source, &temporary_root, &progress)?)
                }
                ImportArchiveKind::TarXz => Some(extract_tar(
                    lzma_rust2::XzReader::new(File::open(&source)?, true),
                    &temporary_root,
                    &progress,
                )?),
                ImportArchiveKind::TarLzma => Some(extract_tar(
                    lzma_rust2::LzmaReader::new_mem_limit(File::open(&source)?, u32::MAX, None)?,
                    &temporary_root,
                    &progress,
                )?),
                ImportArchiveKind::TarZstd => Some(extract_tar(
                    zstd::stream::read::Decoder::new(File::open(&source)?)?,
                    &temporary_root,
                    &progress,
                )?),
                ImportArchiveKind::Bzip2 => extract_compressed_file(
                    MultiBzDecoder::new(File::open(&source)?),
                    &temporary_root,
                    input,
                    ".bz2",
                    &progress,
                )
                .map(|()| None)?,
                ImportArchiveKind::Gzip => extract_compressed_file(
                    MultiGzDecoder::new(File::open(&source)?),
                    &temporary_root,
                    input,
                    ".gz",
                    &progress,
                )
                .map(|()| None)?,
                ImportArchiveKind::Xz => extract_compressed_file(
                    lzma_rust2::XzReader::new(File::open(&source)?, true),
                    &temporary_root,
                    input,
                    ".xz",
                    &progress,
                )
                .map(|()| None)?,
                ImportArchiveKind::Zstd => extract_compressed_file(
                    zstd::stream::read::Decoder::new(File::open(&source)?)?,
                    &temporary_root,
                    input,
                    ".zst",
                    &progress,
                )
                .map(|()| None)?,
            };
            let scanned_entries = if let Some(tar_metadata) = tar_metadata {
                let (entries, metadata_warnings) = tar_metadata.into_tree_entries();
                warnings.extend(metadata_warnings);
                entries
            } else {
                let mut entries = scan_tree(&temporary_root, "")?;
                entries.extend(special_entries);
                entries
            };
            progress.check_cancelled()?;
            entries.extend(scanned_entries);
            temporary_roots.push(temporary_root);
            temporary_dirs.push(temporary_dir);
        } else {
            let prefix = if folder.is_some() {
                source
                    .file_name()
                    .and_then(|name| name.to_str())
                    .ok_or("input path has no UTF-8 file name")?
                    .to_owned()
            } else {
                archive_prefix(input, cwd)?
            };
            let scanned_entries = scan_tree(&source, &prefix)?;
            progress.check_cancelled()?;
            entries.extend(scanned_entries.into_iter().filter(|entry| {
                !temporary_roots
                    .iter()
                    .any(|root: &PathBuf| entry.source_path.starts_with(root))
            }));
        }
    }

    if let Some(folder) = folder {
        for entry in &mut entries {
            entry.archive_path = format!("{}/{}", folder.as_str(), entry.archive_path);
        }
    }
    Ok(ScannedInputs {
        entries,
        warnings,
        _temporary_dirs: temporary_dirs,
    })
}

pub(super) fn import_archive_kind(path: &Path) -> Option<ImportArchiveKind> {
    let filename = path.file_name()?.to_str()?;
    let filename = filename.to_ascii_lowercase();
    if filename.ends_with(".tar.gz") || filename.ends_with(".tgz") {
        return Some(ImportArchiveKind::TarGz);
    }
    if filename.ends_with(".tar.bz2") || filename.ends_with(".tbz2") {
        return Some(ImportArchiveKind::TarBzip2);
    }
    if filename.ends_with(".tar.xz") || filename.ends_with(".txz") {
        return Some(ImportArchiveKind::TarXz);
    }
    if filename.ends_with(".tar.zst") || filename.ends_with(".tzst") {
        return Some(ImportArchiveKind::TarZstd);
    }
    if filename.ends_with(".tar.lzma") {
        return Some(ImportArchiveKind::TarLzma);
    }
    if filename.ends_with(".gz") {
        return Some(ImportArchiveKind::Gzip);
    }
    if filename.ends_with(".bz2") {
        return Some(ImportArchiveKind::Bzip2);
    }
    if filename.ends_with(".xz") {
        return Some(ImportArchiveKind::Xz);
    }
    if filename.ends_with(".zst") {
        return Some(ImportArchiveKind::Zstd);
    }

    let extension = path.extension()?.to_str()?;
    if extension.eq_ignore_ascii_case("zip") {
        Some(ImportArchiveKind::Zip)
    } else if extension.eq_ignore_ascii_case("7z") {
        Some(ImportArchiveKind::SevenZip)
    } else if extension.eq_ignore_ascii_case("rar") {
        Some(ImportArchiveKind::Rar)
    } else if extension.eq_ignore_ascii_case("iso") {
        Some(ImportArchiveKind::Iso)
    } else if extension.eq_ignore_ascii_case("tar") {
        Some(ImportArchiveKind::Tar)
    } else {
        None
    }
}

struct InterruptibleIsoReader<'a, 'b> {
    file: File,
    progress: &'a ProgressReporter<'b>,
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

pub(super) fn extract_iso(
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

fn extract_rar_inner(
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

struct BoundedCaptureWriter(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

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

fn rar_special_kind(source: rars::AttrSource, file_attr: u64) -> Option<TreeEntryKind> {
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

fn rar_entry_path(name: &[u8], is_directory: bool) -> Result<ArchivePath, io::Error> {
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

pub(super) fn extract_compressed_file<R: Read>(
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

fn imported_tree_entry(path: ArchivePath, kind: TreeEntryKind, size: u64) -> TreeEntry {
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

fn decode_link_target(bytes: &[u8]) -> Result<String, io::Error> {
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

fn read_imported_link_data(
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

fn imported_reparse_point(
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

fn imported_symlink(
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
enum ImportedUnixSpecialKind {
    NamedPipe,
    UnixSocket,
    CharacterDevice,
    BlockDevice,
}

fn unix_special_entry_kind(mode: u32) -> Option<ImportedUnixSpecialKind> {
    match mode & 0o170000 {
        0o010000 => Some(ImportedUnixSpecialKind::NamedPipe),
        0o140000 => Some(ImportedUnixSpecialKind::UnixSocket),
        0o020000 => Some(ImportedUnixSpecialKind::CharacterDevice),
        0o060000 => Some(ImportedUnixSpecialKind::BlockDevice),
        _ => None,
    }
}

fn imported_unix_special_entry(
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

fn import_zip_special_entry(
    path: ArchivePath,
    kind: ImportedUnixSpecialKind,
    reader: &mut (impl Read + ?Sized),
    size: u64,
) -> Result<Option<TreeEntry>, Box<dyn std::error::Error>> {
    let payload = read_imported_link_data(reader, size)?;
    Ok(Some(imported_unix_special_entry(path, kind, &payload)?))
}

fn imported_7z_special_entry(
    path: ArchivePath,
    kind: ImportedUnixSpecialKind,
    reader: &mut (impl Read + ?Sized),
    size: u64,
) -> Result<TreeEntry, Box<dyn std::error::Error>> {
    let payload = read_imported_link_data(reader, size)?;
    imported_unix_special_entry(path, kind, &payload)
}

#[cfg(test)]
pub(super) fn extract_zip(
    source: &Path,
    destination: &Path,
    progress: &ProgressReporter<'_>,
) -> Result<Vec<TreeEntry>, Box<dyn std::error::Error>> {
    extract_zip_with_password(source, destination, progress, None, 1)
}

fn extract_zip_with_password(
    source: &Path,
    destination: &Path,
    progress: &ProgressReporter<'_>,
    password: Option<&[u8]>,
    workers: usize,
) -> Result<Vec<TreeEntry>, Box<dyn std::error::Error>> {
    #[cfg(not(target_os = "wasi"))]
    if workers > 1 {
        return extract_zip_parallel_workers(source, destination, progress, password, workers);
    }
    let mut archive = ZipArchive::new(File::open(source)?)?;
    let mut created_directories = HashSet::new();
    let mut special_entries = Vec::new();
    for index in 0..archive.len() {
        if let Some(entry) = extract_zip_entry(
            &mut archive,
            index,
            destination,
            progress,
            &mut created_directories,
            password,
        )? {
            special_entries.push(entry);
        }
    }
    Ok(special_entries)
}

pub(super) fn extract_zip_parallel_with_password(
    source: &Path,
    destination: &Path,
    progress: &ProgressReporter<'_>,
    password: Option<&[u8]>,
) -> Result<Vec<TreeEntry>, Box<dyn std::error::Error>> {
    extract_zip_with_password(
        source,
        destination,
        progress,
        password,
        super::compression_worker_count(super::CREATE_BLOCK_SIZE),
    )
}

#[cfg(test)]
#[cfg(not(target_os = "wasi"))]
fn extract_zip_with_workers(
    source: &Path,
    destination: &Path,
    progress: &ProgressReporter<'_>,
    workers: usize,
) -> Result<Vec<TreeEntry>, Box<dyn std::error::Error>> {
    extract_zip_with_password(source, destination, progress, None, workers)
}

#[cfg(not(target_os = "wasi"))]
fn extract_zip_parallel_workers(
    source: &Path,
    destination: &Path,
    progress: &ProgressReporter<'_>,
    password: Option<&[u8]>,
    workers: usize,
) -> Result<Vec<TreeEntry>, Box<dyn std::error::Error>> {
    use rayon::prelude::*;

    progress.check_cancelled()?;
    let count = ZipArchive::new(File::open(source)?)?.len();
    let workers = workers.min(count);
    if workers <= 1 {
        return extract_zip_with_password(source, destination, progress, password, 1);
    }
    let pool = super::worker_priority::worker_pool(
        workers,
        "zarlib-zip",
        super::worker_priority::worker_priority(),
    )?;
    let results = pool.install(|| {
        (0..workers)
            .into_par_iter()
            .map(|worker| {
                let result = || -> Result<Vec<TreeEntry>, Box<dyn std::error::Error>> {
                    progress.check_cancelled()?;
                    let mut archive = ZipArchive::new(File::open(source)?)?;
                    let mut created_directories = HashSet::new();
                    let mut special_entries = Vec::new();
                    for index in (worker..count).step_by(workers) {
                        if let Some(entry) = extract_zip_entry(
                            &mut archive,
                            index,
                            destination,
                            progress,
                            &mut created_directories,
                            password,
                        )? {
                            special_entries.push(entry);
                        }
                    }
                    Ok(special_entries)
                };
                result().map_err(|error| error.to_string())
            })
            .collect::<Result<Vec<_>, _>>()
    })?;
    Ok(results.into_iter().flatten().collect())
}

fn ensure_cached_directory(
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

fn extract_zip_entry(
    archive: &mut ZipArchive<File>,
    index: usize,
    destination: &Path,
    progress: &ProgressReporter<'_>,
    created_directories: &mut HashSet<PathBuf>,
    password: Option<&[u8]>,
) -> Result<Option<TreeEntry>, Box<dyn std::error::Error>> {
    progress.check_cancelled()?;
    let encrypted = archive.by_index_data(index)?.encrypted();
    let mut entry = if encrypted {
        let password = password.ok_or("encrypted ZIP source requires an input password")?;
        archive.by_index_decrypt(index, password)?
    } else {
        archive.by_index(index)?
    };
    let entry_name = entry.name()?.into_owned();
    let entry_size = entry.size();
    let unix_mode = entry.unix_mode().unwrap_or_default();
    let windows_attributes = entry.external_attributes() & 0xffff;
    let is_symlink = unix_mode & 0o170000 == 0o120000;
    let is_reparse_point = windows_attributes & 0x400 != 0;
    let entry_is_directory = entry.is_dir();
    let path = if entry_is_directory {
        entry_name.strip_suffix('/').unwrap_or(&entry_name)
    } else {
        &entry_name
    };
    let archive_path = ArchivePath::new(path.to_owned())
        .map_err(|error| format!("invalid ZIP entry path {entry_name:?}: {error}"))?;

    if is_symlink || is_reparse_point {
        let payload = read_imported_link_data(&mut entry, entry_size)?;
        let special = if is_symlink {
            imported_symlink(archive_path, &payload)?
        } else {
            let is_directory = windows_attributes & 0x10 != 0 || entry_is_directory;
            imported_reparse_point(archive_path, &payload, is_directory)?
        };
        return Ok(Some(special));
    }

    if entry.system() == zip::System::Unix
        && !is_symlink
        && !is_reparse_point
        && !entry_is_directory
        && let Some(kind) = unix_special_entry_kind(unix_mode)
    {
        return import_zip_special_entry(archive_path, kind, &mut entry, entry_size);
    }

    let destination_path = destination.join(archive_path.as_str());
    if entry_is_directory {
        ensure_cached_directory(&destination_path, created_directories)?;
        return Ok(None);
    }

    let parent = destination_path
        .parent()
        .ok_or("ZIP entry has no parent directory")?;
    ensure_cached_directory(parent, created_directories)?;
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&destination_path)
        .map_err(|error| {
            format!(
                "cannot create ZIP entry {entry_name:?} without overwriting another entry: {error}"
            )
        })?;
    let copied = copy_interruptibly(&mut entry, &mut output, progress)?;
    if copied != entry_size {
        return Err(format!(
            "ZIP entry {entry_name:?} contained {copied} bytes, expected {}",
            entry_size
        )
        .into());
    }
    Ok(None)
}

#[cfg(test)]
pub(super) fn extract_7z(
    source: &Path,
    destination: &Path,
    progress: &ProgressReporter<'_>,
) -> Result<Vec<TreeEntry>, Box<dyn std::error::Error>> {
    extract_7z_with_password(source, destination, progress, None)
}

pub(super) fn extract_7z_with_password(
    source: &Path,
    destination: &Path,
    progress: &ProgressReporter<'_>,
    password: Option<&[u8]>,
) -> Result<Vec<TreeEntry>, Box<dyn std::error::Error>> {
    let password = password
        .map(|password| {
            std::str::from_utf8(password)
                .map(Password::new)
                .map_err(|error| format!("7z passwords must be valid UTF-8: {error}"))
        })
        .transpose()?
        .unwrap_or_else(Password::empty);
    let mut archive = ArchiveReader::new(File::open(source)?, password)
        .map_err(|error| format!("cannot read 7z source {}: {error}", source.display()))?;
    let mut special_entries = Vec::new();
    archive.for_each_entries(|entry, reader| {
        progress.check_cancelled()?;
        if entry.is_anti_item() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("7z anti-items are not supported: {:?}", entry.name),
            )
            .into());
        }

        let windows_attributes = entry.windows_attributes();
        let unix_mode = windows_attributes >> 16;
        let is_symlink = entry.has_windows_attributes && unix_mode & 0o170000 == 0o120000;
        let is_reparse_point =
            entry.has_windows_attributes && windows_attributes & 0x400 != 0 && !is_symlink;
        let entry_name = &entry.name;
        let path = if entry.is_directory() {
            entry_name.strip_suffix('/').unwrap_or(entry_name)
        } else {
            entry_name
        };
        let archive_path = ArchivePath::new(path.to_owned()).map_err(|error| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("invalid 7z entry path {entry_name:?}: {error}"),
            )
        })?;
        if is_symlink || is_reparse_point {
            let payload = read_imported_link_data(reader, entry.size()).map_err(|error| {
                std::io::Error::new(std::io::ErrorKind::InvalidData, error.to_string())
            })?;
            let special = if is_symlink {
                imported_symlink(archive_path, &payload)
            } else {
                imported_reparse_point(
                    archive_path,
                    &payload,
                    windows_attributes & 0x10 != 0 || entry.is_directory(),
                )
            }
            .map_err(|error| {
                std::io::Error::new(std::io::ErrorKind::InvalidData, error.to_string())
            })?;
            special_entries.push(special);
            return Ok(true);
        }

        if entry.has_windows_attributes
            && !entry.is_directory()
            && !is_symlink
            && let Some(kind) = unix_special_entry_kind(unix_mode)
        {
            special_entries.push(
                imported_7z_special_entry(archive_path, kind, reader, entry.size()).map_err(
                    |error| std::io::Error::new(std::io::ErrorKind::InvalidData, error.to_string()),
                )?,
            );
            return Ok(true);
        }

        let destination_path = destination.join(archive_path.as_str());

        if entry.is_directory() {
            std::fs::create_dir_all(&destination_path)?;
            return Ok(true);
        }

        let parent = destination_path
            .parent()
            .ok_or_else(|| std::io::Error::other("7z entry has no parent directory"))?;
        std::fs::create_dir_all(parent)?;
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&destination_path)?;
        let copied = copy_interruptibly(reader, &mut output, progress)?;
        if copied != entry.size() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!(
                    "7z entry {entry_name:?} contained {copied} bytes, expected {}",
                    entry.size()
                ),
            )
            .into());
        }
        Ok(true)
    })?;
    Ok(special_entries)
}

fn copy_tar_entry<R: Read, W: Write>(
    reader: &mut R,
    writer: &mut W,
    size: u64,
    progress: &ProgressReporter<'_>,
) -> io::Result<u64> {
    let mut buffer = vec![0; size.clamp(1, TAR_COPY_BUFFER_SIZE) as usize];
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

pub(super) fn extract_tar<R: Read>(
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
        let copied = copy_tar_entry(&mut entry, &mut output, entry_size, progress)?;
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
    let tree_entries = complete_tar_tree_entries(destination, tree_entries, &special_entries);
    Ok(TarImportMetadata {
        entries: metadata,
        warnings,
        special_entries,
        tree_entries,
    })
}

fn complete_tar_tree_entries(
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

fn read_pax_records<R: Read>(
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

fn apply_pax_records(pax: &mut HashMap<String, Vec<u8>>, records: Vec<(String, Vec<u8>)>) {
    for (key, value) in records {
        if value.is_empty() {
            pax.remove(&key);
        } else {
            pax.insert(key, value);
        }
    }
}

fn pax_path<'a>(
    pax: &'a HashMap<String, Vec<u8>>,
    key: &str,
) -> Result<Option<&'a str>, Box<dyn std::error::Error>> {
    pax.get(key)
        .map(|value| std::str::from_utf8(value))
        .transpose()
        .map_err(Into::into)
}

fn tar_link_name<R: Read>(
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

fn is_supported_pax_field(key: &str) -> bool {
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

fn tar_special_entry_kind<R: Read>(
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

fn tar_pax_reparse_point(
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

fn tar_pax_device_number(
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

fn tar_entry_metadata<R: Read>(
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

fn pax_u64(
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

fn pax_u32(value: u64, key: &str, unsupported_pax_fields: &mut HashSet<String>) -> Option<u32> {
    match u32::try_from(value) {
        Ok(value) => Some(value),
        Err(_) => {
            unsupported_pax_fields.insert(format!("{key} (value exceeds ZAR's 32-bit limit)"));
            None
        }
    }
}

fn parse_pax_timestamp(value: &str) -> Result<i64, Box<dyn std::error::Error>> {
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

pub(super) fn extract_tar_gzip(
    source: &Path,
    destination: &Path,
    progress: &ProgressReporter<'_>,
) -> Result<TarImportMetadata, Box<dyn std::error::Error>> {
    #[cfg(not(target_os = "wasi"))]
    {
        let decoder = rapidgzip_core::Decoder::builder()
            .decoder_threads(super::compression_worker_count(super::CREATE_BLOCK_SIZE))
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

fn ensure_tar_parent_directories(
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
fn create_tar_symlink(target: &str, link_path: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, link_path)
}

#[cfg(windows)]
fn create_tar_symlink(target: &str, link_path: &Path) -> io::Result<()> {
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
fn create_tar_symlink(_target: &str, _link_path: &Path) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "symbolic links are not supported on this platform",
    ))
}

fn tar_archive_path(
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

#[cfg(test)]
mod import_tests {
    use super::*;
    use std::fs;

    fn append_global_pax(builder: &mut tar::Builder<Vec<u8>>, records: &[(&str, &[u8])]) {
        let mut contents = Vec::new();
        for (key, value) in records {
            let mut length = key.len() + value.len() + 3;
            loop {
                let updated = key.len() + value.len() + length.to_string().len() + 3;
                if updated == length {
                    break;
                }
                length = updated;
            }
            contents.extend_from_slice(format!("{length} {key}=").as_bytes());
            contents.extend_from_slice(value);
            contents.push(b'\n');
        }

        let mut header = tar::Header::new_ustar();
        header.set_path("GlobalHead.0").unwrap();
        header.set_entry_type(tar::EntryType::XGlobalHeader);
        header.set_size(contents.len() as u64);
        header.set_cksum();
        builder.append(&header, &contents[..]).unwrap();
    }

    #[test]
    fn relative_gzip_import_does_not_duplicate_temporary_files_when_scanning_parent() {
        use std::io::Write;

        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().canonicalize().unwrap();
        let mut encoder = flate2::write::GzEncoder::new(
            File::create(root.join("payload.txt.gz")).unwrap(),
            flate2::Compression::default(),
        );
        encoder.write_all(b"gzip contents").unwrap();
        encoder.finish().unwrap();
        std::fs::write(root.join("plain.txt"), b"plain").unwrap();
        let scanned = scan_input_paths(
            &[PathBuf::from("payload.txt.gz"), PathBuf::from(".")],
            &root,
            &root,
            None,
        )
        .unwrap();
        let imported: Vec<_> = scanned
            .entries
            .iter()
            .filter(|entry| entry.archive_path == "payload.txt")
            .collect();
        assert_eq!(imported.len(), 1);
        assert_eq!(
            std::fs::read(&imported[0].source_path).unwrap(),
            b"gzip contents"
        );
        assert!(
            scanned
                .entries
                .iter()
                .any(|entry| entry.archive_path == "plain.txt")
        );
        assert!(
            !scanned
                .entries
                .iter()
                .any(|entry| entry.archive_path.contains(".zarlib-archive-import-"))
        );
    }

    #[test]
    fn imports_local_pax_fields_and_warns_for_unrepresented_metadata() {
        let directory = tempfile::tempdir().unwrap();
        let mut builder = tar::Builder::new(Vec::new());
        builder
            .append_pax_extensions([
                ("path", b"renamed/file".as_slice()),
                ("mtime", b"-0.1239".as_slice()),
                ("atime", b"1.25".as_slice()),
                ("uid", b"42".as_slice()),
                ("gid", b"13".as_slice()),
                ("uname", b"pax-owner".as_slice()),
                ("gname", b"pax-group".as_slice()),
                ("SCHILY.mode", b"100640".as_slice()),
                ("LIBARCHIVE.creationtime", b"2.5".as_slice()),
                ("SCHILY.xattr.user.note", b"present".as_slice()),
            ])
            .unwrap();
        let mut header = tar::Header::new_ustar();
        header.set_size(4);
        header.set_mode(0o644);
        header.set_uid(1);
        header.set_gid(2);
        header.set_mtime(9);
        builder
            .append_data(&mut header, "original", &b"data"[..])
            .unwrap();
        builder
            .append_pax_extensions([("linkpath", b"renamed/file".as_slice())])
            .unwrap();
        let mut link_header = tar::Header::new_ustar();
        link_header.set_entry_type(tar::EntryType::Symlink);
        link_header.set_size(0);
        link_header.set_link_name("incorrect").unwrap();
        builder
            .append_data(&mut link_header, "renamed/link", &[][..])
            .unwrap();

        let archive = builder.into_inner().unwrap();
        let output = directory.path().join("output");
        std::fs::create_dir(&output).unwrap();
        let imported = extract_tar(&archive[..], &output, &ProgressReporter(None)).unwrap();

        assert_eq!(std::fs::read(output.join("renamed/file")).unwrap(), b"data");
        assert_eq!(
            std::fs::read_link(output.join("renamed/link")).unwrap(),
            PathBuf::from("renamed/file")
        );
        let metadata = &imported.entries["renamed/file"];
        assert_eq!(metadata.owner, Some(42));
        assert_eq!(metadata.owner_name.as_deref(), Some("pax-owner"));
        assert_eq!(metadata.group, Some(13));
        assert_eq!(metadata.group_name.as_deref(), Some("pax-group"));
        assert_eq!(metadata.permissions, Some(0o640));
        assert_eq!(metadata.modified_unix_millis, Some(-123));
        assert_eq!(metadata.accessed_unix_millis, Some(1250));
        assert_eq!(metadata.created_unix_millis, Some(2500));
        assert!(
            imported
                .warnings
                .iter()
                .any(|warning| warning.contains("SCHILY.xattr.user.note"))
        );
    }

    #[test]
    fn applies_global_pax_fields_with_local_overrides() {
        let directory = tempfile::tempdir().unwrap();
        let mut builder = tar::Builder::new(Vec::new());
        append_global_pax(
            &mut builder,
            &[
                ("mtime", b"1.75"),
                ("uid", b"23"),
                ("uname", b"global-owner"),
                ("gname", b"global-group"),
            ],
        );
        builder
            .append_pax_extensions([
                ("mtime", b"2.125".as_slice()),
                ("uid", b"42".as_slice()),
                ("uname", b"local-owner".as_slice()),
            ])
            .unwrap();
        let mut header = tar::Header::new_ustar();
        header.set_size(1);
        header.set_mode(0o644);
        builder
            .append_data(&mut header, "local", &b"a"[..])
            .unwrap();
        let mut header = tar::Header::new_ustar();
        header.set_size(1);
        header.set_mode(0o644);
        builder
            .append_data(&mut header, "global", &b"b"[..])
            .unwrap();

        let archive = builder.into_inner().unwrap();
        let output = directory.path().join("output");
        std::fs::create_dir(&output).unwrap();
        let imported = extract_tar(&archive[..], &output, &ProgressReporter(None)).unwrap();
        assert_eq!(imported.entries["local"].modified_unix_millis, Some(2125));
        assert_eq!(imported.entries["local"].owner, Some(42));
        assert_eq!(
            imported.entries["local"].owner_name.as_deref(),
            Some("local-owner")
        );
        assert_eq!(
            imported.entries["local"].group_name.as_deref(),
            Some("global-group")
        );
        assert_eq!(imported.entries["global"].modified_unix_millis, Some(1750));
        assert_eq!(imported.entries["global"].owner, Some(23));
        assert_eq!(
            imported.entries["global"].owner_name.as_deref(),
            Some("global-owner")
        );
        assert_eq!(
            imported.entries["global"].group_name.as_deref(),
            Some("global-group")
        );
    }

    #[test]
    fn falls_back_to_tar_header_owner_and_group_names() {
        let directory = tempfile::tempdir().unwrap();
        let mut builder = tar::Builder::new(Vec::new());
        let mut header = tar::Header::new_ustar();
        header.set_size(1);
        header.set_mode(0o644);
        header.set_username("header-owner").unwrap();
        header.set_groupname("header-group").unwrap();
        builder
            .append_data(&mut header, "entry", &b"x"[..])
            .unwrap();

        let archive = builder.into_inner().unwrap();
        let output = directory.path().join("output");
        std::fs::create_dir(&output).unwrap();
        let imported = extract_tar(&archive[..], &output, &ProgressReporter(None)).unwrap();
        assert_eq!(
            imported.entries["entry"].owner_name.as_deref(),
            Some("header-owner")
        );
        assert_eq!(
            imported.entries["entry"].group_name.as_deref(),
            Some("header-group")
        );
    }

    #[test]
    fn attaches_pax_metadata_to_scanned_archive_entries() {
        let directory = tempfile::tempdir().unwrap();
        let mut builder = tar::Builder::new(Vec::new());
        builder
            .append_pax_extensions([
                ("mtime", b"4.75".as_slice()),
                ("SCHILY.xattr.user.note", b"present".as_slice()),
            ])
            .unwrap();
        let mut header = tar::Header::new_ustar();
        header.set_size(1);
        header.set_mode(0o644);
        builder.append_data(&mut header, "file", &b"x"[..]).unwrap();
        let archive = builder.into_inner().unwrap();
        let source = directory.path().join("input.tar");
        std::fs::write(&source, archive).unwrap();

        let scanned = scan_input_paths(
            std::slice::from_ref(&source),
            directory.path(),
            directory.path(),
            None,
        )
        .unwrap();
        let entry = scanned
            .entries
            .iter()
            .find(|entry| entry.archive_path == "file")
            .unwrap();
        assert_eq!(entry.modified_unix_millis, Some(4750));
        assert_eq!(
            entry
                .archive_metadata
                .as_ref()
                .unwrap()
                .modified_unix_millis,
            Some(4750)
        );
        assert!(
            scanned
                .warnings
                .iter()
                .any(|warning| warning.contains("SCHILY.xattr.user.note"))
        );
    }

    #[test]
    fn rejects_global_pax_size_overrides() {
        let directory = tempfile::tempdir().unwrap();
        let mut builder = tar::Builder::new(Vec::new());
        append_global_pax(&mut builder, &[("size", b"0")]);
        let mut header = tar::Header::new_ustar();
        header.set_size(0);
        header.set_mode(0o644);
        builder.append_data(&mut header, "file", &[][..]).unwrap();
        let archive = builder.into_inner().unwrap();
        let output = directory.path().join("output");
        std::fs::create_dir(&output).unwrap();

        let error = extract_tar(&archive[..], &output, &ProgressReporter(None)).unwrap_err();
        assert!(error.to_string().contains("global PAX size"));
        assert!(!output.join("file").exists());
    }

    #[test]
    fn parses_pax_timestamps_without_floating_point_rounding() {
        assert_eq!(parse_pax_timestamp("1.2349").unwrap(), 1234);
        assert_eq!(parse_pax_timestamp("-0.1239").unwrap(), -123);
        assert_eq!(parse_pax_timestamp("-1.5").unwrap(), -1500);
        assert!(parse_pax_timestamp("1e3").is_err());
    }

    #[cfg(not(target_os = "wasi"))]
    #[test]
    fn parallel_tar_gzip_extraction_verifies_concatenated_members() {
        use std::io::Write;

        let directory = tempfile::tempdir().unwrap();
        let mut tar_builder = tar::Builder::new(Vec::new());
        let mut header = tar::Header::new_gnu();
        header.set_size(4);
        header.set_mode(0o644);
        tar_builder
            .append_data(&mut header, "payload", &b"data"[..])
            .unwrap();
        let tar_bytes = tar_builder.into_inner().unwrap();

        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(&tar_bytes).unwrap();
        let mut gzip = encoder.finish().unwrap();
        let empty_member =
            flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default())
                .finish()
                .unwrap();
        gzip.extend_from_slice(&empty_member);

        let source = directory.path().join("archive.tar.gz");
        std::fs::write(&source, &gzip).unwrap();
        let output = directory.path().join("output");
        std::fs::create_dir(&output).unwrap();
        extract_tar_gzip(&source, &output, &ProgressReporter(None)).unwrap();
        assert_eq!(std::fs::read(output.join("payload")).unwrap(), b"data");

        let mut corrupted = gzip;
        let crc_index = corrupted.len() - 8;
        corrupted[crc_index] ^= 1;
        std::fs::write(&source, corrupted).unwrap();
        let corrupt_output = directory.path().join("corrupt-output");
        std::fs::create_dir(&corrupt_output).unwrap();
        let error =
            extract_tar_gzip(&source, &corrupt_output, &ProgressReporter(None)).unwrap_err();
        assert!(error.to_string().contains("CRC32"));
    }

    #[test]
    fn seven_zip_import_handles_directories_and_reparse_points() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("input.7z");
        let output = directory.path().join("output");
        std::fs::create_dir(&output).unwrap();
        let mut writer = sevenz_turbo::ArchiveWriter::new(File::create(&source).unwrap()).unwrap();
        writer
            .push_archive_entry(
                sevenz_turbo::ArchiveEntry::new_directory("empty"),
                None::<&[u8]>,
            )
            .unwrap();
        writer.finish().unwrap();
        extract_7z(&source, &output, &ProgressReporter(None)).unwrap();
        assert!(output.join("empty").is_dir());

        let mut writer = sevenz_turbo::ArchiveWriter::new(File::create(&source).unwrap()).unwrap();
        let mut entry = sevenz_turbo::ArchiveEntry::new_file("link");
        entry.has_windows_attributes = true;
        entry.windows_attributes = 0x400;
        writer
            .push_archive_entry(entry, Some(&b"target"[..]))
            .unwrap();
        writer.finish().unwrap();
        let links = extract_7z(&source, &output, &ProgressReporter(None)).unwrap();
        assert!(matches!(
            &links[0].kind,
            TreeEntryKind::WindowsReparsePoint {
                tag: crate::windows_reparse::SYMLINK_TAG,
                is_directory: false,
                ..
            }
        ));
        assert!(!output.join("link").exists());

        let mut writer = sevenz_turbo::ArchiveWriter::new(File::create(&source).unwrap()).unwrap();
        let mut entry = sevenz_turbo::ArchiveEntry::new_file("deleted");
        entry.has_stream = false;
        entry.is_anti_item = true;
        writer.push_archive_entry(entry, None::<&[u8]>).unwrap();
        writer.finish().unwrap();
        let error = extract_7z(&source, &output, &ProgressReporter(None)).unwrap_err();
        assert!(error.to_string().contains("anti-items are not supported"));
        assert!(!output.join("deleted").exists());
    }

    #[test]
    fn zip_imports_symbolic_links_and_rejects_duplicate_entries() {
        use std::io::Write;

        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("input.zip");
        let output = directory.path().join("output");
        std::fs::create_dir(&output).unwrap();
        let mut writer = zip::ZipWriter::new(File::create(&source).unwrap());
        writer
            .add_symlink("link", "target", zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.finish().unwrap();
        let links = extract_zip(&source, &output, &ProgressReporter(None)).unwrap();
        assert!(matches!(
            &links[0].kind,
            TreeEntryKind::Symlink { target } if target == "target"
        ));
        assert!(!output.join("link").exists());

        let mut writer = zip::ZipWriter::new(File::create(&source).unwrap());
        writer
            .start_file(
                "junction",
                zip::write::SimpleFileOptions::default().external_attributes(0x410),
            )
            .unwrap();
        writer.write_all(br"C:\target").unwrap();
        writer.finish().unwrap();
        let imported = extract_zip(&source, &output, &ProgressReporter(None)).unwrap();
        assert!(matches!(
            &imported[0].kind,
            TreeEntryKind::WindowsReparsePoint {
                tag: crate::windows_reparse::MOUNT_POINT_TAG,
                is_directory: true,
                data,
            } if crate::windows_reparse::link_targets(
                crate::windows_reparse::MOUNT_POINT_TAG,
                data
            )
            .unwrap()
            .contains(&r"C:\target".to_owned())
        ));

        let mut writer = zip::ZipWriter::new(File::create(&source).unwrap());
        writer
            .start_file("file", zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(b"archive contents").unwrap();
        writer.finish().unwrap();
        std::fs::write(output.join("file"), b"existing contents").unwrap();
        let error = extract_zip(&source, &output, &ProgressReporter(None)).unwrap_err();
        assert!(error.to_string().contains("without overwriting"));
        assert_eq!(
            std::fs::read(output.join("file")).unwrap(),
            b"existing contents"
        );
    }

    #[test]
    fn encrypted_rar_imports_with_per_input_passwords_and_preserves_contents() {
        for version in [rars::ArchiveVersion::Rar29, rars::ArchiveVersion::Rar50] {
            for header_encryption in [false, true] {
                let directory = tempfile::tempdir().unwrap();
                let source = directory.path().join("encrypted.rar");
                let output = directory.path().join("extracted");
                fs::create_dir(&output).unwrap();
                let password = b"rar-import-password";
                let mut builder = rars::Builder::new(version)
                    .solid(false)
                    .password(Some(password.to_vec()))
                    .header_encryption(header_encryption);
                builder
                    .add_bytes(
                        b"hello.txt".to_vec(),
                        b"encrypted RAR payload".to_vec(),
                        None,
                        None,
                    )
                    .unwrap();
                fs::write(&source, builder.to_bytes().unwrap()).unwrap();

                let mut passwords = InputArchivePasswords::default();
                passwords.insert(&source, password);
                extract_rar_with_password(
                    &source,
                    &output,
                    &ProgressReporter(None),
                    passwords.get(&source),
                )
                .unwrap_or_else(|error| {
                    panic!("RAR {version:?}, headers encrypted={header_encryption}: {error}")
                });
                assert_eq!(
                    fs::read(output.join("hello.txt")).unwrap(),
                    b"encrypted RAR payload",
                    "RAR {version:?}, headers encrypted={header_encryption}"
                );

                let wrong_output = directory.path().join("wrong-password");
                fs::create_dir(&wrong_output).unwrap();
                let error = extract_rar_with_password(
                    &source,
                    &wrong_output,
                    &ProgressReporter(None),
                    Some(b"wrong-password"),
                )
                .unwrap_err();
                assert!(
                    error.to_string().to_ascii_lowercase().contains("password")
                        || error.to_string().to_ascii_lowercase().contains("crc"),
                    "{error}"
                );
            }
        }
    }

    #[test]
    fn imports_encrypted_zip_and_7z_with_per_input_passwords() {
        use std::io::Write;

        let directory = tempfile::tempdir().unwrap();
        let zip_path = directory.path().join("secret.zip");
        let mut zip_writer = zip::ZipWriter::new(File::create(&zip_path).unwrap());
        zip_writer
            .start_file(
                "zip-secret.txt",
                zip::write::SimpleFileOptions::default()
                    .with_aes_encryption(zip::AesMode::Aes256, "zip-password"),
            )
            .unwrap();
        zip_writer.write_all(b"zip contents").unwrap();
        zip_writer.finish().unwrap();

        let sevenz_path = directory.path().join("secret.7z");
        let mut sevenz_writer =
            sevenz_turbo::ArchiveWriter::new(File::create(&sevenz_path).unwrap()).unwrap();
        sevenz_writer.set_content_methods(vec![
            sevenz_turbo::encoder_options::AesEncoderOptions::new(sevenz_turbo::Password::new(
                "7z-password",
            ))
            .into(),
            sevenz_turbo::EncoderMethod::LZMA2.into(),
        ]);
        sevenz_writer
            .push_archive_entry(
                sevenz_turbo::ArchiveEntry::new_file("7z-secret.txt"),
                Some(&b"7z contents"[..]),
            )
            .unwrap();
        sevenz_writer.finish().unwrap();

        let rar_path = directory.path().join("rar4-password.rar");
        let fixture_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/rars-0.13.0/tests/fixtures/rar15_40/encrypted");
        let rar_fixture = fixture_dir.join("rar4_password.rar");
        if rar_fixture.is_file() {
            fs::copy(&rar_fixture, &rar_path).unwrap();
        } else {
            let mut rar_builder = rars::Builder::new(rars::ArchiveVersion::Rar50)
                .password(Some(b"rar-password".to_vec()));
            rar_builder
                .add_bytes(
                    b"rar-secret.txt".to_vec(),
                    b"rar contents".to_vec(),
                    None,
                    None,
                )
                .unwrap();
            fs::write(&rar_path, rar_builder.to_bytes().unwrap()).unwrap();
        }

        let inputs = [zip_path.clone(), sevenz_path.clone(), rar_path.clone()];
        let mut passwords = InputArchivePasswords::default();
        passwords.insert(&zip_path, b"zip-password");
        passwords.insert(&sevenz_path, b"7z-password");
        let rar_password = if rar_fixture.is_file() {
            b"password".as_slice()
        } else {
            b"rar-password".as_slice()
        };
        passwords.insert(&rar_path, rar_password);
        let scanned = scan_input_paths_with_passwords(
            &inputs,
            directory.path(),
            directory.path(),
            None,
            &passwords,
        )
        .unwrap();
        let entries = scanned
            .entries
            .iter()
            .map(|entry| (entry.archive_path.as_str(), entry))
            .collect::<HashMap<_, _>>();
        assert_eq!(
            std::fs::read(&entries["zip-secret.txt"].source_path).unwrap(),
            b"zip contents"
        );
        assert_eq!(
            std::fs::read(&entries["7z-secret.txt"].source_path).unwrap(),
            b"7z contents"
        );

        let wrong_passwords = InputArchivePasswords::default();
        assert!(
            scan_input_paths_with_passwords(
                &inputs,
                directory.path(),
                directory.path(),
                None,
                &wrong_passwords,
            )
            .err()
            .unwrap()
            .to_string()
            .contains("password")
        );
    }

    #[test]
    fn imports_zip_bzip2_zstd_xz_ppmd_and_lzma_methods() {
        use std::io::Write;

        let directory = tempfile::tempdir().unwrap();
        let archive_path = directory.path().join("methods.zip");
        let output = directory.path().join("output");
        std::fs::create_dir(&output).unwrap();
        let methods = [
            (zip::CompressionMethod::Bzip2, 12),
            (zip::CompressionMethod::Zstd, 93),
            (zip::CompressionMethod::Xz, 95),
            (zip::CompressionMethod::Ppmd, 98),
        ];
        let mut writer = zip::ZipWriter::new(File::create(&archive_path).unwrap());
        for (method, method_code) in methods {
            let name = format!("method-{method_code}.txt");
            writer
                .start_file(
                    name,
                    zip::write::SimpleFileOptions::default()
                        .compression_method(method)
                        .compression_level(Some(6)),
                )
                .unwrap();
            writer.write_all(b"ZIP import codec test data").unwrap();
        }
        writer.finish().unwrap();

        extract_zip(&archive_path, &output, &ProgressReporter(None)).unwrap();
        for (_, method_code) in methods {
            let name = format!("method-{method_code}.txt");
            assert_eq!(
                std::fs::read(output.join(name)).unwrap(),
                b"ZIP import codec test data"
            );
        }
    }

    #[cfg(feature = "archive-export")]
    #[test]
    fn imports_deflate64_zip_exported_by_zarlib() {
        let directory = tempfile::tempdir().unwrap();
        let input = directory.path().join("deflate64-input.txt");
        let zar = directory.path().join("deflate64-source.zar");
        let external = directory.path().join("deflate64.zip");
        let extracted = directory.path().join("deflate64-output");
        std::fs::write(&input, b"ZIP method 9 import data").unwrap();
        super::super::create::create_archive(zar.to_str().unwrap(), std::slice::from_ref(&input))
            .unwrap();
        super::super::export::export_archive_with_progress(
            zar.to_str().unwrap(),
            &external,
            super::super::export::ExportOptions {
                compression_method: Some(super::super::export::ExportCompressionMethod::Deflate64),
                ..Default::default()
            },
            &super::super::common::PasswordSet::default(),
            None,
        )
        .unwrap();
        std::fs::create_dir(&extracted).unwrap();
        extract_zip(&external, &extracted, &ProgressReporter(None)).unwrap();
        assert_eq!(
            std::fs::read(extracted.join("deflate64-input.txt")).unwrap(),
            b"ZIP method 9 import data"
        );
    }

    #[cfg(not(target_os = "wasi"))]
    #[test]
    fn parallel_zip_extraction_checks_contents_paths_and_cancellation() {
        use std::io::Write;
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct CancelDuringExtraction(AtomicUsize);
        impl Progress for CancelDuringExtraction {
            fn message(&self, _: &str) {}
            fn advance(&self, _: u64) {}
            fn is_cancelled(&self) -> bool {
                self.0.fetch_add(1, Ordering::Relaxed) >= 3
            }
        }

        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("input.zip");
        let output = directory.path().join("output");
        std::fs::create_dir(&output).unwrap();
        let mut writer = zip::ZipWriter::new(File::create(&source).unwrap());
        for index in 0..12 {
            writer
                .start_file(
                    format!("nested/{index}.txt"),
                    zip::write::SimpleFileOptions::default()
                        .compression_method(zip::CompressionMethod::Deflated),
                )
                .unwrap();
            writer
                .write_all(format!("content {index}").as_bytes())
                .unwrap();
        }
        writer.finish().unwrap();
        extract_zip_with_workers(&source, &output, &ProgressReporter(None), 3).unwrap();
        for index in 0..12 {
            assert_eq!(
                std::fs::read(output.join(format!("nested/{index}.txt"))).unwrap(),
                format!("content {index}").as_bytes()
            );
        }
        assert!(
            extract_zip_with_workers(&source, &output, &ProgressReporter(None), 3)
                .unwrap_err()
                .to_string()
                .contains("without overwriting")
        );

        let cancelled_output = directory.path().join("cancelled");
        std::fs::create_dir(&cancelled_output).unwrap();
        let cancelled = CancelDuringExtraction(AtomicUsize::new(0));
        assert!(
            extract_zip_with_workers(
                &source,
                &cancelled_output,
                &ProgressReporter(Some(&cancelled)),
                3,
            )
            .unwrap_err()
            .to_string()
            .contains("cancelled")
        );

        let mut writer = zip::ZipWriter::new(File::create(&source).unwrap());
        writer
            .start_file("../escape", zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(b"unsafe").unwrap();
        writer
            .add_symlink("link", "target", zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.finish().unwrap();
        assert!(extract_zip_with_workers(&source, &output, &ProgressReporter(None), 3).is_err());
        assert!(!directory.path().join("escape").exists());
        assert!(!output.join("link").exists());

        let mut writer = zip::ZipWriter::new(File::create(&source).unwrap());
        writer
            .start_file("other", zip::write::SimpleFileOptions::default())
            .unwrap();
        writer
            .add_symlink("link", "target", zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.finish().unwrap();
        let links = extract_zip_with_workers(&source, &output, &ProgressReporter(None), 3).unwrap();
        assert!(matches!(
            &links[0].kind,
            TreeEntryKind::Symlink { target } if target == "target"
        ));
        assert!(!output.join("link").exists());
    }

    #[test]
    fn tar_paths_normalize_current_directories_and_reject_invalid_components() {
        assert!(tar_archive_path("./", true).unwrap().is_none());
        assert_eq!(
            tar_archive_path("./nested/./file", false)
                .unwrap()
                .unwrap()
                .as_str(),
            "nested/file"
        );
        assert_eq!(
            tar_archive_path("nested/", true).unwrap().unwrap().as_str(),
            "nested"
        );
        for invalid in [
            "",
            "../outside",
            "nested/../outside",
            "nested//file",
            "/absolute",
        ] {
            assert!(tar_archive_path(invalid, false).is_err(), "{invalid:?}");
        }
    }

    #[test]
    fn imports_tar_hardlinks_and_special_entries() {
        let directory = tempfile::tempdir().unwrap();
        let mut builder = tar::Builder::new(Vec::new());
        let mut hard_link = tar::Header::new_gnu();
        hard_link.set_entry_type(tar::EntryType::Link);
        hard_link.set_size(0);
        hard_link.set_mode(0o644);
        hard_link.set_link_name("target").unwrap();
        builder
            .append_data(&mut hard_link, "hard-link", &[][..])
            .unwrap();
        builder
            .append_pax_extensions([
                ("uname", b"archive-owner".as_slice()),
                ("gname", b"archive-group".as_slice()),
            ])
            .unwrap();
        let mut target = tar::Header::new_gnu();
        target.set_size(1);
        target.set_mode(0o644);
        builder
            .append_data(&mut target, "target", &b"x"[..])
            .unwrap();

        builder
            .append_pax_extensions([("SCHILY.filetype", b"socket".as_slice())])
            .unwrap();
        let mut socket = tar::Header::new_ustar();
        socket.set_size(0);
        socket.set_mode(0o755);
        builder.append_data(&mut socket, "socket", &[][..]).unwrap();

        let mut fifo = tar::Header::new_gnu();
        fifo.set_entry_type(tar::EntryType::Fifo);
        fifo.set_size(0);
        fifo.set_mode(0o644);
        builder.append_data(&mut fifo, "fifo", &[][..]).unwrap();

        builder
            .append_pax_extensions([
                ("SCHILY.devmajor", b"14".as_slice()),
                ("SCHILY.devminor", b"99".as_slice()),
            ])
            .unwrap();
        let mut character_device = tar::Header::new_gnu();
        character_device.set_entry_type(tar::EntryType::character_special());
        character_device.set_size(0);
        character_device.set_mode(0o600);
        character_device.set_device_major(1).unwrap();
        character_device.set_device_minor(2).unwrap();
        builder
            .append_data(&mut character_device, "character-device", &[][..])
            .unwrap();

        let mut block_device = tar::Header::new_gnu();
        block_device.set_entry_type(tar::EntryType::block_special());
        block_device.set_size(0);
        block_device.set_mode(0o600);
        block_device.set_device_major(3).unwrap();
        block_device.set_device_minor(4).unwrap();
        builder
            .append_data(&mut block_device, "block-device", &[][..])
            .unwrap();

        let source = directory.path().join("types.tar");
        std::fs::write(&source, builder.into_inner().unwrap()).unwrap();
        let scanned = scan_input_paths(
            std::slice::from_ref(&source),
            directory.path(),
            directory.path(),
            None,
        )
        .unwrap();
        let entries = scanned
            .entries
            .iter()
            .map(|entry| (entry.archive_path.as_str(), entry))
            .collect::<HashMap<_, _>>();
        assert!(matches!(&entries["socket"].kind, TreeEntryKind::UnixSocket));
        assert!(matches!(&entries["fifo"].kind, TreeEntryKind::NamedPipe));
        assert!(matches!(
            &entries["character-device"].kind,
            TreeEntryKind::Device {
                kind: DeviceKind::Character,
                major: 14,
                minor: 99,
            }
        ));
        assert!(matches!(
            &entries["block-device"].kind,
            TreeEntryKind::Device {
                kind: DeviceKind::Block,
                major: 3,
                minor: 4,
            }
        ));

        let target_metadata = std::fs::symlink_metadata(&entries["target"].source_path).unwrap();
        let hard_link_metadata =
            std::fs::symlink_metadata(&entries["hard-link"].source_path).unwrap();
        assert_eq!(
            super::super::pipeline::get_hard_link_id(
                &entries["target"].source_path,
                &target_metadata
            ),
            super::super::pipeline::get_hard_link_id(
                &entries["hard-link"].source_path,
                &hard_link_metadata
            )
        );
        assert_eq!(
            entries["target"]
                .archive_metadata
                .as_ref()
                .unwrap()
                .owner_name
                .as_deref(),
            Some("archive-owner")
        );
        assert_eq!(
            entries["target"]
                .archive_metadata
                .as_ref()
                .unwrap()
                .group_name
                .as_deref(),
            Some("archive-group")
        );
        assert!(scanned.warnings.is_empty());

        let archive = directory.path().join("imported.zar");
        crate::operations::create_archive_with_password_progress_and_special_files(
            archive.to_str().unwrap(),
            std::slice::from_ref(&source),
            false,
            Default::default(),
            None,
            None,
            crate::operations::CreateInputOptions {
                save_metadata: true,
                include_special_files: true,
                ..Default::default()
            },
        )
        .unwrap();
        let (toc, details) =
            crate::operations::list_archive_with_details(archive.to_str().unwrap(), None, None)
                .unwrap();
        assert_eq!(
            toc.get(&ArchivePath::new("socket").unwrap()),
            Some(&crate::TocEntry::UnixSocket)
        );
        assert_eq!(
            toc.get(&ArchivePath::new("fifo").unwrap()),
            Some(&crate::TocEntry::NamedPipe)
        );
        assert_eq!(
            toc.get(&ArchivePath::new("character-device").unwrap()),
            Some(&crate::TocEntry::Device {
                kind: DeviceKind::Character,
                major: 14,
                minor: 99,
            })
        );
        assert_eq!(
            toc.get(&ArchivePath::new("block-device").unwrap()),
            Some(&crate::TocEntry::Device {
                kind: DeviceKind::Block,
                major: 3,
                minor: 4,
            })
        );
        assert_eq!(
            toc.get(&ArchivePath::new("target").unwrap()),
            toc.get(&ArchivePath::new("hard-link").unwrap())
        );
        assert_eq!(
            toc.hard_link_group(&ArchivePath::new("target").unwrap()),
            toc.hard_link_group(&ArchivePath::new("hard-link").unwrap())
        );
        assert_eq!(
            details[&ArchivePath::new("target").unwrap()]
                .owner_name
                .as_deref(),
            Some("archive-owner")
        );
        assert_eq!(
            details[&ArchivePath::new("target").unwrap()]
                .group_name
                .as_deref(),
            Some("archive-group")
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;

            let linked_archive = directory.path().join("hard-links.zar");
            crate::operations::create_archive_with_password_progress_and_special_files(
                linked_archive.to_str().unwrap(),
                std::slice::from_ref(&source),
                false,
                Default::default(),
                None,
                None,
                crate::operations::CreateInputOptions {
                    save_metadata: true,
                    include_special_files: false,
                    ..Default::default()
                },
            )
            .unwrap();
            let extracted = directory.path().join("extracted");
            crate::operations::extract_archive(linked_archive.to_str().unwrap(), &extracted, false)
                .unwrap();
            let target = std::fs::metadata(extracted.join("target")).unwrap();
            let hard_link = std::fs::metadata(extracted.join("hard-link")).unwrap();
            assert_eq!(target.ino(), hard_link.ino());

            let filters = crate::operations::filters::FilterSet::from_patterns(
                &["hard-link".to_owned()],
                &[],
                &[],
                &[],
                &[] as &[std::path::PathBuf],
            )
            .unwrap();
            let filtered_extracted = directory.path().join("filtered-extracted");
            crate::operations::extract_archive_with_progress_and_filters(
                linked_archive.to_str().unwrap(),
                &filtered_extracted,
                crate::operations::extract::ExtractionOptions {
                    dry_run: false,
                    to: None,
                    collision_policy: crate::operations::extract::CollisionPolicy::Rename,
                    existing_policy: crate::operations::extract::ExistingPolicy::Error,
                    restore_metadata: false,
                    restore_symlinks: false,
                    allow_external_link_targets: false,
                    restore_devices: false,
                    strip_top_level: false,
                },
                None,
                None,
                &filters,
            )
            .unwrap();
            assert!(!filtered_extracted.join("target").exists());
            assert_eq!(
                std::fs::read(filtered_extracted.join("hard-link")).unwrap(),
                b"x"
            );

            let commits =
                crate::operations::info_archive(linked_archive.to_str().unwrap(), false).unwrap();
            let commit_id = format!("{:08x}", u32::from_le_bytes(commits[0].id));
            crate::operations::join_archive_with_encoding(
                linked_archive.to_str().unwrap(),
                &commit_id,
                &commit_id,
                Default::default(),
            )
            .unwrap();
            let joined_extracted = directory.path().join("joined-extracted");
            crate::operations::extract_archive(
                linked_archive.to_str().unwrap(),
                &joined_extracted,
                false,
            )
            .unwrap();
            let target = std::fs::metadata(joined_extracted.join("target")).unwrap();
            let hard_link = std::fs::metadata(joined_extracted.join("hard-link")).unwrap();
            assert_eq!(target.ino(), hard_link.ino());

            crate::operations::rename_archive_entry(
                linked_archive.to_str().unwrap(),
                &ArchivePath::new("hard-link").unwrap(),
                &ArchivePath::new("renamed-hard-link").unwrap(),
            )
            .unwrap();
            let renamed_extracted = directory.path().join("renamed-extracted");
            crate::operations::extract_archive(
                linked_archive.to_str().unwrap(),
                &renamed_extracted,
                false,
            )
            .unwrap();
            let target = std::fs::metadata(renamed_extracted.join("target")).unwrap();
            let renamed = std::fs::metadata(renamed_extracted.join("renamed-hard-link")).unwrap();
            assert_eq!(target.ino(), renamed.ino());
        }
    }

    #[test]
    fn tar_and_zip_import_directories_and_refuse_overwrite() {
        use std::io::Write;

        let directory = tempfile::tempdir().unwrap();
        let output = directory.path().join("output");
        std::fs::create_dir(&output).unwrap();
        let mut builder = tar::Builder::new(Vec::new());
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Directory);
        header.set_size(0);
        header.set_mode(0o755);
        builder
            .append_data(&mut header, "nested/", &[][..])
            .unwrap();
        let mut header = tar::Header::new_gnu();
        header.set_size(4);
        header.set_mode(0o644);
        builder
            .append_data(&mut header, "nested/file", &b"data"[..])
            .unwrap();
        let tar = builder.into_inner().unwrap();
        extract_tar(&tar[..], &output, &ProgressReporter(None)).unwrap();
        assert_eq!(std::fs::read(output.join("nested/file")).unwrap(), b"data");
        let error = extract_tar(&tar[..], &output, &ProgressReporter(None)).unwrap_err();
        assert!(error.to_string().contains("without overwriting"));

        let zip = directory.path().join("input.zip");
        let mut writer = zip::ZipWriter::new(File::create(&zip).unwrap());
        writer
            .add_directory("empty/", zip::write::SimpleFileOptions::default())
            .unwrap();
        writer
            .start_file("empty/file", zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(b"zip data").unwrap();
        writer.finish().unwrap();
        extract_zip(&zip, &output, &ProgressReporter(None)).unwrap();
        assert_eq!(
            std::fs::read(output.join("empty/file")).unwrap(),
            b"zip data"
        );
    }

    fn archive_with_links(links: &[(&str, &str)], files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut builder = tar::Builder::new(Vec::new());
        for (path, target) in links {
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(tar::EntryType::Link);
            header.set_size(0);
            header.set_mode(0o644);
            header.set_link_name(target).unwrap();
            builder.append_data(&mut header, path, &[][..]).unwrap();
        }
        for (path, contents) in files {
            let mut header = tar::Header::new_gnu();
            header.set_size(contents.len() as u64);
            header.set_mode(0o644);
            builder.append_data(&mut header, path, *contents).unwrap();
        }
        builder.into_inner().unwrap()
    }

    #[test]
    fn resolves_forward_hard_links_and_rejects_cycles_and_invalid_parents() {
        let directory = tempfile::tempdir().unwrap();
        let progress = ProgressReporter(None);
        let forward = archive_with_links(
            &[("nested/final", "middle"), ("middle", "target")],
            &[("target", b"linked data")],
        );
        let output = directory.path().join("forward");
        std::fs::create_dir(&output).unwrap();
        extract_tar(&forward[..], &output, &progress).unwrap();
        assert_eq!(
            std::fs::read(output.join("nested/final")).unwrap(),
            b"linked data"
        );
        assert_eq!(
            std::fs::read(output.join("middle")).unwrap(),
            b"linked data"
        );

        let cycle = archive_with_links(&[("first", "second"), ("second", "first")], &[]);
        let output = directory.path().join("cycle");
        std::fs::create_dir(&output).unwrap();
        let error = extract_tar(&cycle[..], &output, &progress).unwrap_err();
        assert!(error.to_string().contains("no regular-file target"));

        let invalid_parent = archive_with_links(
            &[("parent/link", "target")],
            &[("parent", b"not a directory"), ("target", b"data")],
        );
        let output = directory.path().join("invalid-parent");
        std::fs::create_dir(&output).unwrap();
        let error = extract_tar(&invalid_parent[..], &output, &progress).unwrap_err();
        assert!(error.to_string().contains("parent is not a directory"));

        let directory_target = archive_with_links(&[("link", "target")], &[]);
        let output = directory.path().join("directory-target");
        std::fs::create_dir_all(output.join("target")).unwrap();
        let error = extract_tar(&directory_target[..], &output, &progress).unwrap_err();
        assert!(error.to_string().contains("target is not a regular file"));
        assert!(output.join("target").is_dir());
        assert!(!output.join("link").exists());

        let existing_link = archive_with_links(&[("link", "target")], &[("target", b"data")]);
        let output = directory.path().join("existing-link");
        std::fs::create_dir(&output).unwrap();
        std::fs::write(output.join("link"), b"existing").unwrap();
        let error = extract_tar(&existing_link[..], &output, &progress).unwrap_err();
        assert!(error.to_string().contains("without overwriting"));
        assert_eq!(std::fs::read(output.join("link")).unwrap(), b"existing");
    }
}

#[cfg(test)]
mod rar_path_tests {
    use super::*;

    struct ImportProgress {
        cancelled: bool,
    }

    impl Progress for ImportProgress {
        fn message(&self, _: &str) {}
        fn advance(&self, _: u64) {}
        fn is_cancelled(&self) -> bool {
            self.cancelled
        }
    }

    #[test]
    fn rar_import_with_progress_honors_cancellation() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("input.rar");
        let output = directory.path().join("output");
        std::fs::create_dir(&output).unwrap();
        let mut builder = rars::Builder::new(rars::ArchiveVersion::Rar50);
        builder
            .add_bytes(
                b"nested/file".to_vec(),
                b"RAR contents".to_vec(),
                None,
                None,
            )
            .unwrap();
        std::fs::write(&source, builder.to_bytes().unwrap()).unwrap();
        let progress = ImportProgress { cancelled: false };
        extract_rar_with_password(&source, &output, &ProgressReporter(Some(&progress)), None)
            .unwrap();
        assert_eq!(
            std::fs::read(output.join("nested/file")).unwrap(),
            b"RAR contents"
        );

        let cancelled = ImportProgress { cancelled: true };
        let error =
            extract_rar_with_password(&source, &output, &ProgressReporter(Some(&cancelled)), None)
                .unwrap_err();
        assert!(error.to_string().contains("cancelled"));
        assert_eq!(
            std::fs::read(output.join("nested/file")).unwrap(),
            b"RAR contents"
        );
    }

    #[test]
    fn validates_rar_member_paths() {
        assert_eq!(
            rar_entry_path(br"nested\file.txt", false).unwrap().as_str(),
            "nested/file.txt"
        );
        assert_eq!(rar_entry_path(b"nested/", true).unwrap().as_str(), "nested");
        for path in [
            b"../outside".as_slice(),
            b"/absolute",
            br"C:\outside",
            br"nested\..\outside",
            b"bad\xff",
        ] {
            assert!(rar_entry_path(path, false).is_err(), "{path:?}");
        }
    }
}

#[cfg(test)]
mod iso_tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn rejects_iso_with_truncated_file_payload() {
        let directory = tempfile::tempdir().unwrap();
        let iso_path = directory.path().join("truncated.iso");
        let output = directory.path().join("output");
        std::fs::create_dir(&output).unwrap();
        let mut image = Vec::new();
        flate2::read::GzDecoder::new(&include_bytes!("../../tests/fixtures/iso-large.iso.gz")[..])
            .read_to_end(&mut image)
            .unwrap();
        let iso = libmkiso::IsoReader::open_with_options(
            io::Cursor::new(&image),
            libmkiso::IsoReadOptions {
                namespace: libmkiso::IsoNamespace::PreferRockRidge,
                ..Default::default()
            },
        )
        .unwrap();
        let (_, index) = iso.into_parts();
        let extent = index
            .entries
            .iter()
            .zip(&index.extents)
            .find(|(entry, _)| entry.name == "large.bin")
            .unwrap()
            .1
            .first()
            .unwrap();
        let truncated_length = usize::try_from(extent.offset + extent.size - 1).unwrap();
        std::fs::write(&iso_path, &image[..truncated_length]).unwrap();
        let error = extract_iso(&iso_path, &output, &ProgressReporter(None)).unwrap_err();
        assert!(
            error.to_string().contains("truncated ISO volume"),
            "{error}"
        );
        assert!(!output.join("large.bin").exists());
    }

    struct CancellingProgress(AtomicUsize);

    impl Progress for CancellingProgress {
        fn message(&self, _: &str) {}
        fn advance(&self, _: u64) {}
        fn is_cancelled(&self) -> bool {
            self.0.fetch_add(1, Ordering::Relaxed) >= 5
        }
    }

    #[test]
    fn cancels_iso_index_reads() {
        let directory = tempfile::tempdir().unwrap();
        let iso = directory.path().join("input.iso");
        let mut fixture = flate2::read::GzDecoder::new(
            &include_bytes!("../../tests/fixtures/iso-primary.iso.gz")[..],
        );
        io::copy(&mut fixture, &mut File::create(&iso).unwrap()).unwrap();
        let callback = CancellingProgress(AtomicUsize::new(0));
        let progress = ProgressReporter::new(Some(&callback));
        let error = extract_iso(&iso, directory.path(), &progress).unwrap_err();
        assert!(error.to_string().contains("cancelled"), "{error}");
        assert!(callback.0.load(Ordering::Relaxed) > 5);
    }

    struct CancelAfterFirstChunk(PathBuf);

    impl Progress for CancelAfterFirstChunk {
        fn message(&self, _: &str) {}
        fn advance(&self, _: u64) {}
        fn is_cancelled(&self) -> bool {
            std::fs::metadata(&self.0).is_ok_and(|metadata| metadata.len() > 0)
        }
    }

    #[test]
    fn cancels_iso_payload_copy() {
        let directory = tempfile::tempdir().unwrap();
        let iso = directory.path().join("input.iso");
        let mut fixture = flate2::read::GzDecoder::new(
            &include_bytes!("../../tests/fixtures/iso-large.iso.gz")[..],
        );
        io::copy(&mut fixture, &mut File::create(&iso).unwrap()).unwrap();
        let output = directory.path().join("output");
        std::fs::create_dir(&output).unwrap();
        let target = output.join("large.bin");
        let callback = CancelAfterFirstChunk(target.clone());
        let progress = ProgressReporter::new(Some(&callback));
        let error = extract_iso(&iso, &output, &progress).unwrap_err();
        assert!(error.to_string().contains("cancelled"), "{error}");
        let written = std::fs::metadata(target).unwrap().len();
        assert!(written > 0 && written < 300 * 1024);
    }
}

#[cfg(test)]
mod helper_coverage_tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn import_passwords_and_tar_metadata_apply_only_matching_paths() {
        let mut passwords = InputArchivePasswords::default();
        passwords.insert("input.zip", b"first");
        passwords.insert("input.zip", b"second");
        assert_eq!(
            passwords.get(Path::new("input.zip")),
            Some(b"second".as_slice())
        );
        assert_eq!(passwords.get(Path::new("other.zip")), None);
        assert!(format!("{passwords:?}").contains("entry_count: 1"));

        let metadata = EntryMetadata {
            path: ArchivePath::new("file").unwrap(),
            platform: "unix".to_owned(),
            owner: Some(7),
            owner_name: None,
            group: None,
            group_name: None,
            permissions: Some(0o640),
            modified_unix_millis: Some(1),
            created_unix_millis: None,
            accessed_unix_millis: None,
        };
        let extra = imported_tree_entry(
            ArchivePath::new("special").unwrap(),
            TreeEntryKind::NamedPipe,
            0,
        );
        let pax = TarImportMetadata {
            entries: HashMap::from([("file".to_owned(), metadata)]),
            warnings: vec!["warning".to_owned()],
            special_entries: vec![extra],
            tree_entries: Vec::new(),
        };
        let mut entries = vec![TreeEntry {
            archive_path: "file".to_owned(),
            source_path: PathBuf::new(),
            kind: TreeEntryKind::File,
            size: 1,
            modified_unix_millis: None,
            created_unix_millis: None,
            accessed_unix_millis: None,
            archive_metadata: None,
        }];
        assert_eq!(pax.apply_to_tree_entries(&mut entries), ["warning"]);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].archive_metadata.as_ref().unwrap().owner, Some(7));
        assert_eq!(entries[0].modified_unix_millis, Some(1));
        assert!(matches!(entries[1].kind, TreeEntryKind::NamedPipe));
    }

    #[test]
    fn import_suffix_detection_is_case_insensitive_and_requires_filename() {
        for (name, supported) in [
            ("file.ZIP", true),
            ("file.7z", true),
            ("file.rar", true),
            ("file.iso", true),
            ("file.tar", true),
            ("file.tar.gz", true),
            ("file.tgz", true),
            ("file.tar.bz2", true),
            ("file.tbz2", true),
            ("file.tar.xz", true),
            ("file.txz", true),
            ("file.tar.zst", true),
            ("file.tzst", true),
            ("file.tar.lzma", true),
            ("file.gz", true),
            ("file.bz2", true),
            ("file.xz", true),
            ("file.zst", true),
            ("file.unknown", false),
        ] {
            assert_eq!(
                import_archive_kind(Path::new(name)).is_some(),
                supported,
                "{name}"
            );
            assert_eq!(
                is_supported_import_archive(Path::new(name)),
                supported,
                "{name}"
            );
        }
        assert!(import_archive_kind(Path::new(".")).is_none());
    }

    #[test]
    fn compressed_file_import_rejects_invalid_names_and_preserves_existing_files() {
        let directory = tempfile::tempdir().unwrap();
        let output = directory.path().join("output");
        std::fs::create_dir(&output).unwrap();
        for (input, suffix) in [(".gz", ".gz"), ("file.bz2", ".gz"), ("file.gz", ".gzip")] {
            assert!(
                extract_compressed_file(
                    &b"content"[..],
                    &output,
                    Path::new(input),
                    suffix,
                    &ProgressReporter(None),
                )
                .is_err()
            );
        }
        let target = output.join("file");
        std::fs::write(&target, b"old").unwrap();
        assert!(
            extract_compressed_file(
                &b"new"[..],
                &output,
                Path::new("file.gz"),
                ".gz",
                &ProgressReporter(None),
            )
            .is_err()
        );
        assert_eq!(std::fs::read(target).unwrap(), b"old");
    }

    #[test]
    fn imported_link_and_special_payloads_validate_bounds_and_encodings() {
        assert_eq!(decode_link_target(b"target\0\0").unwrap(), "target");
        let utf16 = [0xff, 0, b't', 0, b'g', 0, 0, 0];
        assert_eq!(decode_link_target(&utf16).unwrap(), "ÿtg");
        for invalid in [&b""[..], b"\xff", b"a\0b", &[0, 0xd8]] {
            assert!(decode_link_target(invalid).is_err(), "{invalid:?}");
        }
        assert!(read_imported_link_data(&mut &b"large"[..], MAX_IMPORTED_LINK_DATA + 1).is_err());
        assert!(read_imported_link_data(&mut &b"short"[..], 4).is_err());
        assert_eq!(
            read_imported_link_data(&mut &b"same"[..], 4).unwrap(),
            b"same"
        );

        assert!(imported_symlink(ArchivePath::new("link").unwrap(), b"target").is_ok());
        assert!(imported_symlink(ArchivePath::new("link").unwrap(), b"\xff").is_err());
        let reparse_data = crate::windows_reparse::payload_from_target(
            crate::windows_reparse::SYMLINK_TAG,
            "target",
        )
        .unwrap();
        let mut reparse_payload = Vec::new();
        reparse_payload.extend_from_slice(&crate::windows_reparse::SYMLINK_TAG.to_le_bytes());
        reparse_payload.extend_from_slice(&(reparse_data.len() as u16).to_le_bytes());
        reparse_payload.extend_from_slice(&0_u16.to_le_bytes());
        reparse_payload.extend_from_slice(&reparse_data);
        assert!(
            imported_reparse_point(ArchivePath::new("link").unwrap(), &reparse_payload, false,)
                .is_ok()
        );
        assert!(imported_reparse_point(ArchivePath::new("link").unwrap(), b"\xff", false).is_err());

        for kind in [
            ImportedUnixSpecialKind::NamedPipe,
            ImportedUnixSpecialKind::UnixSocket,
        ] {
            assert!(
                imported_unix_special_entry(ArchivePath::new("special").unwrap(), kind, b"")
                    .is_ok()
            );
            assert!(
                imported_unix_special_entry(ArchivePath::new("special").unwrap(), kind, b"x")
                    .is_err()
            );
        }
        for kind in [
            ImportedUnixSpecialKind::CharacterDevice,
            ImportedUnixSpecialKind::BlockDevice,
        ] {
            let payload = [1_u32.to_le_bytes(), 2_u32.to_le_bytes()].concat();
            assert!(
                imported_unix_special_entry(ArchivePath::new("device").unwrap(), kind, &payload)
                    .is_ok()
            );
            assert!(
                imported_unix_special_entry(ArchivePath::new("device").unwrap(), kind, b"bad")
                    .is_err()
            );
        }
        assert!(unix_special_entry_kind(0o010000).is_some());
        assert!(unix_special_entry_kind(0o140000).is_some());
        assert!(unix_special_entry_kind(0o020000).is_some());
        assert!(unix_special_entry_kind(0o060000).is_some());
        assert!(unix_special_entry_kind(0o100000).is_none());
        assert!(
            tar_pax_device_number(
                &HashMap::from([("dev".to_owned(), b"4294967296".to_vec())]),
                "dev"
            )
            .is_err()
        );
    }

    #[test]
    fn pax_helpers_cover_overrides_and_malformed_fields() {
        let mut fields = HashMap::from([
            ("path".to_owned(), b"nested/file".to_vec()),
            ("uid".to_owned(), b"42".to_vec()),
            ("custom".to_owned(), b"value".to_vec()),
        ]);
        assert_eq!(pax_path(&fields, "path").unwrap(), Some("nested/file"));
        assert_eq!(pax_u64(&fields, "uid").unwrap(), Some(42));
        assert!(pax_u64(&fields, "custom").is_err());
        assert!(pax_path(&HashMap::from([("path".into(), vec![0xff])]), "path").is_err());
        assert!(is_supported_pax_field("uid"));
        assert!(!is_supported_pax_field("custom"));

        let mut unsupported = HashSet::new();
        assert_eq!(pax_u32(42, "uid", &mut unsupported), Some(42));
        assert_eq!(
            pax_u32(u64::from(u32::MAX) + 1, "uid", &mut unsupported),
            None
        );
        assert!(
            unsupported
                .iter()
                .any(|field| field.contains("32-bit limit"))
        );
        apply_pax_records(
            &mut fields,
            vec![
                ("path".to_owned(), Vec::new()),
                ("uid".to_owned(), b"7".to_vec()),
            ],
        );
        assert!(!fields.contains_key("path"));
        assert_eq!(pax_u64(&fields, "uid").unwrap(), Some(7));
        assert!(pax_u64(&HashMap::from([("uid".into(), b"-1".to_vec())]), "uid").is_err());

        assert!(
            tar_pax_reparse_point(&HashMap::new(), false)
                .unwrap()
                .is_none()
        );
        assert!(
            tar_pax_reparse_point(
                &HashMap::from([("ZAR.reparse_data".into(), b"00".to_vec())]),
                false
            )
            .is_err()
        );
        let missing_data = HashMap::from([("ZAR.reparse_tag".into(), b"1".to_vec())]);
        assert!(tar_pax_reparse_point(&missing_data, false).is_err());
        for encoded in ["0", "zz", "ff"] {
            let pax = HashMap::from([
                (
                    "ZAR.reparse_tag".into(),
                    crate::windows_reparse::SYMLINK_TAG.to_string().into_bytes(),
                ),
                ("ZAR.reparse_data".into(), encoded.as_bytes().to_vec()),
            ]);
            assert!(tar_pax_reparse_point(&pax, false).is_err());
        }
        let data = crate::windows_reparse::payload_from_target(
            crate::windows_reparse::SYMLINK_TAG,
            "target",
        )
        .unwrap();
        let pax = HashMap::from([
            (
                "ZAR.reparse_tag".into(),
                crate::windows_reparse::SYMLINK_TAG.to_string().into_bytes(),
            ),
            (
                "ZAR.reparse_data".into(),
                data.iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect::<String>()
                    .into_bytes(),
            ),
        ]);
        let (tag, restored, is_directory) = tar_pax_reparse_point(&pax, false).unwrap().unwrap();
        assert_eq!(tag, crate::windows_reparse::SYMLINK_TAG);
        assert_eq!(restored, data);
        assert!(!is_directory);

        assert_eq!(parse_pax_timestamp("+1").unwrap(), 1000);
        assert!(parse_pax_timestamp("1.").is_err());
        assert!(parse_pax_timestamp("x").is_err());
        assert!(parse_pax_timestamp("999999999999999999999999999999999999999").is_err());
    }

    #[test]
    fn tar_import_rejects_malformed_special_entries_and_links() {
        let directory = tempfile::tempdir().unwrap();
        let output = directory.path().join("output");
        std::fs::create_dir(&output).unwrap();

        let mut builder = tar::Builder::new(Vec::new());
        builder
            .append_pax_extensions([("SCHILY.filetype", b"unknown-kind".as_slice())])
            .unwrap();
        let mut header = tar::Header::new_ustar();
        header.set_size(0);
        header.set_mode(0o644);
        builder
            .append_data(&mut header, "unknown", &[][..])
            .unwrap();
        let archive = builder.into_inner().unwrap();
        let imported = extract_tar(&archive[..], &output, &ProgressReporter(None)).unwrap();
        assert!(
            imported
                .warnings
                .iter()
                .any(|warning| warning.contains("SCHILY.filetype"))
        );

        let mut builder = tar::Builder::new(Vec::new());
        builder
            .append_pax_extensions([("SCHILY.filetype", b"socket".as_slice())])
            .unwrap();
        let mut header = tar::Header::new_ustar();
        header.set_size(1);
        header.set_mode(0o644);
        builder
            .append_data(&mut header, "socket", &b"x"[..])
            .unwrap();
        assert!(
            extract_tar(
                &builder.into_inner().unwrap()[..],
                &output,
                &ProgressReporter(None)
            )
            .is_err()
        );

        let mut builder = tar::Builder::new(Vec::new());
        builder
            .append_pax_extensions([("ZAR.reparse_tag", b"not-a-tag".as_slice())])
            .unwrap();
        let mut header = tar::Header::new_ustar();
        header.set_size(0);
        header.set_mode(0o644);
        builder
            .append_data(&mut header, "reparse", &[][..])
            .unwrap();
        assert!(
            extract_tar(
                &builder.into_inner().unwrap()[..],
                &output,
                &ProgressReporter(None)
            )
            .is_err()
        );

        let mut builder = tar::Builder::new(Vec::new());
        builder
            .append_pax_extensions([("linkpath", b"".as_slice())])
            .unwrap();
        let mut header = tar::Header::new_ustar();
        header.set_entry_type(tar::EntryType::Symlink);
        header.set_size(0);
        header.set_link_name("fallback").unwrap();
        builder.append_data(&mut header, "link", &[][..]).unwrap();
        let imported = extract_tar(
            &builder.into_inner().unwrap()[..],
            &output,
            &ProgressReporter(None),
        )
        .unwrap();
        assert_eq!(
            std::fs::read_link(output.join("link")).unwrap(),
            Path::new("fallback")
        );
        assert!(imported.entries.contains_key("link"));

        let mut builder = tar::Builder::new(Vec::new());
        builder
            .append_pax_extensions([("linkpath", b"../outside".as_slice())])
            .unwrap();
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Link);
        header.set_size(0);
        header.set_link_name("safe").unwrap();
        builder
            .append_data(&mut header, "bad-hardlink", &[][..])
            .unwrap();
        assert!(
            extract_tar(
                &builder.into_inner().unwrap()[..],
                &output,
                &ProgressReporter(None)
            )
            .is_err()
        );
    }

    #[test]
    fn compressed_and_tar_import_paths_scan_extracted_files() {
        use std::io::Write;

        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let mut gzip = flate2::write::GzEncoder::new(
            File::create(root.join("gzip.txt.gz")).unwrap(),
            flate2::Compression::default(),
        );
        gzip.write_all(b"gzip payload").unwrap();
        gzip.finish().unwrap();
        let mut bzip = bzip2::write::BzEncoder::new(
            File::create(root.join("bzip.txt.bz2")).unwrap(),
            bzip2::Compression::default(),
        );
        bzip.write_all(b"bzip payload").unwrap();
        bzip.finish().unwrap();
        let mut tar_builder = tar::Builder::new(Vec::new());
        let mut header = tar::Header::new_gnu();
        header.set_size(10);
        header.set_mode(0o644);
        tar_builder
            .append_data(&mut header, "inside.txt", &b"tar payload"[..10])
            .unwrap();
        let tar_path = root.join("archive.tar");
        std::fs::write(&tar_path, tar_builder.into_inner().unwrap()).unwrap();

        let inputs = [
            PathBuf::from("gzip.txt.gz"),
            PathBuf::from("bzip.txt.bz2"),
            tar_path,
        ];
        let scanned = scan_input_paths(&inputs, root, root, None).unwrap();
        let contents = scanned
            .entries
            .iter()
            .map(|entry| {
                (
                    entry.archive_path.clone(),
                    std::fs::read(&entry.source_path).unwrap(),
                )
            })
            .collect::<HashMap<_, _>>();
        assert_eq!(contents["gzip.txt"], b"gzip payload");
        assert_eq!(contents["bzip.txt"], b"bzip payload");
        assert_eq!(contents["inside.txt"], b"tar payloa");
    }

    #[test]
    fn bounded_reparse_capture_rejects_oversized_data_and_rar_special_types_map() {
        let payload = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut writer = BoundedCaptureWriter(payload);
        assert_eq!(writer.write(b"small").unwrap(), 5);
        writer.flush().unwrap();

        let payload = std::sync::Arc::new(std::sync::Mutex::new(vec![
            0;
            MAX_IMPORTED_LINK_DATA
                as usize
        ]));
        let mut writer = BoundedCaptureWriter(payload);
        assert!(
            writer
                .write(b"x")
                .unwrap_err()
                .to_string()
                .contains("size limit")
        );

        for (mode, expected) in [
            (0o010000, TreeEntryKind::NamedPipe),
            (0o140000, TreeEntryKind::UnixSocket),
            (
                0o020000,
                TreeEntryKind::Device {
                    kind: DeviceKind::Character,
                    major: 0,
                    minor: 0,
                },
            ),
            (
                0o060000,
                TreeEntryKind::Device {
                    kind: DeviceKind::Block,
                    major: 0,
                    minor: 0,
                },
            ),
        ] {
            let actual = rar_special_kind(rars::AttrSource::Unix, mode).unwrap();
            assert_eq!(format!("{actual:?}"), format!("{expected:?}"));
        }
        assert!(rar_special_kind(rars::AttrSource::Dos, 0o010000).is_none());
    }
}
