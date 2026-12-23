use crate::{
    ArchivePath, CommitHeader, CommitValidationLimits, ContainerHeader, ContentAead, DEK_SIZE,
    EncryptionDescriptor, EncryptionScope, EntryMetadata, HEADER_OFFSET_SIZE, HeaderFrame,
    MetadataType, ValidatedCommit, ValidatedHeader, unwrap_dek_with_password_zeroizing,
};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use sysinfo::System;
use zeroize::Zeroizing;

/// Default extensions whose new data blocks are stored without compression.
pub const SKIP_COMPRESS_EXTENSIONS: [&str; 21] = [
    "gz", "tgz", "bz2", "tbz2", "lzo", "lz4", "lzma", "z", "snappy", "zip", "7z", "rar", "jpg",
    "jpeg", "png", "gif", "mpg", "mpeg", "avi", "mp3", "zar",
];

pub(crate) const COMMIT_CREATED_KEY: &str = "zar.created_unix_millis";
pub(crate) const COMMIT_USER_KEY: &str = "zar.user";

pub(crate) fn commit_metadata(
    username: Option<&str>,
) -> Result<HashMap<String, MetadataType>, Box<dyn std::error::Error>> {
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| format!("system clock is before Unix epoch: {error}"))?
        .as_millis();
    let millis = i64::try_from(millis).map_err(|_| "commit timestamp is out of range")?;
    let mut metadata = HashMap::from([(COMMIT_CREATED_KEY.to_owned(), MetadataType::I64(millis))]);
    if let Some(username) = username {
        metadata.insert(
            COMMIT_USER_KEY.to_owned(),
            MetadataType::String(username.to_owned()),
        );
    }
    Ok(metadata)
}

pub(crate) fn current_username() -> Result<String, Box<dyn std::error::Error>> {
    let username = std::env::var("USER").or_else(|_| std::env::var("USERNAME"))?;
    if username.is_empty() {
        return Err("current OS username is empty".into());
    }
    Ok(username)
}

pub fn format_unix_millis(millis: i64) -> String {
    let seconds = millis.div_euclid(1_000);
    let days = seconds.div_euclid(86_400);
    let day_seconds = seconds.rem_euclid(86_400);
    let shifted_days = days + 719_468;
    let era = if shifted_days >= 0 {
        shifted_days
    } else {
        shifted_days - 146_096
    } / 146_097;
    let day_of_era = shifted_days - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = month_prime + if month_prime < 10 { 3 } else { -9 };
    year += i64::from(month <= 2);
    let hour = day_seconds / 3_600;
    let minute = day_seconds % 3_600 / 60;
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02} UTC")
}

/// Checks the extension against `ZARLIB_SKIP_COMPRESS_EXTENSIONS`, if set, or
/// against [`SKIP_COMPRESS_EXTENSIONS`] otherwise.
///
/// The override is a comma-separated list with optional leading dots and ASCII
/// whitespace. Matching is ASCII case-insensitive; an empty override matches
/// no extensions.
pub fn should_skip_compression(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            if let Some(extensions) = std::env::var_os("ZARLIB_SKIP_COMPRESS_EXTENSIONS") {
                extensions
                    .as_encoded_bytes()
                    .split(|byte| *byte == b',')
                    .map(|entry| entry.trim_ascii())
                    .map(|entry| entry.strip_prefix(b".").unwrap_or(entry))
                    .any(|entry| {
                        !entry.is_empty() && extension.as_bytes().eq_ignore_ascii_case(entry)
                    })
            } else {
                SKIP_COMPRESS_EXTENSIONS
                    .iter()
                    .any(|known| extension.eq_ignore_ascii_case(known))
            }
        })
}

/// Error raised when strict input scanning rejects unsupported file types.
#[derive(Debug)]
pub struct StrictModeWarning;

impl std::fmt::Display for StrictModeWarning {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("strict mode rejected an unsupported input type")
    }
}

impl std::error::Error for StrictModeWarning {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateReport {
    pub warnings: Vec<String>,
    pub block_size: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InputSummary {
    pub files: u64,
    pub empty_files: u64,
    pub tiny_files: u64,
    pub small_files: u64,
    pub big_files: u64,
    pub directories: u64,
    pub symlinks: u64,
    pub named_pipes: u64,
    pub devices: u64,
    pub other_special: u64,
    pub total_bytes: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OverwriteDecision {
    Yes,
    No,
    Always,
    Never,
}

/// Callback receiving progress events while an archive operation runs.
pub trait Progress: Send + Sync {
    fn message(&self, message: &str);
    fn advance(&self, amount: u64);
    fn is_cancelled(&self) -> bool {
        false
    }
    /// Set the operation's estimated total work in bytes.
    fn set_total(&self, _total: u64) {}
    fn start_phase(&self, message: &str, total: u64) {
        self.message(message);
        self.set_total(total);
    }
    fn reset_phase(&self, message: &str, total: u64) {
        self.message(message);
        self.set_total(total);
    }
    fn add_summary(&self, _summary: &InputSummary) {}
    fn extract_summary(&self, summary: &InputSummary) {
        self.add_summary(summary);
    }
    fn is_interactive(&self) -> bool {
        false
    }
    /// Report a warning; the default writes it to standard error.
    fn warning(&self, message: &str) {
        eprintln!("{message}");
    }
    fn confirm_overwrite(
        &self,
        prompt: &str,
    ) -> Result<OverwriteDecision, Box<dyn std::error::Error>> {
        self.confirm(prompt).map(|overwrite| {
            if overwrite {
                OverwriteDecision::Yes
            } else {
                OverwriteDecision::No
            }
        })
    }
    fn confirm(&self, _prompt: &str) -> Result<bool, Box<dyn std::error::Error>> {
        Err("interactive confirmation is unavailable".into())
    }
}

/// Reports bytes read and checks cooperative cancellation at reader I/O boundaries.
///
/// Reads can revisit the same bytes, so advances are I/O volume, not unique
/// archive bytes. CPU-bound work between reads is not interruptible.
pub struct ProgressReader<'a, R> {
    reader: &'a mut R,
    progress: Option<&'a dyn Progress>,
}

impl<'a, R> ProgressReader<'a, R> {
    pub fn new(reader: &'a mut R, progress: Option<&'a dyn Progress>) -> Self {
        Self { reader, progress }
    }

