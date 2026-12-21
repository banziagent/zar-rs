//! Export the current ZAR archive state to common archive formats.

use super::common::{
    CREATE_BLOCK_SIZE, available_compression_workers, available_memory_bytes,
    compression_worker_count,
};
use super::common::{OverwriteDecision, PasswordSet, Progress, ProgressReader};
use super::extract::{CollisionPolicy, ExistingPolicy, ExtractionOptions, PreparedExtraction};
use super::filters::FilterSet;
use super::pipeline::{TreeEntry, TreeEntryKind, archive_prefix, filter_tree_entries, scan_tree};
#[cfg(not(target_os = "wasi"))]
use super::worker_priority::{worker_pool, worker_priority};
use crate::{DeviceKind, TocEntry};
#[cfg(all(feature = "archive-export", not(target_os = "wasi")))]
use gzp::ZWriter;
#[cfg(all(feature = "archive-export", not(target_os = "wasi")))]
use gzp::deflate::Gzip;
#[cfg(all(feature = "archive-export", not(target_os = "wasi")))]
use gzp::par::compress::{ParCompress, ParCompressBuilder};
#[cfg(feature = "archive-export")]
use omnizip_codecs::Codec;
#[cfg(not(target_os = "wasi"))]
use rayon::prelude::*;
#[cfg(feature = "archive-export")]
use sevenz_turbo::encoder_options::{
    AesEncoderOptions, BrotliOptions, Bzip2Options, DeflateOptions, Lz4Options, Lzma2Options,
    LzmaOptions, PpmdOptions, ZstandardOptions,
};
#[cfg(feature = "archive-export")]
use sevenz_turbo::{EncoderConfiguration, EncoderMethod};
use std::fs::{self, File};
use std::io::{self, Cursor, Read, Seek, SeekFrom, Write};
#[cfg(not(target_os = "wasi"))]
use std::num::NonZeroU64;
use std::path::{Path, PathBuf};
#[cfg(not(target_os = "wasi"))]
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::time::{SystemTime, UNIX_EPOCH};
#[cfg(feature = "archive-export")]
use zeroize::Zeroizing;

#[cfg(not(target_os = "wasi"))]
/// Bounds each active file reader to two queued chunks plus its current chunk.
const EXPORT_READ_CHUNK_SIZE: usize = 256 * 1024;
#[cfg(not(target_os = "wasi"))]
const EXPORT_READ_QUEUE_CHUNKS: usize = 2;
/// Matches the largest 7z solid folder, whose readers are all opened up front.
#[cfg(not(target_os = "wasi"))]
const EXPORT_READ_MAX_JOBS: usize = 65_536;

#[cfg(feature = "archive-export")]
const MAX_DEFLATE64_ENTRY_SIZE: u64 = 64 * 1024 * 1024;

#[cfg(feature = "archive-export")]
// Smaller independent blocks improved worker utilization and reduced tail latency.
// The encoder raises this to the preset dictionary size when necessary.
const TAR_XZ_BLOCK_SIZE: u64 = 8 * 1024 * 1024;
#[cfg(feature = "archive-export")]
const TAR_XZ_MAX_WORKERS: usize = 64;
#[cfg(feature = "archive-export")]
const TAR_GZIP_BLOCK_SIZE: usize = 4 * 1024 * 1024;

#[cfg(feature = "archive-export")]
const SEVEN_Z_SOLID_FOLDER_SIZE: u64 = 1024 * 1024 * 1024;
#[cfg(feature = "archive-export")]
const SEVEN_Z_SOLID_FILE_SIZE: u64 = 64 * 1024 * 1024;
#[cfg(feature = "archive-export")]
const SEVEN_Z_LZMA2_CHUNK_SIZE: u64 = 8 * 1024 * 1024;
#[cfg(feature = "archive-export")]
const SEVEN_Z_SOLID_FOLDER_FILES: usize = 65_536;
#[cfg(feature = "archive-export")]
// Additional block/finder threads beyond this point increased memory without
// improving wall time on large solid folders.
const SEVEN_Z_MAX_LZMA2_THREADS: usize = 16;
#[cfg(feature = "archive-export")]
const SEVEN_Z_MAX_LZMA2_MEMORY: usize = 8 * 1024 * 1024 * 1024;
#[cfg(feature = "archive-export")]
const SEVEN_Z_MIN_LZMA2_DICTIONARY: usize = 64 * 1024;
#[cfg(feature = "archive-export")]
// Independent 16 MiB chunks scaled better than larger dictionaries while
// retaining most of the compression ratio on large, mixed-content archives.
const SEVEN_Z_MAX_LZMA2_DICTIONARY: usize = 16 * 1024 * 1024;
#[cfg(feature = "archive-export")]
const SEVEN_Z_BATCH_FILES: usize = 64;
#[cfg(feature = "archive-export")]
const SEVEN_Z_SOLID_GROUP_MIN_FILES: usize = 4;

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

    const fn method(self) -> EncoderMethod {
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

    fn configuration(self) -> EncoderConfiguration {
        if self == Self::Delta {
            sevenz_turbo::encoder_options::DeltaOptions::default().into()
        } else {
            self.method().into()
        }
    }
}

#[cfg(feature = "archive-export")]
fn seven_zip_thread_budget(level: u8) -> (u32, u64, u32) {
    seven_zip_thread_budget_for(
        level,
        available_compression_workers(),
        available_memory_bytes(),
    )
}

#[cfg(feature = "archive-export")]
fn seven_zip_thread_budget_for(
    level: u8,
    available_workers: usize,
    available_memory: usize,
) -> (u32, u64, u32) {
    // Reserve half of available memory for the rest of the process and system.
    // At levels 5+, the binary-tree match finder runs a helper thread for each
    // block encoder. Request up to two threads per available CPU worker so that
    // the match finder and range coder can keep the logical CPUs busy, capped
    // where additional threads no longer improve wall time. The memory budget
    // below remains the hard cap against oversubscription.
    let memory_budget = (available_memory / 2).min(SEVEN_Z_MAX_LZMA2_MEMORY);
    let dictionary_bytes = seven_zip_dictionary_size(level)
        .min(SEVEN_Z_MAX_LZMA2_DICTIONARY)
        .min((memory_budget / 16).max(SEVEN_Z_MIN_LZMA2_DICTIONARY))
        .max(SEVEN_Z_MIN_LZMA2_DICTIONARY);
    let estimated_bytes_per_thread = dictionary_bytes.saturating_mul(4);
    let requested_threads = available_workers
        .saturating_mul(2)
        .clamp(1, SEVEN_Z_MAX_LZMA2_THREADS);
    let threads = requested_threads.min((memory_budget / estimated_bytes_per_thread).max(1));
    (
        u32::try_from(threads).unwrap_or(SEVEN_Z_MAX_LZMA2_THREADS as u32),
        SEVEN_Z_LZMA2_CHUNK_SIZE.max(dictionary_bytes as u64),
        u32::try_from(dictionary_bytes).unwrap_or(SEVEN_Z_MAX_LZMA2_DICTIONARY as u32),
    )
}

#[cfg(feature = "archive-export")]
fn seven_zip_methods(
    method: ExportCompressionMethod,
    compression_level: u8,
    filter: Option<SevenZipFilter>,
    password: Option<&str>,
    threads: u32,
) -> Result<Vec<EncoderConfiguration>, Box<dyn std::error::Error>> {
    let mut methods = Vec::with_capacity(3);
    if let Some(password) = password {
        methods.push(AesEncoderOptions::new(sevenz_turbo::Password::from(password)).into());
    }
    if let Some(filter) = filter {
        if filter == SevenZipFilter::Bcj2 && password.is_some() {
            return Err("BCJ2 filter cannot be combined with 7z password encryption".into());
        }
        if filter == SevenZipFilter::Bcj2 && method == ExportCompressionMethod::Copy {
            return Err("BCJ2 filter requires a compressing 7z method".into());
        }
        if filter != SevenZipFilter::Bcj2 {
            methods.push(filter.configuration());
        }
    }
    let compression = if method == ExportCompressionMethod::Lzma2 {
        let (_, chunk_size, dictionary_size) = seven_zip_thread_budget(compression_level);
        let mut options =
            Lzma2Options::from_level_mt(u32::from(compression_level), threads, chunk_size);
        options.set_dictionary_size(dictionary_size);
        options.into()
    } else {
        seven_zip_compression(method, compression_level)?
    };
    methods.push(compression);
    if filter == Some(SevenZipFilter::Bcj2) {
        methods.push(SevenZipFilter::Bcj2.configuration());
    }
    Ok(methods)
}

#[cfg(feature = "archive-export")]
fn seven_zip_folder_threads(
    folder_bytes: u64,
    compression_level: u8,
    chunk_size: u64,
    thread_budget: u32,
) -> u32 {
    let blocks = folder_bytes.div_ceil(chunk_size.max(1)).max(1);
    let threads_per_block = if compression_level >= 5 { 2 } else { 1 };
    u32::try_from(blocks.saturating_mul(threads_per_block))
        .unwrap_or(thread_budget)
        .min(thread_budget)
        .max(1)
}

fn tar_gzip_worker_count(compression_level: u8) -> usize {
    tar_gzip_worker_count_for(
        compression_level,
        available_memory_bytes(),
        available_compression_workers(),
    )
}

fn tar_gzip_worker_count_for(
    compression_level: u8,
    available_memory: usize,
    requested_workers: usize,
) -> usize {
    if compression_level == 0 {
        return 1;
    }
    super::common::select_compression_workers(
        TAR_GZIP_BLOCK_SIZE,
        available_memory,
        requested_workers,
    )
    .min(TAR_XZ_MAX_WORKERS)
}

fn tar_gzip_writer(file: File, compression_level: u8) -> io::Result<TarWriter> {
    let workers = tar_gzip_worker_count(compression_level);
    #[cfg(target_os = "wasi")]
    {
        let _ = workers;
        Ok(TarWriter::Gzip(flate2::write::GzEncoder::new(
            file,
            flate2::Compression::new(u32::from(compression_level)),
        )))
    }
    #[cfg(not(target_os = "wasi"))]
    {
        if workers > 1 {
            let compressor = ParCompressBuilder::<Gzip>::new()
                .compression_level(gzp::Compression::new(u32::from(compression_level)))
                .buffer_size(gzp::BUFSIZE.saturating_mul(8))
                .map_err(io::Error::other)?
                .num_threads(workers)
                .map_err(io::Error::other)?
                .from_writer(file);
            Ok(TarWriter::GzipMt(compressor))
        } else {
            Ok(TarWriter::Gzip(flate2::write::GzEncoder::new(
                file,
                flate2::Compression::new(u32::from(compression_level)),
            )))
        }
    }
}

fn tar_xz_options(compression_level: u8, block_size: Option<u64>) -> lzma_rust2::XzOptions {
    let mut options = lzma_rust2::XzOptions::with_preset(u32::from(compression_level));
    options.set_block_size(block_size.and_then(NonZeroU64::new));
    options
}

#[cfg(not(target_os = "wasi"))]
fn tar_xz_worker_count(compression_level: u8) -> usize {
    tar_xz_worker_count_for(
        compression_level,
        available_memory_bytes(),
        available_compression_workers(),
    )
}

#[cfg(not(target_os = "wasi"))]
fn tar_xz_worker_count_for(
    compression_level: u8,
    available_memory: usize,
    requested_workers: usize,
) -> usize {
    if compression_level == 0 {
        return 1;
    }
    super::common::select_compression_workers(
        TAR_XZ_BLOCK_SIZE as usize,
        available_memory,
        requested_workers,
    )
    .min(TAR_XZ_MAX_WORKERS)
}

#[cfg(target_os = "wasi")]
fn tar_xz_writer(file: File, compression_level: u8) -> io::Result<TarWriter> {
    let options = tar_xz_options(compression_level, None);
    Ok(TarWriter::Xz(lzma_rust2::XzWriter::new(file, options)?))
}

#[cfg(not(target_os = "wasi"))]
fn tar_xz_writer(file: File, compression_level: u8) -> io::Result<TarWriter> {
    let workers = tar_xz_worker_count(compression_level);
    if workers > 1 {
        let options = tar_xz_options(compression_level, Some(TAR_XZ_BLOCK_SIZE));
        Ok(TarWriter::XzMt(lzma_rust2::XzWriterMt::new(
            file,
            options,
            u32::try_from(workers).unwrap_or(TAR_XZ_MAX_WORKERS as u32),
        )?))
    } else {
        let options = tar_xz_options(compression_level, None);
        Ok(TarWriter::Xz(lzma_rust2::XzWriter::new(file, options)?))
    }
}

#[cfg(feature = "archive-export")]
fn seven_zip_dictionary_size(level: u8) -> usize {
    match level {
        0 => 64 * 1024,
        1 => 256 * 1024,
        2 => 1024 * 1024,
        3 => 4 * 1024 * 1024,
        4 => 16 * 1024 * 1024,
        _ => 32 * 1024 * 1024,
    }
}

