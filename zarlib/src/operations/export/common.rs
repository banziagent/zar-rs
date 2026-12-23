//! Shared export options, entry metadata, scanning, and reader infrastructure.

use crate::DeviceKind;
#[cfg(not(target_os = "wasi"))]
use crate::operations::common::{CREATE_BLOCK_SIZE, compression_worker_count};
use crate::operations::common::{Progress, ProgressReader};
use crate::operations::extract::{CollisionPolicy, ExistingPolicy};
use crate::operations::pipeline::{TreeEntry, TreeEntryKind};
#[cfg(not(target_os = "wasi"))]
use crossbeam_channel::{Receiver, Sender};
use sevenz_turbo::{EncoderConfiguration, EncoderMethod};
use std::fs::{self, File};
#[cfg(not(target_os = "wasi"))]
use std::io::Cursor;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use super::zip::zip_file_options;

#[cfg(not(target_os = "wasi"))]
/// Reads are split into bounded 256 KiB chunks.
pub(super) const EXPORT_READ_CHUNK_SIZE: usize = 256 * 1024;
#[cfg(not(target_os = "wasi"))]
/// Queue eight chunks (2 MiB) per active reader, plus its current chunk.
/// This absorbs consumer jitter while capping chunk data at about 144 MiB for 64 readers.
pub(super) const EXPORT_READ_QUEUE_CHUNKS: usize = 8;
/// Matches the largest 7z solid folder, whose readers are all opened up front.
#[cfg(not(target_os = "wasi"))]
pub(super) const EXPORT_READ_MAX_JOBS: usize = 65_536;

/// Supported external archive formats, selected from the output filename.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ExportFormat {
    /// ZIP archive (`.zip`).
    #[default]
    Zip,
    /// 7-Zip archive (`.7z`).
    SevenZip,
    /// RAR 5 archive (`.rar`).
    Rar,
    /// TAR archive with a selected compression method.
    Tar,
}

impl ExportFormat {
    pub const ALL: [Self; 4] = [Self::Zip, Self::SevenZip, Self::Rar, Self::Tar];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Zip => "ZIP",
            Self::SevenZip => "7-Zip",
            Self::Rar => "RAR",
            Self::Tar => "TAR",
        }
    }

    pub const fn extension(self) -> &'static str {
        match self {
            Self::Zip => "zip",
            Self::SevenZip => "7z",
            Self::Rar => "rar",
            Self::Tar => "tar.gz",
        }
    }

    pub const fn supports_password(self) -> bool {
        matches!(self, Self::Zip | Self::SevenZip | Self::Rar)
    }

    /// Resolves an export format from a supported filename suffix.
    pub fn from_path(path: &Path) -> Result<Self, Box<dyn std::error::Error>> {
        let filename = path
            .file_name()
            .and_then(|filename| filename.to_str())
            .ok_or("export path must have a valid filename")?;
        let filename = filename.to_ascii_lowercase();
        if filename.ends_with(".zip") {
            Ok(Self::Zip)
        } else if filename.ends_with(".7z") {
            Ok(Self::SevenZip)
        } else if filename.ends_with(".rar") {
            Ok(Self::Rar)
        } else if [
            ".tar",
            ".tar.gz",
            ".tgz",
            ".tar.bz2",
            ".tbz2",
            ".tar.xz",
            ".txz",
            ".tar.lzma",
            ".tar.zst",
            ".tzst",
        ]
        .iter()
        .any(|suffix| filename.ends_with(suffix))
        {
            Ok(Self::Tar)
        } else {
            Err("export filename must end in .zip, .7z, .rar, or a supported TAR suffix".into())
        }
    }
}

/// Archive compression method, selected independently of the container.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ExportCompressionMethod {
    #[default]
    Deflate,
    Deflate64,
    Bzip2,
    Zstandard,
    Xz,
    Ppmd,
    Lzma,
    Lzma2,
    /// Native RAR compression.
    Rar,
    Brotli,
    Lz4,
    Copy,
    Gzip,
}