    pub fn check_cancelled(&self) -> std::io::Result<()> {
        if self.progress.is_some_and(Progress::is_cancelled) {
            return Err(std::io::Error::other("operation cancelled"));
        }
        Ok(())
    }
}

impl<R: std::io::Read> std::io::Read for ProgressReader<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.check_cancelled()?;
        let count = self.reader.read(buf)?;
        if count > 0
            && let Some(progress) = self.progress
        {
            progress.advance(count as u64);
        }
        self.check_cancelled()?;
        Ok(count)
    }
}

impl<R: std::io::Seek> std::io::Seek for ProgressReader<'_, R> {
    fn seek(&mut self, position: std::io::SeekFrom) -> std::io::Result<u64> {
        self.check_cancelled()?;
        let result = self.reader.seek(position)?;
        self.check_cancelled()?;
        Ok(result)
    }
}

#[derive(Clone, Copy)]
pub struct ProgressReporter<'a>(pub Option<&'a dyn Progress>);

impl<'a> ProgressReporter<'a> {
    pub fn new(callback: Option<&'a dyn Progress>) -> Self {
        Self(callback)
    }

    pub fn inc(&self, amount: u64) {
        if let Some(progress) = self.0 {
            progress.advance(amount);
        }
    }

    pub fn set_total(&self, total: u64) {
        if let Some(progress) = self.0 {
            progress.set_total(total);
        }
    }

    pub fn start_phase(&self, message: &str, total: u64) {
        if let Some(progress) = self.0 {
            progress.start_phase(message, total);
        }
    }

    pub fn reset_phase(&self, message: &str, total: u64) {
        if let Some(progress) = self.0 {
            progress.reset_phase(message, total);
        }
    }

    pub fn input_summary(&self, summary: &InputSummary) {
        if let Some(progress) = self.0 {
            progress.add_summary(summary);
        }
    }

    pub fn extraction_summary(&self, summary: &InputSummary) {
        if let Some(progress) = self.0 {
            progress.extract_summary(summary);
        }
    }

    pub fn set_message(&self, message: impl Into<String>) {
        if let Some(progress) = self.0 {
            progress.message(&message.into());
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.is_some_and(|progress| progress.is_cancelled())
    }

    pub fn check_cancelled(&self) -> io::Result<()> {
        if self.is_cancelled() {
            Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "operation cancelled",
            ))
        } else {
            Ok(())
        }
    }
}

pub(crate) const COPY_BUFFER_SIZE: usize = 128 * 1024;

pub(crate) fn copy_interruptibly<R: Read + ?Sized, W: Write + ?Sized>(
    reader: &mut R,
    writer: &mut W,
    progress: &ProgressReporter<'_>,
) -> io::Result<u64> {
    let mut buffer = vec![0; COPY_BUFFER_SIZE];
    copy_interruptibly_with_buffer(reader, writer, progress, &mut buffer)
}

pub(crate) fn copy_interruptibly_with_buffer<R: Read + ?Sized, W: Write + ?Sized>(
    reader: &mut R,
    writer: &mut W,
    progress: &ProgressReporter<'_>,
    buffer: &mut [u8],
) -> io::Result<u64> {
    if buffer.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "copy buffer must not be empty",
        ));
    }
    let mut copied = 0_u64;
    loop {
        progress.check_cancelled()?;
        let count = reader.read(buffer)?;
        if count == 0 {
            return Ok(copied);
        }
        writer.write_all(&buffer[..count])?;
        copied = copied
            .checked_add(count as u64)
            .ok_or_else(|| io::Error::other("copied data size overflow"))?;
    }
}

pub const CREATE_BLOCK_SIZE: usize = 8 * 1024 * 1024;
pub const AUTO_MIN_BLOCK_SIZE: usize = 1024 * 1024;
pub const MIN_CREATE_BLOCK_SIZE: usize = 64 * 1024;
pub const MAX_CREATE_BLOCK_SIZE: usize = 32 * 1024 * 1024;
pub const DEFAULT_MEMORY_BUDGET_PERCENT: usize = 50;
pub const COMPRESSION_WORKSPACE_MULTIPLIER: usize = 2;
pub const QUEUED_OUTPUT_MULTIPLIER: usize = 2;
pub const FIXED_WORKER_OVERHEAD: usize = 1024 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EncodingOptions {
    pub block_size: usize,
    pub compression_level: i32,
}

impl Default for EncodingOptions {
    fn default() -> Self {
        Self {
            block_size: CREATE_BLOCK_SIZE,
            compression_level: 3,
        }
    }
}