#[cfg(feature = "archive-export")]
fn seven_zip_compression(
    method: ExportCompressionMethod,
    level: u8,
) -> Result<EncoderConfiguration, Box<dyn std::error::Error>> {
    let level = u32::from(level);
    let configuration = match method {
        ExportCompressionMethod::Lzma => LzmaOptions::from_level(level).into(),
        ExportCompressionMethod::Lzma2 => {
            let (threads, chunk_size, dictionary_size) = seven_zip_thread_budget(level as u8);
            let mut options = Lzma2Options::from_level_mt(level, threads, chunk_size);
            options.set_dictionary_size(dictionary_size);
            options.into()
        }
        ExportCompressionMethod::Ppmd => PpmdOptions::from_level(level).into(),
        ExportCompressionMethod::Bzip2 => Bzip2Options::from_level(level).into(),
        ExportCompressionMethod::Brotli => BrotliOptions::from_quality_window(level, 22).into(),
        ExportCompressionMethod::Lz4 => Lz4Options::default().into(),
        ExportCompressionMethod::Zstandard => ZstandardOptions::from_level(level).into(),
        ExportCompressionMethod::Deflate => DeflateOptions::from_level(level).into(),
        ExportCompressionMethod::Copy => EncoderMethod::COPY.into(),
        _ => return Err(format!("{} is not a 7z compression method", method.label()).into()),
    };
    Ok(configuration)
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

#[derive(Clone, Copy)]
enum ExistingDestinationAction {
    Absent,
    Overwrite,
    Skip,
}

fn resolve_existing_policy(
    options: &ExportOptions<'_>,
) -> Result<ExistingPolicy, Box<dyn std::error::Error>> {
    if options.overwrite {
        if options.existing_policy != ExistingPolicy::Error
            && options.existing_policy != ExistingPolicy::Overwrite
        {
            return Err(
                "overwrite cannot be combined with a different existing-file policy".into(),
            );
        }
        return Ok(ExistingPolicy::Overwrite);
    }
    Ok(options.existing_policy)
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

struct ExportEntry {
    source: PathBuf,
    archive_path: String,
    kind: ExportEntryKind,
    payload: Option<Vec<u8>>,
    is_directory: bool,
    size: u64,
    #[cfg(unix)]
    mode: u32,
    permissions: Option<u32>,
    modified: Option<SystemTime>,
    created: Option<SystemTime>,
    accessed: Option<SystemTime>,
}

#[derive(Clone, Debug)]
enum ExportEntryKind {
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
    fn is_file(&self) -> bool {
        matches!(self.kind, ExportEntryKind::File)
    }

    fn embedded_data(kind: &ExportEntryKind) -> io::Result<Option<Vec<u8>>> {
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

    fn output_size(&self, format: ExportFormat) -> u64 {
        if self.is_file() {
            return self.size;
        }
        if matches!(format, ExportFormat::Zip | ExportFormat::SevenZip) {
            return self.payload.as_ref().map_or(0, |data| data.len() as u64);
        }
        0
    }

    #[cfg(feature = "archive-export")]
    fn zip_data_with_progress(&self, progress: Option<&dyn Progress>) -> io::Result<Vec<u8>> {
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

    fn zip_data_from_reader(&self, reader: &mut impl Read) -> io::Result<Vec<u8>> {
        let mut data = Vec::with_capacity(self.size.min(usize::MAX as u64) as usize);
        reader.read_to_end(&mut data)?;
        Ok(data)
    }

    fn unix_type_mode(&self) -> u32 {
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

    fn unix_mode(&self) -> u32 {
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

    fn windows_attributes(&self) -> u32 {
        let mut attributes = if self.is_directory { 0x10 } else { 0x20 };
        if let ExportEntryKind::WindowsReparsePoint { is_directory, .. } = self.kind {
            attributes |= 0x400;
            if is_directory {
                attributes |= 0x10;
            }
        }
        attributes
    }

    fn zip_external_attributes(&self) -> u32 {
        (self.unix_mode() << 16) | self.windows_attributes()
    }

    fn zip_options(
        &self,
        compression_level: u8,
        method: ExportCompressionMethod,
    ) -> zip::write::SimpleFileOptions {
        zip_file_options(compression_level, method)
            .system(zip::System::Unix)
            .external_attributes(self.zip_external_attributes())
    }
}

/// Creates an external archive from source paths using format defaults.
pub fn create_external_archive(
    output: &Path,
    paths: &[PathBuf],
) -> Result<(), Box<dyn std::error::Error>> {
    create_external_archive_with_progress(
        output,
        paths,
        ExternalCreateOptions::default(),
        None,
        &FilterSet::default(),
    )
}

/// Creates a ZIP, 7z, RAR, or TAR-family archive directly from source paths.
///
/// Unlike exporting a ZAR archive, this scans source files and writes them into
/// the selected external container without staging an intermediate ZAR archive.
/// The output format and default compression method are inferred from `output`.
pub fn create_external_archive_with_progress(
    output: &Path,
    paths: &[PathBuf],
    options: ExternalCreateOptions<'_>,
    progress: Option<&dyn Progress>,
    filters: &FilterSet,
) -> Result<(), Box<dyn std::error::Error>> {
    let format = ExportFormat::from_path(output)?;
    let compression_method = options
        .compression_method
        .unwrap_or_else(|| default_compression_for_path(format, output));
    validate_export_options(format, output, options, compression_method)?;
    validate_external_output_path(output, options.overwrite)?;
    let progress = super::common::ProgressReporter::new(progress);
    progress.check_cancelled()?;

    let cwd = std::env::current_dir()?;
    if paths.is_empty() {
        return Err("at least one source path is required".into());
    }
    validate_external_output_sources(output, paths, &cwd)?;
    let mut tree_entries = Vec::new();
    for path in paths {
        let path = if path.is_absolute() {
            path.clone()
        } else {
            cwd.join(path)
        };
        let prefix = archive_prefix(&path, &cwd)?;
        tree_entries.extend(scan_tree(&path, &prefix)?);
    }
    let tree_entries = filter_tree_entries(tree_entries, filters);
    let entries = external_entries_from_tree(tree_entries)?;
    let output_size = entries.iter().try_fold(0_u64, |total, entry| {
        total
            .checked_add(entry.output_size(format))
            .ok_or_else(|| io::Error::other("export size exceeds supported range"))
    })?;

    let output_parent = output
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    if !output_parent.is_dir() {
        return Err(format!(
            "output parent is not a directory: {}",
            output_parent.display()
        )
        .into());
    }
    let temporary_output = tempfile::Builder::new()
        .prefix(".zar-create-external-")
        .tempfile_in(output_parent)?
        .into_temp_path();
    progress.start_phase(
        match format {
            ExportFormat::Zip => "Writing ZIP archive",
            ExportFormat::SevenZip => "Writing 7-Zip archive",
            ExportFormat::Rar => "Writing RAR archive",
            ExportFormat::Tar => "Writing TAR archive",
        },
        if matches!(format, ExportFormat::SevenZip | ExportFormat::Rar) {
            0
        } else {
            output_size
        },
    );
    match format {
        ExportFormat::Zip => write_zip_tree(
            &temporary_output,
            &entries,
            options.compression_level,
            compression_method,
            options.password,
            progress.0,
        )?,
        ExportFormat::SevenZip => write_7z_tree(
            &temporary_output,
            &entries,
            options.compression_level,
            compression_method,
            options.seven_zip_filter,
            options.password,
            progress.0,
        )?,
        ExportFormat::Rar => write_rar(
            &temporary_output,
            &entries,
            options.compression_level,
            compression_method,
            options.password,
            progress.0,
        )?,
        ExportFormat::Tar => write_tar_tree(
            &temporary_output,
            &entries,
            compression_method,
            options.compression_level,
            progress.0,
        )?,
    }
    progress.check_cancelled()?;
    if options.overwrite {
        temporary_output.persist(output)?;
    } else {
        temporary_output.persist_noclobber(output)?;
    }
    Ok(())
}

/// Validates options shared by direct create and ZAR export.
///
/// Compression levels range from 0 (fastest) to 9 (best compression). Password
/// encryption is available for ZIP, 7z, and RAR.
/// The destination is only installed after the complete external archive is written.
fn validate_export_options(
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
    if options.password.is_some() && !format.supports_password() {
        return Err("password encryption is supported only for ZIP, 7-Zip, and RAR exports".into());
    }
    if options.password.is_some() && compression_method == ExportCompressionMethod::Deflate64 {
        return Err("Deflate64 ZIP export does not support password encryption".into());
    }
    Ok(())
}

fn default_compression_for_path(format: ExportFormat, output: &Path) -> ExportCompressionMethod {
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

fn validate_external_output_sources(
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

fn validate_external_output_path(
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

fn external_entries_from_tree(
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
                .and_then(super::common::unix_millis_to_system_time),
            created: entry
                .created_unix_millis
                .and_then(super::common::unix_millis_to_system_time),
            accessed: entry
                .accessed_unix_millis
                .and_then(super::common::unix_millis_to_system_time),
            payload: ExportEntry::embedded_data(&kind)?,
            kind,
        });
    }
    entries.sort_by(|left, right| left.archive_path.cmp(&right.archive_path));
    Ok(entries)
}

pub fn export_archive_with_progress(
    archive: &str,
    output: &Path,
    options: ExportOptions<'_>,
    passwords: &PasswordSet,
    progress: Option<&dyn Progress>,
) -> Result<(), Box<dyn std::error::Error>> {
    export_archive_with_progress_outcome(archive, output, options, passwords, progress).map(|_| ())
}

/// Exports an archive and reports whether the destination was written or skipped.
pub fn export_archive_with_progress_outcome(
    archive: &str,
    output: &Path,
    options: ExportOptions<'_>,
    passwords: &PasswordSet,
    progress: Option<&dyn Progress>,
) -> Result<ExportOutcome, Box<dyn std::error::Error>> {
    let format = ExportFormat::from_path(output)?;
    let compression_method = options
        .compression_method
        .unwrap_or_else(|| default_compression_for_path(format, output));
    validate_export_options(
        format,
        output,
        ExternalCreateOptions {
            compression_level: options.compression_level,
            compression_method: Some(compression_method),
            seven_zip_filter: options.seven_zip_filter,
            password: options.password,
            overwrite: options.overwrite,
        },
        compression_method,
    )?;
    let existing_policy = resolve_existing_policy(&options)?;
    let progress = super::common::ProgressReporter::new(progress);
    super::extract::validate_interactive_policies(
        progress.0.is_some_and(Progress::is_interactive),
        options.collision_policy,
        existing_policy,
    )?;
    validate_export_paths(archive, output)?;
    progress.check_cancelled()?;
    let existing_action = existing_destination_action(output, existing_policy, &progress)?;
    if matches!(existing_action, ExistingDestinationAction::Skip) {
        return Ok(ExportOutcome::Skipped);
    }

    progress.set_message("Validating archive contents");
    let prepared =
        PreparedExtraction::new_complete_with_progress(archive, options.to, passwords, progress.0)?;
    let extraction_directory = tempfile::Builder::new()
        .prefix("zar-export-contents-")
        .tempdir()?;
    progress.set_message("Preparing archive contents");
    prepared.extract(
        extraction_directory.path(),
        ExtractionOptions {
            dry_run: false,
            to: options.to,
            collision_policy: options.collision_policy,
            existing_policy,
            restore_metadata: true,
            restore_symlinks: false,
            allow_external_link_targets: false,
            restore_devices: false,
            strip_top_level: false,
        },
        progress.0,
        &FilterSet::default(),
    )?;
    progress.check_cancelled()?;

    let mut entries = collect_export_entries(extraction_directory.path())?;
    for (path, entry) in prepared.toc().iter() {
        let kind = match entry {
            TocEntry::File(_) | TocEntry::Directory => continue,
            TocEntry::Symlink { target } => ExportEntryKind::Symlink(target.clone()),
            TocEntry::WindowsReparsePoint {
                tag,
                data,
                is_directory,
            } => ExportEntryKind::WindowsReparsePoint {
                tag: *tag,
                data: data.clone(),
                is_directory: *is_directory,
            },
            TocEntry::NamedPipe => ExportEntryKind::NamedPipe,
            TocEntry::UnixSocket => ExportEntryKind::UnixSocket,
            TocEntry::Device { kind, major, minor } => ExportEntryKind::Device {
                kind: *kind,
                major: *major,
                minor: *minor,
            },
        };
        let metadata = prepared.entry_metadata().get(path);
        let permissions = metadata
            .filter(|metadata| metadata.platform == "unix")
            .and_then(|metadata| metadata.permissions);
        let modified = metadata
            .and_then(|metadata| metadata.modified_unix_millis)
            .and_then(crate::operations::common::unix_millis_to_system_time);
        let created = metadata
            .and_then(|metadata| metadata.created_unix_millis)
            .and_then(crate::operations::common::unix_millis_to_system_time);
        let accessed = metadata
            .and_then(|metadata| metadata.accessed_unix_millis)
            .and_then(crate::operations::common::unix_millis_to_system_time);
        let is_directory = matches!(
            kind,
            ExportEntryKind::WindowsReparsePoint {
                is_directory: true,
                ..
            }
        );
        let payload = ExportEntry::embedded_data(&kind)?;
        entries.push(ExportEntry {
            source: PathBuf::new(),
            archive_path: path.as_str().to_owned(),
            kind,
            payload,
            is_directory,
            size: 0,
            #[cfg(unix)]
            mode: permissions.unwrap_or(0),
            permissions,
            modified,
            created,
            accessed,
        });
    }
    entries.sort_by(|left, right| left.archive_path.cmp(&right.archive_path));
    let output_size = entries.iter().try_fold(0_u64, |total, entry| {
        total
            .checked_add(entry.output_size(format))
            .ok_or_else(|| io::Error::other("export size exceeds supported range"))
    })?;
    let output_parent = output
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let temporary_output = tempfile::Builder::new()
        .prefix(".zar-export-")
        .tempfile_in(output_parent)?
        .into_temp_path();

    progress.start_phase(
        match format {
            ExportFormat::Zip => "Writing ZIP archive",
            ExportFormat::SevenZip => "Writing 7-Zip archive",
            ExportFormat::Rar => "Writing RAR archive",
            ExportFormat::Tar => "Writing TAR archive",
        },
        if matches!(format, ExportFormat::SevenZip | ExportFormat::Rar) {
            0
        } else {
            output_size
        },
    );
    match format {
        ExportFormat::Zip => write_zip(
            &temporary_output,
            &entries,
            options.compression_level,
            compression_method,
            options.password,
            progress.0,
        )?,
        ExportFormat::SevenZip => write_7z(
            &temporary_output,
            &entries,
            options.compression_level,
            compression_method,
            options.seven_zip_filter,
            options.password,
            progress.0,
        )?,
        ExportFormat::Rar => write_rar(
            &temporary_output,
            &entries,
            options.compression_level,
            compression_method,
            options.password,
            progress.0,
        )?,
        ExportFormat::Tar => write_tar(
            &temporary_output,
            &entries,
            compression_method,
            options.compression_level,
            progress.0,
        )?,
    }
    progress.check_cancelled()?;
    let existing_action =
        if output.exists() && matches!(existing_action, ExistingDestinationAction::Absent) {
            existing_destination_action(output, existing_policy, &progress)?
        } else {
            existing_action
        };
    match existing_action {
        ExistingDestinationAction::Absent => {
            temporary_output.persist_noclobber(output)?;
        }
        ExistingDestinationAction::Overwrite => {
            temporary_output.persist(output)?;
        }
        ExistingDestinationAction::Skip => return Ok(ExportOutcome::Skipped),
    }
    Ok(ExportOutcome::Exported)
}

fn validate_export_paths(archive: &str, output: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let archive = fs::canonicalize(archive)?;
    let output_parent = output
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let output_name = output.file_name().ok_or("export path must name a file")?;
    let output_parent = fs::canonicalize(output_parent)?;
    let destination = output_parent.join(output_name);
    let existing_destination = if destination.exists() {
        fs::canonicalize(&destination)?
    } else {
        destination
    };
    if paths_equal(&archive, &existing_destination) {
        return Err("export destination must differ from the source archive".into());
    }
    if output.is_dir() {
        return Err("export destination is a directory".into());
    }
    Ok(())
}

fn existing_destination_action(
    output: &Path,
    policy: ExistingPolicy,
    progress: &super::common::ProgressReporter,
) -> Result<ExistingDestinationAction, Box<dyn std::error::Error>> {
    if !output.exists() {
        return Ok(ExistingDestinationAction::Absent);
    }
    match policy {
        ExistingPolicy::Overwrite => Ok(ExistingDestinationAction::Overwrite),
        ExistingPolicy::Skip => Ok(ExistingDestinationAction::Skip),
        ExistingPolicy::Error => {
            Err(format!("export destination already exists: {}", output.display()).into())
        }
        ExistingPolicy::Ask => {
            let decision = progress
                .0
                .ok_or_else(|| io::Error::other("interactive confirmation is required"))?
                .confirm_overwrite(&format!(
                    "Overwrite `{}`? [y/N/Always/Never] ",
                    output.display()
                ))?;
            match decision {
                OverwriteDecision::Yes | OverwriteDecision::Always => {
                    Ok(ExistingDestinationAction::Overwrite)
                }
                OverwriteDecision::No | OverwriteDecision::Never => {
                    Ok(ExistingDestinationAction::Skip)
                }
            }
        }
    }
}

#[cfg(windows)]
fn paths_equal(left: &Path, right: &Path) -> bool {
    left.to_string_lossy()
        .eq_ignore_ascii_case(&right.to_string_lossy())
}

#[cfg(not(windows))]
fn paths_equal(left: &Path, right: &Path) -> bool {
    left == right
}

#[cfg(not(target_os = "wasi"))]
fn collect_export_entries(root: &Path) -> Result<Vec<ExportEntry>, Box<dyn std::error::Error>> {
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
fn is_scanned_export_root(entry: &scandir::DirEntryExt, root: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;

    entry.is_dir && entry.st_dev == root.dev() && entry.st_ino == root.ino()
}

#[cfg(windows)]
fn is_scanned_export_root(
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
fn collect_export_entries(root: &Path) -> Result<Vec<ExportEntry>, Box<dyn std::error::Error>> {
    let mut entries = Vec::new();
    collect_export_entries_wasi(root, root, &mut entries)?;
    entries.sort_by(|left, right| left.archive_path.cmp(&right.archive_path));
    Ok(entries)
}

#[cfg(target_os = "wasi")]
fn collect_export_entries_wasi(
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

fn write_zip(
    output: &Path,
    entries: &[ExportEntry],
    compression_level: u8,
    method: ExportCompressionMethod,
    password: Option<&str>,
    progress: Option<&dyn Progress>,
) -> Result<(), Box<dyn std::error::Error>> {
    if method == ExportCompressionMethod::Deflate64 {
        if password.is_some() {
            return Err("Deflate64 ZIP export does not support encryption".into());
        }
        return write_zip_deflate64(output, entries, compression_level, progress);
    }
    #[cfg(not(target_os = "wasi"))]
    {
        let workers = export_worker_count(entries);
        let file_count = entries.iter().filter(|entry| entry.is_file()).count();
        if password.is_none()
            && method == ExportCompressionMethod::Deflate
            && workers > 1
            && file_count > 1
            && entries.iter().all(|entry| {
                entry.payload.is_none()
                    && matches!(
                        entry.kind,
                        ExportEntryKind::File | ExportEntryKind::Directory
                    )
            })
        {
            return write_zip_parallel(
                output,
                entries,
                compression_level,
                method,
                password,
                progress,
                workers,
            );
        }
    }
    write_zip_sequential(
        output,
        entries,
        compression_level,
        method,
        password,
        progress,
    )
}

#[cfg(not(target_os = "wasi"))]
fn write_zip_tree(
    output: &Path,
    entries: &[ExportEntry],
    compression_level: u8,
    method: ExportCompressionMethod,
    password: Option<&str>,
    progress: Option<&dyn Progress>,
) -> Result<(), Box<dyn std::error::Error>> {
    let workers = export_worker_count(entries);
    let file_count = entries.iter().filter(|entry| entry.is_file()).count();
    if workers <= 1 || file_count <= 1 {
        return write_zip(
            output,
            entries,
            compression_level,
            method,
            password,
            progress,
        );
    }
    if method == ExportCompressionMethod::Deflate64 {
        return write_zip_deflate64_tree(output, entries, compression_level, progress, workers);
    }
    if password.is_none()
        && method == ExportCompressionMethod::Deflate
        && entries.iter().all(|entry| {
            entry.payload.is_none()
                && matches!(
                    entry.kind,
                    ExportEntryKind::File | ExportEntryKind::Directory
                )
        })
    {
        return write_zip_parallel_tree(
            output,
            entries,
            compression_level,
            method,
            password,
            progress,
            workers,
        );
    }
    with_export_reader_pool(workers, progress, |readers| {
        write_zip_sequential_tree(
            output,
            entries,
            compression_level,
            method,
            password,
            progress,
            readers,
        )
    })
}

#[cfg(target_os = "wasi")]
fn write_zip_tree(
    output: &Path,
    entries: &[ExportEntry],
    compression_level: u8,
    method: ExportCompressionMethod,
    password: Option<&str>,
    progress: Option<&dyn Progress>,
) -> Result<(), Box<dyn std::error::Error>> {
    write_zip(
        output,
        entries,
        compression_level,
        method,
        password,
        progress,
    )
}

fn zip_file_options(
    compression_level: u8,
    method: ExportCompressionMethod,
) -> zip::write::SimpleFileOptions {
    let method = match method {
        ExportCompressionMethod::Deflate if compression_level == 0 => {
            zip::CompressionMethod::Stored
        }
        ExportCompressionMethod::Deflate => zip::CompressionMethod::Deflated,
        ExportCompressionMethod::Deflate64 => zip::CompressionMethod::Deflate64,
        ExportCompressionMethod::Bzip2 => zip::CompressionMethod::Bzip2,
        ExportCompressionMethod::Zstandard => zip::CompressionMethod::Zstd,
        ExportCompressionMethod::Xz => zip::CompressionMethod::Xz,
        ExportCompressionMethod::Ppmd => zip::CompressionMethod::Ppmd,
        _ => zip::CompressionMethod::Stored,
    };
    let level = if matches!(
        method,
        zip::CompressionMethod::Bzip2 | zip::CompressionMethod::Ppmd
    ) {
        compression_level.max(1)
    } else {
        compression_level
    };
    zip::write::SimpleFileOptions::default()
        .compression_method(method)
        .compression_level(
            (level > 0 && method != zip::CompressionMethod::Stored).then_some(i64::from(level)),
        )
}

fn write_zip_deflate64(
    output: &Path,
    entries: &[ExportEntry],
    compression_level: u8,
    progress: Option<&dyn Progress>,
) -> Result<(), Box<dyn std::error::Error>> {
    write_zip_deflate64_with_reader(output, entries, compression_level, progress, |entry| {
        entry.zip_data_with_progress(progress)
    })
}

fn write_zip_deflate64_with_reader(
    output: &Path,
    entries: &[ExportEntry],
    compression_level: u8,
    progress: Option<&dyn Progress>,
    read_entry: impl Fn(&ExportEntry) -> io::Result<Vec<u8>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut writer = File::create(output)?;
    let mut central_directory = Vec::new();
    for entry in entries {
        if progress.is_some_and(Progress::is_cancelled) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "operation cancelled").into());
        }
        if matches!(entry.kind, ExportEntryKind::Directory) {
            let directory_name = format!("{}/", entry.archive_path.trim_end_matches('/'));
            let name = directory_name.as_bytes();
            let method = 0_u16;
            let offset = writer.stream_position()?;
            let local = local_file_header(name, method, 0, 0, 0)?;
            writer.write_all(&local)?;
            let central = central_file_header(
                name,
                method,
                0,
                0,
                0,
                offset,
                entry.zip_external_attributes(),
            )?;
            central_directory.extend_from_slice(&central);
            continue;
        }
        if entry.is_file() && entry.size > MAX_DEFLATE64_ENTRY_SIZE {
            return Err(format!(
                "Deflate64 export currently limits each file to {} MiB",
                MAX_DEFLATE64_ENTRY_SIZE / (1024 * 1024)
            )
            .into());
        }
        let input = read_entry(entry)?;
        let compressed = omnizip_deflate64::Deflate64Codec
            .compress(
                &input,
                omnizip_codecs::CompressionLevel::new(compression_level),
            )
            .map_err(io::Error::other)?;
        let name = entry.archive_path.as_bytes();
        let offset = writer.stream_position()?;
        let method = 9_u16;
        let crc = crc32fast::hash(&input);
        let compressed_len = u32::try_from(compressed.len())
            .map_err(|_| io::Error::other("Deflate64 ZIP entry is too large"))?;
        let input_len = u32::try_from(input.len())
            .map_err(|_| io::Error::other("Deflate64 ZIP entry is too large"))?;
        let local = local_file_header(name, method, crc, compressed_len, input_len)?;
        writer.write_all(&local)?;
        writer.write_all(&compressed)?;
        let central = central_file_header(
            name,
            method,
            crc,
            compressed_len,
            input_len,
            offset,
            entry.zip_external_attributes(),
        )?;
        central_directory.extend_from_slice(&central);
    }
    let central_offset = u32::try_from(writer.stream_position()?)
        .map_err(|_| io::Error::other("Deflate64 ZIP archive exceeds 4 GiB"))?;
    let central_size = u32::try_from(central_directory.len())
        .map_err(|_| io::Error::other("Deflate64 ZIP archive exceeds 4 GiB"))?;
    writer.write_all(&central_directory)?;
    let entries_count = u16::try_from(entries.len())
        .map_err(|_| io::Error::other("Deflate64 ZIP archive has too many entries"))?;
    writer.write_all(&0x06054b50_u32.to_le_bytes())?;
    writer.write_all(&0_u16.to_le_bytes())?;
    writer.write_all(&0_u16.to_le_bytes())?;
    writer.write_all(&entries_count.to_le_bytes())?;
    writer.write_all(&entries_count.to_le_bytes())?;
    writer.write_all(&central_size.to_le_bytes())?;
    writer.write_all(&central_offset.to_le_bytes())?;
    writer.write_all(&0_u16.to_le_bytes())?;
    writer.sync_all()?;
    Ok(())
}

fn local_file_header(
    name: &[u8],
    method: u16,
    crc: u32,
    compressed_size: u32,
    uncompressed_size: u32,
) -> io::Result<Vec<u8>> {
    let name_len = u16::try_from(name.len())
        .map_err(|_| io::Error::other("Deflate64 ZIP filename is too long"))?;
    let mut bytes = Vec::with_capacity(30 + name.len());
    bytes.extend_from_slice(&0x04034b50_u32.to_le_bytes());
    bytes.extend_from_slice(
        &(if method == 9 {
            21_u16
        } else if method == 14 {
            63_u16
        } else {
            20_u16
        })
        .to_le_bytes(),
    );
    bytes.extend_from_slice(&0x0800_u16.to_le_bytes());
    bytes.extend_from_slice(&method.to_le_bytes());
    bytes.extend_from_slice(&0_u16.to_le_bytes());
    bytes.extend_from_slice(&0_u16.to_le_bytes());
    bytes.extend_from_slice(&crc.to_le_bytes());
    bytes.extend_from_slice(&compressed_size.to_le_bytes());
    bytes.extend_from_slice(&uncompressed_size.to_le_bytes());
    bytes.extend_from_slice(&name_len.to_le_bytes());
    bytes.extend_from_slice(&0_u16.to_le_bytes());
    bytes.extend_from_slice(name);
    Ok(bytes)
}

fn central_file_header(
    name: &[u8],
    method: u16,
    crc: u32,
    compressed_size: u32,
    uncompressed_size: u32,
    local_offset: u64,
    external_attributes: u32,
) -> io::Result<Vec<u8>> {
    let name_len = u16::try_from(name.len())
        .map_err(|_| io::Error::other("Deflate64 ZIP filename is too long"))?;
    let local_offset = u32::try_from(local_offset)
        .map_err(|_| io::Error::other("Deflate64 ZIP archive exceeds 4 GiB"))?;
    let mut bytes = Vec::with_capacity(46 + name.len());
    bytes.extend_from_slice(&0x02014b50_u32.to_le_bytes());
    bytes.extend_from_slice(&0x031e_u16.to_le_bytes());
    bytes.extend_from_slice(
        &(if method == 9 {
            21_u16
        } else if method == 14 {
            63_u16
        } else {
            20_u16
        })
        .to_le_bytes(),
    );
    bytes.extend_from_slice(&0x0800_u16.to_le_bytes());
    bytes.extend_from_slice(&method.to_le_bytes());
    bytes.extend_from_slice(&0_u16.to_le_bytes());
    bytes.extend_from_slice(&0_u16.to_le_bytes());
    bytes.extend_from_slice(&crc.to_le_bytes());
    bytes.extend_from_slice(&compressed_size.to_le_bytes());
    bytes.extend_from_slice(&uncompressed_size.to_le_bytes());
    bytes.extend_from_slice(&name_len.to_le_bytes());
    bytes.extend_from_slice(&0_u16.to_le_bytes());
    bytes.extend_from_slice(&0_u16.to_le_bytes());
    bytes.extend_from_slice(&0_u16.to_le_bytes());
    bytes.extend_from_slice(&0_u16.to_le_bytes());
    bytes.extend_from_slice(&external_attributes.to_le_bytes());
    bytes.extend_from_slice(&local_offset.to_le_bytes());
    bytes.extend_from_slice(name);
    Ok(bytes)
}

#[cfg(not(target_os = "wasi"))]
fn write_zip_deflate64_tree(
    output: &Path,
    entries: &[ExportEntry],
    compression_level: u8,
    progress: Option<&dyn Progress>,
    workers: usize,
) -> Result<(), Box<dyn std::error::Error>> {
    with_export_reader_pool(workers, progress, |readers| {
        write_zip_deflate64_with_reader(output, entries, compression_level, progress, |entry| {
            if entry.is_file() && entry.payload.is_none() {
                let mut reader = readers.reader(&entry.source, entry.size)?;
                entry.zip_data_from_reader(&mut reader)
            } else {
                entry.zip_data_with_progress(progress)
            }
        })
    })
}

fn write_zip_sequential(
    output: &Path,
    entries: &[ExportEntry],
    compression_level: u8,
    method: ExportCompressionMethod,
    password: Option<&str>,
    progress: Option<&dyn Progress>,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut writer = zip::ZipWriter::new(File::create(output)?);
    for entry in entries {
        if progress.is_some_and(Progress::is_cancelled) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "operation cancelled").into());
        }
        let options = entry.zip_options(compression_level, method);
        if matches!(entry.kind, ExportEntryKind::Directory) {
            writer.add_directory(&entry.archive_path, options)?;
        } else {
            let file_options = password.map_or(options, |password| {
                options.with_aes_encryption(zip::AesMode::Aes256, password)
            });
            writer.start_file(&entry.archive_path, file_options)?;
            if let ExportEntryKind::Symlink(target) = &entry.kind {
                let mut cursor = Cursor::new(target.as_bytes());
                let mut reader = ProgressReader::new(&mut cursor, progress);
                io::copy(&mut reader, &mut writer)?;
            } else if let Some(payload) = &entry.payload {
                let mut cursor = Cursor::new(payload);
                let mut reader = ProgressReader::new(&mut cursor, progress);
                io::copy(&mut reader, &mut writer)?;
            } else {
                let mut source = File::open(&entry.source)?;
                let mut reader = ProgressReader::new(&mut source, progress);
                io::copy(&mut reader, &mut writer)?;
            }
        }
    }
    writer.finish()?;
    Ok(())
}

#[cfg(not(target_os = "wasi"))]
fn write_zip_sequential_tree(
    output: &Path,
    entries: &[ExportEntry],
    compression_level: u8,
    method: ExportCompressionMethod,
    password: Option<&str>,
    progress: Option<&dyn Progress>,
    readers: &ExportReaderPool<'_>,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut writer = zip::ZipWriter::new(File::create(output)?);
    for batch in entries.chunks(readers.workers) {
        let mut pending = Vec::with_capacity(batch.len());
        for entry in batch {
            if progress.is_some_and(Progress::is_cancelled) {
                return Err(
                    io::Error::new(io::ErrorKind::Interrupted, "operation cancelled").into(),
                );
            }
            let reader = if entry.is_file() && entry.payload.is_none() {
                Some(readers.reader(&entry.source, entry.size)?)
            } else {
                None
            };
            pending.push(reader);
        }
        for (entry, pooled) in batch.iter().zip(pending) {
            if progress.is_some_and(Progress::is_cancelled) {
                return Err(
                    io::Error::new(io::ErrorKind::Interrupted, "operation cancelled").into(),
                );
            }
            let options = entry.zip_options(compression_level, method);
            if matches!(entry.kind, ExportEntryKind::Directory) {
                writer.add_directory(&entry.archive_path, options)?;
            } else {
                let file_options = password.map_or(options, |password| {
                    options.with_aes_encryption(zip::AesMode::Aes256, password)
                });
                writer.start_file(&entry.archive_path, file_options)?;
                if let ExportEntryKind::Symlink(target) = &entry.kind {
                    let mut cursor = Cursor::new(target.as_bytes());
                    let mut reader = ProgressReader::new(&mut cursor, progress);
                    io::copy(&mut reader, &mut writer)?;
                } else if let Some(payload) = &entry.payload {
                    let mut cursor = Cursor::new(payload);
                    let mut reader = ProgressReader::new(&mut cursor, progress);
                    io::copy(&mut reader, &mut writer)?;
                } else if let Some(mut reader) = pooled {
                    io::copy(&mut reader, &mut writer)?;
                } else {
                    let mut source = File::open(&entry.source)?;
                    let mut reader = ProgressReader::new(&mut source, progress);
                    io::copy(&mut reader, &mut writer)?;
                }
            }
        }
    }
    writer.finish()?;
    Ok(())
}

#[cfg(not(target_os = "wasi"))]
fn export_worker_count(entries: &[ExportEntry]) -> usize {
    let file_count = entries.iter().filter(|entry| entry.is_file()).count();
    compression_worker_count(CREATE_BLOCK_SIZE).min(file_count.max(1))
}

#[cfg(not(target_os = "wasi"))]
fn write_zip_parallel(
    output: &Path,
    entries: &[ExportEntry],
    compression_level: u8,
    method: ExportCompressionMethod,
    password: Option<&str>,
    progress: Option<&dyn Progress>,
    workers: usize,
) -> Result<(), Box<dyn std::error::Error>> {
    let pool = worker_pool(workers, "zarlib-export-zip", worker_priority())?;
    let spool_directory = tempfile::Builder::new()
        .prefix("zar-export-zip-entries-")
        .tempdir()?;
    let options = zip_file_options(compression_level, method);
    let mut writer = zip::ZipWriter::new(File::create(output)?);
    for (batch_index, batch) in entries.chunks(workers).enumerate() {
        let first_entry = batch_index * workers;
        let spools = pool.install(|| {
            batch
                .par_iter()
                .enumerate()
                .map(|(index, entry)| {
                    if !entry.is_file() {
                        return Ok(None);
                    }
                    if progress.is_some_and(Progress::is_cancelled) {
                        return Err(io::Error::new(
                            io::ErrorKind::Interrupted,
                            "operation cancelled",
                        ));
                    }
                    let spool = spool_directory
                        .path()
                        .join(format!("{}.zip", first_entry + index));
                    write_zip_entry_spool(&spool, entry, options, method, password, progress)?;
                    Ok(Some(spool))
                })
                .collect::<Result<Vec<_>, io::Error>>()
        })?;
        for (entry, spool) in batch.iter().zip(spools) {
            if progress.is_some_and(Progress::is_cancelled) {
                return Err(
                    io::Error::new(io::ErrorKind::Interrupted, "operation cancelled").into(),
                );
            }
            let options = entry.zip_options(compression_level, method);
            if matches!(entry.kind, ExportEntryKind::Directory) {
                writer.add_directory(&entry.archive_path, options)?;
            } else {
                let spool = spool.ok_or_else(|| io::Error::other("missing ZIP entry spool"))?;
                let mut source = zip::ZipArchive::new(File::open(&spool)?)?;
                let file = source.by_index(0)?;
                writer.raw_copy_file_rename(file, &entry.archive_path)?;
                drop(source);
                fs::remove_file(spool)?;
            }
        }
    }
    writer.finish()?;
    Ok(())
}

#[cfg(not(target_os = "wasi"))]
fn write_zip_parallel_tree(
    output: &Path,
    entries: &[ExportEntry],
    compression_level: u8,
    method: ExportCompressionMethod,
    password: Option<&str>,
    progress: Option<&dyn Progress>,
    workers: usize,
) -> Result<(), Box<dyn std::error::Error>> {
    with_export_reader_pool(workers, progress, |readers| {
        let pool = worker_pool(workers, "zarlib-export-zip", worker_priority())?;
        let spool_directory = tempfile::Builder::new()
            .prefix("zar-export-zip-entries-")
            .tempdir()?;
        let options = zip_file_options(compression_level, method);
        let mut writer = zip::ZipWriter::new(File::create(output)?);
        for (batch_index, batch) in entries.chunks(workers).enumerate() {
            let first_entry = batch_index * workers;
            let spools = pool.install(|| {
                batch
                    .par_iter()
                    .enumerate()
                    .map(|(index, entry)| {
                        if !entry.is_file() {
                            return Ok(None);
                        }
                        if progress.is_some_and(Progress::is_cancelled) {
                            return Err(io::Error::new(
                                io::ErrorKind::Interrupted,
                                "operation cancelled",
                            ));
                        }
                        let spool = spool_directory
                            .path()
                            .join(format!("{}.zip", first_entry + index));
                        let reader = readers.reader(&entry.source, entry.size)?;
                        write_zip_entry_spool_channel(
                            &spool, entry, options, method, password, reader,
                        )?;
                        Ok(Some(spool))
                    })
                    .collect::<Result<Vec<_>, io::Error>>()
            })?;
            for (entry, spool) in batch.iter().zip(spools) {
                if progress.is_some_and(Progress::is_cancelled) {
                    return Err(
                        io::Error::new(io::ErrorKind::Interrupted, "operation cancelled").into(),
                    );
                }
                let options = entry.zip_options(compression_level, method);
                if matches!(entry.kind, ExportEntryKind::Directory) {
                    writer.add_directory(&entry.archive_path, options)?;
                } else {
                    let spool = spool.ok_or_else(|| io::Error::other("missing ZIP entry spool"))?;
                    let mut source = zip::ZipArchive::new(File::open(&spool)?)?;
                    let file = source.by_index(0)?;
                    writer.raw_copy_file_rename(file, &entry.archive_path)?;
                    drop(source);
                    fs::remove_file(spool)?;
                }
            }
        }
        writer.finish()?;
        Ok(())
    })
}

#[cfg(not(target_os = "wasi"))]
fn write_zip_entry_spool(
    output: &Path,
    entry: &ExportEntry,
    options: zip::write::SimpleFileOptions,
    method: ExportCompressionMethod,
    password: Option<&str>,
    progress: Option<&dyn Progress>,
) -> io::Result<()> {
    let mut writer = zip::ZipWriter::new(File::create(output)?);
    let options = entry.zip_options(options.get_compression_level().unwrap_or(0) as u8, method);
    let options = password.map_or(options, |password| {
        options.with_aes_encryption(zip::AesMode::Aes256, password)
    });
    writer
        .start_file(&entry.archive_path, options)
        .map_err(io::Error::other)?;
    if let Some(payload) = &entry.payload {
        let mut cursor = Cursor::new(payload);
        let mut reader = ProgressReader::new(&mut cursor, progress);
        io::copy(&mut reader, &mut writer)?;
    } else {
        let mut source = File::open(&entry.source)?;
        let mut reader = ProgressReader::new(&mut source, progress);
        io::copy(&mut reader, &mut writer)?;
    }
    writer.finish().map_err(io::Error::other)?;
    Ok(())
}

#[cfg(not(target_os = "wasi"))]
fn write_zip_entry_spool_channel<R: Read>(
    output: &Path,
    entry: &ExportEntry,
    options: zip::write::SimpleFileOptions,
    method: ExportCompressionMethod,
    password: Option<&str>,
    mut reader: R,
) -> io::Result<()> {
    let mut writer = zip::ZipWriter::new(File::create(output)?);
    let options = entry.zip_options(options.get_compression_level().unwrap_or(0) as u8, method);
    let options = password.map_or(options, |password| {
        options.with_aes_encryption(zip::AesMode::Aes256, password)
    });
    writer
        .start_file(&entry.archive_path, options)
        .map_err(io::Error::other)?;
    io::copy(&mut reader, &mut writer)?;
    writer.finish().map_err(io::Error::other)?;
    Ok(())
}

#[cfg(feature = "archive-export")]
fn rar_compression_level(level: u8) -> u8 {
    // RAR accepts levels 0 through 5. Round the shared 0-through-9 setting
    // onto that scale; the default level 6 therefore matches native `rar -m3`.
    u8::try_from((u16::from(level) * 5 + 4) / 9).unwrap_or(5)
}

#[cfg(feature = "archive-export")]
fn rar_timestamp(time: Option<SystemTime>) -> Option<rars::Timestamp> {
    time.and_then(|time| rars::Timestamp::try_from(time).ok())
}

#[cfg(feature = "archive-export")]
fn set_rar_times(
    builder: &mut rars::Builder,
    name: &[u8],
    entry: &ExportEntry,
) -> rars::Result<()> {
    builder.set_times(
        name,
        rars::FileTimes {
            modified: rar_timestamp(entry.modified),
            created: rar_timestamp(entry.created),
            accessed: rar_timestamp(entry.accessed),
        },
    )
}

#[cfg(feature = "archive-export")]
struct RarWriteProgress<'a> {
    progress: Option<&'a dyn Progress>,
}

#[cfg(feature = "archive-export")]
impl rars::WriteProgress for RarWriteProgress<'_> {
    fn report(&self, event: rars::WriteProgressEvent<'_>) {
        let Some(progress) = self.progress else {
            return;
        };
        match event {
            rars::WriteProgressEvent::EntryStarted { name, .. } => {
                progress.message(&format!(
                    "Writing RAR entry {}",
                    String::from_utf8_lossy(name)
                ));
            }
            rars::WriteProgressEvent::EntryFinished { input_bytes, .. } => {
                progress.advance(input_bytes);
            }
            _ => {}
        }
    }

    fn is_cancelled(&self) -> bool {
        self.progress.is_some_and(Progress::is_cancelled)
    }
}

#[cfg(feature = "archive-export")]
fn write_rar(
    output: &Path,
    entries: &[ExportEntry],
    compression_level: u8,
    method: ExportCompressionMethod,
    password: Option<&str>,
    progress: Option<&dyn Progress>,
) -> Result<(), Box<dyn std::error::Error>> {
    if !matches!(
        method,
        ExportCompressionMethod::Rar | ExportCompressionMethod::Copy
    ) {
        return Err(format!("{} is not a RAR compression method", method.label()).into());
    }
    if entries
        .iter()
        .any(|entry| matches!(entry.kind, ExportEntryKind::WindowsReparsePoint { .. }))
    {
        return Err("RAR export does not support Windows reparse points".into());
    }

    let password = password.map(|value| Zeroizing::new(value.as_bytes().to_vec()));
    let mut builder = rars::Builder::new(rars::ArchiveVersion::Rar50)
        .compression_level(Some(rar_compression_level(compression_level)))
        .store(method == ExportCompressionMethod::Copy || compression_level == 0)
        .password(password.as_ref().map(|value| value.to_vec()))
        .header_encryption(password.is_some());
    let progress = RarWriteProgress { progress };
    for entry in entries {
        if progress.progress.is_some_and(Progress::is_cancelled) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "operation cancelled").into());
        }
        let name = entry.archive_path.as_bytes().to_vec();
        let modified = rar_timestamp(entry.modified);
        match &entry.kind {
            ExportEntryKind::Directory => {
                builder.add_directory(name.clone(), modified, Some(entry.unix_mode()))?;
            }
            ExportEntryKind::Symlink(target) => {
                builder.add_unix_symlink(
                    name.clone(),
                    target.as_bytes().to_vec(),
                    false,
                    modified,
                    Some(entry.unix_mode()),
                )?;
            }
            ExportEntryKind::File => {
                if let Some(payload) = &entry.payload {
                    builder.add_bytes(
                        name.clone(),
                        payload.clone(),
                        modified,
                        Some(entry.unix_mode()),
                    )?;
                } else {
                    builder.add_source(
                        name.clone(),
                        rars::EntrySource::from_path(&entry.source),
                        modified,
                        Some(entry.unix_mode()),
                    )?;
                }
            }
            ExportEntryKind::NamedPipe
            | ExportEntryKind::UnixSocket
            | ExportEntryKind::Device { .. } => {
                // RAR records the Unix file type but not device numbers.
                builder.add_bytes(name.clone(), Vec::new(), modified, Some(entry.unix_mode()))?;
            }
            ExportEntryKind::WindowsReparsePoint { .. } => {
                return Err("RAR export does not support Windows reparse points".into());
            }
        }
        set_rar_times(&mut builder, &name, entry)?;
    }
    builder
        .write_to_path(output, Some(&progress))
        .map_err(io::Error::other)?;
    Ok(())
}