impl ExportCompressionMethod {
    pub const fn default_for(format: ExportFormat) -> Self {
        match format {
            ExportFormat::Zip => Self::Deflate,
            ExportFormat::SevenZip => Self::Lzma2,
            ExportFormat::Rar => Self::Rar,
            ExportFormat::Tar => Self::Gzip,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Deflate => "Deflate",
            Self::Deflate64 => "Deflate64",
            Self::Bzip2 => "BZip2",
            Self::Zstandard => "Zstandard",
            Self::Xz => "XZ",
            Self::Ppmd => "PPMd",
            Self::Lzma => "LZMA",
            Self::Lzma2 => "LZMA2",
            Self::Rar => "RAR",
            Self::Brotli => "Brotli",
            Self::Lz4 => "LZ4",
            Self::Copy => "Copy",
            Self::Gzip => "Gzip",
        }
    }

    pub const fn choices(format: ExportFormat) -> &'static [Self] {
        match format {
            ExportFormat::Zip => &[
                Self::Deflate,
                Self::Deflate64,
                Self::Bzip2,
                Self::Zstandard,
                Self::Xz,
                Self::Ppmd,
            ],
            ExportFormat::SevenZip => &[
                Self::Copy,
                Self::Lzma,
                Self::Lzma2,
                Self::Ppmd,
                Self::Bzip2,
                Self::Deflate,
                Self::Brotli,
                Self::Lz4,
                Self::Zstandard,
            ],
            ExportFormat::Rar => &[Self::Rar, Self::Copy],
            ExportFormat::Tar => &[
                Self::Gzip,
                Self::Bzip2,
                Self::Xz,
                Self::Lzma,
                Self::Zstandard,
                Self::Copy,
            ],
        }
    }

    pub fn is_supported_for(self, format: ExportFormat) -> bool {
        let choices = Self::choices(format);
        let mut index = 0;
        while index < choices.len() {
            if choices[index] == self {
                return true;
            }
            index += 1;
        }
        false
    }

    pub const fn output_suffix(self, format: ExportFormat) -> &'static str {
        match format {
            ExportFormat::Zip => ".zip",
            ExportFormat::SevenZip => ".7z",
            ExportFormat::Rar => ".rar",
            ExportFormat::Tar => match self {
                Self::Copy => ".tar",
                Self::Bzip2 => ".tar.bz2",
                Self::Xz => ".tar.xz",
                Self::Lzma => ".tar.lzma",
                Self::Zstandard => ".tar.zst",
                _ => ".tar.gz",
            },
        }
    }

    pub fn matches_output_path(self, format: ExportFormat, path: &Path) -> bool {
        let Some(filename) = path.file_name().and_then(|name| name.to_str()) else {
            return false;
        };
        let filename = filename.to_ascii_lowercase();
        if format != ExportFormat::Tar {
            return filename.ends_with(&self.output_suffix(format).to_ascii_lowercase());
        }
        let suffixes: &[&str] = match self {
            Self::Copy => &[".tar"],
            Self::Gzip => &[".tar.gz", ".tgz"],
            Self::Bzip2 => &[".tar.bz2", ".tbz2"],
            Self::Xz => &[".tar.xz", ".txz"],
            Self::Lzma => &[".tar.lzma"],
            Self::Zstandard => &[".tar.zst", ".tzst"],
            _ => return false,
        };
        suffixes.iter().any(|suffix| filename.ends_with(suffix))
    }
}

/// Optional preprocessing filter for 7z compression.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SevenZipFilter {
    BcjX86,
    BcjPpc,
    BcjIa64,
    BcjArm,
    BcjArm64,
    BcjArmThumb,
    BcjSparc,
    BcjRiscV,
    Bcj2,
    Delta,
}