/// Builds a commit header while compressing its logical header only once.
/// Encrypted headers still require a second AEAD pass because the final
/// commit-header size is authenticated as AAD.
pub(crate) fn build_header_frame(
    commit_id: [u8; 4],
    data_section_size: u64,
    header_bytes: &[u8],
    descriptor_bytes: Vec<u8>,
    compression_level: i32,
    encryption: Option<(&[u8; DEK_SIZE], EncryptionScope)>,
) -> Result<(HeaderFrame, CommitHeader), Box<dyn std::error::Error>> {
    let header_encrypted = encryption.is_some_and(|(_, scope)| {
        matches!(
            scope,
            EncryptionScope::Header | EncryptionScope::HeaderAndData
        )
    });
    let compressed = if header_encrypted {
        Some(crate::frames::compress_header(
            header_bytes,
            compression_level,
        )?)
    } else {
        None
    };
    let provisional = CommitHeader::new(0, commit_id, data_section_size, 0)?;
    let staged = match (encryption, compressed.as_deref()) {
        (Some((key, _)), Some(compressed)) => HeaderFrame::from_compressed_encrypted(
            provisional,
            compressed,
            descriptor_bytes.clone(),
            key,
            header_bytes.len(),
        )?,
        _ => HeaderFrame::from_uncompressed(
            provisional,
            header_bytes,
            descriptor_bytes.clone(),
            compression_level,
        )?,
    };
    let header_size = u32::try_from(staged.encoded_size()?)?;
    let commit_header = CommitHeader::new(0, commit_id, data_section_size, header_size)?;
    let header = match (encryption, compressed.as_deref()) {
        (Some((key, _)), Some(compressed)) => HeaderFrame::from_compressed_encrypted(
            commit_header.clone(),
            compressed,
            descriptor_bytes,
            key,
            header_bytes.len(),
        )?,
        _ => staged.with_commit_header_unencrypted(commit_header.clone())?,
    };
    Ok((header, commit_header))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EncodingBudget {
    pub block_size: usize,
    pub workers: usize,
    pub budget_bytes: usize,
    pub estimated_bytes: usize,
    pub warning: bool,
}

pub fn estimate_worker_memory(block_size: usize) -> usize {
    block_size
        .saturating_mul(1 + COMPRESSION_WORKSPACE_MULTIPLIER + QUEUED_OUTPUT_MULTIPLIER)
        .saturating_add(FIXED_WORKER_OVERHEAD)
}

pub fn select_compression_workers(
    block_size: usize,
    available_memory: usize,
    requested_workers: usize,
) -> usize {
    let budget_bytes = available_memory.saturating_mul(DEFAULT_MEMORY_BUDGET_PERCENT) / 100;
    let per_worker_bytes = estimate_worker_memory(block_size).max(1);
    let memory_limited_workers = (budget_bytes / per_worker_bytes).max(1);
    requested_workers.max(1).min(memory_limited_workers)
}

pub fn select_automatic_encoding(
    available_memory: usize,
    requested_workers: usize,
) -> EncodingBudget {
    let budget_bytes = available_memory.saturating_mul(DEFAULT_MEMORY_BUDGET_PERCENT) / 100;
    let requested_workers = requested_workers.max(1);
    let mut workers =
        requested_workers.min((budget_bytes / estimate_worker_memory(AUTO_MIN_BLOCK_SIZE)).max(1));

    loop {
        let per_worker_budget = budget_bytes / workers;
        let affordable = per_worker_budget.saturating_sub(FIXED_WORKER_OVERHEAD)
            / (1 + COMPRESSION_WORKSPACE_MULTIPLIER + QUEUED_OUTPUT_MULTIPLIER);
        if affordable >= AUTO_MIN_BLOCK_SIZE {
            let block_size =
                affordable.min(CREATE_BLOCK_SIZE) / AUTO_MIN_BLOCK_SIZE * AUTO_MIN_BLOCK_SIZE;
            let estimated_bytes = estimate_worker_memory(block_size).saturating_mul(workers);
            return EncodingBudget {
                block_size,
                workers,
                budget_bytes,
                estimated_bytes,
                warning: false,
            };
        }
        if workers == 1 {
            let estimated_bytes = estimate_worker_memory(AUTO_MIN_BLOCK_SIZE);
            return EncodingBudget {
                block_size: AUTO_MIN_BLOCK_SIZE,
                workers: 1,
                budget_bytes,
                estimated_bytes,
                warning: estimated_bytes > budget_bytes,
            };
        }
        workers -= 1;
    }
}

pub fn available_memory_bytes() -> usize {
    static CACHED: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *CACHED.get_or_init(|| {
        if let Ok(mut system) = System::new() {
            system.refresh_memory();
            usize::try_from(system.available_memory()).unwrap_or(usize::MAX)
        } else {
            usize::MAX
        }
    })
}

/// Process-wide overrides for archive worker configuration.
///
/// `None` leaves the corresponding environment variable in effect.
/// A priority of zero keeps the inherited worker priority. Positive priority
/// offsets lower it, just as with `ZARLIB_CPU_PRIORITY`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WorkerOverrides {
    pub cpu_priority: Option<u32>,
    pub max_cpu_count: Option<isize>,
}

static WORKER_OVERRIDES: std::sync::RwLock<WorkerOverrides> =
    std::sync::RwLock::new(WorkerOverrides {
        cpu_priority: None,
        max_cpu_count: None,
    });

/// Changes worker overrides for subsequently configured workers.
///
/// Existing worker pools are not resized or reprioritized. This does not
/// modify the process environment.
pub fn set_worker_overrides(overrides: WorkerOverrides) {
    *WORKER_OVERRIDES
        .write()
        .expect("worker overrides lock poisoned") = overrides;
}

pub(super) fn worker_overrides() -> WorkerOverrides {
    *WORKER_OVERRIDES
        .read()
        .expect("worker overrides lock poisoned")
}

fn requested_worker_count(available: usize, count: isize) -> usize {
    match count {
        0 => available,
        count if count > 0 => count as usize,
        count => available.saturating_sub(count.unsigned_abs()).max(1),
    }
}

/// Returns the requested worker count, accounting for `ZARLIB_MAX_CPU_COUNT`
/// and any process-wide override.
///
/// Unset or zero uses the available parallelism, positive values specify the
/// count, and negative values reserve that many available cores (at least one
/// worker is retained). Invalid values produce a warning and use the default.
pub fn available_compression_workers() -> usize {
    let available = std::thread::available_parallelism().map_or(1, usize::from);
    if let Some(count) = worker_overrides().max_cpu_count {
        return requested_worker_count(available, count);
    }
    match std::env::var("ZARLIB_MAX_CPU_COUNT") {
        Err(std::env::VarError::NotPresent) => available,
        Ok(value) => match value.parse::<isize>() {
            Ok(count) => requested_worker_count(available, count),
            Err(_) => {
                eprintln!("warning: invalid ZARLIB_MAX_CPU_COUNT {value:?}; using available cores");
                available
            }
        },
        Err(std::env::VarError::NotUnicode(value)) => {
            eprintln!("warning: invalid ZARLIB_MAX_CPU_COUNT {value:?}; using available cores");
            available
        }
    }
}

pub fn compression_worker_count(block_size: usize) -> usize {
    #[cfg(target_os = "wasi")]
    let _ = super::worker_priority::worker_priority();
    select_compression_workers(
        block_size,
        available_memory_bytes(),
        available_compression_workers(),
    )
}

pub fn resolve_encoding_options(options: &mut EncodingOptions) -> Option<String> {
    if options.block_size != 0 {
        return None;
    }
    let budget =
        select_automatic_encoding(available_memory_bytes(), available_compression_workers());
    options.block_size = budget.block_size;
    budget.warning.then(|| {
        format!(
            "warning: automatic block size requires an estimated {} bytes, exceeding the {}-byte memory budget",
            budget.estimated_bytes, budget.budget_bytes
        )
    })
}