#[derive(Clone, Copy)]
struct SevenZipWriteOptions<'a> {
    compression_level: u8,
    method: ExportCompressionMethod,
    filter: Option<SevenZipFilter>,
    password: Option<&'a str>,
}

fn write_7z(
    output: &Path,
    entries: &[ExportEntry],
    compression_level: u8,
    method: ExportCompressionMethod,
    filter: Option<SevenZipFilter>,
    password: Option<&str>,
    progress: Option<&dyn Progress>,
) -> Result<(), Box<dyn std::error::Error>> {
    write_7z_with_reader(
        output,
        entries,
        SevenZipWriteOptions {
            compression_level,
            method,
            filter,
            password,
        },
        progress,
        seven_zip_source_reader,
    )
}

fn write_7z_with_reader(
    output: &Path,
    entries: &[ExportEntry],
    options: SevenZipWriteOptions<'_>,
    progress: Option<&dyn Progress>,
    open_reader: impl for<'a> Fn(
        &'a ExportEntry,
        Option<&'a dyn Progress>,
    ) -> io::Result<
        sevenz_turbo::SourceReader<ProgressCallbackReader<'a, SevenZipInputReader<'a>>>,
    > + Sync,
) -> Result<(), Box<dyn std::error::Error>> {
    let SevenZipWriteOptions {
        compression_level,
        method,
        filter,
        password,
    } = options;
    let writer = ProgressWriter {
        inner: File::create(output)?,
        progress,
    };
    let mut archive = sevenz_turbo::ArchiveWriter::new(writer)?;
    archive.set_content_methods(seven_zip_methods(
        method,
        compression_level,
        filter,
        password,
        seven_zip_thread_budget(compression_level).0,
    )?);
    let (lzma2_threads, lzma2_chunk_size, _) = seven_zip_thread_budget(compression_level);
    let mut index = 0;
    while index < entries.len() {
        if progress.is_some_and(Progress::is_cancelled) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "operation cancelled").into());
        }
        if method == ExportCompressionMethod::Lzma2
            && filter.is_none()
            && password.is_none()
            && entry_can_join_solid_folder(&entries[index])
            && (!entries[index].is_file() || entries[index].size <= SEVEN_Z_SOLID_FILE_SIZE)
        {
            let mut end = index;
            let mut folder_size = 0_u64;
            let mut file_count = 0;
            while end < entries.len()
                && entry_can_join_solid_folder(&entries[end])
                && end - index < SEVEN_Z_SOLID_FOLDER_FILES
            {
                let next_size = entries[end].size;
                if entries[end].is_file()
                    && folder_size.saturating_add(next_size) > SEVEN_Z_SOLID_FOLDER_SIZE
                {
                    break;
                }
                if entries[end].is_file() {
                    folder_size = folder_size.saturating_add(next_size);
                    file_count += 1;
                }
                end += 1;
            }
            if file_count >= SEVEN_Z_SOLID_GROUP_MIN_FILES {
                let batch = &entries[index..end];
                let archive_entries = batch.iter().map(export_7z_entry).collect();
                let readers = batch
                    .iter()
                    .map(|entry| open_reader(entry, progress))
                    .collect::<io::Result<Vec<_>>>()?;
                let batch_bytes = batch
                    .iter()
                    .filter(|entry| entry.is_file())
                    .fold(0_u64, |total, entry| total.saturating_add(entry.size));
                let batch_threads = seven_zip_folder_threads(
                    batch_bytes,
                    compression_level,
                    lzma2_chunk_size,
                    lzma2_threads,
                );
                // Match the coder to this folder's actual block count. Forcing
                // smaller folders to one thread leaves a long single-core tail.
                archive.set_content_methods(seven_zip_methods(
                    method,
                    compression_level,
                    filter,
                    password,
                    batch_threads,
                )?);
                archive.push_archive_entries_send(archive_entries, readers)?;
                archive.set_content_methods(seven_zip_methods(
                    method,
                    compression_level,
                    filter,
                    password,
                    lzma2_threads,
                )?);
                index = end;
                continue;
            }
        }

        let mut end = index + 1;
        while end < entries.len() && end - index < SEVEN_Z_BATCH_FILES {
            if method == ExportCompressionMethod::Lzma2
                && filter.is_none()
                && password.is_none()
                && entry_can_join_solid_folder(&entries[end])
                && (!entries[end].is_file() || entries[end].size <= SEVEN_Z_SOLID_FILE_SIZE)
            {
                break;
            }
            end += 1;
        }
        let batch = &entries[index..end];
        let archive_entries = batch.iter().map(export_7z_entry).collect();
        archive.push_archive_entries_non_solid(
            archive_entries,
            |batch_index, _| {
                let entry = &batch[batch_index];
                if matches!(entry.kind, ExportEntryKind::Directory) {
                    Ok(None)
                } else {
                    Ok(Some(open_reader(entry, progress)?))
                }
            },
            lzma2_threads,
        )?;
        index = end;
    }
    archive.finish()?;
    Ok(())
}