impl SevenZipFilter {
    pub const ALL: [Self; 10] = [
        Self::BcjX86,
        Self::BcjPpc,
        Self::BcjIa64,
        Self::BcjArm,
        Self::BcjArm64,
        Self::BcjArmThumb,
        Self::BcjSparc,
        Self::BcjRiscV,
        Self::Bcj2,
        Self::Delta,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::BcjX86 => "BCJ x86",
            Self::BcjPpc => "BCJ PowerPC",
            Self::BcjIa64 => "BCJ IA-64",
            Self::BcjArm => "BCJ ARM",
            Self::BcjArm64 => "BCJ ARM64",
            Self::BcjArmThumb => "BCJ ARM Thumb",
            Self::BcjSparc => "BCJ SPARC",
            Self::BcjRiscV => "BCJ RISC-V",
            Self::Bcj2 => "BCJ2",
            Self::Delta => "Delta",
        }
    }

    pub(super) const fn method(self) -> EncoderMethod {
        match self {
            Self::BcjX86 => EncoderMethod::BCJ_X86_FILTER,
            Self::BcjPpc => EncoderMethod::BCJ_PPC_FILTER,
            Self::BcjIa64 => EncoderMethod::BCJ_IA64_FILTER,
            Self::BcjArm => EncoderMethod::BCJ_ARM_FILTER,
            Self::BcjArm64 => EncoderMethod::BCJ_ARM64_FILTER,
            Self::BcjArmThumb => EncoderMethod::BCJ_ARM_THUMB_FILTER,
            Self::BcjSparc => EncoderMethod::BCJ_SPARC_FILTER,
            Self::BcjRiscV => EncoderMethod::BCJ_RISCV_FILTER,
            Self::Bcj2 => EncoderMethod::BCJ2_FILTER,
            Self::Delta => EncoderMethod::DELTA_FILTER,
        }
    }

    pub(super) fn configuration(self) -> EncoderConfiguration {
        if self == Self::Delta {
            sevenz_turbo::encoder_options::DeltaOptions::default().into()
        } else {
            self.method().into()
        }
    }
}

/// Options that control the archive state and destination behavior during export.
#[derive(Clone, Copy, Debug)]
pub struct ExportOptions<'a> {
    /// Export the archive state through this commit, or the latest state when absent.
    pub to: Option<&'a str>,
    /// Compression level from 0 (fastest) to 9 (best compression).
    pub compression_level: u8,
    /// Optional container-specific compression method.
    pub compression_method: Option<ExportCompressionMethod>,
    /// Optional 7z precompression filter.
    pub seven_zip_filter: Option<SevenZipFilter>,
    /// Optional destination password; supported by ZIP, 7-Zip, and RAR.
    pub password: Option<&'a str>,
    /// Legacy shortcut for `ExistingPolicy::Overwrite`.
    pub overwrite: bool,
    /// Policy for case-only path collisions on case-insensitive filesystems.
    pub collision_policy: CollisionPolicy,
    /// Policy for an existing output file.
    pub existing_policy: ExistingPolicy,
}

impl Default for ExportOptions<'_> {
    fn default() -> Self {
        Self {
            to: None,
            compression_level: 6,
            compression_method: None,
            seven_zip_filter: None,
            password: None,
            overwrite: false,
            collision_policy: CollisionPolicy::Error,
            existing_policy: ExistingPolicy::Error,
        }
    }
}

/// The result of an export operation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExportOutcome {
    /// A new external archive was written.
    Exported,
    /// The destination already existed and the selected policy skipped it.
    Skipped,
}

/// Options for directly creating an external archive from filesystem paths.
#[derive(Clone, Copy, Debug)]
pub struct ExternalCreateOptions<'a> {
    /// Compression level from 0 (fastest) through 9 (best compression).
    pub compression_level: u8,
    /// Optional container-specific compression method.
    pub compression_method: Option<ExportCompressionMethod>,
    /// Optional 7z preprocessing filter.
    pub seven_zip_filter: Option<SevenZipFilter>,
    /// Optional destination password; supported by ZIP, 7z, and RAR.
    pub password: Option<&'a str>,
    /// Replace an existing destination file.
    pub overwrite: bool,
}

impl Default for ExternalCreateOptions<'_> {
    fn default() -> Self {
        Self {
            compression_level: 6,
            compression_method: None,
            seven_zip_filter: None,
            password: None,
            overwrite: false,
        }
    }
}

pub(super) struct ExportEntry {
    pub(super) source: PathBuf,
    pub(super) archive_path: String,
    pub(super) kind: ExportEntryKind,
    pub(super) payload: Option<Vec<u8>>,
    pub(super) is_directory: bool,
    pub(super) size: u64,
    #[cfg(unix)]
    pub(super) mode: u32,
    pub(super) permissions: Option<u32>,
    pub(super) modified: Option<SystemTime>,
    pub(super) created: Option<SystemTime>,
    pub(super) accessed: Option<SystemTime>,
}