pub fn parse_block_size(value: &str) -> Result<usize, Box<dyn std::error::Error>> {
    if value == "auto" {
        return Ok(0);
    }
    let (digits, multiplier) = match value.as_bytes().last().copied() {
        Some(b'k' | b'K') => (&value[..value.len() - 1], 1024_usize),
        Some(b'm' | b'M') => (&value[..value.len() - 1], 1024 * 1024),
        _ => (value, 1),
    };
    let size = digits
        .parse::<usize>()
        .map_err(|_| format!("invalid block size `{value}`"))?
        .checked_mul(multiplier)
        .ok_or_else(|| format!("invalid block size `{value}`: value is too large"))?;
    if !(MIN_CREATE_BLOCK_SIZE..=MAX_CREATE_BLOCK_SIZE).contains(&size) {
        return Err(format!(
            "invalid block size `{value}`: choose {MIN_CREATE_BLOCK_SIZE} bytes through {MAX_CREATE_BLOCK_SIZE} bytes"
        )
        .into());
    }
    Ok(size)
}

pub fn parse_compression_level(value: &str) -> Result<i32, Box<dyn std::error::Error>> {
    let level = value
        .parse::<i32>()
        .map_err(|_| format!("invalid compression level `{value}`"))?;
    if !(-7..=22).contains(&level) {
        return Err("invalid compression level: choose a value from -7 through 22".into());
    }
    Ok(level)
}

pub static TEMP_FILE_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn unique_temp_file_id() -> Result<u64, getrandom::Error> {
    let mut id = [0; 8];
    getrandom::fill(&mut id)?;
    Ok(u64::from_ne_bytes(id))
}

pub struct TemporaryFiles(pub Vec<PathBuf>);

impl Drop for TemporaryFiles {
    fn drop(&mut self) {
        for path in &self.0 {
            let _ = std::fs::remove_file(path);
        }
    }
}

pub fn scan_input_summary(
    paths: &[PathBuf],
    cwd: &Path,
) -> Result<InputSummary, Box<dyn std::error::Error>> {
    fn walk(path: &Path, summary: &mut InputSummary) -> Result<(), Box<dyn std::error::Error>> {
        let metadata = std::fs::symlink_metadata(path)?;
        let file_type = metadata.file_type();
        if file_type.is_symlink() {
            summary.symlinks += 1;
        } else if metadata.is_dir() {
            if path.parent().is_some() {
                summary.directories += 1;
            }
            for child in std::fs::read_dir(path)? {
                walk(&child?.path(), summary)?;
            }
        } else if metadata.is_file() {
            summary.files += 1;
            summary.total_bytes = summary
                .total_bytes
                .checked_add(metadata.len())
                .ok_or("input size estimate overflow")?;
            if metadata.len() == 0 {
                summary.empty_files += 1;
            } else if metadata.len() <= 8 {
                summary.tiny_files += 1;
            } else if metadata.len() < 8 * 1024 * 1024 {
                summary.small_files += 1;
            } else {
                summary.big_files += 1;
            }
        } else {
            #[cfg(unix)]
            {
                use std::os::unix::fs::FileTypeExt;
                if file_type.is_socket() {
                    summary.other_special += 1;
                } else if file_type.is_fifo() {
                    summary.named_pipes += 1;
                } else if file_type.is_char_device() || file_type.is_block_device() {
                    summary.devices += 1;
                } else {
                    summary.other_special += 1;
                }
            }
            #[cfg(not(unix))]
            {
                summary.other_special += 1;
            }
        }
        Ok(())
    }
    let mut summary = InputSummary::default();
    for input in paths {
        let source = if input.is_absolute() {
            input.clone()
        } else {
            cwd.join(input)
        };
        walk(&source, &mut summary)?;
    }
    Ok(summary)
}

#[cfg(unix)]
pub fn platform_identifier() -> &'static str {
    "unix"
}

#[cfg(windows)]
pub fn platform_identifier() -> &'static str {
    "windows"
}

#[cfg(not(any(unix, windows)))]
pub fn platform_identifier() -> &'static str {
    "other"
}

pub fn modified_unix_millis(metadata: &std::fs::Metadata) -> Option<i64> {
    system_time_unix_millis(metadata.modified().ok()?)
}

pub fn created_unix_millis(metadata: &std::fs::Metadata) -> Option<i64> {
    system_time_unix_millis(metadata.created().ok()?)
}

pub fn accessed_unix_millis(metadata: &std::fs::Metadata) -> Option<i64> {
    system_time_unix_millis(metadata.accessed().ok()?)
}

#[cfg(feature = "foreign-archives")]
pub(crate) fn unix_millis_to_system_time(millis: i64) -> Option<std::time::SystemTime> {
    let duration = std::time::Duration::from_millis(millis.unsigned_abs());
    if millis >= 0 {
        std::time::UNIX_EPOCH.checked_add(duration)
    } else {
        std::time::UNIX_EPOCH.checked_sub(duration)
    }
}

pub(crate) fn system_time_unix_millis(time: std::time::SystemTime) -> Option<i64> {
    let millis = match time.duration_since(std::time::UNIX_EPOCH) {
        Ok(duration) => i128::try_from(duration.as_millis()).ok()?,
        Err(error) => -(error.duration().as_millis() as i128),
    };
    i64::try_from(millis).ok()
}

/// Drops unrequested timestamps and omits records that carry no data.
pub fn finalize_entry_metadata(
    mut entries: Vec<EntryMetadata>,
    save_modification_time: bool,
    save_creation_time: bool,
    save_access_time: bool,
) -> Vec<EntryMetadata> {
    if !save_modification_time {
        for entry in &mut entries {
            entry.modified_unix_millis = None;
        }
    }
    if !save_creation_time {
        for entry in &mut entries {
            entry.created_unix_millis = None;
        }
    }
    if !save_access_time {
        for entry in &mut entries {
            entry.accessed_unix_millis = None;
        }
    }
    entries.retain(|entry| {
        entry.owner.is_some()
            || entry.owner_name.is_some()
            || entry.group.is_some()
            || entry.group_name.is_some()
            || entry.permissions.is_some()
            || entry.modified_unix_millis.is_some()
            || entry.created_unix_millis.is_some()
            || entry.accessed_unix_millis.is_some()
    });
    entries
}

pub fn require_creation_times(entries: &[EntryMetadata]) -> Result<(), Box<dyn std::error::Error>> {
    if let Some(entry) = entries
        .iter()
        .find(|entry| entry.created_unix_millis.is_none())
    {
        return Err(format!("creation time unavailable for {}", entry.path).into());
    }
    Ok(())
}