#[cfg(not(target_os = "wasi"))]
fn write_7z_tree(
    output: &Path,
    entries: &[ExportEntry],
    compression_level: u8,
    method: ExportCompressionMethod,
    filter: Option<SevenZipFilter>,
    password: Option<&str>,
    progress: Option<&dyn Progress>,
) -> Result<(), Box<dyn std::error::Error>> {
    let workers = export_worker_count(entries);
    let file_count = entries.iter().filter(|entry| entry.is_file()).count();
    if workers <= 1 || file_count <= 1 {
        return write_7z(
            output,
            entries,
            compression_level,
            method,
            filter,
            password,
            progress,
        );
    }
    with_export_reader_pool(workers, progress, |readers| {
        write_7z_with_reader(
            output,
            entries,
            SevenZipWriteOptions {
                compression_level,
                method,
                filter,
                password,
            },
            progress,
            |entry, progress| seven_zip_source_reader_pooled(entry, progress, readers),
        )
    })
}

#[cfg(target_os = "wasi")]
fn write_7z_tree(
    output: &Path,
    entries: &[ExportEntry],
    compression_level: u8,
    method: ExportCompressionMethod,
    filter: Option<SevenZipFilter>,
    password: Option<&str>,
    progress: Option<&dyn Progress>,
) -> Result<(), Box<dyn std::error::Error>> {
    write_7z(
        output,
        entries,
        compression_level,
        method,
        filter,
        password,
        progress,
    )
}

#[cfg(feature = "archive-export")]
fn entry_can_join_solid_folder(entry: &ExportEntry) -> bool {
    matches!(
        entry.kind,
        ExportEntryKind::File | ExportEntryKind::Directory
    ) && (matches!(entry.kind, ExportEntryKind::Directory)
        || entry.size <= SEVEN_Z_SOLID_FILE_SIZE && entry.payload.is_none())
}

#[cfg(feature = "archive-export")]
fn seven_zip_source_reader<'a>(
    entry: &'a ExportEntry,
    progress: Option<&'a dyn Progress>,
) -> io::Result<sevenz_turbo::SourceReader<ProgressCallbackReader<'a, SevenZipInputReader<'a>>>> {
    let reader = if matches!(entry.kind, ExportEntryKind::Directory) {
        SevenZipInputReader::Empty(io::empty())
    } else {
        match &entry.payload {
            Some(payload) => SevenZipInputReader::Payload(Cursor::new(payload)),
            None => SevenZipInputReader::File(File::open(&entry.source)?),
        }
    };
    Ok(sevenz_turbo::SourceReader::new(ProgressCallbackReader {
        inner: reader,
        progress,
        cancelled: false,
    }))
}

#[cfg(not(target_os = "wasi"))]
fn seven_zip_source_reader_pooled<'a>(
    entry: &'a ExportEntry,
    progress: Option<&'a dyn Progress>,
    readers: &ExportReaderPool<'_>,
) -> io::Result<sevenz_turbo::SourceReader<ProgressCallbackReader<'a, SevenZipInputReader<'a>>>> {
    if entry.is_file() && entry.payload.is_none() {
        let reader = readers.reader(&entry.source, entry.size)?;
        return Ok(sevenz_turbo::SourceReader::new(ProgressCallbackReader {
            inner: SevenZipInputReader::Channel(reader),
            progress: None,
            cancelled: false,
        }));
    }
    seven_zip_source_reader(entry, progress)
}

#[cfg(feature = "archive-export")]
enum SevenZipInputReader<'a> {
    File(File),
    Payload(Cursor<&'a [u8]>),
    Empty(io::Empty),
    #[cfg(not(target_os = "wasi"))]
    Channel(ExportChunkReader),
}

#[cfg(feature = "archive-export")]
impl Read for SevenZipInputReader<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::File(reader) => reader.read(buffer),
            Self::Payload(reader) => reader.read(buffer),
            Self::Empty(reader) => reader.read(buffer),
            #[cfg(not(target_os = "wasi"))]
            Self::Channel(reader) => reader.read(buffer),
        }
    }
}

#[cfg(feature = "archive-export")]
struct ProgressCallbackReader<'a, R = SevenZipInputReader<'a>> {
    inner: R,
    progress: Option<&'a dyn Progress>,
    cancelled: bool,
}

#[cfg(feature = "archive-export")]
impl<R: Read> Read for ProgressCallbackReader<'_, R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.cancelled || self.progress.is_some_and(Progress::is_cancelled) {
            self.cancelled = true;
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "operation cancelled",
            ));
        }
        let read = self.inner.read(buffer)?;
        if read > 0
            && let Some(progress) = self.progress
        {
            progress.advance(read as u64);
        }
        Ok(read)
    }
}

enum TarWriter {
    Gzip(flate2::write::GzEncoder<File>),
    #[cfg(not(target_os = "wasi"))]
    GzipMt(ParCompress<'static, Gzip, File>),
    Bzip2(bzip2::write::BzEncoder<File>),
    Xz(lzma_rust2::XzWriter<File>),
    #[cfg(not(target_os = "wasi"))]
    XzMt(lzma_rust2::XzWriterMt<File>),
    Zstandard(zstd::stream::write::Encoder<'static, File>),
    Copy(File),
}

impl Write for TarWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        match self {
            Self::Gzip(writer) => writer.write(bytes),
            #[cfg(not(target_os = "wasi"))]
            Self::GzipMt(writer) => writer.write(bytes),
            Self::Bzip2(writer) => writer.write(bytes),
            Self::Xz(writer) => writer.write(bytes),
            #[cfg(not(target_os = "wasi"))]
            Self::XzMt(writer) => writer.write(bytes),
            Self::Zstandard(writer) => writer.write(bytes),
            Self::Copy(writer) => writer.write(bytes),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::Gzip(writer) => writer.flush(),
            #[cfg(not(target_os = "wasi"))]
            Self::GzipMt(writer) => writer.flush(),
            Self::Bzip2(writer) => writer.flush(),
            Self::Xz(writer) => writer.flush(),
            #[cfg(not(target_os = "wasi"))]
            Self::XzMt(writer) => writer.flush(),
            Self::Zstandard(writer) => writer.flush(),
            Self::Copy(writer) => writer.flush(),
        }
    }
}

impl TarWriter {
    fn finish(self) -> Result<(), Box<dyn std::error::Error>> {
        match self {
            Self::Gzip(writer) => {
                writer.finish()?;
            }
            #[cfg(not(target_os = "wasi"))]
            Self::GzipMt(mut writer) => {
                writer.finish().map_err(io::Error::other)?;
            }
            Self::Bzip2(writer) => {
                writer.finish()?;
            }
            Self::Xz(writer) => {
                writer.finish()?;
            }
            #[cfg(not(target_os = "wasi"))]
            Self::XzMt(writer) => {
                writer.finish()?;
            }
            Self::Zstandard(writer) => {
                writer.finish()?;
            }
            Self::Copy(writer) => writer.sync_all()?,
        }
        Ok(())
    }
}

fn write_tar_lzma(
    output: &Path,
    entries: &[ExportEntry],
    compression_level: u8,
    progress: Option<&dyn Progress>,
) -> Result<(), Box<dyn std::error::Error>> {
    write_tar_lzma_with_append(
        output,
        entries,
        compression_level,
        progress,
        append_tar_entries,
    )
}

fn write_tar_lzma_with_append(
    output: &Path,
    entries: &[ExportEntry],
    compression_level: u8,
    progress: Option<&dyn Progress>,
    append: impl FnOnce(
        &mut tar::Builder<File>,
        &[ExportEntry],
        Option<&dyn Progress>,
    ) -> Result<(), Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let parent = output
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let temporary_tar = tempfile::Builder::new()
        .prefix(".zar-export-tar-")
        .tempfile_in(parent)?;
    {
        let mut archive = tar::Builder::new(temporary_tar.reopen()?);
        append(&mut archive, entries, progress)?;
        archive.into_inner()?;
    }
    let tar_size = temporary_tar.as_file().metadata()?.len();
    let options = lzma_rust2::LzmaOptions::with_preset(u32::from(compression_level));
    let mut encoder =
        lzma_rust2::LzmaWriter::new_use_header(File::create(output)?, &options, Some(tar_size))?;
    let mut tar_file = temporary_tar.reopen()?;
    io::copy(&mut tar_file, &mut encoder)?;
    encoder.finish()?;
    Ok(())
}

fn tar_writer(
    file: File,
    method: ExportCompressionMethod,
    compression_level: u8,
) -> Result<TarWriter, Box<dyn std::error::Error>> {
    match method {
        ExportCompressionMethod::Gzip => Ok(tar_gzip_writer(file, compression_level)?),
        ExportCompressionMethod::Bzip2 => Ok(TarWriter::Bzip2(bzip2::write::BzEncoder::new(
            file,
            bzip2::Compression::new(u32::from(compression_level)),
        ))),
        ExportCompressionMethod::Xz => Ok(tar_xz_writer(file, compression_level)?),
        ExportCompressionMethod::Zstandard => Ok(TarWriter::Zstandard(
            zstd::stream::write::Encoder::new(file, i32::from(compression_level))?,
        )),
        ExportCompressionMethod::Copy => Ok(TarWriter::Copy(file)),
        _ => Err(format!("{} compression is not supported for TAR", method.label()).into()),
    }
}

fn write_tar_with_append(
    writer: TarWriter,
    entries: &[ExportEntry],
    progress: Option<&dyn Progress>,
    append: impl FnOnce(
        &mut tar::Builder<TarWriter>,
        &[ExportEntry],
        Option<&dyn Progress>,
    ) -> Result<(), Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut archive = tar::Builder::new(writer);
    append(&mut archive, entries, progress)?;
    archive.into_inner()?.finish()?;
    Ok(())
}

fn write_tar(
    output: &Path,
    entries: &[ExportEntry],
    method: ExportCompressionMethod,
    compression_level: u8,
    progress: Option<&dyn Progress>,
) -> Result<(), Box<dyn std::error::Error>> {
    let file = File::create(output)?;
    if method == ExportCompressionMethod::Lzma {
        drop(file);
        return write_tar_lzma(output, entries, compression_level, progress);
    }
    let writer = tar_writer(file, method, compression_level)?;
    write_tar_with_append(writer, entries, progress, append_tar_entries)
}

#[cfg(not(target_os = "wasi"))]
fn write_tar_tree(
    output: &Path,
    entries: &[ExportEntry],
    method: ExportCompressionMethod,
    compression_level: u8,
    progress: Option<&dyn Progress>,
) -> Result<(), Box<dyn std::error::Error>> {
    let workers = export_worker_count(entries);
    let file_count = entries.iter().filter(|entry| entry.is_file()).count();
    if workers <= 1 || file_count <= 1 {
        return write_tar(output, entries, method, compression_level, progress);
    }
    let file = File::create(output)?;
    if method == ExportCompressionMethod::Lzma {
        drop(file);
        return with_export_reader_pool(workers, progress, |readers| {
            write_tar_lzma_with_append(
                output,
                entries,
                compression_level,
                progress,
                |archive, entries, _| append_tar_entries_from_pool(archive, entries, readers),
            )
        });
    }
    let writer = tar_writer(file, method, compression_level)?;
    with_export_reader_pool(workers, progress, |readers| {
        write_tar_with_append(writer, entries, progress, |archive, entries, _| {
            append_tar_entries_from_pool(archive, entries, readers)
        })
    })
}

#[cfg(target_os = "wasi")]
fn write_tar_tree(
    output: &Path,
    entries: &[ExportEntry],
    method: ExportCompressionMethod,
    compression_level: u8,
    progress: Option<&dyn Progress>,
) -> Result<(), Box<dyn std::error::Error>> {
    write_tar(output, entries, method, compression_level, progress)
}

#[cfg(not(target_os = "wasi"))]
fn append_tar_entries_from_pool<W: Write>(
    archive: &mut tar::Builder<W>,
    entries: &[ExportEntry],
    readers: &ExportReaderPool<'_>,
) -> Result<(), Box<dyn std::error::Error>> {
    for batch in entries.chunks(readers.workers) {
        let mut pending = Vec::with_capacity(batch.len());
        for entry in batch {
            if readers.progress.is_some_and(Progress::is_cancelled) {
                return Err(
                    io::Error::new(io::ErrorKind::Interrupted, "operation cancelled").into(),
                );
            }
            let reader = if entry.is_file() {
                Some(readers.reader(&entry.source, entry.size)?)
            } else {
                None
            };
            pending.push((entry, reader));
        }
        for (entry, reader) in pending {
            if let Some(reader) = reader {
                append_tar_entry(archive, entry, reader)?;
            } else {
                append_tar_entry(archive, entry, io::empty())?;
            }
        }
    }
    Ok(())
}

#[cfg(not(target_os = "wasi"))]
fn append_tar_entries<W: Write + Send>(
    archive: &mut tar::Builder<W>,
    entries: &[ExportEntry],
    progress: Option<&dyn Progress>,
) -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(not(target_os = "wasi"))]
    {
        let workers = export_worker_count(entries);
        let file_count = entries.iter().filter(|entry| entry.is_file()).count();
        if workers > 1 && file_count > 1 {
            return append_tar_entries_parallel(archive, entries, progress, workers);
        }
    }
    append_tar_entries_sequential(archive, entries, progress)
}

#[cfg(target_os = "wasi")]
fn append_tar_entries<W: Write>(
    archive: &mut tar::Builder<W>,
    entries: &[ExportEntry],
    progress: Option<&dyn Progress>,
) -> Result<(), Box<dyn std::error::Error>> {
    append_tar_entries_sequential(archive, entries, progress)
}

fn append_tar_entries_sequential<W: Write>(
    archive: &mut tar::Builder<W>,
    entries: &[ExportEntry],
    progress: Option<&dyn Progress>,
) -> Result<(), Box<dyn std::error::Error>> {
    for entry in entries {
        if progress.is_some_and(Progress::is_cancelled) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "operation cancelled").into());
        }
        if entry.is_file() {
            let mut source = File::open(&entry.source)?;
            let mut reader = ProgressReader::new(&mut source, progress);
            append_tar_entry(archive, entry, &mut reader)?;
        } else {
            append_tar_entry(archive, entry, io::empty())?;
        }
    }
    Ok(())
}

#[cfg(not(target_os = "wasi"))]
fn append_tar_entries_parallel<W: Write + Send>(
    archive: &mut tar::Builder<W>,
    entries: &[ExportEntry],
    progress: Option<&dyn Progress>,
    workers: usize,
) -> Result<(), Box<dyn std::error::Error>> {
    let pool = worker_pool(workers, "zarlib-export-read", worker_priority())?;
    for batch in entries.chunks(workers) {
        pool.scope(|scope| -> io::Result<()> {
            let mut readers = Vec::with_capacity(batch.len());
            for entry in batch {
                if !entry.is_file() {
                    readers.push(None);
                } else {
                    let (sender, receiver) = mpsc::sync_channel(1);
                    let source = &entry.source;
                    scope.spawn(move |_| {
                        read_export_file_chunks(source, entry.size, progress, sender)
                    });
                    readers.push(Some(receiver));
                }
            }
            for (entry, receiver) in batch.iter().zip(readers) {
                if progress.is_some_and(Progress::is_cancelled) {
                    return Err(io::Error::new(
                        io::ErrorKind::Interrupted,
                        "operation cancelled",
                    ));
                }
                if !entry.is_file() {
                    append_tar_entry(archive, entry, io::empty())?;
                } else {
                    let reader = ExportChunkReader {
                        receiver: receiver
                            .ok_or_else(|| io::Error::other("missing TAR read channel"))?,
                        current: Cursor::new(Vec::new()),
                    };
                    append_tar_entry(archive, entry, reader)?;
                }
            }
            Ok(())
        })?;
    }
    Ok(())
}