#[derive(Clone, Debug)]
pub(super) enum ExportEntryKind {
    File,
    Directory,
    Symlink(String),
    WindowsReparsePoint {
        tag: u32,
        data: Vec<u8>,
        is_directory: bool,
    },
    NamedPipe,
    UnixSocket,
    Device {
        kind: DeviceKind,
        major: u32,
        minor: u32,
    },
}

impl ExportEntry {
    pub(super) fn is_file(&self) -> bool {
        matches!(self.kind, ExportEntryKind::File)
    }

    pub(super) fn embedded_data(kind: &ExportEntryKind) -> io::Result<Option<Vec<u8>>> {
        match kind {
            ExportEntryKind::Symlink(target) => Ok(Some(target.as_bytes().to_vec())),
            ExportEntryKind::WindowsReparsePoint { tag, data, .. } => {
                let data_length = u16::try_from(data.len())
                    .map_err(|_| io::Error::other("Windows reparse data is too large to export"))?;
                let mut payload = Vec::with_capacity(data.len() + 8);
                payload.extend_from_slice(&tag.to_le_bytes());
                payload.extend_from_slice(&data_length.to_le_bytes());
                payload.extend_from_slice(&0_u16.to_le_bytes());
                payload.extend_from_slice(data);
                Ok(Some(payload))
            }
            ExportEntryKind::Device { major, minor, .. } => {
                let mut payload = Vec::with_capacity(8);
                payload.extend_from_slice(&major.to_le_bytes());
                payload.extend_from_slice(&minor.to_le_bytes());
                Ok(Some(payload))
            }
            ExportEntryKind::NamedPipe | ExportEntryKind::UnixSocket => Ok(Some(Vec::new())),
            _ => Ok(None),
        }
    }

    pub(super) fn output_size(&self, format: ExportFormat) -> u64 {
        if self.is_file() {
            return self.size;
        }
        if matches!(format, ExportFormat::Zip | ExportFormat::SevenZip) {
            return self.payload.as_ref().map_or(0, |data| data.len() as u64);
        }
        0
    }

    #[cfg(feature = "foreign-archives")]
    pub(super) fn zip_data_with_progress(
        &self,
        progress: Option<&dyn Progress>,
    ) -> io::Result<Vec<u8>> {
        if let Some(payload) = &self.payload {
            return Ok(payload.clone());
        }
        if let ExportEntryKind::Symlink(target) = &self.kind {
            return Ok(target.as_bytes().to_vec());
        }
        let mut source = File::open(&self.source)?;
        let mut reader = ProgressReader::new(&mut source, progress);
        self.zip_data_from_reader(&mut reader)
    }

    pub(super) fn zip_data_from_reader(&self, reader: &mut impl Read) -> io::Result<Vec<u8>> {
        let mut data = Vec::with_capacity(self.size.min(usize::MAX as u64) as usize);
        reader.read_to_end(&mut data)?;
        Ok(data)
    }

    pub(super) fn unix_type_mode(&self) -> u32 {
        match self.kind {
            ExportEntryKind::Directory => 0o040000,
            ExportEntryKind::Symlink(_) => 0o120000,
            ExportEntryKind::NamedPipe => 0o010000,
            ExportEntryKind::UnixSocket => 0o140000,
            ExportEntryKind::Device {
                kind: DeviceKind::Character,
                ..
            } => 0o020000,
            ExportEntryKind::Device {
                kind: DeviceKind::Block,
                ..
            } => 0o060000,
            ExportEntryKind::File | ExportEntryKind::WindowsReparsePoint { .. } => 0o100000,
        }
    }

    pub(super) fn unix_mode(&self) -> u32 {
        let permissions = self
            .permissions
            .map(|mode| mode & 0o7777)
            .unwrap_or_else(|| match self.kind {
                ExportEntryKind::Symlink(_) => 0o777,
                ExportEntryKind::Directory => 0o755,
                _ => export_mode(self),
            });
        permissions | self.unix_type_mode()
    }

    pub(super) fn windows_attributes(&self) -> u32 {
        let mut attributes = if self.is_directory { 0x10 } else { 0x20 };
        if let ExportEntryKind::WindowsReparsePoint { is_directory, .. } = self.kind {
            attributes |= 0x400;
            if is_directory {
                attributes |= 0x10;
            }
        }
        attributes
    }

    pub(super) fn zip_external_attributes(&self) -> u32 {
        (self.unix_mode() << 16) | self.windows_attributes()
    }