pub fn require_access_times(entries: &[EntryMetadata]) -> Result<(), Box<dyn std::error::Error>> {
    if let Some(entry) = entries
        .iter()
        .find(|entry| entry.accessed_unix_millis.is_none())
    {
        return Err(format!("access time unavailable for {}", entry.path).into());
    }
    Ok(())
}

pub fn entry_date_metadata(
    path: &ArchivePath,
    modified_unix_millis: Option<i64>,
    created_unix_millis: Option<i64>,
    accessed_unix_millis: Option<i64>,
) -> EntryMetadata {
    EntryMetadata {
        path: path.clone(),
        platform: platform_identifier().to_owned(),
        owner: None,
        owner_name: None,
        group: None,
        group_name: None,
        permissions: None,
        modified_unix_millis,
        created_unix_millis,
        accessed_unix_millis,
    }
}

#[cfg(unix)]
pub fn capture_entry_metadata(
    path: &ArchivePath,
    metadata: &std::fs::Metadata,
    save_metadata: bool,
) -> Result<EntryMetadata, Box<dyn std::error::Error>> {
    use std::os::unix::fs::MetadataExt;
    Ok(EntryMetadata {
        path: path.clone(),
        platform: platform_identifier().to_owned(),
        owner: save_metadata.then(|| metadata.uid()),
        owner_name: None,
        group: save_metadata.then(|| metadata.gid()),
        group_name: None,
        permissions: save_metadata.then(|| metadata.mode() & 0o7777),
        modified_unix_millis: modified_unix_millis(metadata),
        created_unix_millis: created_unix_millis(metadata),
        accessed_unix_millis: accessed_unix_millis(metadata),
    })
}

#[cfg(windows)]
pub fn capture_entry_metadata(
    path: &ArchivePath,
    metadata: &std::fs::Metadata,
    save_metadata: bool,
) -> Result<EntryMetadata, Box<dyn std::error::Error>> {
    Ok(EntryMetadata {
        path: path.clone(),
        platform: platform_identifier().to_owned(),
        owner: None,
        owner_name: None,
        group: None,
        group_name: None,
        permissions: save_metadata.then(|| u32::from(metadata.permissions().readonly())),
        modified_unix_millis: modified_unix_millis(metadata),
        created_unix_millis: created_unix_millis(metadata),
        accessed_unix_millis: accessed_unix_millis(metadata),
    })
}

#[cfg(not(any(unix, windows)))]
pub fn capture_entry_metadata(
    path: &ArchivePath,
    metadata: &std::fs::Metadata,
    save_metadata: bool,
) -> Result<EntryMetadata, Box<dyn std::error::Error>> {
    if save_metadata {
        return Err("metadata preservation is unsupported on this platform".into());
    }
    Ok(entry_date_metadata(
        path,
        modified_unix_millis(metadata),
        created_unix_millis(metadata),
        accessed_unix_millis(metadata),
    ))
}

pub fn push_unique_path(
    path: ArchivePath,
    seen_paths: &mut std::collections::BTreeSet<ArchivePath>,
) -> Result<(), Box<dyn std::error::Error>> {
    if !seen_paths.insert(path.clone()) {
        return Err(format!("duplicate archive path: {path}").into());
    }
    Ok(())
}

pub fn commit_id(value: u32) -> [u8; 4] {
    value.to_le_bytes()
}

pub fn parse_commit_id(value: &str) -> Result<[u8; 4], Box<dyn std::error::Error>> {
    if value.len() != 8 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("commit ID must contain exactly 8 hexadecimal digits".into());
    }
    Ok(u32::from_str_radix(value, 16)?.to_le_bytes())
}

pub fn next_commit_id(archive: &Path) -> Result<[u8; 4], Box<dyn std::error::Error>> {
    let mut file = File::open(archive)?;
    let limits = CommitValidationLimits::default();
    let first_header_offset = read_first_header_offset(&mut file)?;
    let mut highest_id = 0_u32;
    let mut header_offset = first_header_offset;
    while header_offset != 0 {
        let (commit_header, _, next_header_offset) =
            read_commit_at_offset(&mut file, header_offset, limits)?;
        highest_id = highest_id.max(u32::from_le_bytes(commit_header.commit_id));
        header_offset = next_header_offset;
    }
    Ok(highest_id
        .checked_add(1)
        .ok_or("commit ID counter exhausted")?
        .to_le_bytes())
}

pub fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        output.push(HEX[(byte >> 4) as usize] as char);
        output.push(HEX[(byte & 0x0f) as usize] as char);
    }
    output
}

pub fn skip_exact(file: &mut File, mut remaining: u64) -> io::Result<()> {
    let mut buffer = [0_u8; 8192];
    while remaining > 0 {
        let chunk = remaining.min(buffer.len() as u64) as usize;
        file.read_exact(&mut buffer[..chunk])?;
        remaining -= chunk as u64;
    }
    Ok(())
}

pub fn read_first_header_offset(file: &mut File) -> Result<u64, Box<dyn std::error::Error>> {
    read_first_header_offset_from_reader(file)
}

pub(crate) fn read_first_header_offset_from_reader(
    file: &mut impl Read,
) -> Result<u64, Box<dyn std::error::Error>> {
    let container = ContainerHeader::read_from(file)?;
    Ok(container.first_header_offset)
}

pub fn read_commit_at_offset(
    file: &mut File,
    header_offset: u64,
    limits: CommitValidationLimits,
) -> Result<(CommitHeader, u64, u64), Box<dyn std::error::Error>> {
    read_commit_at_offset_from_reader(file, header_offset, limits)
}