#[cfg(not(target_os = "wasi"))]
fn read_export_file_chunks(
    path: &Path,
    size: u64,
    progress: Option<&dyn Progress>,
    sender: SyncSender<io::Result<Vec<u8>>>,
) {
    let result = (|| {
        let mut source = File::open(path)?;
        let mut reader = ProgressReader::new(&mut source, progress);
        let chunk_size = usize::try_from(size).map_or(EXPORT_READ_CHUNK_SIZE, |size| {
            size.clamp(1, EXPORT_READ_CHUNK_SIZE)
        });
        loop {
            let mut chunk = vec![0; chunk_size];
            let length = reader.read(&mut chunk)?;
            if length == 0 {
                break;
            }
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
struct ExportChunkReader {
    receiver: Receiver<io::Result<Vec<u8>>>,
    current: Cursor<Vec<u8>>,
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
struct ExportReadJob<'a> {
    path: PathBuf,
    size: u64,
    progress: Option<&'a dyn Progress>,
    sender: SyncSender<io::Result<Vec<u8>>>,
}

#[cfg(not(target_os = "wasi"))]
struct ExportReaderPool<'a> {
    jobs: SyncSender<ExportReadJob<'a>>,
    progress: Option<&'a dyn Progress>,
    workers: usize,
}

#[cfg(not(target_os = "wasi"))]
impl ExportReaderPool<'_> {
    fn reader(&self, path: &Path, size: u64) -> io::Result<ExportChunkReader> {
        let (sender, receiver) = mpsc::sync_channel(EXPORT_READ_QUEUE_CHUNKS);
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
fn with_export_reader_pool<T>(
    workers: usize,
    progress: Option<&dyn Progress>,
    operation: impl FnOnce(&ExportReaderPool<'_>) -> Result<T, Box<dyn std::error::Error>>,
) -> Result<T, Box<dyn std::error::Error>> {
    let workers = workers.max(1);
    std::thread::scope(|scope| {
        let (sender, receiver) = mpsc::sync_channel::<ExportReadJob<'_>>(EXPORT_READ_MAX_JOBS);
        let receiver = std::sync::Arc::new(std::sync::Mutex::new(receiver));
        for _ in 0..workers {
            let receiver = std::sync::Arc::clone(&receiver);
            scope.spawn(move || {
                loop {
                    let job = receiver
                        .lock()
                        .ok()
                        .and_then(|receiver| receiver.recv().ok());
                    let Some(job) = job else {
                        break;
                    };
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

fn append_tar_entry<W: Write, R: Read>(
    archive: &mut tar::Builder<W>,
    entry: &ExportEntry,
    mut reader: R,
) -> io::Result<()> {
    let mut header = tar::Header::new_gnu();
    header.set_mode(export_mode(entry));
    header.set_mtime(export_mtime(entry));
    match &entry.kind {
        ExportEntryKind::Directory => {
            header.set_entry_type(tar::EntryType::Directory);
            header.set_size(0);
            header.set_cksum();
            archive.append_data(&mut header, &entry.archive_path, io::empty())
        }
        ExportEntryKind::Symlink(target) => {
            header.set_entry_type(tar::EntryType::Symlink);
            header.set_size(0);
            archive.append_link(&mut header, &entry.archive_path, target)
        }
        ExportEntryKind::WindowsReparsePoint {
            tag,
            data,
            is_directory,
        } => {
            header.set_entry_type(if *is_directory {
                tar::EntryType::Directory
            } else {
                tar::EntryType::file()
            });
            header.set_size(0);
            let tag = tag.to_string();
            let data = data
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>();
            archive.append_pax_extensions([
                ("ZAR.reparse_tag", tag.as_bytes()),
                ("ZAR.reparse_data", data.as_bytes()),
            ])?;
            header.set_cksum();
            archive.append_data(&mut header, &entry.archive_path, io::empty())
        }
        ExportEntryKind::NamedPipe => {
            header.set_entry_type(tar::EntryType::fifo());
            header.set_size(0);
            header.set_cksum();
            archive.append_data(&mut header, &entry.archive_path, io::empty())
        }
        ExportEntryKind::UnixSocket => {
            header.set_entry_type(tar::EntryType::file());
            header.set_size(0);
            archive.append_pax_extensions([("SCHILY.filetype", b"socket".as_slice())])?;
            header.set_cksum();
            archive.append_data(&mut header, &entry.archive_path, io::empty())
        }
        ExportEntryKind::Device { kind, major, minor } => {
            header.set_entry_type(match kind {
                DeviceKind::Character => tar::EntryType::character_special(),
                DeviceKind::Block => tar::EntryType::block_special(),
            });
            header.set_size(0);
            header.set_device_major(*major)?;
            header.set_device_minor(*minor)?;
            header.set_cksum();
            archive.append_data(&mut header, &entry.archive_path, io::empty())
        }
        ExportEntryKind::File => {
            header.set_size(entry.size);
            header.set_cksum();
            archive.append_data(&mut header, &entry.archive_path, &mut reader)
        }
    }
}

#[cfg(unix)]
fn export_mode(entry: &ExportEntry) -> u32 {
    let mode = entry.permissions.unwrap_or(entry.mode) & 0o7777;
    if mode == 0 {
        if entry.is_directory { 0o755 } else { 0o644 }
    } else {
        mode
    }
}

fn export_7z_entry(entry: &ExportEntry) -> sevenz_turbo::ArchiveEntry {
    let mut archive_entry = if matches!(entry.kind, ExportEntryKind::Directory) {
        sevenz_turbo::ArchiveEntry::new_directory(&entry.archive_path)
    } else {
        sevenz_turbo::ArchiveEntry::new_file(&entry.archive_path)
    };
    if let Some(date) = entry
        .created
        .and_then(|time| sevenz_turbo::NtTime::try_from(time).ok())
    {
        archive_entry.creation_date = date;
        archive_entry.has_creation_date = true;
    }
    if let Some(date) = entry
        .modified
        .and_then(|time| sevenz_turbo::NtTime::try_from(time).ok())
    {
        archive_entry.last_modified_date = date;
        archive_entry.has_last_modified_date = true;
    }
    if let Some(date) = entry
        .accessed
        .and_then(|time| sevenz_turbo::NtTime::try_from(time).ok())
    {
        archive_entry.access_date = date;
        archive_entry.has_access_date = true;
    }
    {
        const READ_ONLY_ATTRIBUTE: u32 = 0x1;
        const DIRECTORY_ATTRIBUTE: u32 = 0x10;
        const ARCHIVE_ATTRIBUTE: u32 = 0x20;
        const UNIX_MODE_ATTRIBUTE: u32 = 0x8000;
        let mode = entry.unix_mode();
        let mut attributes = entry.windows_attributes();
        if attributes & DIRECTORY_ATTRIBUTE == 0 {
            attributes |= ARCHIVE_ATTRIBUTE;
        }
        if entry
            .permissions
            .is_some_and(|permissions| permissions & 0o222 == 0)
        {
            attributes |= READ_ONLY_ATTRIBUTE;
        }
        archive_entry.has_windows_attributes = true;
        archive_entry.windows_attributes =
            attributes | UNIX_MODE_ATTRIBUTE | ((mode & 0xFFFF) << 16);
    }
    archive_entry.size = entry.output_size(ExportFormat::SevenZip);
    archive_entry
}

#[cfg(not(unix))]
fn export_mode(entry: &ExportEntry) -> u32 {
    if let Some(mode) = entry.permissions {
        mode & 0o7777
    } else if entry.is_directory {
        0o755
    } else {
        0o644
    }
}

fn export_mtime(entry: &ExportEntry) -> u64 {
    entry
        .modified
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |duration| duration.as_secs())
}

struct ProgressWriter<'a, W> {
    inner: W,
    progress: Option<&'a dyn Progress>,
}

impl<W: Write> Write for ProgressWriter<'_, W> {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        if self.progress.is_some_and(Progress::is_cancelled) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "operation cancelled",
            ));
        }
        let written = self.inner.write(buffer)?;
        if written > 0
            && let Some(progress) = self.progress
        {
            progress.advance(written as u64);
        }
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

impl<W: Seek> Seek for ProgressWriter<'_, W> {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.inner.seek(position)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direct_create_outputs_external_formats_without_zar_intermediate() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("source");
        fs::create_dir_all(source.join("nested")).unwrap();
        fs::write(source.join("empty.txt"), []).unwrap();
        fs::write(source.join("nested/hello.txt"), b"direct archive contents").unwrap();
        fs::create_dir(source.join("empty-directory")).unwrap();

        for (extension, method) in [
            ("zip", ExportCompressionMethod::Deflate),
            ("7z", ExportCompressionMethod::Lzma2),
            ("rar", ExportCompressionMethod::Rar),
            ("tar", ExportCompressionMethod::Copy),
            ("tar.gz", ExportCompressionMethod::Gzip),
            ("tar.xz", ExportCompressionMethod::Xz),
        ] {
            let output = directory.path().join(format!("direct.{extension}"));
            create_external_archive_with_progress(
                &output,
                std::slice::from_ref(&source),
                ExternalCreateOptions {
                    compression_method: Some(method),
                    ..Default::default()
                },
                None,
                &FilterSet::default(),
            )
            .unwrap_or_else(|error| panic!("direct .{extension} create failed: {error}"));
            let imported = directory.path().join(format!("roundtrip-{extension}.zar"));
            super::super::create::create_archive(
                imported.to_str().unwrap(),
                std::slice::from_ref(&output),
            )
            .unwrap();
            let contents = super::super::extract::extract_archive_to_memory(
                imported.to_str().unwrap(),
                None,
                None,
                None,
                0,
            )
            .unwrap();
            assert_eq!(
                contents.get("source/nested/hello.txt"),
                Some(&b"direct archive contents".to_vec()),
                "round trip failed for .{extension}"
            );
        }
    }

    #[cfg(not(target_os = "wasi"))]
    #[test]
    fn export_reader_pool_preserves_chunk_boundaries_and_errors() {
        let directory = tempfile::tempdir().unwrap();
        let sizes = [
            0,
            1,
            EXPORT_READ_CHUNK_SIZE - 1,
            EXPORT_READ_CHUNK_SIZE,
            EXPORT_READ_CHUNK_SIZE + 1,
            3 * EXPORT_READ_CHUNK_SIZE + 17,
        ];
        let mut expected = Vec::new();
        for (index, size) in sizes.into_iter().enumerate() {
            let path = directory.path().join(format!("file-{index}"));
            let contents = (0..size)
                .map(|offset| ((offset + index) % 251) as u8)
                .collect::<Vec<_>>();
            fs::write(&path, &contents).unwrap();
            expected.push((path, contents));
        }

        with_export_reader_pool(3, None, |pool| {
            let mut readers = expected
                .iter()
                .map(|(path, contents)| pool.reader(path, contents.len() as u64))
                .collect::<io::Result<Vec<_>>>()?;
            for (reader, (_, contents)) in readers.iter_mut().zip(&expected) {
                let mut actual = Vec::new();
                reader.read_to_end(&mut actual)?;
                assert_eq!(actual.as_slice(), contents.as_slice());
            }

            let mut missing = pool.reader(&directory.path().join("missing"), 1)?;
            let error = missing.read_to_end(&mut Vec::new()).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::NotFound);
            Ok(())
        })
        .unwrap();
    }

    #[cfg(not(target_os = "wasi"))]
    #[test]
    fn direct_tree_pool_preserves_multi_batch_order() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("source");
        fs::create_dir(&source).unwrap();
        let sizes = [
            0,
            1,
            17,
            EXPORT_READ_CHUNK_SIZE - 1,
            EXPORT_READ_CHUNK_SIZE,
            EXPORT_READ_CHUNK_SIZE + 1,
        ];
        let mut expected = Vec::new();
        for index in 0..20 {
            let name = format!("file-{index:02}.bin");
            let size = sizes[index % sizes.len()];
            let contents = (0..size)
                .map(|offset| (index as u8).wrapping_add((offset % 251) as u8))
                .collect::<Vec<_>>();
            fs::write(source.join(&name), &contents).unwrap();
            expected.push((format!("source/{name}"), contents));
        }

        for extension in ["zip", "tar"] {
            let output = directory.path().join(format!("pooled.{extension}"));
            create_external_archive_with_progress(
                &output,
                std::slice::from_ref(&source),
                ExternalCreateOptions::default(),
                None,
                &FilterSet::default(),
            )
            .unwrap();
            let mut actual = Vec::new();
            if extension == "zip" {
                let mut archive = zip::ZipArchive::new(File::open(&output).unwrap()).unwrap();
                for index in 0..archive.len() {
                    let mut entry = archive.by_index(index).unwrap();
                    if entry.is_dir() {
                        continue;
                    }
                    let name = entry.name().unwrap().into_owned();
                    let mut contents = Vec::new();
                    entry.read_to_end(&mut contents).unwrap();
                    actual.push((name, contents));
                }
            } else {
                let mut archive = tar::Archive::new(File::open(&output).unwrap());
                for entry in archive.entries().unwrap() {
                    let mut entry = entry.unwrap();
                    if !entry.header().entry_type().is_file() {
                        continue;
                    }
                    let name = entry.path().unwrap().to_string_lossy().into_owned();
                    let mut contents = Vec::new();
                    entry.read_to_end(&mut contents).unwrap();
                    actual.push((name, contents));
                }
            }
            assert_eq!(actual.as_slice(), expected.as_slice(), ".{extension}");
        }
    }

    #[cfg(not(target_os = "wasi"))]
    #[test]
    fn direct_tree_pool_supports_zip_codecs_and_passwords() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("source");
        fs::create_dir(&source).unwrap();
        fs::write(source.join("a.txt"), b"first direct-tree payload").unwrap();
        fs::write(source.join("b.txt"), b"second direct-tree payload").unwrap();

        for method in [
            ExportCompressionMethod::Deflate64,
            ExportCompressionMethod::Bzip2,
            ExportCompressionMethod::Zstandard,
            ExportCompressionMethod::Xz,
            ExportCompressionMethod::Ppmd,
        ] {
            let output = directory
                .path()
                .join(format!("direct-{}.zip", method.label()));
            create_external_archive_with_progress(
                &output,
                std::slice::from_ref(&source),
                ExternalCreateOptions {
                    compression_method: Some(method),
                    ..Default::default()
                },
                None,
                &FilterSet::default(),
            )
            .unwrap();
            let imported = directory
                .path()
                .join(format!("imported-{}.zar", method.label()));
            super::super::create::create_archive(
                imported.to_str().unwrap(),
                std::slice::from_ref(&output),
            )
            .unwrap();
            let contents = super::super::extract::extract_archive_to_memory(
                imported.to_str().unwrap(),
                None,
                None,
                None,
                0,
            )
            .unwrap();
            assert_eq!(
                contents.get("source/a.txt"),
                Some(&b"first direct-tree payload".to_vec())
            );
            assert_eq!(
                contents.get("source/b.txt"),
                Some(&b"second direct-tree payload".to_vec())
            );
        }

        let password = "direct-tree-secret";
        let protected_zip = directory.path().join("protected.zip");
        create_external_archive_with_progress(
            &protected_zip,
            std::slice::from_ref(&source),
            ExternalCreateOptions {
                password: Some(password),
                ..Default::default()
            },
            None,
            &FilterSet::default(),
        )
        .unwrap();
        let mut zip = zip::ZipArchive::new(File::open(&protected_zip).unwrap()).unwrap();
        let mut entry = zip
            .by_name_decrypt("source/a.txt", password.as_bytes())
            .unwrap();
        let mut contents = Vec::new();
        entry.read_to_end(&mut contents).unwrap();
        assert_eq!(contents, b"first direct-tree payload");

        let protected_7z = directory.path().join("protected.7z");
        create_external_archive_with_progress(
            &protected_7z,
            std::slice::from_ref(&source),
            ExternalCreateOptions {
                password: Some(password),
                ..Default::default()
            },
            None,
            &FilterSet::default(),
        )
        .unwrap();
        let extracted = directory.path().join("protected-7z");
        sevenz_turbo::decompress_file_with_password(
            &protected_7z,
            &extracted,
            sevenz_turbo::Password::from(password),
        )
        .unwrap();
        assert_eq!(
            fs::read(extracted.join("source/b.txt")).unwrap(),
            b"second direct-tree payload"
        );
    }

    #[cfg(not(target_os = "wasi"))]
    #[test]
    fn tar_gzip_worker_budget_is_parallel_but_memory_bounded() {
        assert_eq!(tar_gzip_worker_count_for(0, usize::MAX, 16), 1);
        let workers = tar_gzip_worker_count_for(6, 8 * 1024 * 1024 * 1024, 16);
        assert!(workers > 1);
        assert!(workers <= TAR_XZ_MAX_WORKERS);
        assert_eq!(tar_gzip_worker_count_for(6, 1, 16), 1);
        assert!(tar_gzip_worker_count_for(6, 512 * 1024 * 1024, 16) < 16);
    }

    #[cfg(not(target_os = "wasi"))]
    #[test]
    fn tar_gzip_parallel_members_round_trip() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("source");
        fs::create_dir(&source).unwrap();
        let contents = vec![b'G'; 10 * 1024 * 1024];
        fs::write(source.join("payload.bin"), &contents).unwrap();
        let output = directory.path().join("parallel.tar.gz");
        create_external_archive_with_progress(
            &output,
            std::slice::from_ref(&source),
            ExternalCreateOptions {
                compression_method: Some(ExportCompressionMethod::Gzip),
                ..Default::default()
            },
            None,
            &FilterSet::default(),
        )
        .unwrap();

        let mut decoded = Vec::new();
        flate2::read::MultiGzDecoder::new(File::open(&output).unwrap())
            .read_to_end(&mut decoded)
            .unwrap();
        let mut archive = tar::Archive::new(decoded.as_slice());
        let mut payload = Vec::new();
        archive
            .entries()
            .unwrap()
            .find_map(|entry| {
                let mut entry = entry.unwrap();
                (entry.path().unwrap().as_ref() == Path::new("source/payload.bin"))
                    .then(|| entry.read_to_end(&mut payload).unwrap())
            })
            .expect("payload entry exists");
        assert_eq!(payload, contents);
    }

    #[cfg(not(target_os = "wasi"))]
    #[test]
    fn tar_xz_worker_budget_is_parallel_but_memory_bounded() {
        assert_eq!(tar_xz_worker_count_for(0, usize::MAX, 16), 1);
        let workers = tar_xz_worker_count_for(6, 8 * 1024 * 1024 * 1024, 16);
        assert!(
            workers > 1,
            "TAR.XZ should use multiple workers on a multicore host"
        );
        assert!(workers <= TAR_XZ_MAX_WORKERS);
        assert_eq!(tar_xz_worker_count_for(6, 1, 16), 1);
        assert!(tar_xz_worker_count_for(6, 512 * 1024 * 1024, 16) < 16);
    }

    #[test]
    fn seven_zip_lzma2_budget_is_bounded_and_threaded() {
        let (threads, chunk_size, dictionary_size) =
            seven_zip_thread_budget_for(6, 16, 8 * 1024 * 1024 * 1024);
        assert_eq!(
            threads, 16,
            "level 6 should cap block and finder threads for 16 cores"
        );
        assert_eq!(
            seven_zip_thread_budget_for(5, 16, 8 * 1024 * 1024 * 1024).0,
            16,
            "level 5 should use the same bounded thread budget"
        );
        assert_eq!(
            seven_zip_folder_threads(16 * 1024 * 1024, 5, chunk_size, threads),
            2
        );
        assert_eq!(
            seven_zip_folder_threads(512 * 1024 * 1024, 5, chunk_size, threads),
            16
        );
        assert!(seven_zip_folder_threads(0, 5, chunk_size, threads) >= 1);
        assert!(threads <= SEVEN_Z_MAX_LZMA2_THREADS as u32);
        let (low_memory_threads, _, _) = seven_zip_thread_budget_for(6, 64, 256 * 1024 * 1024);
        assert!(
            low_memory_threads < threads,
            "memory budget must cap LZMA2 workers"
        );
        let (cpu_limited_threads, _, _) = seven_zip_thread_budget_for(6, 8, 8 * 1024 * 1024 * 1024);
        assert_eq!(
            cpu_limited_threads, 16,
            "honor block and finder threads for 8 cores"
        );
        assert!(chunk_size >= u64::from(dictionary_size));
        assert!(dictionary_size as usize <= SEVEN_Z_MAX_LZMA2_DICTIONARY);
        let configuration = seven_zip_compression(ExportCompressionMethod::Lzma2, 6).unwrap();
        assert_eq!(configuration.method, EncoderMethod::LZMA2);
        assert_eq!(
            configuration.options.unwrap().get_lzma_dict_size(),
            dictionary_size
        );
    }

    #[test]
    fn seven_zip_batches_solid_small_files_and_parallelizes_large_files() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("source");
        fs::create_dir(&source).unwrap();
        for index in 0..12 {
            fs::write(
                source.join(format!("small-{index:02}.txt")),
                format!("repeated small-file payload {index}\n").repeat(32),
            )
            .unwrap();
        }
        let nested = source.join("small-dir");
        fs::create_dir(&nested).unwrap();
        for index in 0..4 {
            fs::write(
                nested.join(format!("nested-{index:02}.txt")),
                format!("nested solid content {index}\n").repeat(64),
            )
            .unwrap();
        }
        for index in 0..8 {
            let path = source.join(format!("large-{index:02}.bin"));
            let mut file = File::create(path).unwrap();
            let pattern = [index as u8; 64 * 1024];
            for _ in 0..272 {
                file.write_all(&pattern).unwrap();
            }
        }
        let output = directory.path().join("batched.7z");
        create_external_archive_with_progress(
            &output,
            std::slice::from_ref(&source),
            ExternalCreateOptions::default(),
            None,
            &FilterSet::default(),
        )
        .unwrap();

        let archive =
            sevenz_turbo::ArchiveReader::open(&output, sevenz_turbo::Password::empty()).unwrap();
        let solid_sizes = archive
            .archive()
            .blocks
            .iter()
            .map(|block| block.get_unpack_size())
            .collect::<Vec<_>>();
        assert_eq!(
            solid_sizes.len(),
            1,
            "small files should share one solid folder; all entries fit one solid folder"
        );
        assert!(
            solid_sizes
                .iter()
                .all(|size| *size <= SEVEN_Z_SOLID_FOLDER_SIZE)
        );

        let extracted = directory.path().join("extracted");
        sevenz_turbo::decompress_file(&output, &extracted).unwrap();
        for index in 0..12 {
            assert_eq!(
                fs::read(
                    extracted
                        .join("source")
                        .join(format!("small-{index:02}.txt"))
                )
                .unwrap(),
                fs::read(source.join(format!("small-{index:02}.txt"))).unwrap()
            );
        }
        for index in 0..4 {
            assert_eq!(
                fs::read(
                    extracted
                        .join("source")
                        .join("small-dir")
                        .join(format!("nested-{index:02}.txt"))
                )
                .unwrap(),
                fs::read(nested.join(format!("nested-{index:02}.txt"))).unwrap()
            );
        }
        for index in 0..8 {
            let name = format!("large-{index:02}.bin");
            assert_eq!(
                fs::read(extracted.join("source").join(&name)).unwrap(),
                fs::read(source.join(name)).unwrap()
            );
        }
    }

    #[test]
    fn direct_create_rejects_output_inside_source_and_preserves_existing_output() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("source");
        fs::create_dir(&source).unwrap();
        fs::write(source.join("file.txt"), b"contents").unwrap();
        let nested_output = source.join("inside.zip");
        assert!(
            create_external_archive_with_progress(
                &nested_output,
                std::slice::from_ref(&source),
                ExternalCreateOptions::default(),
                None,
                &FilterSet::default(),
            )
            .unwrap_err()
            .to_string()
            .contains("inside a source directory")
        );

        let output = directory.path().join("existing.zip");
        fs::write(&output, b"preserve me").unwrap();
        assert!(
            create_external_archive_with_progress(
                &output,
                std::slice::from_ref(&source),
                ExternalCreateOptions::default(),
                None,
                &FilterSet::default(),
            )
            .is_err()
        );
        assert_eq!(fs::read(output).unwrap(), b"preserve me");
    }

    #[test]
    fn exported_formats_can_be_imported_without_changing_contents() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("source");
        fs::create_dir_all(source.join("nested")).unwrap();
        fs::write(source.join("empty.txt"), []).unwrap();
        fs::write(source.join("nested/hello.txt"), b"hello export").unwrap();
        fs::create_dir(source.join("empty-directory")).unwrap();
        let archive = directory.path().join("source.zar");
        super::super::create::create_archive(
            archive.to_str().unwrap(),
            std::slice::from_ref(&source),
        )
        .unwrap();
        let original = super::super::extract::extract_archive_to_memory(
            archive.to_str().unwrap(),
            None,
            None,
            None,
            0,
        )
        .unwrap();

        for (extension, method) in [
            ("zip", ExportCompressionMethod::Deflate),
            ("7z", ExportCompressionMethod::Lzma2),
            ("tar.gz", ExportCompressionMethod::Gzip),
            ("tar.xz", ExportCompressionMethod::Xz),
            ("tar.bz2", ExportCompressionMethod::Bzip2),
            ("tar.zst", ExportCompressionMethod::Zstandard),
            ("tar", ExportCompressionMethod::Copy),
            ("tar.lzma", ExportCompressionMethod::Lzma),
        ] {
            let output = directory.path().join(format!("export.{extension}"));
            export_archive_with_progress(
                archive.to_str().unwrap(),
                &output,
                ExportOptions {
                    compression_method: Some(method),
                    ..Default::default()
                },
                &PasswordSet::default(),
                None,
            )
            .unwrap();
            let imported = directory.path().join(format!("roundtrip-{extension}.zar"));
            super::super::create::create_archive(
                imported.to_str().unwrap(),
                std::slice::from_ref(&output),
            )
            .unwrap();
            let actual = super::super::extract::extract_archive_to_memory(
                imported.to_str().unwrap(),
                None,
                None,
                None,
                0,
            )
            .unwrap();
            assert_eq!(actual, original, "round trip failed for .{extension}");
        }
    }

    #[test]
    fn tar_lzma_export_round_trips_using_lzma_suffix() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("source.txt");
        let archive = directory.path().join("source.zar");
        let output = directory.path().join("export.tar.lzma");
        let imported = directory.path().join("imported.zar");
        fs::write(&source, b"TAR LZMA round-trip contents").unwrap();
        super::super::create::create_archive(
            archive.to_str().unwrap(),
            std::slice::from_ref(&source),
        )
        .unwrap();
        export_archive_with_progress(
            archive.to_str().unwrap(),
            &output,
            ExportOptions {
                compression_method: Some(ExportCompressionMethod::Lzma),
                ..Default::default()
            },
            &PasswordSet::default(),
            None,
        )
        .unwrap();
        super::super::create::create_archive(
            imported.to_str().unwrap(),
            std::slice::from_ref(&output),
        )
        .unwrap();
        let contents = super::super::extract::extract_archive_to_memory(
            imported.to_str().unwrap(),
            None,
            None,
            None,
            0,
        )
        .unwrap();
        assert_eq!(
            contents.values().next().unwrap(),
            b"TAR LZMA round-trip contents"
        );
    }

    #[test]
    fn zip_export_supported_codecs_round_trip() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("source.txt");
        let archive = directory.path().join("source.zar");
        fs::write(&source, b"ZIP codec round trip test data. ".repeat(100)).unwrap();
        super::super::create::create_archive(
            archive.to_str().unwrap(),
            std::slice::from_ref(&source),
        )
        .unwrap();

        for method in [
            ExportCompressionMethod::Deflate,
            ExportCompressionMethod::Deflate64,
            ExportCompressionMethod::Bzip2,
            ExportCompressionMethod::Zstandard,
            ExportCompressionMethod::Xz,
            ExportCompressionMethod::Ppmd,
        ] {
            let external = directory
                .path()
                .join(format!("test-{}.zip", method.label()));
            export_archive_with_progress(
                archive.to_str().unwrap(),
                &external,
                ExportOptions {
                    compression_method: Some(method),
                    ..Default::default()
                },
                &PasswordSet::default(),
                None,
            )
            .unwrap_or_else(|error| panic!("{method:?} export failed: {error}"));
            let mut zip = zip::ZipArchive::new(File::open(&external).unwrap()).unwrap();
            let filenames = zip
                .file_names()
                .map(|name| name.unwrap().into_owned())
                .collect::<Vec<_>>();
            let filename = filenames
                .iter()
                .find(|name| name.as_str() == "source.txt")
                .unwrap();
            assert_eq!(
                zip.by_name(filename).unwrap().compression(),
                match method {
                    ExportCompressionMethod::Deflate => zip::CompressionMethod::Deflated,
                    ExportCompressionMethod::Deflate64 => zip::CompressionMethod::Deflate64,
                    ExportCompressionMethod::Bzip2 => zip::CompressionMethod::Bzip2,
                    ExportCompressionMethod::Zstandard => zip::CompressionMethod::Zstd,
                    ExportCompressionMethod::Xz => zip::CompressionMethod::Xz,
                    ExportCompressionMethod::Ppmd => zip::CompressionMethod::Ppmd,
                    _ => unreachable!(),
                }
            );
            drop(zip);
            let imported = directory
                .path()
                .join(format!("imported-{}.zar", method.label()));
            super::super::create::create_archive(
                imported.to_str().unwrap(),
                std::slice::from_ref(&external),
            )
            .unwrap();
            let contents = super::super::extract::extract_archive_to_memory(
                imported.to_str().unwrap(),
                None,
                None,
                None,
                0,
            )
            .unwrap();
            assert_eq!(
                contents.values().next().unwrap(),
                &fs::read(&source).unwrap()
            );
        }
    }

    #[test]
    fn zip_lzma_method_14_imports() {
        let directory = tempfile::tempdir().unwrap();
        let zip_path = directory.path().join("lzma-method-14.zip");
        let imported_zar = directory.path().join("lzma-method-14.zar");
        let contents = b"ZIP LZMA method 14 import fixture";

        let options = lzma_rust2::LzmaOptions::with_preset(1);
        let mut compressed = Vec::new();
        {
            let mut encoder =
                lzma_rust2::LzmaWriter::new_no_header(&mut compressed, &options, true).unwrap();
            encoder.write_all(contents).unwrap();
            encoder.finish().unwrap();
        }
        let mut packed = Vec::new();
        packed.extend_from_slice(&0x0409_u16.to_le_bytes());
        packed.extend_from_slice(&5_u16.to_le_bytes());
        packed.push(options.get_props());
        packed.extend_from_slice(&options.dict_size.to_le_bytes());
        packed.extend_from_slice(&compressed);

        let name = b"lzma.txt";
        let crc = crc32fast::hash(contents);
        let packed_size = u32::try_from(packed.len()).unwrap();
        let unpacked_size = u32::try_from(contents.len()).unwrap();
        let mut file = File::create(&zip_path).unwrap();
        let local = local_file_header(name, 14, crc, packed_size, unpacked_size).unwrap();
        file.write_all(&local).unwrap();
        file.write_all(&packed).unwrap();
        let central_offset = file.stream_position().unwrap();
        let central = central_file_header(
            name,
            14,
            crc,
            packed_size,
            unpacked_size,
            0,
            (0o100644 << 16) | 0x20,
        )
        .unwrap();
        file.write_all(&central).unwrap();
        file.write_all(&0x06054b50_u32.to_le_bytes()).unwrap();
        file.write_all(&0_u16.to_le_bytes()).unwrap();
        file.write_all(&0_u16.to_le_bytes()).unwrap();
        file.write_all(&1_u16.to_le_bytes()).unwrap();
        file.write_all(&1_u16.to_le_bytes()).unwrap();
        file.write_all(&u32::try_from(central.len()).unwrap().to_le_bytes())
            .unwrap();
        file.write_all(&u32::try_from(central_offset).unwrap().to_le_bytes())
            .unwrap();
        file.write_all(&0_u16.to_le_bytes()).unwrap();
        file.sync_all().unwrap();

        super::super::create::create_archive(
            imported_zar.to_str().unwrap(),
            std::slice::from_ref(&zip_path),
        )
        .unwrap();
        let extracted_contents = super::super::extract::extract_archive_to_memory(
            imported_zar.to_str().unwrap(),
            None,
            None,
            None,
            0,
        )
        .unwrap();
        assert_eq!(extracted_contents.values().next().unwrap(), contents);
    }

    #[test]
    fn seven_zip_filters_are_optional_and_round_trip() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("source.txt");
        let archive = directory.path().join("source.zar");
        let output = directory.path().join("filtered.7z");
        fs::write(&source, b"7z filter test content").unwrap();
        super::super::create::create_archive(
            archive.to_str().unwrap(),
            std::slice::from_ref(&source),
        )
        .unwrap();
        for filter in SevenZipFilter::ALL {
            export_archive_with_progress(
                archive.to_str().unwrap(),
                &output,
                ExportOptions {
                    seven_zip_filter: Some(filter),
                    overwrite: true,
                    ..Default::default()
                },
                &PasswordSet::default(),
                None,
            )
            .unwrap_or_else(|error| panic!("{filter:?} filter failed: {error}"));
            let extracted = directory
                .path()
                .join(format!("extracted-{}", filter.label()));
            sevenz_turbo::decompress_file(&output, &extracted).unwrap();
            assert_eq!(
                fs::read(extracted.join("source.txt")).unwrap(),
                b"7z filter test content"
            );
        }
    }

    #[test]
    fn bcj2_filter_rejects_password_encryption() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("source.txt");
        let archive = directory.path().join("source.zar");
        let output = directory.path().join("filtered.7z");
        fs::write(&source, b"BCJ2 filter requires unencrypted 7z output").unwrap();
        super::super::create::create_archive(
            archive.to_str().unwrap(),
            std::slice::from_ref(&source),
        )
        .unwrap();
        let error = export_archive_with_progress(
            archive.to_str().unwrap(),
            &output,
            ExportOptions {
                seven_zip_filter: Some(SevenZipFilter::Bcj2),
                password: Some("secret"),
                ..Default::default()
            },
            &PasswordSet::default(),
            None,
        )
        .unwrap_err();
        assert!(error.to_string().contains("BCJ2 filter cannot be combined"));
        assert!(!output.exists());
    }

    #[test]
    fn exported_formats_preserve_links_reparse_points_and_special_entries() {
        let directory = tempfile::tempdir().unwrap();
        let archive = directory.path().join("special.zar");
        let root = crate::ArchivePath::new("root").unwrap();
        let archive_entry_path =
            |name: &str| crate::ArchivePath::new(format!("root/{name}")).unwrap();
        let reparse_data = crate::windows_reparse::payload_from_target(
            crate::windows_reparse::SYMLINK_TAG,
            "target",
        )
        .unwrap();
        let changes = vec![
            crate::TocChange::PutDirectory { path: root },
            crate::TocChange::PutSymlink {
                path: archive_entry_path("link"),
                target: "target".into(),
            },
            crate::TocChange::PutWindowsReparsePoint {
                path: archive_entry_path("reparse"),
                tag: crate::windows_reparse::SYMLINK_TAG,
                data: reparse_data.clone(),
                is_directory: false,
            },
            crate::TocChange::PutNamedPipe {
                path: archive_entry_path("pipe"),
            },
            crate::TocChange::PutUnixSocket {
                path: archive_entry_path("socket"),
            },
            crate::TocChange::PutDevice {
                path: archive_entry_path("character"),
                kind: DeviceKind::Character,
                major: 1,
                minor: 2,
            },
            crate::TocChange::PutDevice {
                path: archive_entry_path("block"),
                kind: DeviceKind::Block,
                major: 3,
                minor: 4,
            },
        ];
        let mut output = Cursor::new(Vec::new());
        super::super::stream::create_archive_from_readers_with_entries(
            &mut output,
            &mut [],
            &changes,
            &[],
            super::super::common::EncodingOptions::default(),
            None,
        )
        .unwrap();
        fs::write(&archive, output.into_inner()).unwrap();

        let expected = [
            (
                "link",
                TocEntry::Symlink {
                    target: "target".into(),
                },
            ),
            (
                "reparse",
                TocEntry::WindowsReparsePoint {
                    tag: crate::windows_reparse::SYMLINK_TAG,
                    data: reparse_data,
                    is_directory: false,
                },
            ),
            ("pipe", TocEntry::NamedPipe),
            ("socket", TocEntry::UnixSocket),
            (
                "character",
                TocEntry::Device {
                    kind: DeviceKind::Character,
                    major: 1,
                    minor: 2,
                },
            ),
            (
                "block",
                TocEntry::Device {
                    kind: DeviceKind::Block,
                    major: 3,
                    minor: 4,
                },
            ),
        ];
        let mut mount_data = crate::windows_reparse::payload_from_target(
            crate::windows_reparse::MOUNT_POINT_TAG,
            r"C:\\target",
        )
        .unwrap();
        let mount_change = crate::TocChange::PutWindowsReparsePoint {
            path: archive_entry_path("mount"),
            tag: crate::windows_reparse::MOUNT_POINT_TAG,
            data: mount_data.clone(),
            is_directory: true,
        };
        let mut full_changes = changes.clone();
        full_changes.push(mount_change);
        let mut full_archive = Cursor::new(Vec::new());
        super::super::stream::create_archive_from_readers_with_entries(
            &mut full_archive,
            &mut [],
            &full_changes,
            &[],
            super::super::common::EncodingOptions::default(),
            None,
        )
        .unwrap();
        let full_archive_path = directory.path().join("special-full.zar");
        fs::write(&full_archive_path, full_archive.into_inner()).unwrap();
        let mut expected = expected.to_vec();
        expected.push((
            "mount",
            TocEntry::WindowsReparsePoint {
                tag: crate::windows_reparse::MOUNT_POINT_TAG,
                data: std::mem::take(&mut mount_data),
                is_directory: true,
            },
        ));
        for (extension, method) in [
            ("zip", ExportCompressionMethod::Deflate),
            ("7z", ExportCompressionMethod::Lzma2),
            ("tar.gz", ExportCompressionMethod::Gzip),
            ("tar.xz", ExportCompressionMethod::Xz),
            ("tar.bz2", ExportCompressionMethod::Bzip2),
            ("tar.zst", ExportCompressionMethod::Zstandard),
            ("tar", ExportCompressionMethod::Copy),
            ("tar.lzma", ExportCompressionMethod::Lzma),
        ] {
            let external = directory.path().join(format!("special.{extension}"));
            export_archive_with_progress(
                full_archive_path.to_str().unwrap(),
                &external,
                ExportOptions {
                    compression_method: Some(method),
                    ..Default::default()
                },
                &PasswordSet::default(),
                None,
            )
            .unwrap();
            let imported = directory.path().join(format!("roundtrip-{extension}.zar"));
            super::super::create::create_archive(
                imported.to_str().unwrap(),
                std::slice::from_ref(&external),
            )
            .unwrap();
            let actual =
                super::super::list::list_archive(imported.to_str().unwrap(), None, None).unwrap();
            for (name, entry) in &expected {
                let imported_path = archive_entry_path(name);
                assert_eq!(
                    actual.get(&imported_path),
                    Some(entry),
                    "entry {name} did not round trip through .{extension}"
                );
            }
        }
    }

    #[cfg(not(target_os = "wasi"))]
    #[test]
    fn parallel_zip_writer_preserves_entry_order_and_contents() {
        let directory = tempfile::tempdir().unwrap();
        let entries = ["first", "second"].map(|name| {
            let source = directory.path().join(format!("{name}.txt"));
            fs::write(&source, format!("contents for {name}")).unwrap();
            ExportEntry {
                source,
                archive_path: format!("{name}.txt"),
                kind: ExportEntryKind::File,
                payload: None,
                is_directory: false,
                size: 0,
                #[cfg(unix)]
                mode: 0o644,
                permissions: Some(0o644),
                modified: None,
                created: None,
                accessed: None,
            }
        });
        let output = directory.path().join("parallel.zip");

        write_zip_parallel(
            &output,
            &entries,
            6,
            ExportCompressionMethod::Deflate,
            None,
            None,
            2,
        )
        .unwrap();

        let mut archive = zip::ZipArchive::new(File::open(output).unwrap()).unwrap();
        let names = archive
            .file_names()
            .map(|name| name.unwrap().into_owned())
            .collect::<Vec<_>>();
        assert_eq!(names, ["first.txt".to_owned(), "second.txt".to_owned()]);
        for (index, name) in ["first", "second"].iter().enumerate() {
            let mut entry = archive.by_index(index).unwrap();
            let mut contents = String::new();
            entry.read_to_string(&mut contents).unwrap();
            assert_eq!(contents, format!("contents for {name}"));
        }
    }

    #[test]
    fn rar_writer_preserves_contents_times_and_unix_special_entries() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("file.txt");
        fs::write(&source, b"file bytes").unwrap();
        let entry = |source: PathBuf, archive_path: &str, kind, size| {
            let is_directory = matches!(&kind, ExportEntryKind::Directory);
            ExportEntry {
                source,
                archive_path: archive_path.to_owned(),
                kind,
                payload: None,
                is_directory,
                size,
                #[cfg(unix)]
                mode: 0o644,
                permissions: Some(0o644),
                modified: Some(UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000)),
                created: Some(UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_001)),
                accessed: Some(UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_002)),
            }
        };
        let entries = vec![
            entry(source, "file.txt", ExportEntryKind::File, 10),
            entry(PathBuf::new(), "empty", ExportEntryKind::Directory, 0),
            entry(
                PathBuf::new(),
                "link",
                ExportEntryKind::Symlink("file.txt".to_owned()),
                0,
            ),
            entry(PathBuf::new(), "pipe", ExportEntryKind::NamedPipe, 0),
            entry(PathBuf::new(), "socket", ExportEntryKind::UnixSocket, 0),
            entry(
                PathBuf::new(),
                "character",
                ExportEntryKind::Device {
                    kind: DeviceKind::Character,
                    major: 1,
                    minor: 2,
                },
                0,
            ),
            entry(
                PathBuf::new(),
                "block",
                ExportEntryKind::Device {
                    kind: DeviceKind::Block,
                    major: 3,
                    minor: 4,
                },
                0,
            ),
        ];
        let output = directory.path().join("special.rar");
        write_rar(
            &output,
            &entries,
            6,
            ExportCompressionMethod::Rar,
            None,
            None,
        )
        .unwrap();

        let parsed = rars::ArchiveReader::read_owned(fs::read(&output).unwrap()).unwrap();
        let member = parsed
            .members()
            .find(|member| member.meta.name == b"file.txt")
            .unwrap();
        let times = member.times().unwrap();
        assert_eq!(
            times.modified.map(|time| time.unix_seconds()),
            Some(1_600_000_000)
        );
        assert_eq!(
            times.created.map(|time| time.unix_seconds()),
            Some(1_600_000_001)
        );
        assert_eq!(
            times.accessed.map(|time| time.unix_seconds()),
            Some(1_600_000_002)
        );

        let imported = directory.path().join("imported.zar");
        super::super::create::create_archive(
            imported.to_str().unwrap(),
            std::slice::from_ref(&output),
        )
        .unwrap();
        let contents = super::super::extract::extract_archive_to_memory(
            imported.to_str().unwrap(),
            None,
            None,
            None,
            0,
        )
        .unwrap();
        assert_eq!(contents.get("file.txt"), Some(&b"file bytes".to_vec()));
        let toc = super::super::list::list_archive(imported.to_str().unwrap(), None, None).unwrap();
        let path = |name: &str| crate::ArchivePath::new(name).unwrap();
        assert_eq!(
            toc.get(&path("link")),
            Some(&TocEntry::Symlink {
                target: "file.txt".to_owned()
            })
        );
        assert_eq!(toc.get(&path("pipe")), Some(&TocEntry::NamedPipe));
        assert_eq!(toc.get(&path("socket")), Some(&TocEntry::UnixSocket));
        assert_eq!(
            toc.get(&path("character")),
            Some(&TocEntry::Device {
                kind: DeviceKind::Character,
                major: 0,
                minor: 0,
            })
        );
        assert_eq!(
            toc.get(&path("block")),
            Some(&TocEntry::Device {
                kind: DeviceKind::Block,
                major: 0,
                minor: 0,
            })
        );
    }

    #[test]
    fn rar_writer_encrypts_headers_and_rejects_reparse_points() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("file.txt");
        fs::write(&source, b"secret contents").unwrap();
        let entry = ExportEntry {
            source,
            archive_path: "file.txt".to_owned(),
            kind: ExportEntryKind::File,
            payload: None,
            is_directory: false,
            size: 15,
            #[cfg(unix)]
            mode: 0o644,
            permissions: Some(0o644),
            modified: None,
            created: None,
            accessed: None,
        };
        let output = directory.path().join("encrypted.rar");
        write_rar(
            &output,
            std::slice::from_ref(&entry),
            6,
            ExportCompressionMethod::Rar,
            Some("secret"),
            None,
        )
        .unwrap();
        let bytes = fs::read(&output).unwrap();
        assert!(rars::ArchiveReader::read_owned(bytes.clone()).is_err());
        assert!(
            rars::ArchiveReader::read_owned_with_options(
                bytes.clone(),
                rars::ArchiveReadOptions::with_password(b"wrong"),
            )
            .is_err()
        );
        let archive = rars::ArchiveReader::read_owned_with_options(
            bytes,
            rars::ArchiveReadOptions::with_password(b"secret"),
        )
        .unwrap();
        assert_eq!(archive.members().next().unwrap().meta.name, b"file.txt");

        let reparse = ExportEntry {
            kind: ExportEntryKind::WindowsReparsePoint {
                tag: 1,
                data: vec![0xab],
                is_directory: false,
            },
            ..entry
        };
        let rejected = directory.path().join("rejected.rar");
        let error = write_rar(
            &rejected,
            std::slice::from_ref(&reparse),
            6,
            ExportCompressionMethod::Rar,
            None,
            None,
        )
        .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("does not support Windows reparse points")
        );
        assert!(!rejected.exists());
    }

    #[test]
    fn rar_compression_levels_map_to_the_native_scale() {
        let expected = [0, 1, 1, 2, 2, 3, 3, 4, 4, 5];
        for (level, expected) in expected.into_iter().enumerate() {
            assert_eq!(rar_compression_level(level as u8), expected);
        }
        assert_eq!(
            ExportCompressionMethod::default_for(ExportFormat::Rar),
            ExportCompressionMethod::Rar
        );
        assert_eq!(
            ExportCompressionMethod::Rar.output_suffix(ExportFormat::Rar),
            ".rar"
        );
        assert!(ExportFormat::Rar.supports_password());
    }

    #[test]
    fn output_format_is_selected_from_compound_suffix_case_insensitively() {
        assert_eq!(
            ExportFormat::from_path(Path::new("backup.TAR.XZ")).unwrap(),
            ExportFormat::Tar
        );
        assert_eq!(
            ExportFormat::from_path(Path::new("backup.rar")).unwrap(),
            ExportFormat::Rar
        );
    }

    #[test]
    fn export_method_defaults_and_suffixes_are_container_specific() {
        assert_eq!(
            ExportCompressionMethod::default_for(ExportFormat::Zip),
            ExportCompressionMethod::Deflate
        );
        assert_eq!(
            ExportCompressionMethod::default_for(ExportFormat::SevenZip),
            ExportCompressionMethod::Lzma2
        );
        assert_eq!(
            ExportCompressionMethod::default_for(ExportFormat::Tar),
            ExportCompressionMethod::Gzip
        );
        assert!(
            ExportCompressionMethod::Bzip2
                .matches_output_path(ExportFormat::Tar, Path::new("backup.tar.bz2"))
        );
        assert!(
            !ExportCompressionMethod::Xz
                .matches_output_path(ExportFormat::Tar, Path::new("backup.tar.gz"))
        );
        assert_eq!(
            default_compression_for_path(ExportFormat::Tar, Path::new("backup.tar.xz")),
            ExportCompressionMethod::Xz
        );
        assert_eq!(
            default_compression_for_path(ExportFormat::Tar, Path::new("backup.txz")),
            ExportCompressionMethod::Xz
        );
        assert_eq!(
            default_compression_for_path(ExportFormat::Tar, Path::new("backup.tar")),
            ExportCompressionMethod::Copy
        );
    }

    #[test]
    fn export_tar_xz_defaults_to_xz_and_round_trips() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("source.txt");
        let archive = directory.path().join("source.zar");
        let output = directory.path().join("output.tar.xz");
        fs::write(&source, b"default xz export").unwrap();
        super::super::create::create_archive(
            archive.to_str().unwrap(),
            std::slice::from_ref(&source),
        )
        .unwrap();

        export_archive_with_progress(
            archive.to_str().unwrap(),
            &output,
            ExportOptions::default(),
            &PasswordSet::default(),
            None,
        )
        .unwrap();

        let mut decoded = Vec::new();
        lzma_rust2::XzReader::new(File::open(&output).unwrap(), true)
            .read_to_end(&mut decoded)
            .unwrap();
        let mut tar = tar::Archive::new(decoded.as_slice());
        let mut entries = tar.entries().unwrap();
        let mut entry = entries.next().unwrap().unwrap();
        let mut contents = Vec::new();
        entry.read_to_end(&mut contents).unwrap();
        assert_eq!(contents, b"default xz export");
    }

    #[test]
    fn compression_level_boundaries_work_for_every_export_format() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("source.txt");
        let archive = directory.path().join("source.zar");
        fs::write(&source, b"compression levels are selectable").unwrap();
        super::super::create::create_archive(
            archive.to_str().unwrap(),
            std::slice::from_ref(&source),
        )
        .unwrap();

        for (extension, method) in [
            ("zip", ExportCompressionMethod::Deflate),
            ("7z", ExportCompressionMethod::Lzma2),
            ("rar", ExportCompressionMethod::Rar),
            ("tar.gz", ExportCompressionMethod::Gzip),
            ("tar.xz", ExportCompressionMethod::Xz),
        ] {
            for compression_level in [0, 9] {
                let output = directory
                    .path()
                    .join(format!("export-{compression_level}.{extension}"));
                export_archive_with_progress(
                    archive.to_str().unwrap(),
                    &output,
                    ExportOptions {
                        compression_level,
                        compression_method: Some(method),
                        ..Default::default()
                    },
                    &PasswordSet::default(),
                    None,
                )
                .unwrap();
                let imported = directory
                    .path()
                    .join(format!("roundtrip-{compression_level}-{extension}.zar"));
                super::super::create::create_archive(
                    imported.to_str().unwrap(),
                    std::slice::from_ref(&output),
                )
                .unwrap();
                let actual = super::super::extract::extract_archive_to_memory(
                    imported.to_str().unwrap(),
                    None,
                    None,
                    None,
                    0,
                )
                .unwrap();
                assert_eq!(
                    actual.values().next().unwrap(),
                    b"compression levels are selectable",
                    "round trip failed for .{extension} at level {compression_level}"
                );
            }
        }
    }

    #[test]
    fn export_existing_policies_return_outcomes_and_preserve_skipped_files() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("source.txt");
        let archive = directory.path().join("source.zar");
        let output = directory.path().join("output.zip");
        fs::write(&source, b"new contents").unwrap();
        super::super::create::create_archive(
            archive.to_str().unwrap(),
            std::slice::from_ref(&source),
        )
        .unwrap();
        fs::write(&output, b"keep me").unwrap();

        let outcome = export_archive_with_progress_outcome(
            archive.to_str().unwrap(),
            &output,
            ExportOptions {
                existing_policy: ExistingPolicy::Skip,
                ..Default::default()
            },
            &PasswordSet::default(),
            None,
        )
        .unwrap();
        assert_eq!(outcome, ExportOutcome::Skipped);
        assert_eq!(fs::read(&output).unwrap(), b"keep me");

        let outcome = export_archive_with_progress_outcome(
            archive.to_str().unwrap(),
            &output,
            ExportOptions {
                existing_policy: ExistingPolicy::Overwrite,
                ..Default::default()
            },
            &PasswordSet::default(),
            None,
        )
        .unwrap();
        assert_eq!(outcome, ExportOutcome::Exported);
        assert!(zip::ZipArchive::new(File::open(&output).unwrap()).is_ok());

        fs::write(&output, b"keep me").unwrap();
        let error = export_archive_with_progress_outcome(
            archive.to_str().unwrap(),
            &output,
            ExportOptions {
                overwrite: true,
                existing_policy: ExistingPolicy::Skip,
                ..Default::default()
            },
            &PasswordSet::default(),
            None,
        )
        .unwrap_err();
        assert!(error.to_string().contains("cannot be combined"));
        assert_eq!(fs::read(&output).unwrap(), b"keep me");

        let outcome = export_archive_with_progress_outcome(
            archive.to_str().unwrap(),
            &output,
            ExportOptions {
                overwrite: true,
                ..Default::default()
            },
            &PasswordSet::default(),
            None,
        )
        .unwrap();
        assert_eq!(outcome, ExportOutcome::Exported);
        assert!(zip::ZipArchive::new(File::open(&output).unwrap()).is_ok());
    }

    #[test]
    fn export_existing_ask_policy_honors_confirmation_and_interactivity() {
        struct Decide(OverwriteDecision);
        impl Progress for Decide {
            fn message(&self, _: &str) {}
            fn advance(&self, _: u64) {}
            fn is_interactive(&self) -> bool {
                true
            }
            fn confirm_overwrite(
                &self,
                _: &str,
            ) -> Result<OverwriteDecision, Box<dyn std::error::Error>> {
                Ok(self.0)
            }
        }

        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("source.txt");
        let archive = directory.path().join("source.zar");
        let output = directory.path().join("output.zip");
        fs::write(&source, b"new contents").unwrap();
        super::super::create::create_archive(
            archive.to_str().unwrap(),
            std::slice::from_ref(&source),
        )
        .unwrap();

        for (decision, expected) in [
            (OverwriteDecision::No, ExportOutcome::Skipped),
            (OverwriteDecision::Never, ExportOutcome::Skipped),
            (OverwriteDecision::Yes, ExportOutcome::Exported),
            (OverwriteDecision::Always, ExportOutcome::Exported),
        ] {
            fs::write(&output, b"keep me").unwrap();
            let outcome = export_archive_with_progress_outcome(
                archive.to_str().unwrap(),
                &output,
                ExportOptions {
                    existing_policy: ExistingPolicy::Ask,
                    ..Default::default()
                },
                &PasswordSet::default(),
                Some(&Decide(decision)),
            )
            .unwrap();
            assert_eq!(outcome, expected);
            if expected == ExportOutcome::Skipped {
                assert_eq!(fs::read(&output).unwrap(), b"keep me");
            } else {
                assert!(zip::ZipArchive::new(File::open(&output).unwrap()).is_ok());
            }
        }

        fs::write(&output, b"keep me").unwrap();
        let error = export_archive_with_progress_outcome(
            archive.to_str().unwrap(),
            &output,
            ExportOptions {
                existing_policy: ExistingPolicy::Ask,
                ..Default::default()
            },
            &PasswordSet::default(),
            None,
        )
        .unwrap_err();
        assert!(error.to_string().contains("interactive terminal"));
        assert_eq!(fs::read(&output).unwrap(), b"keep me");
    }

    #[test]
    fn export_collision_policies_match_filesystem_case_sensitivity() {
        fn contents(output: &Path, name: &str) -> Option<Vec<u8>> {
            let mut archive = zip::ZipArchive::new(File::open(output).unwrap()).unwrap();
            let mut entry = archive.by_name(name).ok()?;
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            Some(bytes)
        }

        let directory = tempfile::tempdir().unwrap();
        let archive = directory.path().join("collisions.zar");
        let mut old = Cursor::new(b"old".to_vec());
        let mut new = Cursor::new(b"new".to_vec());
        let mut inputs = [
            super::super::stream::StreamInput {
                path: "file.txt",
                reader: &mut old,
            },
            super::super::stream::StreamInput {
                path: "FILE.txt",
                reader: &mut new,
            },
        ];
        let mut encoded = Cursor::new(Vec::new());
        super::super::stream::create_archive_from_readers_with_entries(
            &mut encoded,
            &mut inputs,
            &[],
            &[],
            super::super::common::EncodingOptions::default(),
            None,
        )
        .unwrap();
        fs::write(&archive, encoded.into_inner()).unwrap();
        let case_sensitive = super::super::extract::is_case_sensitive(directory.path()).unwrap();

        for policy in [
            CollisionPolicy::Error,
            CollisionPolicy::First,
            CollisionPolicy::Latest,
            CollisionPolicy::Rename,
        ] {
            let output = directory.path().join(format!("{policy:?}.zip"));
            let result = export_archive_with_progress_outcome(
                archive.to_str().unwrap(),
                &output,
                ExportOptions {
                    collision_policy: policy,
                    ..Default::default()
                },
                &PasswordSet::default(),
                None,
            );
            if case_sensitive {
                assert_eq!(result.unwrap(), ExportOutcome::Exported);
                assert_eq!(contents(&output, "file.txt").unwrap(), b"old");
                assert_eq!(contents(&output, "FILE.txt").unwrap(), b"new");
                continue;
            }
            match policy {
                CollisionPolicy::Error => {
                    assert!(result.is_err());
                    assert!(!output.exists());
                }
                CollisionPolicy::First => {
                    assert_eq!(result.unwrap(), ExportOutcome::Exported);
                    assert_eq!(contents(&output, "file.txt").unwrap(), b"old");
                    assert!(contents(&output, "FILE.txt").is_none());
                }
                CollisionPolicy::Latest => {
                    assert_eq!(result.unwrap(), ExportOutcome::Exported);
                    assert_eq!(contents(&output, "FILE.txt").unwrap(), b"new");
                    assert!(contents(&output, "file.txt").is_none());
                }
                CollisionPolicy::Rename => {
                    assert_eq!(result.unwrap(), ExportOutcome::Exported);
                    assert_eq!(contents(&output, "file.txt").unwrap(), b"old");
                    assert_eq!(contents(&output, "FILE (1).txt").unwrap(), b"new");
                }
                CollisionPolicy::Ask => unreachable!(),
            }
        }
    }

    #[test]
    fn export_existing_policy_rechecks_destination_before_publication() {
        struct Race(PathBuf);
        impl Progress for Race {
            fn message(&self, _: &str) {}
            fn advance(&self, _: u64) {}
            fn start_phase(&self, message: &str, _: u64) {
                if message == "Writing ZIP archive" {
                    fs::write(&self.0, b"raced destination").unwrap();
                }
            }
        }

        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("source.txt");
        let archive = directory.path().join("source.zar");
        let output = directory.path().join("output.zip");
        fs::write(&source, b"new contents").unwrap();
        super::super::create::create_archive(
            archive.to_str().unwrap(),
            std::slice::from_ref(&source),
        )
        .unwrap();

        let outcome = export_archive_with_progress_outcome(
            archive.to_str().unwrap(),
            &output,
            ExportOptions {
                existing_policy: ExistingPolicy::Skip,
                ..Default::default()
            },
            &PasswordSet::default(),
            Some(&Race(output.clone())),
        )
        .unwrap();
        assert_eq!(outcome, ExportOutcome::Skipped);
        assert_eq!(fs::read(&output).unwrap(), b"raced destination");
    }

    #[test]
    fn rar_copy_method_stores_members() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("source.txt");
        let archive = directory.path().join("source.zar");
        let output = directory.path().join("copy.rar");
        fs::write(&source, b"stored without compression").unwrap();
        super::super::create::create_archive(
            archive.to_str().unwrap(),
            std::slice::from_ref(&source),
        )
        .unwrap();
        export_archive_with_progress(
            archive.to_str().unwrap(),
            &output,
            ExportOptions {
                compression_method: Some(ExportCompressionMethod::Copy),
                ..Default::default()
            },
            &PasswordSet::default(),
            None,
        )
        .unwrap();
        let parsed = rars::ArchiveReader::read_owned(fs::read(output).unwrap()).unwrap();
        assert!(parsed.members().next().unwrap().meta.is_stored);
    }

    #[test]
    fn output_password_protects_zip_7z_and_rar_and_is_rejected_for_tar() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("source.txt");
        let second = directory.path().join("second.txt");
        let archive = directory.path().join("source.zar");
        fs::write(&source, b"password-protected output").unwrap();
        fs::write(&second, b"parallel password-protected output").unwrap();
        let sources = [source.clone(), second.clone()];
        super::super::create::create_archive(archive.to_str().unwrap(), &sources).unwrap();
        let password = "export-secret";

        for extension in ["zip", "7z", "rar"] {
            let output = directory.path().join(format!("protected.{extension}"));
            export_archive_with_progress(
                archive.to_str().unwrap(),
                &output,
                ExportOptions {
                    compression_level: 9,
                    compression_method: Some(if extension == "zip" {
                        ExportCompressionMethod::Deflate
                    } else if extension == "7z" {
                        ExportCompressionMethod::Lzma2
                    } else {
                        ExportCompressionMethod::Rar
                    }),
                    password: Some(password),
                    ..Default::default()
                },
                &PasswordSet::default(),
                None,
            )
            .unwrap();

            let extracted = directory.path().join(format!("extracted-{extension}"));
            if extension == "zip" {
                let mut zip = zip::ZipArchive::new(File::open(&output).unwrap()).unwrap();
                for (name, expected) in [
                    ("source.txt", b"password-protected output".as_slice()),
                    (
                        "second.txt",
                        b"parallel password-protected output".as_slice(),
                    ),
                ] {
                    let mut entry = zip.by_name_decrypt(name, password.as_bytes()).unwrap();
                    let mut contents = Vec::new();
                    io::copy(&mut entry, &mut contents).unwrap();
                    assert_eq!(contents, expected);
                }
            } else if extension == "7z" {
                sevenz_turbo::decompress_file_with_password(
                    &output,
                    &extracted,
                    sevenz_turbo::Password::from(password),
                )
                .unwrap();
                assert_eq!(
                    fs::read(extracted.join("source.txt")).unwrap(),
                    b"password-protected output"
                );
                assert_eq!(
                    fs::read(extracted.join("second.txt")).unwrap(),
                    b"parallel password-protected output"
                );
            } else {
                let bytes = fs::read(&output).unwrap();
                assert!(rars::ArchiveReader::read(&bytes).is_err());
                let archive = rars::ArchiveReader::read_with_options(
                    &bytes,
                    rars::ArchiveReadOptions::with_password(password.as_bytes()),
                )
                .unwrap();
                archive.test(Some(password.as_bytes())).unwrap();
                assert!(archive.test(Some(b"wrong")).is_err());
                for (name, expected) in [
                    ("source.txt", b"password-protected output".as_slice()),
                    (
                        "second.txt",
                        b"parallel password-protected output".as_slice(),
                    ),
                ] {
                    let index = archive
                        .members()
                        .position(|member| member.meta.name == name.as_bytes())
                        .unwrap();
                    let contents = archive
                        .read_member_at(index, Some(password.as_bytes()))
                        .unwrap()
                        .unwrap();
                    assert_eq!(contents, expected);
                }
            }
        }

        for (extension, method) in [
            ("tar.gz", ExportCompressionMethod::Gzip),
            ("tar.xz", ExportCompressionMethod::Xz),
        ] {
            let output = directory.path().join(format!("unsupported.{extension}"));
            let error = export_archive_with_progress(
                archive.to_str().unwrap(),
                &output,
                ExportOptions {
                    password: Some(password),
                    compression_method: Some(method),
                    ..Default::default()
                },
                &PasswordSet::default(),
                None,
            )
            .unwrap_err();
            assert!(error.to_string().contains("only for ZIP, 7-Zip, and RAR"));
            assert!(!output.exists());
        }
    }

    #[test]
    fn existing_output_is_preserved_unless_overwrite_is_enabled() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("source.txt");
        let archive = directory.path().join("source.zar");
        let output = directory.path().join("export.zip");
        fs::write(&source, b"new archive contents").unwrap();
        super::super::create::create_archive(
            archive.to_str().unwrap(),
            std::slice::from_ref(&source),
        )
        .unwrap();
        fs::write(&output, b"keep this file").unwrap();

        let error = export_archive_with_progress(
            archive.to_str().unwrap(),
            &output,
            ExportOptions {
                compression_method: Some(ExportCompressionMethod::Deflate),
                ..Default::default()
            },
            &PasswordSet::default(),
            None,
        )
        .unwrap_err();
        assert!(error.to_string().contains("already exists"));
        assert_eq!(fs::read(&output).unwrap(), b"keep this file");

        export_archive_with_progress(
            archive.to_str().unwrap(),
            &output,
            ExportOptions {
                compression_method: Some(ExportCompressionMethod::Deflate),
                overwrite: true,
                ..Default::default()
            },
            &PasswordSet::default(),
            None,
        )
        .unwrap();
        let imported = directory.path().join("overwritten.zar");
        super::super::create::create_archive(
            imported.to_str().unwrap(),
            std::slice::from_ref(&output),
        )
        .unwrap();
        let actual = super::super::extract::extract_archive_to_memory(
            imported.to_str().unwrap(),
            None,
            None,
            None,
            0,
        )
        .unwrap();
        assert_eq!(actual.values().next().unwrap(), b"new archive contents");
    }

    #[test]
    fn format_helpers_cover_each_suffix_and_7z_mapping() {
        for suffix in [
            "tar", "tar.gz", "tgz", "tar.bz2", "tbz2", "tar.xz", "txz", "tar.lzma", "tar.zst",
            "tzst",
        ] {
            assert_eq!(
                ExportFormat::from_path(Path::new(&format!("archive.{suffix}"))).unwrap(),
                ExportFormat::Tar
            );
        }
        assert_eq!(
            ExportFormat::from_path(Path::new("ARCHIVE.ZIP")).unwrap(),
            ExportFormat::Zip
        );
        assert_eq!(
            ExportFormat::from_path(Path::new("ARCHIVE.7Z")).unwrap(),
            ExportFormat::SevenZip
        );
        assert!(ExportFormat::from_path(Path::new(".")).is_err());
        assert!(ExportFormat::from_path(Path::new("archive.unknown")).is_err());

        for method in [
            ExportCompressionMethod::Lzma,
            ExportCompressionMethod::Lzma2,
            ExportCompressionMethod::Ppmd,
            ExportCompressionMethod::Bzip2,
            ExportCompressionMethod::Brotli,
            ExportCompressionMethod::Lz4,
            ExportCompressionMethod::Zstandard,
            ExportCompressionMethod::Deflate,
            ExportCompressionMethod::Copy,
        ] {
            seven_zip_compression(method, 3).unwrap();
        }
        assert!(seven_zip_compression(ExportCompressionMethod::Deflate64, 3).is_err());
        assert!(seven_zip_compression(ExportCompressionMethod::Gzip, 3).is_err());

        assert_eq!(ExportCompressionMethod::Deflate64.label(), "Deflate64");
        assert_eq!(ExportCompressionMethod::Bzip2.label(), "BZip2");
        assert_eq!(ExportCompressionMethod::Zstandard.label(), "Zstandard");
        assert_eq!(ExportCompressionMethod::Xz.label(), "XZ");
        assert_eq!(ExportCompressionMethod::Ppmd.label(), "PPMd");
        assert_eq!(ExportCompressionMethod::Lzma.label(), "LZMA");
        assert_eq!(ExportCompressionMethod::Lzma2.label(), "LZMA2");
        assert_eq!(ExportCompressionMethod::Brotli.label(), "Brotli");
        assert_eq!(ExportCompressionMethod::Lz4.label(), "LZ4");
        assert_eq!(ExportCompressionMethod::Copy.label(), "Copy");
        assert_eq!(ExportCompressionMethod::Gzip.label(), "Gzip");
    }

    #[test]
    fn export_entry_attributes_and_embedded_payloads_are_consistent() {
        let base = |kind, is_directory, permissions| ExportEntry {
            source: PathBuf::new(),
            archive_path: "entry".to_owned(),
            kind,
            payload: None,
            is_directory,
            size: 0,
            #[cfg(unix)]
            mode: 0,
            permissions,
            modified: None,
            created: None,
            accessed: None,
        };

        let symlink = base(ExportEntryKind::Symlink("target".to_owned()), false, None);
        assert_eq!(
            ExportEntry::embedded_data(&symlink.kind).unwrap(),
            Some(b"target".to_vec())
        );
        assert_eq!(symlink.unix_mode() & 0o170000, 0o120000);
        let pipe = base(ExportEntryKind::NamedPipe, false, None);
        assert_eq!(
            ExportEntry::embedded_data(&pipe.kind).unwrap(),
            Some(Vec::new())
        );
        assert_eq!(pipe.unix_mode() & 0o170000, 0o010000);
        let socket = base(ExportEntryKind::UnixSocket, false, None);
        assert_eq!(socket.unix_mode() & 0o170000, 0o140000);
        let character = base(
            ExportEntryKind::Device {
                kind: DeviceKind::Character,
                major: 1,
                minor: 2,
            },
            false,
            None,
        );
        assert_eq!(character.unix_mode() & 0o170000, 0o020000);
        assert_eq!(
            ExportEntry::embedded_data(&character.kind).unwrap(),
            Some([1_u32.to_le_bytes(), 2_u32.to_le_bytes()].concat())
        );
        let block = base(
            ExportEntryKind::Device {
                kind: DeviceKind::Block,
                major: 3,
                minor: 4,
            },
            false,
            None,
        );
        assert_eq!(block.unix_mode() & 0o170000, 0o060000);
        let directory = base(ExportEntryKind::Directory, true, Some(0o750));
        assert_eq!(directory.unix_mode(), 0o040750);
        let reparse = base(
            ExportEntryKind::WindowsReparsePoint {
                tag: 7,
                data: vec![1, 2],
                is_directory: true,
            },
            false,
            None,
        );
        assert_eq!(reparse.windows_attributes() & 0x410, 0x410);
        assert_eq!(reparse.unix_mode() & 0o170000, 0o100000);
        assert!(ExportEntry::embedded_data(&reparse.kind).unwrap().is_some());
        assert_eq!(
            ExportCompressionMethod::Deflate.output_suffix(ExportFormat::Zip),
            ".zip"
        );
        assert_eq!(
            ExportCompressionMethod::Copy.output_suffix(ExportFormat::Tar),
            ".tar"
        );
        assert_eq!(
            ExportCompressionMethod::Lzma.output_suffix(ExportFormat::Tar),
            ".tar.lzma"
        );
        assert_eq!(
            ExportCompressionMethod::Bzip2.output_suffix(ExportFormat::Tar),
            ".tar.bz2"
        );
        assert_eq!(
            ExportCompressionMethod::Zstandard.output_suffix(ExportFormat::Tar),
            ".tar.zst"
        );
        assert!(
            !ExportCompressionMethod::Lzma
                .matches_output_path(ExportFormat::Tar, Path::new("wrong.tar.gz"))
        );
        assert!(
            ExportCompressionMethod::Gzip
                .matches_output_path(ExportFormat::Tar, Path::new("upper.TGZ"))
        );
    }

    #[test]
    fn export_validation_rejects_unsupported_options_before_writing() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("source.txt");
        let archive = directory.path().join("source.zar");
        fs::write(&source, b"contents").unwrap();
        super::super::create::create_archive(
            archive.to_str().unwrap(),
            std::slice::from_ref(&source),
        )
        .unwrap();
        let options = |output: &Path, options: ExportOptions<'_>| {
            export_archive_with_progress(
                archive.to_str().unwrap(),
                output,
                options,
                &PasswordSet::default(),
                None,
            )
            .unwrap_err()
            .to_string()
        };

        assert!(options(Path::new("bad.unknown"), ExportOptions::default()).contains("filename"));
        let bad_zip = directory.path().join("bad.zip");
        let wrong_zip = directory.path().join("wrong.zip");
        let wrong_tar = directory.path().join("wrong.tar.gz");
        assert!(
            options(
                &bad_zip,
                ExportOptions {
                    compression_level: 10,
                    ..Default::default()
                }
            )
            .contains("between 0 and 9")
        );
        assert!(
            options(
                &wrong_zip,
                ExportOptions {
                    compression_method: Some(ExportCompressionMethod::Gzip),
                    ..Default::default()
                }
            )
            .contains("not supported")
        );
        assert!(
            options(
                &wrong_tar,
                ExportOptions {
                    compression_method: Some(ExportCompressionMethod::Xz),
                    ..Default::default()
                }
            )
            .contains("suffix")
        );
        assert!(
            options(
                &wrong_zip,
                ExportOptions {
                    seven_zip_filter: Some(SevenZipFilter::Delta),
                    ..Default::default()
                }
            )
            .contains("only valid for 7z")
        );
        assert!(
            options(
                &wrong_zip,
                ExportOptions {
                    password: Some(""),
                    ..Default::default()
                }
            )
            .contains("must not be empty")
        );
        assert!(
            options(
                &wrong_zip,
                ExportOptions {
                    password: Some("secret"),
                    compression_method: Some(ExportCompressionMethod::Deflate64),
                    ..Default::default()
                }
            )
            .contains("does not support password")
        );
        assert!(validate_export_paths(archive.to_str().unwrap(), &archive).is_err());
        assert!(validate_export_paths(archive.to_str().unwrap(), directory.path()).is_err());
        assert!(
            validate_export_paths(
                archive.to_str().unwrap(),
                &directory.path().join("absent/output.zip"),
            )
            .is_err()
        );
    }

    #[test]
    fn entry_readers_and_7z_metadata_preserve_payload_and_attributes() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("contents");
        fs::write(&source, b"file bytes").unwrap();
        let entry = ExportEntry {
            source: source.clone(),
            archive_path: "file".to_owned(),
            kind: ExportEntryKind::File,
            payload: None,
            is_directory: false,
            size: 10,
            #[cfg(unix)]
            mode: 0o644,
            permissions: Some(0o444),
            modified: Some(UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000)),
            created: Some(UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_001)),
            accessed: Some(UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_002)),
        };
        assert!(entry.is_file());
        assert_eq!(entry.output_size(ExportFormat::Zip), 10);
        assert_eq!(entry.zip_data_with_progress(None).unwrap(), b"file bytes");
        let zip_options = entry.zip_options(6, ExportCompressionMethod::Deflate);
        let _ = zip_options;
        assert_ne!(entry.zip_external_attributes(), 0);
        assert_eq!(entry.windows_attributes() & 0x20, 0x20);
        let archive_entry = export_7z_entry(&entry);
        assert!(archive_entry.has_creation_date);
        assert!(archive_entry.has_last_modified_date);
        assert!(archive_entry.has_access_date);
        assert!(archive_entry.windows_attributes & 0x1 != 0);

        let payload = ExportEntry {
            payload: Some(b"embedded".to_vec()),
            ..entry
        };
        assert_eq!(payload.zip_data_with_progress(None).unwrap(), b"embedded");
        assert_eq!(
            ExportEntry {
                kind: ExportEntryKind::Symlink("target".to_owned()),
                payload: Some(b"embedded".to_vec()),
                source: payload.source.clone(),
                archive_path: payload.archive_path.clone(),
                is_directory: payload.is_directory,
                size: payload.size,
                #[cfg(unix)]
                mode: payload.mode,
                permissions: payload.permissions,
                modified: payload.modified,
                created: payload.created,
                accessed: payload.accessed,
            }
            .output_size(ExportFormat::SevenZip),
            8
        );
        let unix_epoch = ExportEntry {
            modified: Some(UNIX_EPOCH - std::time::Duration::from_secs(1)),
            ..payload
        };
        assert_eq!(export_mtime(&unix_epoch), 0);
    }

    #[cfg(not(target_os = "wasi"))]
    #[test]
    fn parallel_tar_writer_preserves_file_order_and_data() {
        let directory = tempfile::tempdir().unwrap();
        let entries = ["one", "two"].map(|name| {
            let source = directory.path().join(name);
            fs::write(&source, format!("contents-{name}")).unwrap();
            ExportEntry {
                source,
                archive_path: format!("{name}.txt"),
                kind: ExportEntryKind::File,
                payload: None,
                is_directory: false,
                size: 10 + name.len() as u64,
                #[cfg(unix)]
                mode: 0o644,
                permissions: Some(0o644),
                modified: None,
                created: None,
                accessed: None,
            }
        });
        let output = tempfile::tempfile().unwrap();
        let mut builder = tar::Builder::new(output);
        append_tar_entries_parallel(&mut builder, &entries, None, 2).unwrap();
        let mut output = builder.into_inner().unwrap();
        output.seek(SeekFrom::Start(0)).unwrap();
        let mut archive = tar::Archive::new(output);
        let found = archive
            .entries()
            .unwrap()
            .map(|entry| {
                let mut entry = entry.unwrap();
                let path = entry.path().unwrap().to_string_lossy().into_owned();
                let mut contents = Vec::new();
                entry.read_to_end(&mut contents).unwrap();
                while contents.last() == Some(&0) {
                    contents.pop();
                }
                (path, contents)
            })
            .collect::<Vec<_>>();
        assert_eq!(
            found,
            [
                ("one.txt".to_owned(), b"contents-one".to_vec()),
                ("two.txt".to_owned(), b"contents-two".to_vec()),
            ]
        );
    }

    #[test]
    fn zip_tar_and_rar_writers_honor_cancellation_and_tar_finishes_formats() {
        struct Cancelled;
        impl Progress for Cancelled {
            fn message(&self, _: &str) {}
            fn advance(&self, _: u64) {}
            fn is_cancelled(&self) -> bool {
                true
            }
        }

        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("source");
        fs::write(&source, b"data").unwrap();
        let entry = ExportEntry {
            source: source.clone(),
            archive_path: "source".to_owned(),
            kind: ExportEntryKind::File,
            payload: None,
            is_directory: false,
            size: 4,
            #[cfg(unix)]
            mode: 0o644,
            permissions: Some(0o644),
            modified: None,
            created: None,
            accessed: None,
        };
        let output = directory.path().join("cancelled.zip");
        assert!(
            write_zip_sequential(
                &output,
                std::slice::from_ref(&entry),
                6,
                ExportCompressionMethod::Deflate,
                None,
                Some(&Cancelled),
            )
            .unwrap_err()
            .to_string()
            .contains("cancelled")
        );
        assert!(
            write_tar(
                &directory.path().join("cancelled.tar"),
                std::slice::from_ref(&entry),
                ExportCompressionMethod::Copy,
                3,
                Some(&Cancelled),
            )
            .is_err()
        );
        let cancelled_rar = directory.path().join("cancelled.rar");
        assert!(
            write_rar(
                &cancelled_rar,
                std::slice::from_ref(&entry),
                6,
                ExportCompressionMethod::Rar,
                None,
                Some(&Cancelled),
            )
            .unwrap_err()
            .to_string()
            .contains("cancelled")
        );
        assert!(!cancelled_rar.exists());

        for method in [
            ExportCompressionMethod::Gzip,
            ExportCompressionMethod::Bzip2,
            ExportCompressionMethod::Xz,
            ExportCompressionMethod::Zstandard,
            ExportCompressionMethod::Copy,
            ExportCompressionMethod::Lzma,
        ] {
            let output = directory.path().join(
                method
                    .output_suffix(ExportFormat::Tar)
                    .trim_start_matches('.'),
            );
            write_tar(&output, std::slice::from_ref(&entry), method, 1, None).unwrap();
            assert!(fs::metadata(output).unwrap().len() > 0);
        }
    }

    #[test]
    fn tar_entry_writer_preserves_all_supported_types_and_defaults() {
        let mut builder = tar::Builder::new(Vec::new());
        let entry = |archive_path: &str, kind, payload| {
            let is_directory = matches!(kind, ExportEntryKind::Directory);
            ExportEntry {
                source: PathBuf::new(),
                archive_path: archive_path.to_owned(),
                kind,
                payload,
                is_directory,
                size: 0,
                #[cfg(unix)]
                mode: 0,
                permissions: None,
                modified: None,
                created: None,
                accessed: None,
            }
        };
        let entries = [
            entry("dir", ExportEntryKind::Directory, None),
            entry("link", ExportEntryKind::Symlink("target".to_owned()), None),
            entry(
                "reparse",
                ExportEntryKind::WindowsReparsePoint {
                    tag: 1,
                    data: vec![0xab],
                    is_directory: false,
                },
                None,
            ),
            entry("pipe", ExportEntryKind::NamedPipe, None),
            entry("socket", ExportEntryKind::UnixSocket, None),
            entry(
                "device",
                ExportEntryKind::Device {
                    kind: DeviceKind::Character,
                    major: 1,
                    minor: 2,
                },
                None,
            ),
        ];
        for item in &entries {
            append_tar_entry(&mut builder, item, io::empty()).unwrap();
        }
        let mut archive = tar::Archive::new(Cursor::new(builder.into_inner().unwrap()));
        let entries = archive
            .entries()
            .unwrap()
            .map(|entry| {
                let entry = entry.unwrap();
                let name = entry.path().unwrap().to_string_lossy().into_owned();
                let kind = entry.header().entry_type();
                (name, kind)
            })
            .collect::<Vec<_>>();
        assert_eq!(entries.len(), 6);
        assert!(
            entries
                .iter()
                .any(|(name, kind)| name == "dir" && kind.is_dir())
        );
        assert!(
            entries
                .iter()
                .any(|(name, kind)| name == "link" && kind.is_symlink())
        );
        assert!(
            entries
                .iter()
                .any(|(name, kind)| name == "pipe" && kind.is_fifo())
        );
        assert!(
            entries
                .iter()
                .any(|(name, kind)| name == "device" && kind.is_character_special())
        );
        assert_eq!(
            export_mode(&entry("default", ExportEntryKind::File, None)),
            0o644
        );
        assert_eq!(
            export_mode(&entry("default-dir", ExportEntryKind::Directory, None)),
            0o755
        );
        assert_eq!(
            export_mtime(&entry("no-time", ExportEntryKind::File, None)),
            0
        );
        assert!(
            entry("file", ExportEntryKind::File, None)
                .zip_data_with_progress(None)
                .is_err()
        );
    }

    #[test]
    fn progress_wrappers_forward_io_and_stop_when_cancelled() {
        use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

        struct Callback {
            cancelled: AtomicBool,
            advanced: AtomicU64,
        }
        impl Progress for Callback {
            fn message(&self, _: &str) {}
            fn advance(&self, amount: u64) {
                self.advanced.fetch_add(amount, Ordering::Relaxed);
            }
            fn is_cancelled(&self) -> bool {
                self.cancelled.load(Ordering::Relaxed)
            }
        }

        let callback = Callback {
            cancelled: AtomicBool::new(false),
            advanced: AtomicU64::new(0),
        };
        let mut inner = Cursor::new(Vec::new());
        {
            let mut writer = ProgressWriter {
                inner: &mut inner,
                progress: Some(&callback),
            };
            writer.write_all(b"bytes").unwrap();
            writer.flush().unwrap();
            writer.seek(SeekFrom::Start(0)).unwrap();
        }
        assert_eq!(inner.into_inner(), b"bytes");
        assert_eq!(callback.advanced.load(Ordering::Relaxed), 5);

        callback.cancelled.store(true, Ordering::Relaxed);
        let mut writer = ProgressWriter {
            inner: Vec::new(),
            progress: Some(&callback),
        };
        assert_eq!(
            writer.write(b"nope").unwrap_err().kind(),
            io::ErrorKind::Interrupted
        );
        assert!(writer.flush().is_ok());

        callback.cancelled.store(false, Ordering::Relaxed);
        let mut source = Cursor::new(b"read bytes".to_vec());
        let mut reader = ProgressReader::new(&mut source, Some(&callback));
        let mut bytes = [0; 4];
        assert_eq!(reader.read(&mut bytes).unwrap(), 4);
        assert_eq!(&bytes, b"read");
        assert_eq!(reader.seek(SeekFrom::Start(5)).unwrap(), 5);
        assert_eq!(callback.advanced.load(Ordering::Relaxed), 9);
    }

    #[test]
    fn parallel_zip_writer_handles_directories_payloads_and_missing_inputs() {
        let directory = tempfile::tempdir().unwrap();
        let file_path = directory.path().join("file");
        fs::write(&file_path, b"file data").unwrap();
        let entries = [
            ExportEntry {
                source: file_path.clone(),
                archive_path: "dir".to_owned(),
                kind: ExportEntryKind::Directory,
                payload: None,
                is_directory: true,
                size: 0,
                #[cfg(unix)]
                mode: 0o755,
                permissions: Some(0o755),
                modified: None,
                created: None,
                accessed: None,
            },
            ExportEntry {
                source: file_path,
                archive_path: "file".to_owned(),
                kind: ExportEntryKind::File,
                payload: Some(b"inline".to_vec()),
                is_directory: false,
                size: 6,
                #[cfg(unix)]
                mode: 0o644,
                permissions: Some(0o644),
                modified: None,
                created: None,
                accessed: None,
            },
        ];
        let output = directory.path().join("parallel.zip");
        write_zip_parallel(
            &output,
            &entries,
            6,
            ExportCompressionMethod::Deflate,
            None,
            None,
            2,
        )
        .unwrap();
        let archive = zip::ZipArchive::new(File::open(output).unwrap()).unwrap();
        assert_eq!(archive.file_names().count(), 2);

        let missing = ExportEntry {
            source: directory.path().join("missing"),
            archive_path: "missing".to_owned(),
            kind: ExportEntryKind::File,
            payload: None,
            is_directory: false,
            size: 1,
            #[cfg(unix)]
            mode: 0o644,
            permissions: None,
            modified: None,
            created: None,
            accessed: None,
        };
        assert!(
            write_zip_entry_spool(
                &directory.path().join("missing-spool"),
                &missing,
                zip_file_options(6, ExportCompressionMethod::Deflate),
                ExportCompressionMethod::Deflate,
                None,
                None,
            )
            .is_err()
        );
    }
}