    pub(super) fn zip_options(
        &self,
        compression_level: u8,
        method: ExportCompressionMethod,
    ) -> zip::write::SimpleFileOptions {
        zip_file_options(compression_level, method)
            .system(zip::System::Unix)
            .external_attributes(self.zip_external_attributes())
    }
}

/// Validates options shared by direct create and ZAR export.
///
/// Compression levels range from 0 (fastest) to 9 (best compression). Password
/// encryption is available for ZIP, 7z, and RAR.
/// The destination is only installed after the complete external archive is written.
pub(super) fn validate_export_options(
    format: ExportFormat,
    output: &Path,
    options: ExternalCreateOptions<'_>,
    compression_method: ExportCompressionMethod,
) -> Result<(), Box<dyn std::error::Error>> {
    if options.compression_level > 9 {
        return Err("export compression level must be between 0 and 9".into());
    }
    if !compression_method.is_supported_for(format) {
        return Err(format!(
            "{} compression is not supported for {} export",
            compression_method.label(),
            format.label()
        )
        .into());
    }
    if !compression_method.matches_output_path(format, output) {
        return Err(format!(
            "{} output must use the {} suffix",
            compression_method.label(),
            compression_method.output_suffix(format)
        )
        .into());
    }
    if options.seven_zip_filter.is_some() && format != ExportFormat::SevenZip {
        return Err("7z filter is only valid for 7z export".into());
    }
    if options.password.is_some_and(str::is_empty) {
        return Err("export password must not be empty".into());
    }
    #[cfg(not(feature = "encryption"))]
    if options.password.is_some() {
        return Err("encryption support is disabled for foreign archive export".into());
    }
    if options.password.is_some() && !format.supports_password() {
        return Err("password encryption is supported only for ZIP, 7-Zip, and RAR exports".into());
    }
    if options.password.is_some() && compression_method == ExportCompressionMethod::Deflate64 {
        return Err("Deflate64 ZIP export does not support password encryption".into());
    }
    Ok(())
}

pub(super) fn default_compression_for_path(
    format: ExportFormat,
    output: &Path,
) -> ExportCompressionMethod {
    if format == ExportFormat::Tar {
        let filename = output
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if filename.ends_with(".tar.xz") || filename.ends_with(".txz") {
            return ExportCompressionMethod::Xz;
        }
        if filename.ends_with(".tar") {
            return ExportCompressionMethod::Copy;
        }
    }
    ExportCompressionMethod::default_for(format)
}

pub(super) fn validate_external_output_sources(
    output: &Path,
    paths: &[PathBuf],
    cwd: &Path,
) -> Result<(), Box<dyn std::error::Error>> {
    let output_parent = output
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let output_parent = fs::canonicalize(output_parent)?;
    let output_path = output_parent.join(output.file_name().ok_or("output path must name a file")?);
    let output_path = if output_path.exists() {
        fs::canonicalize(output_path)?
    } else {
        output_path
    };
    for path in paths {
        let source = if path.is_absolute() {
            path.clone()
        } else {
            cwd.join(path)
        };
        let source = fs::canonicalize(source)?;
        if paths_equal(&source, &output_path) {
            return Err("archive output must not overwrite a source path".into());
        }
        if source.is_dir() && output_path.starts_with(&source) {
            return Err("archive output must not be inside a source directory".into());
        }
    }
    Ok(())
}

pub(super) fn validate_external_output_path(
    output: &Path,
    overwrite: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let parent = output
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let parent = fs::canonicalize(parent)?;
    let output = parent.join(output.file_name().ok_or("output path must name a file")?);
    if output.is_dir() {
        return Err("output destination is a directory".into());
    }
    if !overwrite && output.exists() {
        return Err(format!("output destination already exists: {}", output.display()).into());
    }
    Ok(())
}