pub(crate) fn read_commit_at_offset_from_reader(
    file: &mut (impl Read + Seek),
    header_offset: u64,
    limits: CommitValidationLimits,
) -> Result<(CommitHeader, u64, u64), Box<dyn std::error::Error>> {
    if header_offset == 0 {
        return Err("invalid header offset: 0".into());
    }
    file.seek(SeekFrom::Start(header_offset))?;
    let header_frame = HeaderFrame::read_from(file, limits.max_frame_payload_size)?;
    let commit_header = header_frame.commit_header.clone();
    let data_start = header_offset
        .checked_sub(commit_header.data_section_size)
        .ok_or("data section offset underflow")?;
    let next_offset_pos = data_start
        .checked_sub(HEADER_OFFSET_SIZE)
        .ok_or("next_header_offset position underflow")?;
    file.seek(SeekFrom::Start(next_offset_pos))?;
    let mut next_offset_bytes = [0u8; 8];
    file.read_exact(&mut next_offset_bytes)?;
    let next_header_offset = u64::from_le_bytes(next_offset_bytes);
    file.seek(SeekFrom::Start(data_start))?;
    Ok((commit_header, data_start, next_header_offset))
}

pub fn find_last_commit(
    file: &mut File,
    limits: CommitValidationLimits,
) -> Result<(u64, CommitHeader), Box<dyn std::error::Error>> {
    let file_len = file.metadata()?.len();
    if file_len < crate::CONTAINER_HEADER_SIZE + HEADER_OFFSET_SIZE {
        return Err("archive is too small to contain a commit".into());
    }
    let this_offset_pos = file_len - HEADER_OFFSET_SIZE;
    file.seek(SeekFrom::Start(this_offset_pos))?;
    let mut bytes = [0u8; 8];
    file.read_exact(&mut bytes)?;
    let header_offset = u64::from_le_bytes(bytes);
    if header_offset == 0 || header_offset >= file_len {
        return Err("archive has no valid last commit".into());
    }
    file.seek(SeekFrom::Start(header_offset))?;
    let header_frame = HeaderFrame::read_from(file, limits.max_frame_payload_size)?;
    Ok((header_offset, header_frame.commit_header))
}

#[derive(Clone, Copy)]
pub(crate) struct ReusableEmptyTail {
    pub commit_id: [u8; 4],
    pub link_position: u64,
    pub incoming_link_position: u64,
    pub is_root: bool,
}

pub(crate) fn find_reusable_empty_tail(
    archive_path: &Path,
    passwords: &PasswordSet,
) -> Result<Option<ReusableEmptyTail>, Box<dyn std::error::Error>> {
    let mut file = File::open(archive_path)?;
    let limits = CommitValidationLimits::default();
    let first_header_offset = read_first_header_offset(&mut file)?;
    if first_header_offset == 0 {
        return Ok(None);
    }
    let (header_offset, commit_header) = find_last_commit(&mut file, limits)?;
    let mut incoming_link_position = 4;
    let mut current_offset = first_header_offset;
    while current_offset != header_offset {
        let (_, data_start, next_header_offset) =
            read_commit_at_offset(&mut file, current_offset, limits)?;
        if next_header_offset == 0 {
            return Err("last archive commit is not reachable from the container header".into());
        }
        incoming_link_position = data_start
            .checked_sub(HEADER_OFFSET_SIZE)
            .ok_or("previous commit offset underflow")?;
        current_offset = next_header_offset;
    }
    let (validated_header, data_start, next_header_offset) =
        read_commit_at_offset(&mut file, header_offset, limits)?;
    if validated_header.commit_id != commit_header.commit_id || next_header_offset != 0 {
        return Err("last archive commit changed while checking for reuse".into());
    }
    if commit_header.data_section_size != 0 {
        return Ok(None);
    }
    let (validated, _) =
        read_commit_with_passwords(&mut file, commit_header.clone(), limits, passwords)?;
    let Some(header) = validated.logical_header else {
        return Ok(None);
    };
    if !header.changes.is_empty()
        || !header.entry_metadata.is_empty()
        || header
            .metadata
            .keys()
            .any(|key| key != COMMIT_CREATED_KEY && key != COMMIT_USER_KEY)
    {
        return Ok(None);
    }
    let link_position = data_start
        .checked_sub(HEADER_OFFSET_SIZE)
        .ok_or("last commit offset underflow")?;
    Ok(Some(ReusableEmptyTail {
        commit_id: commit_header.commit_id,
        link_position,
        incoming_link_position,
        is_root: first_header_offset == header_offset,
    }))
}

pub fn ensure_archive_unencrypted(archive_path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let mut file = File::open(archive_path)?;
    let limits = CommitValidationLimits::default();
    let first_header_offset = read_first_header_offset(&mut file)?;
    let mut header_offset = first_header_offset;
    let mut visited = HashSet::new();
    while header_offset != 0 {
        if !visited.insert(header_offset) {
            return Err("archive commit chain contains a cycle".into());
        }
        file.seek(SeekFrom::Start(header_offset))?;
        let header_frame = HeaderFrame::read_from(&mut file, limits.max_frame_payload_size)?;
        let (descriptor, _) = EncryptionDescriptor::decode(&header_frame.encryption_descriptor)?;
        if descriptor.is_header_encrypted() || descriptor.is_data_encrypted() {
            return Err(
                "mutations on archives containing encrypted commits are unsupported".into(),
            );
        }
        let (_, _, next_header_offset) = read_commit_at_offset(&mut file, header_offset, limits)?;
        header_offset = next_header_offset;
    }
    Ok(())
}

pub type UnlockedCommit = (ValidatedCommit, Option<Zeroizing<[u8; DEK_SIZE]>>);
pub type UnlockedHeader = (ValidatedHeader, Option<Zeroizing<[u8; DEK_SIZE]>>);

#[derive(Clone, Default, PartialEq, Eq)]
pub struct PasswordSet {
    default: Option<Zeroizing<Vec<u8>>>,
    by_commit: BTreeMap<[u8; 4], Zeroizing<Vec<u8>>>,
}

impl PasswordSet {
    pub fn new(default: Option<Vec<u8>>) -> Self {
        Self {
            default: default.map(Zeroizing::new),
            by_commit: BTreeMap::new(),
        }
    }

    pub fn insert_for_commit(&mut self, commit_id: [u8; 4], password: Vec<u8>) {
        self.by_commit.insert(commit_id, Zeroizing::new(password));
    }

    pub fn default_password(&self) -> Option<&[u8]> {
        self.default.as_ref().map(|password| password.as_slice())
    }

    pub fn password_for(&self, commit_id: &[u8; 4]) -> Option<&[u8]> {
        self.by_commit
            .get(commit_id)
            .or(self.default.as_ref())
            .map(|password| password.as_slice())
    }
}