pub(super) fn external_entries_from_tree(
    tree_entries: Vec<TreeEntry>,
) -> Result<Vec<ExportEntry>, Box<dyn std::error::Error>> {
    let mut entries = Vec::with_capacity(tree_entries.len());
    let mut seen_paths = std::collections::HashSet::with_capacity(tree_entries.len());
    for entry in tree_entries {
        if entry.archive_path.contains('\\') {
            return Err(format!(
                "source path cannot be represented in an archive: {}",
                entry.source_path.display()
            )
            .into());
        }
        if !seen_paths.insert(entry.archive_path.clone()) {
            return Err(format!("duplicate archive path: {}", entry.archive_path).into());
        }
        #[cfg(unix)]
        let source_metadata = fs::symlink_metadata(&entry.source_path)?;
        #[cfg(unix)]
        let permissions = {
            use std::os::unix::fs::MetadataExt;
            Some(source_metadata.mode() & 0o7777)
        };
        #[cfg(not(unix))]
        let permissions = None;
        let kind = match entry.kind {
            TreeEntryKind::Directory => ExportEntryKind::Directory,
            TreeEntryKind::File => ExportEntryKind::File,
            TreeEntryKind::Symlink { target } => ExportEntryKind::Symlink(target),
            TreeEntryKind::WindowsReparsePoint {
                tag,
                data,
                is_directory,
            } => ExportEntryKind::WindowsReparsePoint {
                tag,
                data,
                is_directory,
            },
            TreeEntryKind::NamedPipe => ExportEntryKind::NamedPipe,
            TreeEntryKind::UnixSocket => ExportEntryKind::UnixSocket,
            TreeEntryKind::Device { kind, major, minor } => {
                ExportEntryKind::Device { kind, major, minor }
            }
            TreeEntryKind::Unsupported => {
                return Err(
                    format!("unsupported source entry: {}", entry.source_path.display()).into(),
                );
            }
        };
        entries.push(ExportEntry {
            source: entry.source_path,
            archive_path: entry.archive_path,
            is_directory: matches!(
                kind,
                ExportEntryKind::Directory
                    | ExportEntryKind::WindowsReparsePoint {
                        is_directory: true,
                        ..
                    }
            ),
            size: entry.size,
            #[cfg(unix)]
            mode: permissions.unwrap_or(0),
            permissions,
            modified: entry
                .modified_unix_millis
                .and_then(crate::operations::common::unix_millis_to_system_time),
            created: entry
                .created_unix_millis
                .and_then(crate::operations::common::unix_millis_to_system_time),
            accessed: entry
                .accessed_unix_millis
                .and_then(crate::operations::common::unix_millis_to_system_time),
            payload: ExportEntry::embedded_data(&kind)?,
            kind,
        });
    }
    entries.sort_by(|left, right| left.archive_path.cmp(&right.archive_path));
    Ok(entries)
}

#[cfg(windows)]
pub(super) fn paths_equal(left: &Path, right: &Path) -> bool {
    left.to_string_lossy()
        .eq_ignore_ascii_case(&right.to_string_lossy())
}

#[cfg(not(windows))]
pub(super) fn paths_equal(left: &Path, right: &Path) -> bool {
    left == right
}

#[cfg(not(target_os = "wasi"))]
pub(super) fn collect_export_entries(
    root: &Path,
) -> Result<Vec<ExportEntry>, Box<dyn std::error::Error>> {
    #[cfg(unix)]
    let root_metadata = fs::metadata(root)?;
    #[cfg(windows)]
    let root_identity =
        jwalk_meta::DirEntry::<((), ())>::from_path(0, root, true, true, false, None)
            .ok()
            .and_then(|entry| entry.metadata_ext);
    let results = scandir::Scandir::new(root, None)?
        .sorted(true)
        .return_type(scandir::ReturnType::Ext)
        .collect()?;
    let mut entries = Vec::new();
    for result in &results.results {
        let Some(metadata) = result.ext() else {
            continue;
        };
        #[cfg(unix)]
        if is_scanned_export_root(metadata, &root_metadata) {
            continue;
        }
        #[cfg(windows)]
        if is_scanned_export_root(metadata, root_identity.as_ref()) {
            continue;
        }
        if metadata.is_symlink {
            continue;
        }
        let relative_components = metadata
            .path
            .components()
            .filter_map(|component| match component {
                std::path::Component::Normal(name) => {
                    Some(name.to_str().ok_or("file name is not valid UTF-8"))
                }
                std::path::Component::CurDir => None,
                _ => Some(Err("scanned path escaped export root")),
            })
            .collect::<Result<Vec<_>, _>>()?;
        let relative = relative_components.join("/");
        if relative.is_empty() {
            continue;
        }
        if !metadata.is_dir && !metadata.is_file {
            continue;
        }
        #[cfg(windows)]
        let created = metadata.st_ctime.or(metadata.st_btime);
        #[cfg(not(windows))]
        let created = metadata.st_btime;
        entries.push(ExportEntry {
            source: root.join(&relative),
            archive_path: relative,
            kind: if metadata.is_dir {
                ExportEntryKind::Directory
            } else {
                ExportEntryKind::File
            },
            payload: None,
            is_directory: metadata.is_dir,
            size: metadata.st_size,
            #[cfg(unix)]
            mode: metadata.st_mode,
            permissions: Some(metadata.st_mode & 0o7777),
            modified: metadata.st_mtime,
            created,
            accessed: metadata.st_atime,
        });
    }
    entries.sort_by(|left, right| left.archive_path.cmp(&right.archive_path));
    Ok(entries)
}