pub fn read_header_with_password(
    file: &mut File,
    limits: CommitValidationLimits,
    password: Option<&[u8]>,
) -> Result<UnlockedHeader, Box<dyn std::error::Error>> {
    let passwords = PasswordSet::new(password.map(<[u8]>::to_vec));
    read_header_with_passwords(file, limits, &passwords)
}

pub fn read_header_with_passwords(
    file: &mut File,
    limits: CommitValidationLimits,
    passwords: &PasswordSet,
) -> Result<UnlockedHeader, Box<dyn std::error::Error>> {
    read_header_with_passwords_from_reader(file, limits, passwords)
}

pub(crate) fn read_header_with_passwords_from_reader(
    file: &mut impl Read,
    limits: CommitValidationLimits,
    passwords: &PasswordSet,
) -> Result<UnlockedHeader, Box<dyn std::error::Error>> {
    let header_frame = HeaderFrame::read_from(file, limits.max_frame_payload_size)?;
    let password = passwords.password_for(&header_frame.commit_header.commit_id);
    let (descriptor, _) = EncryptionDescriptor::decode(&header_frame.encryption_descriptor)?;
    let key = match (password, descriptor) {
        (Some(password), EncryptionDescriptor::Password { key_wrap, .. }) => {
            Some(unwrap_dek_with_password_zeroizing(password, &key_wrap)?)
        }
        (Some(password), EncryptionDescriptor::PasswordAndRecipients { password: wrap, .. }) => {
            Some(unwrap_dek_with_password_zeroizing(password, &wrap)?)
        }
        (Some(_), descriptor)
            if descriptor.is_header_encrypted() || descriptor.is_data_encrypted() =>
        {
            return Err("this encryption descriptor cannot be unlocked with a password".into());
        }
        _ => None,
    };
    let validated = ValidatedHeader::from_header_frame(header_frame, limits, key.as_deref())?;
    Ok((validated, key))
}

pub fn read_commit_with_password(
    file: &mut File,
    commit_header: CommitHeader,
    limits: CommitValidationLimits,
    password: Option<&[u8]>,
) -> Result<UnlockedCommit, Box<dyn std::error::Error>> {
    let passwords = PasswordSet::new(password.map(<[u8]>::to_vec));
    read_commit_with_passwords(file, commit_header, limits, &passwords)
}

pub fn read_commit_with_passwords(
    file: &mut File,
    commit_header: CommitHeader,
    limits: CommitValidationLimits,
    passwords: &PasswordSet,
) -> Result<UnlockedCommit, Box<dyn std::error::Error>> {
    read_commit_with_passwords_internal(file, commit_header, limits, passwords, true)
}

pub(super) fn read_commit_framing_with_passwords(
    file: &mut File,
    commit_header: CommitHeader,
    limits: CommitValidationLimits,
    passwords: &PasswordSet,
) -> Result<UnlockedCommit, Box<dyn std::error::Error>> {
    read_commit_with_passwords_internal(file, commit_header, limits, passwords, false)
}

fn read_commit_with_passwords_internal(
    file: &mut File,
    commit_header: CommitHeader,
    limits: CommitValidationLimits,
    passwords: &PasswordSet,
    validate_content: bool,
) -> Result<UnlockedCommit, Box<dyn std::error::Error>> {
    let data_start = file.stream_position()?;
    let header_offset = data_start
        .checked_add(commit_header.data_section_size)
        .ok_or("header offset overflow")?;
    file.seek(SeekFrom::Start(header_offset))?;
    let header = HeaderFrame::read_from(file, limits.max_frame_payload_size)?;
    let password = passwords.password_for(&commit_header.commit_id);
    let (descriptor, _) = EncryptionDescriptor::decode(&header.encryption_descriptor)?;
    let key = match (password, descriptor) {
        (Some(password), EncryptionDescriptor::Password { key_wrap, .. }) => {
            Some(unwrap_dek_with_password_zeroizing(password, &key_wrap)?)
        }
        (Some(password), EncryptionDescriptor::PasswordAndRecipients { password: wrap, .. }) => {
            Some(unwrap_dek_with_password_zeroizing(password, &wrap)?)
        }
        (Some(_), descriptor)
            if descriptor.is_header_encrypted() || descriptor.is_data_encrypted() =>
        {
            return Err("this encryption descriptor cannot be unlocked with a password".into());
        }
        _ => None,
    };
    file.seek(SeekFrom::Start(data_start))?;
    let validated = match (validate_content, key.as_ref()) {
        (true, Some(key)) => ValidatedCommit::read_body_with_key(file, commit_header, limits, key)?,
        (true, None) => ValidatedCommit::read_body(file, commit_header, limits)?,
        (false, key) => {
            ValidatedCommit::read_body_framing(file, commit_header, limits, key.map(|key| &**key))?
        }
    };
    Ok((validated, key))
}

pub fn extraction_content_nonce(descriptor: &EncryptionDescriptor) -> Option<[u8; 12]> {
    match descriptor {
        EncryptionDescriptor::Unencrypted => None,
        EncryptionDescriptor::Symmetric { nonce, .. }
        | EncryptionDescriptor::Password { nonce, .. }
        | EncryptionDescriptor::Recipients { nonce, .. }
        | EncryptionDescriptor::PasswordAndRecipients { nonce, .. } => Some(*nonce),
    }
}

pub fn encryption_algorithm(descriptor: &EncryptionDescriptor) -> Option<ContentAead> {
    match descriptor {
        EncryptionDescriptor::Unencrypted => None,
        EncryptionDescriptor::Symmetric { algorithm, .. }
        | EncryptionDescriptor::Password { algorithm, .. }
        | EncryptionDescriptor::Recipients { algorithm, .. }
        | EncryptionDescriptor::PasswordAndRecipients { algorithm, .. } => Some(*algorithm),
    }
}

#[cfg(all(test, feature = "foreign-archives", feature = "encryption"))]
mod tests {
    use super::*;
    use crate::UNENCRYPTED_DESCRIPTOR;