#[cfg(unix)]
pub(super) fn is_scanned_export_root(entry: &scandir::DirEntryExt, root: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;

    entry.is_dir && entry.st_dev == root.dev() && entry.st_ino == root.ino()
}

#[cfg(windows)]
pub(super) fn is_scanned_export_root(
    entry: &scandir::DirEntryExt,
    root: Option<&jwalk_meta::MetaDataExt>,
) -> bool {
    entry.is_dir
        && root.is_some_and(|identity| {
            identity
                .volume_serial_number
                .is_some_and(|device| entry.st_dev == u64::from(device))
                && identity
                    .file_index
                    .is_some_and(|inode| entry.st_ino == inode)
        })
}

#[cfg(target_os = "wasi")]
pub(super) fn collect_export_entries(
    root: &Path,
) -> Result<Vec<ExportEntry>, Box<dyn std::error::Error>> {
    let mut entries = Vec::new();
    collect_export_entries_wasi(root, root, &mut entries)?;
    entries.sort_by(|left, right| left.archive_path.cmp(&right.archive_path));
    Ok(entries)
}

#[cfg(target_os = "wasi")]
pub(super) fn collect_export_entries_wasi(
    root: &Path,
    directory: &Path,
    entries: &mut Vec<ExportEntry>,
) -> io::Result<()> {
    let mut children = fs::read_dir(directory)?.collect::<Result<Vec<_>, _>>()?;
    children.sort_by_key(std::fs::DirEntry::file_name);
    for child in children {
        let source = child.path();
        let metadata = fs::symlink_metadata(&source)?;
        let is_directory = metadata.is_dir();
        if !is_directory && !metadata.is_file() {
            continue;
        }
        let relative = source
            .strip_prefix(root)
            .map_err(|error| io::Error::other(error.to_string()))?;
        let archive_path = relative
            .to_str()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid export path"))?
            .replace('\\', "/");
        entries.push(ExportEntry {
            source: source.clone(),
            archive_path,
            kind: if is_directory {
                ExportEntryKind::Directory
            } else {
                ExportEntryKind::File
            },
            payload: None,
            is_directory,
            size: metadata.len(),
            #[cfg(unix)]
            mode: u32::from(metadata.permissions().readonly()),
            permissions: None,
            modified: metadata.modified().ok(),
            created: metadata.created().ok(),
            accessed: metadata.accessed().ok(),
        });
        if is_directory {
            collect_export_entries_wasi(root, &source, entries)?;
        }
    }
    Ok(())
}

#[cfg(not(target_os = "wasi"))]
pub(super) fn export_worker_count(entries: &[ExportEntry]) -> usize {
    let file_count = entries.iter().filter(|entry| entry.is_file()).count();
    compression_worker_count(CREATE_BLOCK_SIZE).min(file_count.max(1))
}

#[cfg(not(target_os = "wasi"))]
pub(super) fn read_export_file_chunks(
    path: &Path,
    size: u64,
    progress: Option<&dyn Progress>,
    sender: Sender<io::Result<Vec<u8>>>,
) {
    let result = (|| {
        let mut source = File::open(path)?;
        if size == 0 {
            return Ok(());
        }
        let mut reader = ProgressReader::new(&mut source, progress);
        let chunk_size = usize::try_from(size).map_or(EXPORT_READ_CHUNK_SIZE, |size| {
            size.clamp(1, EXPORT_READ_CHUNK_SIZE)
        });
        let mut remaining = size;
        while remaining > 0 {
            let request = remaining.min(chunk_size as u64) as usize;
            let mut chunk = vec![0; request];
            let length = reader.read(&mut chunk)?;
            if length == 0 {
                break;
            }
            remaining -= length as u64;
            chunk.truncate(length);
            if sender.send(Ok(chunk)).is_err() {
                return Ok(());
            }
        }
        Ok::<(), io::Error>(())
    })();
    if let Err(error) = result {
        let _ = sender.send(Err(error));
    }
}