    #[test]
    fn header_building_matches_direct_encoding() {
        let bytes = b"logical header contents".as_slice();
        let commit_id = [7; 4];
        let data_section_size = 123;
        let compression_level = 3;

        let (header, commit_header) = build_header_frame(
            commit_id,
            data_section_size,
            bytes,
            UNENCRYPTED_DESCRIPTOR.to_vec(),
            compression_level,
            None,
        )
        .unwrap();
        let expected = HeaderFrame::from_uncompressed(
            commit_header.clone(),
            bytes,
            UNENCRYPTED_DESCRIPTOR.to_vec(),
            compression_level,
        )
        .unwrap();
        assert_eq!(header, expected);
        assert_eq!(
            usize::try_from(commit_header.header_frame_size).unwrap(),
            header.encoded_size().unwrap()
        );

        let key = [11; DEK_SIZE];
        for scope in [
            EncryptionScope::Data,
            EncryptionScope::Header,
            EncryptionScope::HeaderAndData,
        ] {
            let descriptor = EncryptionDescriptor::Symmetric {
                scope,
                algorithm: ContentAead::Aes256Gcm,
                nonce: [5; 12],
            }
            .encode()
            .unwrap();
            let (header, commit_header) = build_header_frame(
                commit_id,
                data_section_size,
                bytes,
                descriptor.clone(),
                compression_level,
                Some((&key, scope)),
            )
            .unwrap();
            let expected = if matches!(
                scope,
                EncryptionScope::Header | EncryptionScope::HeaderAndData
            ) {
                HeaderFrame::from_uncompressed_encrypted(
                    commit_header.clone(),
                    bytes,
                    descriptor,
                    compression_level,
                    &key,
                )
                .unwrap()
            } else {
                HeaderFrame::from_uncompressed(
                    commit_header.clone(),
                    bytes,
                    descriptor,
                    compression_level,
                )
                .unwrap()
            };
            assert_eq!(header, expected);
            assert_eq!(
                usize::try_from(commit_header.header_frame_size).unwrap(),
                header.encoded_size().unwrap()
            );
        }
    }

    #[test]
    fn empty_archives_have_no_reusable_tail_or_last_commit() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("empty.zar");
        let mut file = File::create(&path).unwrap();
        ContainerHeader::new(0).write_to(&mut file).unwrap();
        drop(file);

        assert!(
            find_reusable_empty_tail(&path, &PasswordSet::default())
                .unwrap()
                .is_none()
        );
        assert!(ensure_archive_unencrypted(&path).is_ok());
        let mut file = File::open(path).unwrap();
        assert!(find_last_commit(&mut file, CommitValidationLimits::default()).is_err());
    }

    #[test]
    fn progress_reporter_forwards_callbacks_and_checks_cancellation() {
        struct Callbacks {
            cancelled: bool,
            messages: std::sync::Mutex<Vec<String>>,
            advances: std::sync::Mutex<Vec<u64>>,
            totals: std::sync::Mutex<Vec<u64>>,
            summaries: std::sync::Mutex<Vec<InputSummary>>,
        }

        impl Progress for Callbacks {
            fn message(&self, message: &str) {
                self.messages.lock().unwrap().push(message.to_owned());
            }

            fn advance(&self, amount: u64) {
                self.advances.lock().unwrap().push(amount);
            }

            fn is_cancelled(&self) -> bool {
                self.cancelled
            }

            fn set_total(&self, total: u64) {
                self.totals.lock().unwrap().push(total);
            }

            fn add_summary(&self, summary: &InputSummary) {
                self.summaries.lock().unwrap().push(summary.clone());
            }

            fn confirm(&self, _: &str) -> Result<bool, Box<dyn std::error::Error>> {
                Ok(true)
            }
        }

        let callback = Callbacks {
            cancelled: false,
            messages: std::sync::Mutex::new(Vec::new()),
            advances: std::sync::Mutex::new(Vec::new()),
            totals: std::sync::Mutex::new(Vec::new()),
            summaries: std::sync::Mutex::new(Vec::new()),
        };
        let reporter = ProgressReporter::new(Some(&callback));
        reporter.inc(5);
        reporter.set_total(10);
        reporter.start_phase("starting", 20);
        reporter.reset_phase("reset", 30);
        reporter.input_summary(&InputSummary {
            files: 1,
            ..InputSummary::default()
        });
        reporter.extraction_summary(&InputSummary {
            directories: 1,
            ..InputSummary::default()
        });
        reporter.set_message("message");
        assert!(!reporter.is_cancelled());
        reporter.check_cancelled().unwrap();
        assert_eq!(
            *callback.messages.lock().unwrap(),
            ["starting", "reset", "message"]
        );
        assert_eq!(*callback.advances.lock().unwrap(), [5]);
        assert_eq!(*callback.totals.lock().unwrap(), [10, 20, 30]);
        assert_eq!(callback.summaries.lock().unwrap().len(), 2);
        assert_eq!(
            callback.confirm_overwrite("overwrite").unwrap(),
            OverwriteDecision::Yes
        );

        let cancelled_callback = Callbacks {
            cancelled: true,
            messages: std::sync::Mutex::new(Vec::new()),
            advances: std::sync::Mutex::new(Vec::new()),
            totals: std::sync::Mutex::new(Vec::new()),
            summaries: std::sync::Mutex::new(Vec::new()),
        };
        let cancelled = ProgressReporter::new(Some(&cancelled_callback));
        assert_eq!(
            cancelled.check_cancelled().unwrap_err().kind(),
            io::ErrorKind::Interrupted
        );
        assert!(ProgressReporter::new(None).check_cancelled().is_ok());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn copy_interruptibly_works_on_a_small_worker_stack() {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(1)
            .stack_size(128 * 1024)
            .build()
            .unwrap();
        let copied = pool.install(|| {
            let mut input = &b"small worker stack"[..];
            let mut output = Vec::new();
            copy_interruptibly(&mut input, &mut output, &ProgressReporter(None))?;
            Ok::<_, io::Error>(output)
        });

        assert_eq!(copied.unwrap(), b"small worker stack");
    }

    #[test]
    fn copy_with_reused_buffer_handles_small_buffers_and_rejects_empty_ones() {
        let mut input = &b"abcdefgh"[..];
        let mut output = Vec::new();
        let mut buffer = [0_u8; 3];
        let copied = copy_interruptibly_with_buffer(
            &mut input,
            &mut output,
            &ProgressReporter(None),
            &mut buffer,
        )
        .unwrap();
        assert_eq!(copied, 8);
        assert_eq!(output, b"abcdefgh");

        let error = copy_interruptibly_with_buffer(
            &mut input,
            &mut output,
            &ProgressReporter(None),
            &mut [],
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    }
}