#[cfg(not(target_os = "wasi"))]
pub(super) struct ExportChunkReader {
    pub(super) receiver: Receiver<io::Result<Vec<u8>>>,
    pub(super) current: Cursor<Vec<u8>>,
}

#[cfg(not(target_os = "wasi"))]
impl Read for ExportChunkReader {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if buffer.is_empty() {
            return Ok(0);
        }
        loop {
            let read = self.current.read(buffer)?;
            if read > 0 {
                return Ok(read);
            }
            match self.receiver.recv() {
                Ok(Ok(chunk)) => self.current = Cursor::new(chunk),
                Ok(Err(error)) => return Err(error),
                Err(_) => return Ok(0),
            }
        }
    }
}

#[cfg(not(target_os = "wasi"))]
pub(super) struct ExportReadJob<'a> {
    pub(super) path: PathBuf,
    pub(super) size: u64,
    pub(super) progress: Option<&'a dyn Progress>,
    pub(super) sender: Sender<io::Result<Vec<u8>>>,
}

#[cfg(not(target_os = "wasi"))]
pub(super) struct ExportReaderPool<'a> {
    pub(super) jobs: Sender<ExportReadJob<'a>>,
    pub(super) progress: Option<&'a dyn Progress>,
    pub(super) workers: usize,
}

#[cfg(not(target_os = "wasi"))]
impl ExportReaderPool<'_> {
    pub(super) fn reader(&self, path: &Path, size: u64) -> io::Result<ExportChunkReader> {
        let (sender, receiver) = crossbeam_channel::bounded(EXPORT_READ_QUEUE_CHUNKS);
        self.jobs
            .send(ExportReadJob {
                path: path.to_path_buf(),
                size,
                progress: self.progress,
                sender,
            })
            .map_err(|_| io::Error::other("file reader pool stopped"))?;
        Ok(ExportChunkReader {
            receiver,
            current: Cursor::new(Vec::new()),
        })
    }
}

/// Runs an export with scoped file readers and bounded job/chunk queues.
/// Dropping the pool closes job submission; dropping chunk readers releases blocked workers.
#[cfg(not(target_os = "wasi"))]
pub(super) fn with_export_reader_pool<T>(
    workers: usize,
    progress: Option<&dyn Progress>,
    operation: impl FnOnce(&ExportReaderPool<'_>) -> Result<T, Box<dyn std::error::Error>>,
) -> Result<T, Box<dyn std::error::Error>> {
    let workers = workers.max(1);
    std::thread::scope(|scope| {
        let (sender, receiver) =
            crossbeam_channel::bounded::<ExportReadJob<'_>>(EXPORT_READ_MAX_JOBS);
        for _ in 0..workers {
            let receiver = receiver.clone();
            scope.spawn(move || {
                while let Ok(job) = receiver.recv() {
                    read_export_file_chunks(&job.path, job.size, job.progress, job.sender);
                }
            });
        }
        let pool = ExportReaderPool {
            jobs: sender,
            progress,
            workers,
        };
        operation(&pool)
    })
}

#[cfg(unix)]
pub(super) fn export_mode(entry: &ExportEntry) -> u32 {
    let mode = entry.permissions.unwrap_or(entry.mode) & 0o7777;
    if mode == 0 {
        if entry.is_directory { 0o755 } else { 0o644 }
    } else {
        mode
    }
}

#[cfg(not(unix))]
pub(super) fn export_mode(entry: &ExportEntry) -> u32 {
    if let Some(mode) = entry.permissions {
        mode & 0o7777
    } else if entry.is_directory {
        0o755
    } else {
        0o644
    }
}

pub(super) fn export_mtime(entry: &ExportEntry) -> u64 {
    entry
        .modified
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |duration| duration.as_secs())
}
