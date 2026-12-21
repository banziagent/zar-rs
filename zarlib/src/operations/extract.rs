use super::InputArchivePasswords;
use super::archive_input::{
    ImportArchiveKind, extract_7z_with_password, extract_compressed_file, extract_iso,
    extract_rar_with_password, extract_tar, extract_tar_gzip, extract_zip_parallel_with_password,
    import_archive_kind,
};
use super::common::*;
use super::filters::FilterSet;
use super::pipeline::{TreeEntryKind, filter_tree_entries, scan_tree};
use crate::{
    ArchivePath, BlockFrame, CommitHeader, CommitValidationLimits, ContentAead, DEK_SIZE,
    DeviceKind, EncryptionDescriptor, EntryMetadata, FileEntry, HEADER_OFFSET_SIZE, HeaderFrame,
    Toc, TocChange, TocEntry, ValidatedHeader,
};
#[cfg(not(target_os = "wasi"))]
use rayon::prelude::*;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
#[cfg(unix)]
use std::ffi::CString;
use std::fs::{File, OpenOptions};
use std::io::{self, BufReader, Read, Seek, SeekFrom, Write};
use std::ops::Range;
#[cfg(unix)]
use std::os::fd::{AsRawFd, FromRawFd};
#[cfg(unix)]
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use xxhash_rust::xxh3::Xxh3;
use zeroize::{Zeroize, Zeroizing};

#[derive(Clone)]
pub struct ExtractedBlock {
    pub offset: u64,
    pub block_index: u32,
    pub encoded_size: u64,
    pub uncompressed_size: usize,
    pub commit_header: CommitHeader,
    pub algorithm: Option<ContentAead>,
    pub dek: Option<Zeroizing<[u8; DEK_SIZE]>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExtractedKind {
    File,
    Symlink(String),
    WindowsReparsePoint {
        tag: u32,
        data: Vec<u8>,
        is_directory: bool,
        allow_external_targets: bool,
    },
    NamedPipe,
    UnixSocket,
    Device {
        kind: DeviceKind,
        major: u32,
        minor: u32,
    },
}

#[derive(Clone)]
pub struct ExtractedSource {
    pub entry: FileEntry,
    pub blocks: Vec<ExtractedBlock>,
    pub metadata: Option<EntryMetadata>,
    pub kind: ExtractedKind,
    pub hard_link_group: Option<u64>,
}

impl ExtractedSource {
    pub fn symlink(target: String, metadata: Option<EntryMetadata>) -> Self {
        Self {
            entry: FileEntry::new(0, Vec::new()).expect("empty file metadata is valid"),
            blocks: Vec::new(),
            metadata,
            kind: ExtractedKind::Symlink(target),
            hard_link_group: None,
        }
    }

    pub fn windows_reparse_point(
        tag: u32,
        data: Vec<u8>,
        is_directory: bool,
        allow_external_targets: bool,
        metadata: Option<EntryMetadata>,
    ) -> Self {
        Self {
            entry: FileEntry::new(0, Vec::new()).expect("empty file metadata is valid"),
            blocks: Vec::new(),
            metadata,
            kind: ExtractedKind::WindowsReparsePoint {
                tag,
                data,
                is_directory,
                allow_external_targets,
            },
            hard_link_group: None,
        }
    }

    pub fn named_pipe(metadata: Option<EntryMetadata>) -> Self {
        Self {
            entry: FileEntry::new(0, Vec::new()).expect("empty file metadata is valid"),
            blocks: Vec::new(),
            metadata,
            kind: ExtractedKind::NamedPipe,
            hard_link_group: None,
        }
    }

    pub fn unix_socket(metadata: Option<EntryMetadata>) -> Self {
        Self {
            entry: FileEntry::new(0, Vec::new()).expect("empty file metadata is valid"),
            blocks: Vec::new(),
            metadata,
            kind: ExtractedKind::UnixSocket,
            hard_link_group: None,
        }
    }

    pub fn device(
        kind: DeviceKind,
        major: u32,
        minor: u32,
        metadata: Option<EntryMetadata>,
    ) -> Self {
        Self {
            entry: FileEntry::new(0, Vec::new()).expect("empty file metadata is valid"),
            blocks: Vec::new(),
            metadata,
            kind: ExtractedKind::Device { kind, major, minor },
            hard_link_group: None,
        }
    }
}

pub type ExtractionSources = BTreeMap<ArchivePath, ExtractedSource>;
pub type ArchivedEntryMetadata = BTreeMap<ArchivePath, EntryMetadata>;
pub type LoadedExtractionState = (Toc, ExtractionSources, ArchivedEntryMetadata);
type DecodedBlockCache = Option<(u64, Zeroizing<Vec<u8>>)>;
const MAX_WORKER_EXTRACTION_CACHE_BYTES: usize = 32 * 1024 * 1024;
/// Progress callbacks are buffered per file and flushed once this many bytes
/// have been written, so per-block callbacks do not dominate tiny files.
/// Cancellation is still checked before every block.
const PROGRESS_FLUSH_BYTES: u64 = 1024 * 1024;
/// Maximum duplicate decoded bytes introduced by splitting one shared-block
/// group across workers. This keeps parallelism from multiplying large decodes.
#[cfg(not(target_os = "wasi"))]
const MAX_GROUP_DECODE_BYTES: usize = 64 * 1024 * 1024;
/// Small groups stay on one worker; larger groups are predecoded before being
/// split so every worker reuses the same authenticated block.
#[cfg(not(target_os = "wasi"))]
const MIN_GROUP_SPLIT_FILES: usize = 32;

#[cfg(not(target_os = "wasi"))]
fn extraction_group_chunk_size(group: &[(PathBuf, ExtractedSource)], workers: usize) -> usize {
    if group.len() <= 1 {
        return 1;
    }
    if workers <= 1 || group.len() < MIN_GROUP_SPLIT_FILES {
        return group.len();
    }
    let Some(block) = group[0].1.blocks.first() else {
        return group.len();
    };
    // Encrypted blocks are more expensive to decode repeatedly.
    let decode_budget = if block.dek.is_some() {
        MAX_GROUP_DECODE_BYTES / 4
    } else {
        MAX_GROUP_DECODE_BYTES
    };
    let max_chunks =
        (decode_budget / block.uncompressed_size.max(1)).clamp(1, workers.saturating_mul(4).max(1));
    group.len().div_ceil(max_chunks).max(1)
}

#[cfg(not(target_os = "wasi"))]
type ExtractionGroup<'a> = &'a [(PathBuf, ExtractedSource)];
#[cfg(not(target_os = "wasi"))]
type PlannedExtractionGroups<'a> =
    Result<Vec<ExtractionGroup<'a>>, Box<dyn std::error::Error + Send + Sync>>;

#[cfg(not(target_os = "wasi"))]
fn plan_extraction_groups<'a>(
    base_groups: Vec<ExtractionGroup<'a>>,
    workers: usize,
    archive: &str,
    validate_blocks: bool,
    shared_cache: &Option<std::sync::Arc<SharedBlockCache>>,
) -> PlannedExtractionGroups<'a> {
    let Some(cache) = shared_cache else {
        return Ok(base_groups);
    };
    if !base_groups
        .iter()
        .any(|group| extraction_group_chunk_size(group, workers) < group.len())
    {
        return Ok(base_groups);
    }
    let mut reader =
        ExtractionReader::open_with_shared_cache(archive, validate_blocks, cache.clone())?;
    if reader.shared_cache.is_none() {
        return Ok(base_groups);
    }

    let mut split_offsets = HashSet::new();
    let mut decoded_bytes = 0_usize;
    for group in &base_groups {
        if extraction_group_chunk_size(group, workers) == group.len() {
            continue;
        }
        let Some(block) = group[0].1.blocks.first() else {
            continue;
        };
        if block.uncompressed_size > MAX_WORKER_EXTRACTION_CACHE_BYTES
            || decoded_bytes.saturating_add(block.uncompressed_size) > SHARED_VALIDATION_CACHE_BYTES
        {
            continue;
        }
        let mut decoded = reader.decode_group_block(block)?;
        if decoded.contents.len() != block.uncompressed_size {
            return Err(Box::new(ExtractionFailure::new(
                "archive block changed after extraction validation",
            )));
        }
        decoded_bytes += decoded.contents.len();
        let wipe = decoded.wipe;
        let contents = std::mem::take(&mut decoded.contents);
        cache.insert(
            block.offset,
            SharedBlock {
                contents,
                wipe,
                fully_decoded: true,
            },
        );
        split_offsets.insert(block.offset);
    }

    Ok(base_groups
        .into_iter()
        .flat_map(|group| {
            let split = group[0]
                .1
                .blocks
                .first()
                .is_some_and(|block| split_offsets.contains(&block.offset));
            let chunk_size = if split {
                extraction_group_chunk_size(group, workers)
            } else {
                group.len().max(1)
            };
            group.chunks(chunk_size)
        })
        .collect())
}

/// Total byte budget for blocks retained from the validation phase and shared
/// by all extraction workers. Blocks beyond the budget are decoded again by
/// the workers, so this bounds the extra memory at one budget per extraction.
const SHARED_VALIDATION_CACHE_BYTES: usize = 64 * 1024 * 1024;
#[cfg(unix)]
const MAX_CACHED_EXTRACTION_DIRECTORIES: usize = 32;

/// Validated extraction state for an archive that has not changed.
pub struct PreparedExtraction {
    archive: PathBuf,
    size: u64,
    modified: std::time::SystemTime,
    #[cfg(unix)]
    identity: (u64, u64, i64, i64),
    to: Option<String>,
    state: LoadedExtractionState,
    range_cache: std::sync::Mutex<DecodedBlockCache>,
    /// Blocks retained while validating, reused by `extract` workers when the
    /// archive identity still matches.
    shared_cache: std::sync::Arc<SharedBlockCache>,
}

impl std::fmt::Debug for PreparedExtraction {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PreparedExtraction")
            .field("to", &self.to)
            .finish_non_exhaustive()
    }
}

impl PreparedExtraction {
    /// Validates an archive through the requested commit.
    pub fn new(
        archive: &str,
        to: Option<&str>,
        passwords: &PasswordSet,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        Self::new_with_progress(archive, to, passwords, None)
    }

    /// Validates an archive, checking for cancellation during preparation.
    pub fn new_with_progress(
        archive: &str,
        to: Option<&str>,
        passwords: &PasswordSet,
        progress: Option<&dyn Progress>,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        Self::prepare(archive, to, passwords, progress, false, None)
    }

    /// Validates an archive and rejects any commit whose header is locked.
    pub fn new_complete(
        archive: &str,
        to: Option<&str>,
        passwords: &PasswordSet,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        Self::new_complete_with_progress(archive, to, passwords, None)
    }

    /// Validates an archive and rejects locked commit headers, checking for cancellation.
    pub fn new_complete_with_progress(
        archive: &str,
        to: Option<&str>,
        passwords: &PasswordSet,
        progress: Option<&dyn Progress>,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        Self::prepare(archive, to, passwords, progress, true, None)
    }

    fn prepare(
        archive: &str,
        to: Option<&str>,
        passwords: &PasswordSet,
        progress: Option<&dyn Progress>,
        require_complete: bool,
        filters: Option<&FilterSet>,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let progress = ProgressReporter::new(progress);
        progress.check_cancelled()?;
        let metadata = std::fs::metadata(archive)?;
        let size = metadata.len();
        let modified = metadata.modified()?;
        #[cfg(unix)]
        let identity = {
            use std::os::unix::fs::MetadataExt;
            (
                metadata.dev(),
                metadata.ino(),
                metadata.ctime(),
                metadata.ctime_nsec(),
            )
        };
        let shared_cache =
            std::sync::Arc::new(SharedBlockCache::new(SHARED_VALIDATION_CACHE_BYTES));
        let state = if require_complete {
            let headers =
                load_extraction_headers(&mut File::open(archive)?, to, passwords, Some(&progress))?;
            if headers
                .commits
                .iter()
                .any(|commit| commit.validated.logical_header.is_none())
            {
                return Err("cannot prepare an archive with locked commit headers".into());
            }
            load_extraction_state_impl(
                archive,
                to,
                passwords,
                Some(&progress),
                filters,
                Some(headers),
                false,
                Some(shared_cache.as_ref()),
            )?
        } else {
            load_extraction_state_impl(
                archive,
                to,
                passwords,
                Some(&progress),
                None,
                None,
                false,
                Some(shared_cache.as_ref()),
            )?
        };
        let prepared = Self {
            archive: PathBuf::from(archive),
            size,
            modified,
            #[cfg(unix)]
            identity,
            to: to.map(str::to_owned),
            state,
            range_cache: std::sync::Mutex::new(None),
            shared_cache,
        };
        prepared.check_unchanged()?;
        Ok(prepared)
    }

    fn check_unchanged(&self) -> Result<(), Box<dyn std::error::Error>> {
        let metadata = std::fs::metadata(&self.archive)?;
        self.check_metadata(&metadata)
    }

    fn check_metadata(
        &self,
        metadata: &std::fs::Metadata,
    ) -> Result<(), Box<dyn std::error::Error>> {
        if metadata.len() != self.size || metadata.modified()? != self.modified {
            return Err("archive changed since validation".into());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if (
                metadata.dev(),
                metadata.ino(),
                metadata.ctime(),
                metadata.ctime_nsec(),
            ) != self.identity
            {
                return Err("archive changed since validation".into());
            }
        }
        Ok(())
    }

    /// Returns the validated table of contents of the archive.
    pub fn toc(&self) -> &Toc {
        &self.state.0
    }

    pub(crate) fn entry_metadata(&self) -> &ArchivedEntryMetadata {
        &self.state.2
    }

    pub(crate) fn ensure_unchanged(&self) -> Result<(), Box<dyn std::error::Error>> {
        self.check_unchanged()
    }

    /// Returns the commit limit used when preparing the archive.
    pub fn to(&self) -> Option<&str> {
        self.to.as_deref()
    }

    /// Reads a bounded range of one regular file, validating each decoded block.
    ///
    /// The archive must not change after preparation. A partial read validates
    /// its blocks, but cannot verify the checksum of the complete file.
    pub fn read_file_range(
        &self,
        path: &str,
        offset: u64,
        size_limit: u64,
    ) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
        self.check_unchanged()?;
        let archive_path = ArchivePath::new(path)?;
        let Some(TocEntry::File(entry)) = self.state.0.get(&archive_path) else {
            return Err(format!("{path} is not a file in the archive").into());
        };
        let source = self
            .state
            .1
            .get(&archive_path)
            .ok_or_else(|| format!("missing extraction source for {path}"))?;
        if !matches!(source.kind, ExtractedKind::File) || source.entry != *entry {
            return Err(format!("extraction source mismatch for {path}").into());
        }
        let mut file = File::open(&self.archive)?;
        self.check_metadata(&file.metadata()?)?;
        let mut cache = self
            .range_cache
            .lock()
            .map_err(|_| "range cache is poisoned")?;
        let result = read_file_range_from_state(
            &mut file,
            path,
            entry,
            source,
            offset,
            Some(size_limit),
            Some(&mut cache),
            None,
        )?;
        self.check_metadata(&file.metadata()?)?;
        self.check_unchanged()?;
        Ok(result)
    }

    /// Extracts entries without rebuilding the validated state.
    pub fn extract(
        &self,
        destination: &Path,
        options: ExtractionOptions<'_>,
        progress: Option<&dyn Progress>,
        filters: &FilterSet,
    ) -> Result<ExtractionPlan, Box<dyn std::error::Error>> {
        self.extract_with_block_validation(destination, options, progress, filters, true)
    }

    /// Extracts entries, optionally rechecking block checksums when reading output data.
    pub fn extract_with_block_validation(
        &self,
        destination: &Path,
        options: ExtractionOptions<'_>,
        progress: Option<&dyn Progress>,
        filters: &FilterSet,
        validate_blocks: bool,
    ) -> Result<ExtractionPlan, Box<dyn std::error::Error>> {
        if options.to != self.to.as_deref() {
            return Err("prepared archive commit does not match extraction options".into());
        }
        self.check_unchanged()?;
        let archive = self.archive.to_str().ok_or("invalid archive path")?;
        extract_archive_impl(
            archive,
            destination,
            options,
            progress,
            filters,
            ExtractionPreparation::Prepared(self),
            validate_blocks,
        )
    }

    /// Extracts one file without rebuilding the validated state.
    pub fn extract_single_file(
        &self,
        path: &str,
        output: &Path,
    ) -> Result<u64, Box<dyn std::error::Error>> {
        self.extract_single_file_with_block_validation(path, output, true)
    }

    /// Extracts one file, optionally rechecking block checksums while reading it.
    pub fn extract_single_file_with_block_validation(
        &self,
        path: &str,
        output: &Path,
        validate_blocks: bool,
    ) -> Result<u64, Box<dyn std::error::Error>> {
        self.check_unchanged()?;
        let archive = self.archive.to_str().ok_or("invalid archive path")?;
        extract_single_file_from_state(
            archive,
            path,
            output,
            &self.state.0,
            &self.state.1,
            validate_blocks,
        )
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CollisionPolicy {
    Error,
    Latest,
    First,
    Rename,
    Ask,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExistingPolicy {
    Overwrite,
    Skip,
    Error,
    Ask,
}

fn validate_link_target(target: &str, destination: &Path, output_path: &Path) -> io::Result<()> {
    let relative_target = Path::new(target);
    if relative_target.is_absolute() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "absolute symbolic-link targets are not allowed",
        ));
    }
    let parent = output_path.parent().unwrap_or(destination);
    let mut components = parent
        .strip_prefix(destination)
        .map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "link path escaped extraction root",
            )
        })?
        .components()
        .collect::<Vec<_>>();
    for component in relative_target.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                if components.pop().is_none() {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "symbolic-link target escapes extraction root",
                    ));
                }
            }
            std::path::Component::Normal(value) => {
                components.push(std::path::Component::Normal(value))
            }
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "unsupported symbolic-link target",
                ));
            }
        }
    }
    Ok(())
}

fn validate_windows_link_targets(
    tag: u32,
    data: &[u8],
    destination: &Path,
    output_path: &Path,
    allow_external_targets: bool,
) -> io::Result<()> {
    let targets = crate::windows_reparse::link_targets(tag, data)
        .map_err(|message| io::Error::new(io::ErrorKind::InvalidData, message))?;
    for target in targets {
        let windows_absolute = target.starts_with('\\')
            || target.starts_with('/')
            || target
                .as_bytes()
                .get(1)
                .is_some_and(|&separator| separator == b':')
                && target.as_bytes()[0].is_ascii_alphabetic();
        if !allow_external_targets && windows_absolute {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "absolute Windows reparse targets are not allowed",
            ));
        }
        if !allow_external_targets {
            validate_link_target(&target.replace('\\', "/"), destination, output_path)?;
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
pub struct ExtractionOptions<'a> {
    pub dry_run: bool,
    pub to: Option<&'a str>,
    pub collision_policy: CollisionPolicy,
    pub existing_policy: ExistingPolicy,
    /// Restore recorded timestamps and supported platform-specific metadata.
    pub restore_metadata: bool,
    /// Restore symbolic links and supported Windows reparse points.
    pub restore_symlinks: bool,
    /// Permit absolute or extraction-root-escaping link targets.
    pub allow_external_link_targets: bool,
    pub restore_devices: bool,
    /// Drops the first path component of every archive path.
    pub strip_top_level: bool,
}

pub fn extract_archive(
    archive: &str,
    destination: &Path,
    dry_run: bool,
) -> Result<ExtractionPlan, Box<dyn std::error::Error>> {
    extract_archive_with_progress(
        archive,
        destination,
        ExtractionOptions {
            dry_run,
            to: None,
            collision_policy: CollisionPolicy::Rename,
            existing_policy: ExistingPolicy::Error,
            restore_metadata: false,
            restore_symlinks: false,
            allow_external_link_targets: false,
            restore_devices: false,
            strip_top_level: false,
        },
        None,
        None,
    )
}

pub fn extract_archive_to_memory(
    archive: &str,
    to: Option<&str>,
    password: Option<&[u8]>,
    size_limit: Option<u64>,
    offset: u64,
) -> Result<HashMap<String, Vec<u8>>, Box<dyn std::error::Error>> {
    extract_archive_to_memory_with_filters(
        archive,
        to,
        password,
        size_limit,
        offset,
        &FilterSet::default(),
    )
}

pub fn extract_archive_to_memory_with_filters(
    archive: &str,
    to: Option<&str>,
    password: Option<&[u8]>,
    size_limit: Option<u64>,
    offset: u64,
    filters: &FilterSet,
) -> Result<HashMap<String, Vec<u8>>, Box<dyn std::error::Error>> {
    let passwords = PasswordSet::new(password.map(<[u8]>::to_vec));
    extract_archive_to_memory_with_passwords_and_filters(
        archive, to, &passwords, size_limit, offset, filters,
    )
}

pub fn extract_archive_to_memory_with_passwords(
    archive: &str,
    to: Option<&str>,
    passwords: &PasswordSet,
    size_limit: Option<u64>,
    offset: u64,
) -> Result<HashMap<String, Vec<u8>>, Box<dyn std::error::Error>> {
    extract_archive_to_memory_with_passwords_and_filters(
        archive,
        to,
        passwords,
        size_limit,
        offset,
        &FilterSet::default(),
    )
}

pub fn extract_archive_to_memory_with_passwords_and_filters(
    archive: &str,
    to: Option<&str>,
    passwords: &PasswordSet,
    size_limit: Option<u64>,
    offset: u64,
    filters: &FilterSet,
) -> Result<HashMap<String, Vec<u8>>, Box<dyn std::error::Error>> {
    extract_archive_to_memory_with_selection(
        archive,
        super::CommitSelection {
            to,
            ..Default::default()
        },
        passwords,
        size_limit,
        offset,
        filters,
    )
}

/// Extracts files from the selected commits into memory.
pub fn extract_archive_to_memory_with_selection(
    archive: &str,
    selection: super::CommitSelection<'_>,
    passwords: &PasswordSet,
    size_limit: Option<u64>,
    offset: u64,
    filters: &FilterSet,
) -> Result<HashMap<String, Vec<u8>>, Box<dyn std::error::Error>> {
    let mut file = File::open(archive)?;
    let headers = load_selected_extraction_headers(&mut file, selection, passwords, None)?;
    let (toc, extraction_sources, _) = load_extraction_state_from_reader(
        &mut file,
        selection.to,
        passwords,
        None,
        None,
        Some(headers),
        ExtractionWork::default(),
        None,
    )?;
    let toc = filters.filter_toc(&toc)?;
    let mut archive_file = File::open(archive)?;
    let mut files = HashMap::new();

    for (path, entry) in toc.iter() {
        let TocEntry::File(file_entry) = entry else {
            continue;
        };
        let source = extraction_sources
            .get(path)
            .ok_or_else(|| format!("missing extraction source for {path}"))?;
        if !matches!(source.kind, ExtractedKind::File) || source.entry != *file_entry {
            return Err(format!("extraction source mismatch for {path}").into());
        }

        let contents = read_file_range_from_state(
            &mut archive_file,
            path.as_str(),
            file_entry,
            source,
            offset,
            size_limit,
            None,
            None,
        )?;
        files.insert(path.as_str().to_owned(), contents);
    }

    Ok(files)
}

/// Extracts selected regular files from an unchanged reader within a total size limit.
///
/// The caller must keep the archive unchanged for the duration of this call.
/// Selected encrypted headers and all referenced encrypted data must be unlocked.
pub fn extract_archive_reader_to_memory_with_limits(
    reader: &mut (impl Read + Seek),
    selection: super::CommitSelection<'_>,
    passwords: &PasswordSet,
    filters: &FilterSet,
    limits: ArchiveListingLimits,
    max_total_size: u64,
) -> Result<HashMap<String, Vec<u8>>, Box<dyn std::error::Error>> {
    let headers = load_selected_extraction_headers_with_limits(
        reader,
        selection,
        passwords,
        None,
        Some(limits),
    )?;
    if headers
        .commits
        .iter()
        .any(|commit| commit.selected && commit.validated.logical_header.is_none())
    {
        return Err("password required to read selected commit headers".into());
    }
    let filtered = filters.filter_toc(&headers.toc)?;
    let mut total_size = 0_u64;
    for (_, entry) in filtered.iter() {
        if let TocEntry::File(file) = entry {
            total_size = total_size
                .checked_add(file.size)
                .ok_or("selected file size overflow")?;
            if total_size > max_total_size {
                return Err("selected file size limit exceeded".into());
            }
        }
    }
    let (_, sources, _) = load_extraction_state_from_reader(
        reader,
        selection.to,
        passwords,
        None,
        Some(filters),
        Some(headers),
        ExtractionWork {
            skip_unselected_frame_validation: false,
            bounded_work: Some((limits.validation, max_total_size.saturating_mul(8))),
        },
        None,
    )?;
    let mut selected = Vec::new();
    for (path, entry) in filtered.iter() {
        let TocEntry::File(file) = entry else {
            continue;
        };
        let source = sources.get(path).ok_or("missing extraction source")?;
        if !matches!(source.kind, ExtractedKind::File) || source.entry != *file {
            return Err("extraction source mismatch".into());
        }
        selected.push((path, file, source));
    }
    // Keep files sharing a block together so the bounded cache can reuse it.
    selected.sort_unstable_by_key(|(_, _, source)| source.blocks.first().map(|block| block.offset));
    let mut files = HashMap::new();
    let mut read_budget = max_total_size.saturating_mul(8);
    let mut cache = None;
    for (path, file, source) in selected {
        let contents = read_file_range_from_state(
            reader,
            path.as_str(),
            file,
            source,
            0,
            None,
            Some(&mut cache),
            Some(&mut read_budget),
        )?;
        files.insert(path.as_str().to_owned(), contents);
    }
    Ok(files)
}

#[allow(clippy::too_many_arguments)]
fn read_file_range_from_state(
    archive_file: &mut (impl Read + Seek),
    path: &str,
    file_entry: &FileEntry,
    source: &ExtractedSource,
    offset: u64,
    size_limit: Option<u64>,
    mut cache: Option<&mut DecodedBlockCache>,
    mut read_budget: Option<&mut u64>,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let requested_size = file_entry.size.saturating_sub(offset);
    let selected_size = size_limit.map_or(requested_size, |limit| requested_size.min(limit));
    let selected_capacity = usize::try_from(selected_size)
        .map_err(|_| format!("selected file contents are too large for {path}"))?;
    let mut contents = Vec::new();
    contents.try_reserve_exact(selected_capacity)?;

    let selected_end = offset
        .checked_add(selected_size)
        .ok_or("selected file range overflow")?;
    let read_full_file = offset == 0 && selected_end == file_entry.size;
    let mut file_offset = 0_u64;
    let mut checksum = Xxh3::new();

    for block in &source.blocks {
        let block_range =
            entry_block_range(&source.entry, block.block_index, block.uncompressed_size)?;
        let block_file_size = u64::try_from(block_range.len())?;
        let block_end = file_offset
            .checked_add(block_file_size)
            .ok_or("decoded file size overflow")?;
        if file_offset < selected_end && block_end > offset {
            let uncached;
            let block_contents = if let Some(cache) = cache.as_deref_mut() {
                if cache
                    .as_ref()
                    .is_none_or(|(offset, _)| *offset != block.offset)
                {
                    if let Some(budget) = read_budget.as_deref_mut() {
                        *budget = (*budget)
                            .checked_sub(block.uncompressed_size as u64)
                            .ok_or("archive decoded file work limit exceeded")?;
                    }
                    *cache = Some((
                        block.offset,
                        Zeroizing::new(
                            decode_extraction_block(archive_file, block)
                                .map_err(ExtractionFailure::from_send_sync)?,
                        ),
                    ));
                }
                &**cache.as_ref().expect("decoded block is cached").1
            } else {
                if let Some(budget) = read_budget.as_deref_mut() {
                    *budget = (*budget)
                        .checked_sub(block.uncompressed_size as u64)
                        .ok_or("archive decoded file work limit exceeded")?;
                }
                uncached = decode_extraction_block(archive_file, block)
                    .map_err(ExtractionFailure::from_send_sync)?;
                &uncached
            };
            if block_contents.len() != block.uncompressed_size {
                return Err("archive block changed after extraction validation".into());
            }
            let file_contents = &block_contents[block_range.clone()];
            if read_full_file {
                checksum.update(file_contents);
            }
            let start = block_range.start
                + usize::try_from(offset.saturating_sub(file_offset))
                    .map_err(|_| "selected block offset is too large")?;
            let end = block_range.start
                + usize::try_from(selected_end.min(block_end) - file_offset)
                    .map_err(|_| "selected block end is too large")?;
            contents.extend_from_slice(&block_contents[start..end]);
        }
        file_offset = block_end;
    }

    if file_offset != file_entry.size || contents.len() != selected_capacity {
        return Err(format!("decoded size mismatch for {path}").into());
    }
    if read_full_file
        && file_entry.size != 0
        && file_entry
            .checksum
            .is_some_and(|expected| expected != checksum.digest())
    {
        return Err(format!("file checksum mismatch for {path}").into());
    }
    Ok(contents)
}

/// Extracts exactly one file into `output` in a single pass over the archive.
/// Only the data blocks of that file are read and decoded.
pub fn extract_single_file(
    archive: &str,
    path: &str,
    output: &Path,
    passwords: &PasswordSet,
) -> Result<u64, Box<dyn std::error::Error>> {
    extract_single_file_through(archive, path, output, passwords, None)
}

/// Extracts one file from the archive state through the selected commit.
pub fn extract_single_file_through(
    archive: &str,
    path: &str,
    output: &Path,
    passwords: &PasswordSet,
    to: Option<&str>,
) -> Result<u64, Box<dyn std::error::Error>> {
    extract_single_file_through_with_block_validation(archive, path, output, passwords, to, true)
}

/// Extracts one file, optionally rechecking block checksums while reading it.
pub fn extract_single_file_through_with_block_validation(
    archive: &str,
    path: &str,
    output: &Path,
    passwords: &PasswordSet,
    to: Option<&str>,
    validate_blocks: bool,
) -> Result<u64, Box<dyn std::error::Error>> {
    let wanted = FilterSet::from_patterns(&[escape_glob(path)], &[], &[], &[], &[] as &[PathBuf])?;
    let (toc, sources, _) = load_extraction_state_impl(
        archive,
        to,
        passwords,
        None,
        Some(&wanted),
        None,
        false,
        None,
    )?;
    extract_single_file_from_state(archive, path, output, &toc, &sources, validate_blocks)
}

fn extract_single_file_from_state(
    archive: &str,
    path: &str,
    output: &Path,
    toc: &Toc,
    sources: &ExtractionSources,
    validate_blocks: bool,
) -> Result<u64, Box<dyn std::error::Error>> {
    let archive_path = ArchivePath::new(path)?;
    let Some(TocEntry::File(file_entry)) = toc
        .iter()
        .find_map(|(entry_path, entry)| (*entry_path == archive_path).then_some(entry))
    else {
        return Err(format!("{path} is not a file in the archive").into());
    };
    let source = sources
        .get(&archive_path)
        .ok_or_else(|| format!("missing extraction source for {path}"))?;
    if !matches!(source.kind, ExtractedKind::File) || source.entry != *file_entry {
        return Err(format!("extraction source mismatch for {path}").into());
    }
    let mut archive_file = File::open(archive)?;
    let mut writer = io::BufWriter::new(File::create(output)?);
    let written = write_single_file_from_state(
        &mut archive_file,
        path,
        &mut writer,
        file_entry,
        source,
        validate_blocks,
        true,
    )?;
    Ok(written)
}

fn write_single_file_from_state(
    archive_file: &mut (impl Read + Seek),
    path: &str,
    writer: &mut (impl Write + ?Sized),
    file_entry: &FileEntry,
    source: &ExtractedSource,
    validate_blocks: bool,
    flush_output: bool,
) -> Result<u64, Box<dyn std::error::Error>> {
    let mut checksum = Xxh3::new();
    let mut written = 0_u64;
    for block in &source.blocks {
        let contents =
            decode_extraction_block_with_validation(archive_file, block, validate_blocks)
                .map_err(ExtractionFailure::from_send_sync)?;
        if contents.len() != block.uncompressed_size {
            return Err("archive block changed after extraction validation".into());
        }
        let range = entry_block_range(&source.entry, block.block_index, contents.len())?;
        let file_contents = &contents[range];
        checksum.update(file_contents);
        writer.write_all(file_contents)?;
        written += file_contents.len() as u64;
    }
    if flush_output {
        writer.flush()?;
    }
    if written != file_entry.size {
        return Err(format!("decoded size mismatch for {path}").into());
    }
    if file_entry.size != 0
        && file_entry
            .checksum
            .is_some_and(|expected| expected != checksum.digest())
    {
        return Err(format!("file checksum mismatch for {path}").into());
    }
    Ok(written)
}

/// Extracts one file from a seekable ZAR archive into a writer.
///
/// The reader must contain the archive starting at offset zero. Locked headers
/// through the selected commit are rejected rather than returning a partial
/// archive view. The destination may contain partial data if an I/O or
/// integrity error occurs. Callers must flush the writer themselves and must
/// not modify the archive during the call.
pub fn extract_single_file_to_writer(
    archive: &mut (impl Read + Seek),
    path: &str,
    output: &mut (impl Write + ?Sized),
    passwords: &PasswordSet,
    to: Option<&str>,
) -> Result<u64, Box<dyn std::error::Error>> {
    let archive_path = ArchivePath::new(path)?;
    let wanted = FilterSet::from_patterns(&[escape_glob(path)], &[], &[], &[], &[] as &[PathBuf])?;
    archive.seek(SeekFrom::Start(0))?;
    let headers = load_extraction_headers(archive, to, passwords, None)?;
    if headers
        .commits
        .iter()
        .any(|commit| commit.validated.logical_header.is_none())
    {
        return Err("cannot stream a file with locked commit headers".into());
    }
    let (toc, sources, _) = load_extraction_state_from_reader(
        archive,
        to,
        passwords,
        None,
        Some(&wanted),
        Some(headers),
        ExtractionWork {
            skip_unselected_frame_validation: true,
            bounded_work: None,
        },
        None,
    )?;
    let Some(TocEntry::File(entry)) = toc.get(&archive_path) else {
        return Err(format!("{path} is not a file in the archive").into());
    };
    let source = sources
        .get(&archive_path)
        .ok_or_else(|| format!("missing extraction source for {path}"))?;
    if !matches!(source.kind, ExtractedKind::File) || source.entry != *entry {
        return Err(format!("extraction source mismatch for {path}").into());
    }
    write_single_file_from_state(archive, path, output, entry, source, true, false)
}

fn escape_glob(path: &str) -> String {
    let mut escaped = String::with_capacity(path.len());
    for character in path.chars() {
        if matches!(character, '*' | '?' | '[' | '{') {
            escaped.push('[');
            escaped.push(character);
            escaped.push(']');
        } else {
            escaped.push(character);
        }
    }
    escaped
}

pub fn extract_archive_with_options(
    archive: &str,
    destination: &Path,
    dry_run: bool,
    to: Option<&str>,
    password: Option<&[u8]>,
    collision_policy: CollisionPolicy,
    existing_policy: ExistingPolicy,
) -> Result<ExtractionPlan, Box<dyn std::error::Error>> {
    extract_archive_with_progress(
        archive,
        destination,
        ExtractionOptions {
            dry_run,
            to,
            collision_policy,
            existing_policy,
            restore_metadata: false,
            restore_symlinks: false,
            allow_external_link_targets: false,
            restore_devices: false,
            strip_top_level: false,
        },
        password,
        None,
    )
}

#[derive(Clone)]
pub struct ExtractionPlan {
    pub toc: Toc,
    pub directories: Vec<PathBuf>,
    pub files: Vec<(PathBuf, FileEntry, ExtractedKind)>,
}

pub fn extract_archive_with_progress(
    archive: &str,
    destination: &Path,
    options: ExtractionOptions<'_>,
    password: Option<&[u8]>,
    progress: Option<&dyn Progress>,
) -> Result<ExtractionPlan, Box<dyn std::error::Error>> {
    extract_archive_with_progress_and_filters(
        archive,
        destination,
        options,
        password,
        progress,
        &FilterSet::default(),
    )
}

pub fn extract_archive_with_progress_and_filters(
    archive: &str,
    destination: &Path,
    options: ExtractionOptions<'_>,
    password: Option<&[u8]>,
    progress: Option<&dyn Progress>,
    filters: &FilterSet,
) -> Result<ExtractionPlan, Box<dyn std::error::Error>> {
    let passwords = PasswordSet::new(password.map(<[u8]>::to_vec));
    let mut source_passwords = InputArchivePasswords::default();
    if let (Some(password), Some(ImportArchiveKind::Rar)) =
        (password, import_archive_kind(Path::new(archive)))
    {
        source_passwords.insert(PathBuf::from(archive), password);
    }
    extract_archive_with_source_passwords_progress_and_filters(
        archive,
        destination,
        options,
        &passwords,
        &source_passwords,
        progress,
        filters,
    )
}

/// Extracts a ZAR archive or supported external archive with passwords supplied
/// for the archive's encrypted commit history and per-input source files.
#[allow(clippy::too_many_arguments)]
pub fn extract_archive_with_source_passwords_progress_and_filters(
    archive: &str,
    destination: &Path,
    options: ExtractionOptions<'_>,
    passwords: &PasswordSet,
    source_passwords: &super::InputArchivePasswords,
    progress: Option<&dyn Progress>,
    filters: &FilterSet,
) -> Result<ExtractionPlan, Box<dyn std::error::Error>> {
    if let Some(kind) = import_archive_kind(Path::new(archive)) {
        return extract_external_archive(
            Path::new(archive),
            destination,
            options,
            passwords,
            source_passwords,
            progress,
            filters,
            kind,
        );
    }
    extract_archive_with_passwords_progress_and_filters(
        archive,
        destination,
        options,
        passwords,
        progress,
        filters,
    )
}

struct DirectExtractionGuard {
    destination: PathBuf,
    existed: bool,
    armed: bool,
}

impl DirectExtractionGuard {
    fn new(destination: &Path, existed: bool) -> Self {
        Self {
            destination: destination.to_path_buf(),
            existed,
            armed: true,
        }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for DirectExtractionGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        if !self.existed {
            let _ = std::fs::remove_dir_all(&self.destination);
            return;
        }
        let Ok(entries) = std::fs::read_dir(&self.destination) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                let _ = std::fs::remove_dir_all(path);
            } else {
                let _ = std::fs::remove_file(path);
            }
        }
    }
}

fn direct_tar_destination(
    destination: &Path,
    options: ExtractionOptions<'_>,
    filters: &FilterSet,
    kind: ImportArchiveKind,
) -> Result<Option<(PathBuf, bool)>, Box<dyn std::error::Error>> {
    if !matches!(
        kind,
        ImportArchiveKind::Tar
            | ImportArchiveKind::TarBzip2
            | ImportArchiveKind::TarGz
            | ImportArchiveKind::TarXz
            | ImportArchiveKind::TarLzma
            | ImportArchiveKind::TarZstd
    ) || options.dry_run
        || options.restore_metadata
        || options.restore_symlinks
        || options.restore_devices
        || options.strip_top_level
        || options.collision_policy != CollisionPolicy::Error
        || !filters.is_unrestricted()
    {
        return Ok(None);
    }
    let existed = match std::fs::symlink_metadata(destination) {
        Ok(metadata) => {
            if !metadata.is_dir() || std::fs::read_dir(destination)?.next().is_some() {
                return Ok(None);
            }
            true
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            create_destination_directory(destination)?;
            false
        }
        Err(error) => return Err(error.into()),
    };
    Ok(Some((destination.canonicalize()?, existed)))
}

fn finish_direct_tar_extraction(
    destination: &Path,
    entries: Vec<super::pipeline::TreeEntry>,
    progress: &ProgressReporter<'_>,
    mut guard: Option<DirectExtractionGuard>,
) -> Result<ExtractionPlan, Box<dyn std::error::Error>> {
    let mut toc = Toc::default();
    let mut changes = Vec::with_capacity(entries.len());
    let mut directories = Vec::new();
    let mut files = Vec::new();
    let mut total_bytes = 0_u64;
    for entry in entries {
        progress.check_cancelled()?;
        let super::pipeline::TreeEntry {
            archive_path,
            kind,
            size,
            ..
        } = entry;
        let path = ArchivePath::new(archive_path)?;
        let target = path
            .as_str()
            .split('/')
            .fold(destination.to_path_buf(), |path, component| {
                path.join(component)
            });
        match kind {
            TreeEntryKind::Directory => {
                changes.push(crate::TocChange::PutDirectory { path });
                directories.push(target);
            }
            TreeEntryKind::File => {
                let entry = FileEntry::new(size, if size == 0 { Vec::new() } else { vec![1] })?;
                total_bytes = total_bytes
                    .checked_add(size)
                    .ok_or("archive size overflow")?;
                changes.push(crate::TocChange::PutFile {
                    path,
                    entry: entry.clone(),
                });
                files.push((target, entry, ExtractedKind::File));
            }
            _ => {}
        }
    }
    toc.apply_commit(&changes)?;
    let summary = InputSummary {
        files: files.len() as u64,
        directories: directories.len() as u64,
        total_bytes,
        ..InputSummary::default()
    };
    progress.extraction_summary(&summary);
    if let Some(guard) = guard.as_mut() {
        guard.disarm();
    }
    Ok(ExtractionPlan {
        toc,
        directories,
        files,
    })
}

#[allow(clippy::too_many_arguments)]
fn extract_external_archive(
    archive: &Path,
    destination: &Path,
    options: ExtractionOptions<'_>,
    passwords: &PasswordSet,
    source_passwords: &super::InputArchivePasswords,
    callback: Option<&dyn Progress>,
    filters: &FilterSet,
    kind: ImportArchiveKind,
) -> Result<ExtractionPlan, Box<dyn std::error::Error>> {
    if !archive.is_file() {
        return Err(format!("input archive is not a file: {}", archive.display()).into());
    }
    let progress = ProgressReporter::new(callback);
    progress.check_cancelled()?;
    let direct = direct_tar_destination(destination, options, filters, kind)?;
    let direct_tar = direct.is_some();
    let (_temporary, temporary_root, direct_guard) = if let Some((root, existed)) = direct {
        (
            None,
            root,
            Some(DirectExtractionGuard::new(destination, existed)),
        )
    } else {
        let parent = destination
            .ancestors()
            .map(|path| {
                if path.as_os_str().is_empty() {
                    Path::new(".")
                } else {
                    path
                }
            })
            .find(|path| path.is_dir())
            .ok_or("no accessible directory for temporary extraction files")?;
        let temporary = tempfile::Builder::new()
            .prefix(".zar-extract-")
            .tempdir_in(parent)?;
        let root = temporary.path().canonicalize()?;
        (Some(temporary), root, None)
    };
    progress.set_message("Unpacking archive");
    let mut special_entries = Vec::new();
    let tar_metadata = match kind {
        ImportArchiveKind::Zip => {
            special_entries = extract_zip_parallel_with_password(
                archive,
                &temporary_root,
                &progress,
                passwords.default_password(),
            )?;
            None
        }
        ImportArchiveKind::SevenZip => {
            special_entries = extract_7z_with_password(
                archive,
                &temporary_root,
                &progress,
                passwords.default_password(),
            )?;
            None
        }
        ImportArchiveKind::Rar => {
            extract_rar_with_password(
                archive,
                &temporary_root,
                &progress,
                source_passwords.get(archive),
            )?;
            None
        }
        ImportArchiveKind::Iso => {
            extract_iso(archive, &temporary_root, &progress)?;
            None
        }
        ImportArchiveKind::Tar => Some(extract_tar(
            File::open(archive)?,
            &temporary_root,
            &progress,
        )?),
        ImportArchiveKind::TarBzip2 => Some(extract_tar(
            bzip2::read::MultiBzDecoder::new(File::open(archive)?),
            &temporary_root,
            &progress,
        )?),
        ImportArchiveKind::TarGz => Some(extract_tar_gzip(archive, &temporary_root, &progress)?),
        ImportArchiveKind::TarXz => Some(extract_tar(
            lzma_rust2::XzReader::new(File::open(archive)?, true),
            &temporary_root,
            &progress,
        )?),
        ImportArchiveKind::TarLzma => Some(extract_tar(
            lzma_rust2::LzmaReader::new_mem_limit(File::open(archive)?, u32::MAX, None)?,
            &temporary_root,
            &progress,
        )?),
        ImportArchiveKind::TarZstd => Some(extract_tar(
            zstd::stream::read::Decoder::new(File::open(archive)?)?,
            &temporary_root,
            &progress,
        )?),
        ImportArchiveKind::Bzip2 => {
            extract_compressed_file(
                bzip2::read::MultiBzDecoder::new(File::open(archive)?),
                &temporary_root,
                archive,
                ".bz2",
                &progress,
            )?;
            None
        }
        ImportArchiveKind::Gzip => {
            extract_compressed_file(
                flate2::read::MultiGzDecoder::new(File::open(archive)?),
                &temporary_root,
                archive,
                ".gz",
                &progress,
            )?;
            None
        }
        ImportArchiveKind::Xz => {
            extract_compressed_file(
                lzma_rust2::XzReader::new(File::open(archive)?, true),
                &temporary_root,
                archive,
                ".xz",
                &progress,
            )?;
            None
        }
        ImportArchiveKind::Zstd => {
            extract_compressed_file(
                zstd::stream::read::Decoder::new(File::open(archive)?)?,
                &temporary_root,
                archive,
                ".zst",
                &progress,
            )?;
            None
        }
    };

    progress.check_cancelled()?;
    let entries = if let Some(tar_metadata) = tar_metadata {
        tar_metadata.into_tree_entries().0
    } else {
        let mut entries = scan_tree(&temporary_root, "")?;
        entries.extend(special_entries);
        entries
    };
    let entries = if direct_tar {
        let mut retained = Vec::with_capacity(entries.len());
        for entry in entries {
            if matches!(&entry.kind, TreeEntryKind::Symlink { .. }) {
                match std::fs::remove_file(&entry.source_path) {
                    Ok(()) => {}
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                    Err(error) => return Err(error.into()),
                }
            } else {
                retained.push(entry);
            }
        }
        retained
    } else {
        entries
    };
    if direct_tar {
        return finish_direct_tar_extraction(destination, entries, &progress, direct_guard);
    }
    let entries = filter_tree_entries(entries, filters);
    progress.check_cancelled()?;
    let mut toc = Toc::default();
    let mut toc_changes = Vec::with_capacity(entries.len());
    let mut planned_directories: Vec<(PathBuf, Option<EntryMetadata>)> = Vec::new();
    let mut regular_files = Vec::new();
    let mut specials = Vec::new();
    for entry in entries {
        progress.check_cancelled()?;
        let source_archive_path = ArchivePath::new(entry.archive_path.clone())?;
        let relative = if options.strip_top_level {
            match source_archive_path.as_str().split_once('/') {
                Some((_, rest)) => rest,
                None if matches!(entry.kind, TreeEntryKind::Directory) => continue,
                None => source_archive_path.as_str(),
            }
        } else {
            source_archive_path.as_str()
        };
        if relative.is_empty() {
            continue;
        }
        let path = ArchivePath::new(relative.to_owned())?;
        let target = relative
            .split('/')
            .fold(destination.to_path_buf(), |path, component| {
                path.join(component)
            });
        match entry.kind {
            TreeEntryKind::Directory => {
                toc_changes.push(crate::TocChange::PutDirectory { path: path.clone() });
                planned_directories.push((target.clone(), None));
            }
            TreeEntryKind::File => {
                toc_changes.push(crate::TocChange::PutFile {
                    path: path.clone(),
                    entry: FileEntry::new(
                        entry.size,
                        if entry.size == 0 { Vec::new() } else { vec![1] },
                    )?,
                });
                regular_files.push((path.clone(), target.clone(), entry.source_path, entry.size));
            }
            TreeEntryKind::Symlink {
                target: link_target,
            } if options.restore_symlinks => {
                toc_changes.push(crate::TocChange::PutSymlink {
                    path: path.clone(),
                    target: link_target.clone(),
                });
                specials.push((target.clone(), ExtractedSource::symlink(link_target, None)));
            }
            TreeEntryKind::WindowsReparsePoint {
                tag,
                data,
                is_directory,
            } if options.restore_symlinks => {
                toc_changes.push(crate::TocChange::PutWindowsReparsePoint {
                    path: path.clone(),
                    tag,
                    data: data.clone(),
                    is_directory,
                });
                specials.push((
                    target.clone(),
                    ExtractedSource::windows_reparse_point(
                        tag,
                        data,
                        is_directory,
                        options.allow_external_link_targets,
                        None,
                    ),
                ));
            }
            TreeEntryKind::NamedPipe if options.restore_devices => {
                toc_changes.push(crate::TocChange::PutNamedPipe { path: path.clone() });
                specials.push((target.clone(), ExtractedSource::named_pipe(None)));
            }
            TreeEntryKind::UnixSocket if options.restore_devices => {
                toc_changes.push(crate::TocChange::PutUnixSocket { path: path.clone() });
                specials.push((target.clone(), ExtractedSource::unix_socket(None)));
            }
            TreeEntryKind::Device { kind, major, minor } if options.restore_devices => {
                toc_changes.push(crate::TocChange::PutDevice {
                    path: path.clone(),
                    kind,
                    major,
                    minor,
                });
                specials.push((
                    target.clone(),
                    ExtractedSource::device(kind, major, minor, None),
                ));
            }
            _ => continue,
        }
    }
    toc.apply_commit(&toc_changes)?;
    let summary = InputSummary {
        files: regular_files.len() as u64,
        directories: planned_directories.len() as u64,
        total_bytes: regular_files
            .iter()
            .try_fold(0_u64, |total, (_, _, _, size)| total.checked_add(*size))
            .ok_or("archive size overflow")?,
        ..InputSummary::default()
    };
    progress.extraction_summary(&summary);
    let mut accepted_directories = Vec::new();
    for (target, metadata) in planned_directories {
        progress.check_cancelled()?;
        if target.exists() && !target.is_dir() {
            return Err(
                format!("destination path is not a directory: {}", target.display()).into(),
            );
        }
        accepted_directories.push((target, metadata));
    }
    let mut accepted_files: Vec<(PathBuf, ExtractedSource)> = Vec::new();
    let mut skipped_targets = std::collections::HashSet::new();
    let mut overwrite_all = None;
    for (_, target, _source_path, size) in &regular_files {
        progress.check_cancelled()?;
        if options.existing_policy != ExistingPolicy::Overwrite && target.exists() {
            match options.existing_policy {
                ExistingPolicy::Skip => {
                    skipped_targets.insert(target.clone());
                    continue;
                }
                ExistingPolicy::Error => {
                    return Err(
                        format!("destination file already exists: {}", target.display()).into(),
                    );
                }
                ExistingPolicy::Ask => {
                    let decision = match overwrite_all {
                        Some(decision) => decision,
                        None => progress
                            .0
                            .ok_or("interactive confirmation is unavailable")?
                            .confirm_overwrite(&format!(
                                "Overwrite `{}`? [y/N/Always/Never] ",
                                target.display()
                            ))?,
                    };
                    match decision {
                        OverwriteDecision::Yes => {}
                        OverwriteDecision::No => {
                            skipped_targets.insert(target.clone());
                            continue;
                        }
                        OverwriteDecision::Always => overwrite_all = Some(OverwriteDecision::Yes),
                        OverwriteDecision::Never => {
                            overwrite_all = Some(OverwriteDecision::No);
                            skipped_targets.insert(target.clone());
                            continue;
                        }
                    }
                }
                ExistingPolicy::Overwrite => unreachable!(),
            }
        }
        accepted_files.push((
            target.clone(),
            ExtractedSource {
                entry: FileEntry::new(*size, if *size == 0 { Vec::new() } else { vec![1] })?,
                blocks: Vec::new(),
                metadata: None,
                kind: ExtractedKind::File,
                hard_link_group: None,
            },
        ));
    }
    for (target, source) in &specials {
        progress.check_cancelled()?;
        validate_special_target(target, destination, &source.kind)?;
        accepted_files.push((target.clone(), source.clone()));
    }
    let plan = ExtractionPlan {
        toc,
        directories: accepted_directories
            .iter()
            .map(|(path, _)| path.clone())
            .collect(),
        files: accepted_files
            .iter()
            .map(|(path, source)| (path.clone(), source.entry.clone(), source.kind.clone()))
            .collect(),
    };
    if options.dry_run {
        progress.check_cancelled()?;
        return Ok(plan);
    }
    let selected_total = accepted_files
        .iter()
        .filter(|(_, source)| matches!(source.kind, ExtractedKind::File))
        .try_fold(accepted_files.len() as u64, |total, (_, source)| {
            total.checked_add(source.entry.size)
        })
        .ok_or("extraction progress size overflow")?;
    progress.reset_phase("Extracting files", selected_total.max(1));
    progress.check_cancelled()?;
    let directory_paths = accepted_directories
        .iter()
        .map(|(path, _)| path.clone())
        .collect::<Vec<_>>();
    validate_destination_paths(
        destination,
        &directory_paths,
        &accepted_files,
        options.existing_policy,
    )?;
    create_destination_directory(destination)?;
    let mut all_dirs = std::collections::BTreeSet::new();
    for directory in &directory_paths {
        all_dirs.insert(directory.clone());
    }
    for (target, _) in &accepted_files {
        if let Some(parent) = target.parent() {
            all_dirs.insert(parent.to_path_buf());
        }
    }
    let mut ensured_directories = std::collections::HashSet::new();
    for directory in &all_dirs {
        progress.check_cancelled()?;
        ensure_directory_no_follow(destination, directory, &mut ensured_directories)?;
    }
    for (target, source) in &specials {
        progress.check_cancelled()?;
        if let Some(parent) = target.parent() {
            ensure_directory_no_follow(destination, parent, &mut ensured_directories)?;
        }
        create_special_entry(destination, target, &source.kind, options.existing_policy)?;
    }
    let copy_file = |(_, target, source_path, size): &(ArchivePath, PathBuf, PathBuf, u64)|
     -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        if !target.exists() || options.existing_policy == ExistingPolicy::Overwrite {
            if target.exists() {
                std::fs::remove_file(target)?;
            }
            match std::fs::rename(source_path, target) {
                Ok(()) => {
                    progress.inc(*size);
                    progress.inc(1);
                    return Ok(());
                }
                Err(error) if error.kind() == io::ErrorKind::CrossesDevices => {}
                Err(error) => return Err(error.into()),
            }
        }
        let mut input = BufReader::new(File::open(source_path)?);
        let mut output =
            match create_extraction_file(destination, target, options.existing_policy) {
                Ok(output) => output,
                Err(error)
                    if options.existing_policy == ExistingPolicy::Skip
                        && error.kind() == io::ErrorKind::AlreadyExists =>
                {
                    return Ok(());
                }
                Err(error) => return Err(error.into()),
            };
        let copied = copy_interruptibly(&mut input, &mut output, &progress)?;
        if copied != *size {
            return Err(format!("extracted size mismatch for {}", target.display()).into());
        }
        progress.inc(copied);
        progress.inc(1);
        Ok(())
    };
    let is_selected = |(_, target, _, _): &&(ArchivePath, PathBuf, PathBuf, u64)| {
        !skipped_targets.contains(target)
    };
    #[cfg(target_os = "wasi")]
    regular_files
        .iter()
        .filter(is_selected)
        .try_for_each(copy_file)
        .map_err(extraction_worker_error)?;
    #[cfg(not(target_os = "wasi"))]
    {
        let pool = super::worker_priority::worker_pool(
            compression_worker_count(CREATE_BLOCK_SIZE),
            "zarc-extract",
            super::worker_priority::worker_priority(),
        )?;
        pool.install(|| {
            regular_files
                .par_iter()
                .filter(is_selected)
                .try_for_each(copy_file)
        })
        .map_err(extraction_worker_error)?;
    }
    Ok(plan)
}

/// Extracts entries whose commits are visible with `passwords`. Commits with
/// locked headers are skipped, so the resulting plan may be a partial view.
pub fn extract_archive_with_passwords_progress_and_filters(
    archive: &str,
    destination: &Path,
    options: ExtractionOptions<'_>,
    passwords: &PasswordSet,
    progress: Option<&dyn Progress>,
    filters: &FilterSet,
) -> Result<ExtractionPlan, Box<dyn std::error::Error>> {
    extract_archive_with_passwords_progress_and_filters_and_frame_validation(
        archive,
        destination,
        options,
        passwords,
        progress,
        filters,
        false,
    )
}

/// Extracts selected entries, optionally skipping unselected frame checks when an index is available.
/// Selected frames and the block index are always validated; without an index all frames are scanned.
pub fn extract_archive_with_passwords_progress_and_filters_and_frame_validation(
    archive: &str,
    destination: &Path,
    options: ExtractionOptions<'_>,
    passwords: &PasswordSet,
    progress: Option<&dyn Progress>,
    filters: &FilterSet,
    skip_unselected_frame_validation: bool,
) -> Result<ExtractionPlan, Box<dyn std::error::Error>> {
    extract_archive_with_validation_options(
        archive,
        destination,
        options,
        passwords,
        progress,
        filters,
        ExtractionFrameValidation {
            skip_unselected: skip_unselected_frame_validation,
            validate_on_read: true,
        },
    )
}

/// Controls frame validation during extraction.
#[derive(Debug, Clone, Copy)]
pub struct ExtractionFrameValidation {
    /// Skip validation of unselected frames where an index permits it.
    pub skip_unselected: bool,
    /// Recheck frame checksums when reading data for output.
    pub validate_on_read: bool,
}

impl Default for ExtractionFrameValidation {
    fn default() -> Self {
        Self {
            skip_unselected: false,
            validate_on_read: true,
        }
    }
}

/// Extracts selected entries with configurable frame checks.
pub fn extract_archive_with_validation_options(
    archive: &str,
    destination: &Path,
    options: ExtractionOptions<'_>,
    passwords: &PasswordSet,
    progress: Option<&dyn Progress>,
    filters: &FilterSet,
    validation: ExtractionFrameValidation,
) -> Result<ExtractionPlan, Box<dyn std::error::Error>> {
    extract_archive_impl(
        archive,
        destination,
        options,
        progress,
        filters,
        ExtractionPreparation::Validate {
            passwords,
            skip_unselected_frame_validation: validation.skip_unselected,
            selection: None,
        },
        validation.validate_on_read,
    )
}

/// Extracts the changes from an inclusive commit range or matching commit names.
#[allow(clippy::too_many_arguments)]
pub fn extract_archive_with_selection(
    archive: &str,
    destination: &Path,
    options: ExtractionOptions<'_>,
    selection: super::CommitSelection<'_>,
    passwords: &PasswordSet,
    progress: Option<&dyn Progress>,
    filters: &FilterSet,
    validation: ExtractionFrameValidation,
) -> Result<ExtractionPlan, Box<dyn std::error::Error>> {
    if options.to.is_some() && options.to != selection.to {
        return Err(
            "extraction options and commit selection specify different last commits".into(),
        );
    }
    if import_archive_kind(Path::new(archive)).is_some() {
        return Err("commit selection is only supported for ZAR archives".into());
    }
    extract_archive_impl(
        archive,
        destination,
        options,
        progress,
        filters,
        ExtractionPreparation::Validate {
            passwords,
            skip_unselected_frame_validation: validation.skip_unselected,
            selection: Some(selection),
        },
        validation.validate_on_read,
    )
}

enum ExtractionPreparation<'a> {
    Validate {
        passwords: &'a PasswordSet,
        skip_unselected_frame_validation: bool,
        selection: Option<super::CommitSelection<'a>>,
    },
    Prepared(&'a PreparedExtraction),
}

fn extract_archive_impl(
    archive: &str,
    destination: &Path,
    options: ExtractionOptions<'_>,
    progress: Option<&dyn Progress>,
    filters: &FilterSet,
    preparation: ExtractionPreparation<'_>,
    validate_blocks: bool,
) -> Result<ExtractionPlan, Box<dyn std::error::Error>> {
    let default_passwords = PasswordSet::default();
    let (passwords, skip_unselected_frame_validation, selection, prepared, prepared_cache) =
        match preparation {
            ExtractionPreparation::Validate {
                passwords,
                skip_unselected_frame_validation,
                selection,
            } => (
                passwords,
                skip_unselected_frame_validation,
                selection,
                None,
                None,
            ),
            ExtractionPreparation::Prepared(prepared) => (
                &default_passwords,
                false,
                None,
                Some(&prepared.state),
                Some(prepared.shared_cache.clone()),
            ),
        };
    if let Some(kind) = import_archive_kind(Path::new(archive)) {
        return extract_external_archive(
            Path::new(archive),
            destination,
            options,
            passwords,
            &InputArchivePasswords::default(),
            progress,
            filters,
            kind,
        );
    }
    let mut dest_buf = destination.canonicalize().unwrap_or_else(|_| {
        if destination.is_relative() {
            std::env::current_dir()
                .map(|cwd| cwd.join(destination))
                .unwrap_or_else(|_| destination.to_path_buf())
        } else {
            destination.to_path_buf()
        }
    });
    if let Ok(stripped) = dest_buf.strip_prefix(r"\\?\") {
        dest_buf = stripped.to_path_buf();
    }
    let destination = dest_buf.as_path();
    let case_sensitive = is_case_sensitive(
        destination
            .ancestors()
            .find(|ancestor| ancestor.is_dir())
            .unwrap_or(Path::new(".")),
    )?;
    let ExtractionOptions {
        dry_run,
        to,
        collision_policy,
        existing_policy,
        restore_metadata,
        restore_symlinks,
        allow_external_link_targets: _,
        restore_devices,
        strip_top_level,
    } = options;
    let progress = ProgressReporter::new(progress);
    progress.check_cancelled()?;
    let archive_size = File::open(archive)?.metadata()?.len().saturating_sub(4);
    progress.start_phase("Reading archive headers", archive_size.max(1));
    let headers = if prepared.is_none() {
        Some(load_selected_extraction_headers(
            &mut File::open(archive)?,
            selection.unwrap_or(super::CommitSelection {
                to,
                ..Default::default()
            }),
            passwords,
            Some(&progress),
        )?)
    } else {
        None
    };
    let full_toc = prepared
        .map(|state| &state.0)
        .or(headers.as_ref().map(|headers| &headers.toc))
        .unwrap();
    progress.check_cancelled()?;
    let toc = filters.filter_toc(full_toc)?;
    progress.reset_phase("Planning extraction", archive_size.max(1));
    let summary = summarize_toc(&toc, restore_symlinks, restore_devices)?;
    progress.extraction_summary(&summary);
    let loaded;
    let shared_cache: Option<std::sync::Arc<SharedBlockCache>>;
    let (_, extraction_sources, entry_metadata) = if let Some(state) = prepared {
        shared_cache = prepared_cache;
        state
    } else if dry_run {
        shared_cache = None;
        loaded = load_extraction_state_impl(
            archive,
            to,
            passwords,
            None,
            Some(filters),
            headers,
            skip_unselected_frame_validation,
            None,
        )?;
        &loaded
    } else {
        progress.reset_phase("Preparing extraction", archive_size.max(1));
        progress.set_message(if skip_unselected_frame_validation {
            "Preparing selected data frames"
        } else {
            "Validating data frames"
        });
        // Retain blocks that validation authenticates and decodes so the
        // extraction workers below can reuse them instead of decoding twice.
        let cache = std::sync::Arc::new(SharedBlockCache::new(SHARED_VALIDATION_CACHE_BYTES));
        loaded = load_extraction_state_impl(
            archive,
            to,
            passwords,
            Some(&progress),
            Some(filters),
            headers,
            skip_unselected_frame_validation,
            Some(cache.as_ref()),
        )?;
        shared_cache = Some(cache);
        &loaded
    };
    progress.check_cancelled()?;
    validate_interactive_policies(
        progress.0.is_some_and(Progress::is_interactive),
        collision_policy,
        existing_policy,
    )?;
    let mut planned_files: Vec<(PathBuf, ExtractedSource)> = Vec::new();
    let mut planned_directories = Vec::new();
    let mut collision_indices = HashMap::<String, (usize, String)>::with_capacity(toc.len());
    let mut replace_all_collisions = None;
    let mut reserved_paths: HashSet<String> = toc
        .iter()
        .map(|(path, _)| extraction_collision_key(path.as_str(), case_sensitive))
        .collect();

    for (path, entry) in toc.iter() {
        progress.check_cancelled()?;
        let relative = if strip_top_level {
            match path.as_str().split_once('/') {
                Some((_, rest)) => rest,
                None if matches!(entry, TocEntry::Directory) => continue,
                None => path.as_str(),
            }
        } else {
            path.as_str()
        };
        let target = relative
            .split('/')
            .fold(destination.to_path_buf(), |target, component| {
                target.join(component)
            });
        match entry {
            TocEntry::Directory => {
                planned_directories.push((target, entry_metadata.get(path).cloned()))
            }
            TocEntry::File(file_entry) => {
                let source = extraction_sources
                    .get(path)
                    .ok_or_else(|| format!("missing extraction source for {path}"))?;
                if !matches!(source.kind, ExtractedKind::File) || source.entry != *file_entry {
                    return Err(format!("extraction source mismatch for {path}").into());
                }
                let mut source = source.clone();
                source.metadata = entry_metadata.get(path).cloned();
                source.hard_link_group = toc.hard_link_group(path);
                let collision_key = extraction_collision_key(relative, case_sensitive);
                if let Some((index, colliding_path)) = collision_indices.get(&collision_key) {
                    match collision_policy {
                        CollisionPolicy::Error => {
                            return Err(format!(
                                "destination path collision: {path} collides with {colliding_path}"
                            )
                            .into());
                        }
                        CollisionPolicy::First => continue,
                        CollisionPolicy::Latest => {
                            planned_files[*index] = (target, source.clone());
                            continue;
                        }
                        CollisionPolicy::Rename => {
                            let renamed =
                                next_renamed_path(&target, &mut reserved_paths, case_sensitive);
                            planned_files.push((renamed, source.clone()));
                            continue;
                        }
                        CollisionPolicy::Ask => {
                            let decision = match replace_all_collisions {
                                Some(decision) => decision,
                                None => progress.0.unwrap().confirm_overwrite(&format!(
                                    "Replace colliding extraction entry with `{path}`? [y/N/Always/Never] "
                                ))?,
                            };
                            let replace = match decision {
                                OverwriteDecision::Yes => true,
                                OverwriteDecision::No => false,
                                OverwriteDecision::Always => {
                                    replace_all_collisions = Some(OverwriteDecision::Yes);
                                    true
                                }
                                OverwriteDecision::Never => {
                                    replace_all_collisions = Some(OverwriteDecision::No);
                                    false
                                }
                            };
                            if replace {
                                planned_files[*index] = (target, source.clone());
                            }
                            continue;
                        }
                    }
                }
                collision_indices.insert(collision_key, (planned_files.len(), path.to_string()));
                planned_files.push((target, source));
            }
            TocEntry::Symlink {
                target: link_target,
            } => {
                if restore_symlinks {
                    planned_files.push((
                        target,
                        ExtractedSource::symlink(
                            link_target.clone(),
                            entry_metadata.get(path).cloned(),
                        ),
                    ));
                }
            }
            TocEntry::WindowsReparsePoint {
                tag,
                data,
                is_directory,
            } => {
                if restore_symlinks {
                    planned_files.push((
                        target,
                        ExtractedSource::windows_reparse_point(
                            *tag,
                            data.clone(),
                            *is_directory,
                            options.allow_external_link_targets,
                            entry_metadata.get(path).cloned(),
                        ),
                    ));
                }
            }
            TocEntry::NamedPipe => planned_files.push((
                target,
                ExtractedSource::named_pipe(entry_metadata.get(path).cloned()),
            )),
            TocEntry::UnixSocket => planned_files.push((
                target,
                ExtractedSource::unix_socket(entry_metadata.get(path).cloned()),
            )),
            TocEntry::Device { kind, major, minor } if restore_devices => planned_files.push((
                target,
                ExtractedSource::device(*kind, *major, *minor, entry_metadata.get(path).cloned()),
            )),
            TocEntry::Device { .. } => {}
        }
    }

    let mut accepted_directories = Vec::new();
    for (target, metadata) in &planned_directories {
        progress.check_cancelled()?;
        if target.exists() && !target.is_dir() {
            return Err(
                format!("destination path is not a directory: {}", target.display()).into(),
            );
        }
        accepted_directories.push((target.clone(), metadata.clone()));
    }
    let mut accepted_files = Vec::new();
    let mut overwrite_all = None;
    for (target, source) in planned_files {
        progress.check_cancelled()?;
        if !matches!(source.kind, ExtractedKind::File) {
            validate_special_target(&target, destination, &source.kind)?;
            let exists = std::fs::symlink_metadata(&target).is_ok();
            if exists {
                match existing_policy {
                    ExistingPolicy::Overwrite => {}
                    ExistingPolicy::Skip => continue,
                    ExistingPolicy::Error => {
                        return Err(format!(
                            "destination path already exists: {}",
                            target.display()
                        )
                        .into());
                    }
                    ExistingPolicy::Ask => {
                        let decision = if overwrite_all == Some(OverwriteDecision::No) {
                            OverwriteDecision::No
                        } else if overwrite_all == Some(OverwriteDecision::Yes) {
                            OverwriteDecision::Yes
                        } else {
                            progress.0.unwrap().confirm_overwrite(&format!(
                                "Replace `{}`? [y/N/Always/Never] ",
                                target.display()
                            ))?
                        };
                        match decision {
                            OverwriteDecision::Yes => {}
                            OverwriteDecision::No => continue,
                            OverwriteDecision::Always => {
                                overwrite_all = Some(OverwriteDecision::Yes)
                            }
                            OverwriteDecision::Never => {
                                overwrite_all = Some(OverwriteDecision::No);
                                continue;
                            }
                        }
                    }
                }
            }
            accepted_files.push((target, source));
            continue;
        }
        if existing_policy != ExistingPolicy::Overwrite && target.exists() {
            match existing_policy {
                ExistingPolicy::Overwrite => unreachable!(),
                ExistingPolicy::Skip => continue,
                ExistingPolicy::Error => {
                    return Err(
                        format!("destination file already exists: {}", target.display()).into(),
                    );
                }
                ExistingPolicy::Ask => {
                    let decision = match overwrite_all {
                        Some(decision) => decision,
                        None => progress.0.unwrap().confirm_overwrite(&format!(
                            "Overwrite `{}`? [y/N/Always/Never] ",
                            target.display()
                        ))?,
                    };
                    match decision {
                        OverwriteDecision::Yes => {}
                        OverwriteDecision::No => continue,
                        OverwriteDecision::Always => overwrite_all = Some(OverwriteDecision::Yes),
                        OverwriteDecision::Never => {
                            overwrite_all = Some(OverwriteDecision::No);
                            continue;
                        }
                    }
                }
            }
        }
        accepted_files.push((target, source));
    }

    let plan = ExtractionPlan {
        toc,
        directories: accepted_directories
            .iter()
            .map(|(path, _)| path.clone())
            .collect(),
        files: accepted_files
            .iter()
            .map(|(path, source)| (path.clone(), source.entry.clone(), source.kind.clone()))
            .collect(),
    };
    if dry_run {
        progress.check_cancelled()?;
        return Ok(plan);
    }

    let total_progress = accepted_files
        .iter()
        .try_fold(accepted_files.len() as u64, |total, (_, source)| {
            let bytes = if matches!(source.kind, ExtractedKind::File) {
                source.entry.size
            } else {
                0
            };
            total.checked_add(bytes)
        })
        .ok_or("extraction progress size overflow")?;
    progress.reset_phase("Extracting files", total_progress.max(1));
    progress.check_cancelled()?;
    let directory_paths = accepted_directories
        .iter()
        .map(|(path, _)| path.clone())
        .collect::<Vec<_>>();
    validate_destination_paths(
        destination,
        &directory_paths,
        &accepted_files,
        existing_policy,
    )?;
    create_destination_directory(destination)?;
    let mut all_dirs = std::collections::BTreeSet::new();
    for (directory, _) in &accepted_directories {
        all_dirs.insert(directory.clone());
    }
    for (target, _) in &accepted_files {
        if let Some(parent) = target.parent() {
            all_dirs.insert(parent.to_path_buf());
        }
    }
    let mut ensured_directories = std::collections::HashSet::new();
    for directory in &all_dirs {
        progress.check_cancelled()?;
        ensure_directory_no_follow(destination, directory, &mut ensured_directories)?;
    }

    let mut regular_files = Vec::new();
    for (target, source) in accepted_files {
        progress.check_cancelled()?;
        if matches!(source.kind, ExtractedKind::File) {
            regular_files.push((target, source));
            continue;
        }
        progress.set_message(format!("Extracting {}", target.display()));
        if let Some(parent) = target.parent() {
            ensure_directory_no_follow(destination, parent, &mut ensured_directories)?;
        }
        create_special_entry(destination, &target, &source.kind, existing_policy)?;
        apply_special_metadata(
            &target,
            source.metadata.as_ref(),
            restore_metadata,
            progress.0,
        )?;
        if restore_metadata {
            restore_special_timestamps(destination, &target, source.metadata.as_ref(), progress.0)?;
        }
        progress.inc(1);
    }
    let mut hard_link_groups = BTreeMap::<u64, Vec<PathBuf>>::new();
    for (target, source) in &regular_files {
        if let Some(group) = &source.hard_link_group {
            hard_link_groups
                .entry(*group)
                .or_default()
                .push(target.clone());
        }
    }
    regular_files.sort_by_key(|(_, source)| {
        (
            source.blocks.first().map(|b| b.offset).unwrap_or(0),
            source.blocks.len() != 1,
        )
    });
    let base_groups: Vec<_> = regular_files
        .chunk_by(|(_, left), (_, right)| {
            left.blocks.len() == 1
                && right.blocks.len() == 1
                && left.blocks.first().map(|block| block.offset)
                    == right.blocks.first().map(|block| block.offset)
        })
        .collect();
    #[cfg(not(target_os = "wasi"))]
    let workers = compression_worker_count(CREATE_BLOCK_SIZE);
    #[cfg(not(target_os = "wasi"))]
    let groups = plan_extraction_groups(
        base_groups,
        workers,
        archive,
        validate_blocks,
        &shared_cache,
    )
    .map_err(extraction_worker_error)?;
    #[cfg(target_os = "wasi")]
    let groups = base_groups;

    #[cfg(target_os = "wasi")]
    {
        // One reader for all groups so its decoded-block and directory caches
        // persist across files instead of being rebuilt per group.
        let mut reader = match &shared_cache {
            Some(cache) => {
                ExtractionReader::open_with_shared_cache(archive, validate_blocks, cache.clone())?
            }
            None => ExtractionReader::open(archive, validate_blocks)?,
        };
        for group in groups {
            for (target, source) in group {
                extract_regular_file(
                    &mut reader,
                    destination,
                    target,
                    source,
                    existing_policy,
                    restore_metadata,
                    progress.0,
                )
                .map_err(extraction_worker_error)?;
            }
        }
    }

    #[cfg(not(target_os = "wasi"))]
    {
        let parallel_files = super::worker_priority::worker_pool(
            workers,
            "zarc-extract",
            super::worker_priority::worker_priority(),
        )?;
        parallel_files
            .install(|| {
                groups.into_par_iter().try_for_each_init(
                    || match &shared_cache {
                        Some(cache) => ExtractionReader::open_with_shared_cache(
                            archive,
                            validate_blocks,
                            cache.clone(),
                        ),
                        None => ExtractionReader::open(archive, validate_blocks),
                    },
                    |reader, group| {
                        let reader = match reader {
                            Ok(reader) => reader,
                            Err(error) => {
                                return Err(Box::new(ExtractionFailure::wrap(io::Error::new(
                                    error.kind(),
                                    error.to_string(),
                                )))
                                    as Box<dyn std::error::Error + Send + Sync>);
                            }
                        };
                        // Keep decoded blocks cached across groups: the cache is
                        // byte-bounded, and deduplicated content is often referenced
                        // by files in later groups.
                        for (target, source) in group {
                            extract_regular_file(
                                reader,
                                destination,
                                target,
                                source,
                                existing_policy,
                                restore_metadata,
                                progress.0,
                            )?;
                        }
                        Ok(())
                    },
                )
            })
            .map_err(extraction_worker_error)?;
    }
    for paths in hard_link_groups.values() {
        let Some((anchor, aliases)) = paths.split_first() else {
            continue;
        };
        for alias in aliases {
            progress.check_cancelled()?;
            std::fs::remove_file(alias)?;
            std::fs::hard_link(anchor, alias)?;
        }
    }
    if restore_metadata {
        progress.check_cancelled()?;
        restore_directory_metadata(destination, &accepted_directories, progress.0)?;
    }
    Ok(plan)
}

fn summarize_toc(
    toc: &Toc,
    restore_symlinks: bool,
    restore_devices: bool,
) -> Result<InputSummary, Box<dyn std::error::Error>> {
    let mut summary = InputSummary::default();
    for (_, entry) in toc.iter() {
        match entry {
            TocEntry::Directory => summary.directories += 1,
            TocEntry::File(file) => {
                summary.files += 1;
                summary.total_bytes = summary
                    .total_bytes
                    .checked_add(file.size)
                    .ok_or("extraction size estimate overflow")?;
                if file.size == 0 {
                    summary.empty_files += 1;
                } else if file.size <= 8 {
                    summary.tiny_files += 1;
                } else if file.size < 8 * 1024 * 1024 {
                    summary.small_files += 1;
                } else {
                    summary.big_files += 1;
                }
            }
            TocEntry::Symlink { .. } if restore_symlinks => summary.symlinks += 1,
            TocEntry::WindowsReparsePoint { .. } if restore_symlinks => summary.symlinks += 1,
            TocEntry::NamedPipe => summary.named_pipes += 1,
            TocEntry::UnixSocket => summary.other_special += 1,
            TocEntry::Device { .. } if restore_devices => summary.devices += 1,
            TocEntry::Symlink { .. }
            | TocEntry::WindowsReparsePoint { .. }
            | TocEntry::Device { .. } => {}
        }
    }
    Ok(summary)
}

#[derive(Debug)]
struct ExtractionFailure {
    message: String,
    source: Option<Box<dyn std::error::Error + Send + Sync>>,
}

impl ExtractionFailure {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            source: None,
        }
    }
    fn wrap(error: impl std::error::Error + Send + Sync + 'static) -> Self {
        Self {
            message: error.to_string(),
            source: Some(Box::new(error)),
        }
    }

    fn from_send_sync(error: Box<dyn std::error::Error + Send + Sync>) -> Self {
        Self {
            message: error.to_string(),
            source: Some(error),
        }
    }

    fn from_error(error: Box<dyn std::error::Error>) -> Self {
        if let Some(io_error) = error.downcast_ref::<io::Error>() {
            return Self::wrap(io::Error::new(io_error.kind(), error.to_string()));
        }
        Self::new(error.to_string())
    }
}

impl std::fmt::Display for ExtractionFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}
impl std::error::Error for ExtractionFailure {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.source
            .as_deref()
            .map(|error| error as &(dyn std::error::Error + 'static))
    }
}

fn extraction_worker_error(
    error: Box<dyn std::error::Error + Send + Sync>,
) -> Box<dyn std::error::Error> {
    Box::new(ExtractionFailure::from_send_sync(error))
}

/// Identity snapshot of an archive file, used to gate reuse of blocks that
/// were authenticated during the validation phase. If the archive changes
/// between validation and extraction, cached blocks are not trusted.
#[derive(Clone, Copy, PartialEq, Eq)]
struct ArchiveIdentity {
    len: u64,
    modified: SystemTime,
    #[cfg(unix)]
    unix: (u64, u64, i64, i64),
}

impl ArchiveIdentity {
    fn capture(metadata: &std::fs::Metadata) -> io::Result<Self> {
        Ok(Self {
            len: metadata.len(),
            modified: metadata.modified()?,
            #[cfg(unix)]
            unix: {
                use std::os::unix::fs::MetadataExt;
                (
                    metadata.dev(),
                    metadata.ino(),
                    metadata.ctime(),
                    metadata.ctime_nsec(),
                )
            },
        })
    }
}

/// A block that the validation phase already authenticated and (partially)
/// decoded, retained for reuse by extraction workers.
///
/// Cloning a `SharedBlock` copies the contents; the copy is a memcpy, which is
/// still far cheaper than repeating decryption and decompression.
#[derive(Clone)]
struct SharedBlock {
    contents: Vec<u8>,
    /// Wipe the contents on drop (decrypted data).
    wipe: bool,
    /// True when `contents` are final block data; false when they are a
    /// decrypted payload that still needs zstd decompression.
    fully_decoded: bool,
}

impl Drop for SharedBlock {
    fn drop(&mut self) {
        if self.wipe {
            self.contents.zeroize();
        }
    }
}

struct SharedBlockCacheInner {
    blocks: HashMap<u64, SharedBlock>,
    order: VecDeque<u64>,
    bytes: usize,
    identity: Option<ArchiveIdentity>,
}

/// Bounded cache of blocks decoded during validation, shared by all extraction
/// workers. Only blocks whose payload checksum (and AEAD tag, for encrypted
/// blocks) was verified during validation are inserted, and workers consult
/// the cache only when the archive identity still matches the snapshot taken
/// at validation time. Cache misses fall back to the normal decoding path.
struct SharedBlockCache {
    inner: std::sync::Mutex<SharedBlockCacheInner>,
    budget: usize,
}

impl SharedBlockCache {
    fn new(budget: usize) -> Self {
        Self {
            inner: std::sync::Mutex::new(SharedBlockCacheInner {
                blocks: HashMap::new(),
                order: VecDeque::new(),
                bytes: 0,
                identity: None,
            }),
            budget,
        }
    }

    fn set_identity(&self, identity: ArchiveIdentity) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.identity = Some(identity);
        }
    }

    fn matches_identity(&self, identity: &ArchiveIdentity) -> bool {
        self.inner
            .lock()
            .is_ok_and(|inner| inner.identity.as_ref() == Some(identity))
    }

    fn insert(&self, offset: u64, block: SharedBlock) {
        let Ok(mut inner) = self.inner.lock() else {
            return;
        };
        if block.contents.len() > self.budget {
            return;
        }
        if let Some(existing) = inner.blocks.remove(&offset) {
            inner.bytes -= existing.contents.len();
            inner.order.retain(|queued| *queued != offset);
        }
        while inner.bytes + block.contents.len() > self.budget {
            let Some(oldest) = inner.order.pop_front() else {
                break;
            };
            if let Some(evicted) = inner.blocks.remove(&oldest) {
                inner.bytes -= evicted.contents.len();
            }
        }
        inner.bytes += block.contents.len();
        inner.order.push_back(offset);
        inner.blocks.insert(offset, block);
    }

    fn get(&self, offset: u64) -> Option<SharedBlock> {
        self.inner
            .lock()
            .ok()
            .and_then(|inner| inner.blocks.get(&offset).cloned())
    }
}

/// Decoded block held by a worker. Blocks decoded from encrypted data are
/// wiped on drop. Plaintext blocks skip the wipe, which costs measurable time
/// when very many small blocks pass through the cache.
struct CachedBlock {
    contents: Vec<u8>,
    wipe: bool,
}

impl Drop for CachedBlock {
    fn drop(&mut self) {
        if self.wipe {
            self.contents.zeroize();
        }
    }
}

struct ExtractionReader {
    archive: File,
    block_cache: HashMap<u64, CachedBlock>,
    block_cache_order: VecDeque<u64>,
    block_cache_bytes: usize,
    #[cfg(unix)]
    directory_cache: HashMap<PathBuf, File>,
    #[cfg(unix)]
    directory_cache_order: VecDeque<PathBuf>,
    validate_blocks: bool,
    /// Blocks retained by the validation phase; only set when this reader's
    /// archive file still matches the identity snapshot taken during validation.
    shared_cache: Option<std::sync::Arc<SharedBlockCache>>,
}

impl ExtractionReader {
    fn open(archive: &str, validate_blocks: bool) -> io::Result<Self> {
        Self::open_inner(File::open(archive)?, validate_blocks, None)
    }

    fn open_with_shared_cache(
        archive: &str,
        validate_blocks: bool,
        cache: std::sync::Arc<SharedBlockCache>,
    ) -> io::Result<Self> {
        let file = File::open(archive)?;
        let identity = ArchiveIdentity::capture(&file.metadata()?)?;
        // Trust validation-phase blocks only while the archive is unchanged;
        // otherwise fall back to decoding and validating every block here.
        let shared_cache = cache.matches_identity(&identity).then_some(cache);
        Self::open_inner(file, validate_blocks, shared_cache)
    }

    fn open_inner(
        file: File,
        validate_blocks: bool,
        shared_cache: Option<std::sync::Arc<SharedBlockCache>>,
    ) -> io::Result<Self> {
        Ok(Self {
            archive: file,
            block_cache: HashMap::new(),
            block_cache_order: VecDeque::new(),
            block_cache_bytes: 0,
            #[cfg(unix)]
            directory_cache: HashMap::new(),
            #[cfg(unix)]
            directory_cache_order: VecDeque::new(),
            validate_blocks,
            shared_cache,
        })
    }

    /// Returns a block retained during validation, if this reader may trust it.
    fn shared_block(&self, offset: u64) -> Option<SharedBlock> {
        self.shared_cache
            .as_ref()
            .and_then(|cache| cache.get(offset))
    }

    /// Decodes a block once before a same-block group is split across workers.
    fn decode_group_block(
        &mut self,
        block: &ExtractedBlock,
    ) -> Result<CachedBlock, Box<dyn std::error::Error + Send + Sync>> {
        if let Some(cached) = self.block_cache.get(&block.offset) {
            return Ok(CachedBlock {
                contents: cached.contents.clone(),
                wipe: cached.wipe,
            });
        }
        let (contents, wipe) = if let Some(mut shared) = self.shared_block(block.offset) {
            let wipe = shared.wipe;
            let contents = if shared.fully_decoded {
                std::mem::take(&mut shared.contents)
            } else {
                crate::frames::decompress_zstd_limited(
                    &shared.contents,
                    CommitValidationLimits::default().max_uncompressed_block_size,
                )
                .map_err(ExtractionFailure::wrap)?
            };
            (contents, wipe)
        } else {
            (
                decode_extraction_block_with_validation(
                    &mut self.archive,
                    block,
                    self.validate_blocks,
                )?,
                block.dek.is_some(),
            )
        };
        Ok(CachedBlock { contents, wipe })
    }

    fn create_output_file(
        &mut self,
        destination: &Path,
        target: &Path,
        policy: ExistingPolicy,
    ) -> io::Result<File> {
        #[cfg(unix)]
        {
            let parent = target.parent().unwrap_or(destination);
            if !self.directory_cache.contains_key(parent) {
                let directory = open_parent_directory_for_creation(destination, target)?;
                if self.directory_cache.len() == MAX_CACHED_EXTRACTION_DIRECTORIES
                    && let Some(oldest) = self.directory_cache_order.pop_front()
                {
                    self.directory_cache.remove(&oldest);
                }
                self.directory_cache_order.push_back(parent.to_path_buf());
                self.directory_cache.insert(parent.to_path_buf(), directory);
            }
            let directory = self
                .directory_cache
                .get(parent)
                .expect("parent directory was cached");
            let name = target
                .file_name()
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "missing filename"))?;
            create_extraction_file_at(directory, name, policy)
        }
        #[cfg(not(unix))]
        {
            create_extraction_file(destination, target, policy)
        }
    }

    /// Drops decoded blocks that no later file in this worker can reuse.
    /// Used by cache-invalidation tests; production eviction is byte-bounded LRU.
    #[cfg_attr(not(test), allow(dead_code))]
    fn clear_block_cache(&mut self) {
        self.block_cache.clear();
        self.block_cache_order.clear();
        self.block_cache_bytes = 0;
    }

    fn cache_decoded_block(
        &mut self,
        offset: u64,
        contents: Vec<u8>,
        wipe: bool,
    ) -> Result<(), Vec<u8>> {
        if contents.len() > MAX_WORKER_EXTRACTION_CACHE_BYTES {
            return Err(contents);
        }
        while self.block_cache_bytes + contents.len() > MAX_WORKER_EXTRACTION_CACHE_BYTES {
            let Some(oldest) = self.block_cache_order.pop_front() else {
                break;
            };
            if let Some(evicted) = self.block_cache.remove(&oldest) {
                self.block_cache_bytes -= evicted.contents.len();
            }
        }
        self.block_cache_bytes += contents.len();
        self.block_cache_order.push_back(offset);
        self.block_cache
            .insert(offset, CachedBlock { contents, wipe });
        Ok(())
    }
}

fn extract_regular_file(
    reader: &mut ExtractionReader,
    destination: &Path,
    target: &Path,
    source: &ExtractedSource,
    existing_policy: ExistingPolicy,
    restore_metadata: bool,
    callback: Option<&dyn Progress>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let progress = ProgressReporter::new(callback);
    progress.check_cancelled()?;
    let mut output = match reader.create_output_file(destination, target, existing_policy) {
        Ok(output) => output,
        Err(error)
            if existing_policy == ExistingPolicy::Skip
                && error.kind() == io::ErrorKind::AlreadyExists =>
        {
            return Ok(());
        }
        Err(error) => return Err(error.into()),
    };
    let mut written = 0_u64;
    let mut checksum = Xxh3::new();
    // Buffered progress so the callback runs per MiB instead of per block.
    let mut pending_progress = 0_u64;
    for block in &source.blocks {
        progress.check_cancelled()?;
        let mut uncached = None;
        if !reader.block_cache.contains_key(&block.offset) {
            // Prefer the worker-local cache. Only a local miss consults the
            // shared validation cache, and a hit is moved into the local cache
            // so later files do not repeat the mutex lookup and memcpy.
            let (decoded, wipe) = if let Some(mut shared) = reader.shared_block(block.offset) {
                let wipe = shared.wipe;
                let decoded = if shared.fully_decoded {
                    std::mem::take(&mut shared.contents)
                } else {
                    // Validation retained the decrypted but still compressed
                    // payload; only decompression remains.
                    crate::frames::decompress_zstd_limited(
                        &shared.contents,
                        CommitValidationLimits::default().max_uncompressed_block_size,
                    )
                    .map_err(ExtractionFailure::wrap)?
                };
                (decoded, wipe)
            } else {
                (
                    decode_extraction_block_with_validation(
                        &mut reader.archive,
                        block,
                        reader.validate_blocks,
                    )?,
                    block.dek.is_some(),
                )
            };
            if let Err(contents) = reader.cache_decoded_block(block.offset, decoded, wipe) {
                uncached = Some(Zeroizing::new(contents));
            }
        }
        let contents: &[u8] = reader
            .block_cache
            .get(&block.offset)
            .map(|cached| cached.contents.as_slice())
            .or(uncached.as_deref().map(Vec::as_slice))
            .expect("decoded block is available");
        if contents.len() != block.uncompressed_size {
            return Err(Box::new(ExtractionFailure::new(
                "archive block changed after extraction validation",
            )));
        }
        let range = entry_block_range(&source.entry, block.block_index, contents.len())
            .map_err(|error| ExtractionFailure::new(error.to_string()))?;
        let file_contents = &contents[range];
        output.write_all(file_contents)?;
        checksum.update(file_contents);
        pending_progress += file_contents.len() as u64;
        if pending_progress >= PROGRESS_FLUSH_BYTES {
            progress.inc(pending_progress);
            pending_progress = 0;
        }
        written = written
            .checked_add(file_contents.len() as u64)
            .ok_or_else(|| ExtractionFailure::new("extracted file size overflow"))?;
    }
    if pending_progress > 0 {
        progress.inc(pending_progress);
    }
    if written != source.entry.size {
        return Err(Box::new(ExtractionFailure::new(format!(
            "decoded size mismatch: expected {} bytes, got {written}",
            source.entry.size
        ))));
    }
    if written != 0
        && source
            .entry
            .checksum
            .is_some_and(|expected| expected != checksum.digest())
    {
        return Err(Box::new(ExtractionFailure::new(format!(
            "file checksum mismatch for {}",
            target.display()
        ))));
    }
    if restore_metadata {
        apply_metadata(&output, source.metadata.as_ref(), target, callback)
            .map_err(ExtractionFailure::from_error)?;
        restore_file_timestamps(&output, source.metadata.as_ref(), target, callback)?;
    }
    drop(output);
    progress.inc(1);
    Ok(())
}

fn entry_block_range(
    entry: &FileEntry,
    block_index: u32,
    block_size: usize,
) -> Result<Range<usize>, io::Error> {
    let Some(offset) = entry.offset_in_block else {
        return Ok(0..block_size);
    };
    if entry.block_indices.as_slice() != [block_index] {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "packed file must reference exactly one block",
        ));
    }
    let start = usize::try_from(offset)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "file block offset overflow"))?;
    let size = usize::try_from(entry.size)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "file size overflow"))?;
    let end = start
        .checked_add(size)
        .filter(|&end| end <= block_size)
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "packed file range exceeds its data block",
            )
        })?;
    Ok(start..end)
}

fn decode_extraction_block(
    archive_file: &mut (impl Read + Seek),
    block: &ExtractedBlock,
) -> Result<Vec<u8>, Box<dyn std::error::Error + Send + Sync>> {
    decode_extraction_block_with_validation(archive_file, block, true)
}

fn decode_extraction_block_with_validation(
    archive_file: &mut (impl Read + Seek),
    block: &ExtractedBlock,
    validate_blocks: bool,
) -> Result<Vec<u8>, Box<dyn std::error::Error + Send + Sync>> {
    archive_file.seek(SeekFrom::Start(block.offset))?;
    let mut raw = vec![0u8; block.encoded_size as usize];
    archive_file.read_exact(&mut raw)?;
    let frame = BlockFrame::read_with_checksum_validation(
        &mut raw.as_slice(),
        CommitValidationLimits::default().max_frame_payload_size,
        validate_blocks,
    )?;

    if frame.block_index != block.block_index {
        return Err(Box::new(ExtractionFailure::new(
            "archive block index changed after extraction validation",
        )));
    }
    let contents = if frame.flags & crate::BLOCK_FLAG_ENCRYPTED != 0 {
        let algorithm = block
            .algorithm
            .ok_or_else(|| ExtractionFailure::new("encrypted block has no content algorithm"))?;
        let key = block
            .dek
            .as_ref()
            .ok_or_else(|| ExtractionFailure::new("encrypted block has not been unlocked"))?;
        frame.uncompressed_encrypted_with_checksum_validation(
            &block.commit_header,
            key,
            algorithm,
            CommitValidationLimits::default().max_uncompressed_block_size,
            false,
        )?
    } else {
        frame.into_uncompressed_with_checksum_validation(
            CommitValidationLimits::default().max_uncompressed_block_size,
            false,
        )?
    };
    Ok(contents)
}

#[allow(clippy::too_many_arguments)]
fn validate_extraction_block_batch(
    batch: Vec<(u64, crate::frames::BlockFrameMetadata, Vec<u8>)>,
    commit_header: &CommitHeader,
    algorithm: Option<ContentAead>,
    dek: Option<&Zeroizing<[u8; DEK_SIZE]>>,
    limits: CommitValidationLimits,
    budget: Option<&mut u64>,
    cache: Option<&SharedBlockCache>,
    #[cfg(not(target_os = "wasi"))] pool: Option<&rayon::ThreadPool>,
) -> Result<HashMap<u32, ExtractedBlock>, Box<dyn std::error::Error>> {
    #[cfg(target_os = "wasi")]
    let validated = batch.into_iter().map(|(offset, metadata, bytes)| {
        validate_encoded_extraction_frame(
            offset,
            metadata,
            bytes,
            commit_header,
            algorithm,
            dek,
            limits,
            cache,
        )
    });
    #[cfg(not(target_os = "wasi"))]
    let validated = || {
        batch
            .into_par_iter()
            .map(|(offset, metadata, bytes)| {
                validate_encoded_extraction_frame(
                    offset,
                    metadata,
                    bytes,
                    commit_header,
                    algorithm,
                    dek,
                    limits,
                    cache,
                )
            })
            .collect::<Result<HashMap<_, _>, ExtractionFailure>>()
    };
    #[cfg(not(target_os = "wasi"))]
    let result = match pool {
        Some(pool) => pool.install(validated),
        None => validated(),
    }
    .map_err(|error| Box::new(error) as Box<dyn std::error::Error>)?;
    #[cfg(target_os = "wasi")]
    let result = validated
        .collect::<Result<HashMap<_, _>, ExtractionFailure>>()
        .map_err(|error| Box::new(error) as Box<dyn std::error::Error>)?;
    if let Some(budget) = budget {
        for block in result.values() {
            *budget = budget
                .checked_sub(block.uncompressed_size as u64)
                .ok_or("archive decoded block work limit exceeded")?;
        }
    }
    Ok(result)
}

#[allow(clippy::too_many_arguments)]
fn validate_encoded_extraction_frame(
    offset: u64,
    metadata: crate::frames::BlockFrameMetadata,
    bytes: Vec<u8>,
    commit_header: &CommitHeader,
    algorithm: Option<ContentAead>,
    dek: Option<&Zeroizing<[u8; DEK_SIZE]>>,
    limits: CommitValidationLimits,
    cache: Option<&SharedBlockCache>,
) -> Result<(u32, ExtractedBlock), ExtractionFailure> {
    let mut input = bytes.as_slice();
    let frame = BlockFrame::read_from(&mut input, limits.max_frame_payload_size)
        .map_err(ExtractionFailure::wrap)?;
    if !input.is_empty()
        || frame.block_index != metadata.block_index
        || frame.flags != metadata.flags
        || frame.nonce != metadata.nonce
    {
        return Err(ExtractionFailure::wrap(crate::FramingError::InvalidSize));
    }
    validate_extraction_frame(offset, frame, commit_header, algorithm, dek, limits, cache)
}

fn validate_extraction_frame(
    offset: u64,
    mut frame: BlockFrame,
    commit_header: &CommitHeader,
    algorithm: Option<ContentAead>,
    dek: Option<&Zeroizing<[u8; DEK_SIZE]>>,
    limits: CommitValidationLimits,
    cache: Option<&SharedBlockCache>,
) -> Result<(u32, ExtractedBlock), ExtractionFailure> {
    // Computed up front because the payload may be moved into the shared cache
    // below, and `encoded_size` still has to describe the original frame.
    let block_index = frame.block_index;
    let encoded_size = u64::try_from(frame.encoded_size().map_err(ExtractionFailure::wrap)?)
        .map_err(ExtractionFailure::wrap)?;
    let uncompressed_size = if frame.flags & crate::BLOCK_FLAG_ENCRYPTED != 0 {
        let (Some(key), Some(algorithm)) = (dek, algorithm) else {
            return Err(ExtractionFailure::new(
                "cannot extract data-encrypted blocks without a password",
            ));
        };
        let validated = frame
            .decrypt_payload_for_validation(
                commit_header,
                key,
                algorithm,
                limits.max_uncompressed_block_size,
            )
            .map_err(ExtractionFailure::wrap)?;
        if let Some(cache) = cache {
            // Retain the authenticated plaintext so extraction does not have
            // to decrypt (and possibly decompress) this block a second time.
            let mut payload = validated.payload;
            let contents = std::mem::take(&mut *payload);
            cache.insert(
                offset,
                SharedBlock {
                    contents,
                    wipe: true,
                    fully_decoded: validated.fully_decoded,
                },
            );
        }
        validated.decoded_size
    } else if frame.flags & crate::BLOCK_FLAG_UNCOMPRESSED != 0 {
        if frame.payload.len() > limits.max_uncompressed_block_size {
            return Err(ExtractionFailure::wrap(crate::FramingError::InvalidSize));
        }
        let size = frame.payload.len();
        if let Some(cache) = cache {
            // The payload checksum was already verified when the frame was
            // read; move it into the cache so extraction can write it without
            // reading and hashing the same bytes again.
            let contents = std::mem::take(&mut frame.payload);
            cache.insert(
                offset,
                SharedBlock {
                    contents,
                    wipe: false,
                    fully_decoded: true,
                },
            );
        }
        size
    } else if let Ok(Some(content_size)) = zstd::zstd_safe::get_frame_content_size(&frame.payload) {
        let content_size = usize::try_from(content_size)
            .map_err(|_| ExtractionFailure::wrap(crate::FramingError::InvalidSize))?;
        if content_size > limits.max_uncompressed_block_size {
            return Err(ExtractionFailure::wrap(crate::FramingError::InvalidSize));
        }
        content_size
    } else {
        // Unknown content size: validation has to decompress the block anyway,
        // so retain the result for extraction.
        let decoded = frame
            .uncompressed_at_most(limits.max_uncompressed_block_size)
            .map_err(ExtractionFailure::wrap)?;
        let size = decoded.len();
        if let Some(cache) = cache {
            cache.insert(
                offset,
                SharedBlock {
                    contents: decoded,
                    wipe: false,
                    fully_decoded: true,
                },
            );
        }
        size
    };
    Ok((
        block_index,
        ExtractedBlock {
            offset,
            block_index,
            encoded_size,
            uncompressed_size,
            commit_header: commit_header.clone(),
            algorithm,
            dek: dek.map(|key| Zeroizing::new(**key)),
        },
    ))
}

/// Buffered reader whose relative seeks keep the buffer, so skipping small
/// block payloads does not cost a syscall per block. It tracks the logical
/// position itself because querying it would require a syscall.
struct RelativeSeekReader<R> {
    inner: BufReader<R>,
    position: u64,
}

impl<R: Read + Seek> RelativeSeekReader<R> {
    fn new(mut reader: R) -> io::Result<Self> {
        let position = reader.stream_position()?;
        Ok(Self {
            inner: BufReader::with_capacity(128 * 1024, reader),
            position,
        })
    }
}

impl<R: Read> Read for RelativeSeekReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let read = self.inner.read(buf)?;
        self.position += read as u64;
        Ok(read)
    }
}

impl<R: Read + Seek> Seek for RelativeSeekReader<R> {
    fn seek(&mut self, target: SeekFrom) -> io::Result<u64> {
        match target {
            SeekFrom::Current(offset) => {
                self.inner.seek_relative(offset)?;
                self.position = self
                    .position
                    .checked_add_signed(offset)
                    .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
            }
            other => self.position = self.inner.seek(other)?,
        }
        Ok(self.position)
    }

    fn stream_position(&mut self) -> io::Result<u64> {
        Ok(self.position)
    }
}

pub fn load_extraction_state(
    archive: &str,
    to: Option<&str>,
    password: Option<&[u8]>,
) -> Result<LoadedExtractionState, Box<dyn std::error::Error>> {
    load_extraction_state_with_progress(archive, to, password, None)
}

pub fn load_extraction_state_with_progress(
    archive: &str,
    to: Option<&str>,
    password: Option<&[u8]>,
    progress: Option<&ProgressReporter<'_>>,
) -> Result<LoadedExtractionState, Box<dyn std::error::Error>> {
    let passwords = PasswordSet::new(password.map(<[u8]>::to_vec));
    load_extraction_state_with_passwords_progress(archive, to, &passwords, progress)
}

pub fn load_extraction_state_with_passwords(
    archive: &str,
    to: Option<&str>,
    passwords: &PasswordSet,
) -> Result<LoadedExtractionState, Box<dyn std::error::Error>> {
    load_extraction_state_with_passwords_progress(archive, to, passwords, None)
}

pub fn load_extraction_state_with_passwords_progress(
    archive: &str,
    to: Option<&str>,
    passwords: &PasswordSet,
    progress: Option<&ProgressReporter<'_>>,
) -> Result<LoadedExtractionState, Box<dyn std::error::Error>> {
    load_extraction_state_impl(archive, to, passwords, progress, None, None, false, None)
}

struct ExtractionCommit {
    validated: ValidatedHeader,
    dek: Option<Zeroizing<[u8; DEK_SIZE]>>,
    data_start: u64,
    header_size: u64,
    selected: bool,
}

struct ExtractionHeaders {
    toc: Toc,
    commits: Vec<ExtractionCommit>,
}

/// Builds a table of contents by applying only the selected commits.
///
/// Earlier commits remain available as sources for cross-commit file references.
pub fn list_archive_with_selection(
    archive: &str,
    selection: super::CommitSelection<'_>,
    passwords: &PasswordSet,
) -> Result<Toc, Box<dyn std::error::Error>> {
    let mut file = File::open(archive)?;
    list_archive_reader_with_selection(&mut file, selection, passwords)
}

/// Builds a selected table of contents from an already-open archive reader.
///
/// The caller must keep the archive unchanged for the duration of this call.
pub fn list_archive_reader_with_selection(
    reader: &mut (impl Read + Seek),
    selection: super::CommitSelection<'_>,
    passwords: &PasswordSet,
) -> Result<Toc, Box<dyn std::error::Error>> {
    let headers = load_selected_extraction_headers(reader, selection, passwords, None)?;
    if headers
        .commits
        .iter()
        .any(|commit| commit.selected && commit.validated.logical_header.is_none())
    {
        return Err("password required to list selected commit headers".into());
    }
    Ok(headers.toc)
}

/// Resource limits for listing an archive from an untrusted source.
#[derive(Debug, Clone, Copy)]
pub struct ArchiveListingLimits {
    pub validation: CommitValidationLimits,
    pub max_commits: usize,
    pub max_total_header_size: u64,
}

/// Controls which selected information is retained in a materialized archive.
pub struct MaterializedArchiveOptions {
    /// Retain selected custom and filesystem entry metadata.
    pub include_metadata: bool,
    /// Retain directories, symbolic links, and special entries.
    pub include_special_entries: bool,
}

/// Adds selected entries and optional metadata to a materialized single-commit archive.
///
/// The target must contain the selected regular files and be unencrypted. Only
/// entries present in the filtered selected view receive filesystem metadata.
#[allow(
    clippy::too_many_arguments,
    reason = "matches the bounded selection APIs"
)]
pub fn apply_selected_view_to_archive_from_reader_with_limits(
    reader: &mut (impl Read + Seek),
    selection: super::CommitSelection<'_>,
    passwords: &PasswordSet,
    filters: &FilterSet,
    target: &[u8],
    options: MaterializedArchiveOptions,
    limits: ArchiveListingLimits,
    max_archive_bytes: u64,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    if target.len() as u64 > max_archive_bytes {
        return Err("target archive size limit exceeded".into());
    }
    let headers = load_selected_extraction_headers_with_limits(
        reader,
        selection,
        passwords,
        None,
        Some(limits),
    )?;
    let mut metadata = HashMap::new();
    let mut custom = HashMap::new();
    for commit in headers.commits.into_iter().filter(|commit| commit.selected) {
        let header = commit
            .validated
            .logical_header
            .ok_or("password required to read selected commit metadata")?;
        super::meta::merge_custom_metadata(&mut custom, &header.metadata);
        for change in &header.changes {
            match change {
                TocChange::PutFile { path, .. }
                | TocChange::PutDirectory { path }
                | TocChange::PutSymlink { path, .. }
                | TocChange::PutWindowsReparsePoint { path, .. }
                | TocChange::PutNamedPipe { path }
                | TocChange::PutUnixSocket { path }
                | TocChange::PutDevice { path, .. }
                | TocChange::PutHardLink { path, .. }
                | TocChange::RemoveFile { path } => {
                    metadata.remove(path);
                }
                TocChange::RemoveDirectory { path } => {
                    metadata.retain(|existing: &ArchivePath, _| {
                        existing != path
                            && !existing
                                .as_str()
                                .starts_with(&format!("{}/", path.as_str()))
                    })
                }
            }
        }
        for entry in header.entry_metadata {
            metadata.insert(entry.path.clone(), entry);
        }
    }
    reader.seek(SeekFrom::Start(0))?;
    let selected =
        super::list_archive_reader_with_selection_and_limits(reader, selection, passwords, limits)?;
    let selected = filters.filter_toc(&selected)?;
    let mut input = io::Cursor::new(target);
    let offset = read_first_header_offset_from_reader(&mut input)?;
    let (header, _, next) =
        read_commit_at_offset_from_reader(&mut input, offset, limits.validation)?;
    if next != 0 {
        return Err("target must contain exactly one commit".into());
    }
    input.seek(SeekFrom::Start(offset))?;
    let frame = HeaderFrame::read_from(&mut input, limits.validation.max_frame_payload_size)?;
    let (descriptor, _) = EncryptionDescriptor::decode(&frame.encryption_descriptor)?;
    if descriptor.is_header_encrypted() || descriptor.is_data_encrypted() {
        return Err("target must be unencrypted".into());
    }
    let mut logical = crate::LogicalHeader::decode(
        &frame.uncompressed(limits.validation.max_logical_header_size)?,
    )?;
    let mut target_paths: HashSet<_> = logical
        .changes
        .iter()
        .filter_map(|change| match change {
            TocChange::PutFile { path, .. } | TocChange::PutDirectory { path } => {
                Some(path.clone())
            }
            _ => None,
        })
        .collect();
    let selected_files: HashSet<_> = selected
        .iter()
        .filter_map(|(path, entry)| matches!(entry, TocEntry::File(_)).then_some(path.clone()))
        .collect();
    let target_files: HashSet<_> = logical
        .changes
        .iter()
        .filter_map(|change| match change {
            TocChange::PutFile { path, .. } => Some(path.clone()),
            _ => None,
        })
        .collect();
    if selected_files != target_files {
        return Err("target does not contain exactly the selected files".into());
    }
    for (path, entry) in selected.iter() {
        let change = match entry {
            TocEntry::Directory
                if options.include_special_entries
                    || (options.include_metadata && metadata.contains_key(path)) =>
            {
                Some(TocChange::PutDirectory { path: path.clone() })
            }
            TocEntry::Symlink { target } if options.include_special_entries => {
                Some(TocChange::PutSymlink {
                    path: path.clone(),
                    target: target.clone(),
                })
            }
            TocEntry::NamedPipe if options.include_special_entries => {
                Some(TocChange::PutNamedPipe { path: path.clone() })
            }
            TocEntry::UnixSocket if options.include_special_entries => {
                Some(TocChange::PutUnixSocket { path: path.clone() })
            }
            TocEntry::Device { kind, major, minor } if options.include_special_entries => {
                Some(TocChange::PutDevice {
                    path: path.clone(),
                    kind: *kind,
                    major: *major,
                    minor: *minor,
                })
            }
            _ => None,
        };
        if let Some(change) = change
            && target_paths.insert(path.clone())
        {
            logical.changes.push(change);
        }
    }
    logical.entry_metadata = if options.include_metadata {
        metadata
            .into_iter()
            .filter_map(|(path, entry)| {
                (target_paths.contains(&path) && selected.get(&path).is_some()).then_some(entry)
            })
            .collect()
    } else {
        Vec::new()
    };
    logical
        .entry_metadata
        .sort_unstable_by(|left, right| left.path.cmp(&right.path));
    logical
        .metadata
        .retain(|key, _| key.starts_with(super::meta::RESERVED_KEY_PREFIX));
    if options.include_metadata {
        logical.metadata.extend(
            custom
                .into_iter()
                .filter(|(key, _)| !key.starts_with(super::meta::RESERVED_KEY_PREFIX)),
        );
    }
    let bytes = logical.encode()?;
    if bytes.len() > limits.validation.max_logical_header_size
        || bytes.len() as u64 > limits.max_total_header_size
    {
        return Err("materialized header size limit exceeded".into());
    }
    let make_frame = |size| -> Result<HeaderFrame, Box<dyn std::error::Error>> {
        Ok(HeaderFrame::from_uncompressed(
            CommitHeader::new(
                header.flags,
                header.commit_id,
                header.data_section_size,
                size,
            )?,
            &bytes,
            frame.encryption_descriptor.clone(),
            3,
        )?)
    };
    let new_frame = make_frame(u32::try_from(make_frame(0)?.encoded_size()?)?)?;
    let mut output = super::join::BoundedArchiveOutput {
        cursor: io::Cursor::new(Vec::new()),
        max_bytes: max_archive_bytes,
    };
    input.set_position(0);
    if io::copy(&mut input.take(offset), &mut output)? != offset {
        return Err("truncated target archive".into());
    }
    new_frame.write_to(&mut output)?;
    output.write_all(&offset.to_le_bytes())?;
    let result = output.cursor.into_inner();
    super::list_archive_reader_with_selection_and_limits(
        &mut io::Cursor::new(&result),
        super::CommitSelection::default(),
        &PasswordSet::default(),
        limits,
    )?;
    Ok(result)
}

/// Reads effective custom metadata from the selected commits of an open archive.
///
/// Selected encrypted headers must be unlocked. The caller must keep the
/// archive unchanged for the duration of this call.
pub fn read_selected_custom_metadata_from_reader_with_limits(
    reader: &mut (impl Read + Seek),
    selection: super::CommitSelection<'_>,
    passwords: &PasswordSet,
    limits: ArchiveListingLimits,
) -> Result<BTreeMap<String, crate::MetadataType>, Box<dyn std::error::Error>> {
    let headers = load_selected_extraction_headers_with_limits(
        reader,
        selection,
        passwords,
        None,
        Some(limits),
    )?;
    let mut metadata = HashMap::new();
    for commit in headers.commits.into_iter().filter(|commit| commit.selected) {
        let header = commit
            .validated
            .logical_header
            .ok_or("password required to read selected commit metadata")?;
        super::meta::merge_custom_metadata(&mut metadata, &header.metadata);
    }
    Ok(metadata
        .into_iter()
        .filter(|(key, _)| !key.starts_with(super::meta::RESERVED_KEY_PREFIX))
        .collect())
}

/// Resource limits for password key derivation in untrusted archives.
#[derive(Debug, Clone, Copy)]
pub struct PasswordWorkLimits {
    pub max_memory_kib: u32,
    pub max_iterations: u32,
    pub max_parallelism: u32,
    pub max_total_kib_iterations: u64,
}

/// Checks password key-derivation costs without deriving keys or decrypting headers.
///
/// The caller must keep the archive unchanged until the checked operation ends.
pub fn validate_archive_password_work(
    reader: &mut (impl Read + Seek),
    validation: CommitValidationLimits,
    max_commits: usize,
    limits: PasswordWorkLimits,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut offset = read_first_header_offset_from_reader(reader)?;
    let mut offsets = HashSet::new();
    let mut total_work = 0u64;
    while offset != 0 {
        if offsets.len() >= max_commits || !offsets.insert(offset) {
            return Err("archive commit limit exceeded or commit chain contains a cycle".into());
        }
        let (_, _, next) = read_commit_at_offset_from_reader(reader, offset, validation)?;
        reader.seek(SeekFrom::Start(offset))?;
        let frame = HeaderFrame::read_from(reader, validation.max_frame_payload_size)?;
        let (descriptor, _) = EncryptionDescriptor::decode(&frame.encryption_descriptor)?;
        let wrap = match descriptor {
            EncryptionDescriptor::Password { key_wrap, .. } => Some(key_wrap),
            EncryptionDescriptor::PasswordAndRecipients { password, .. } => Some(password),
            _ => None,
        };
        if let Some(wrap) = wrap {
            if wrap.memory_kib > limits.max_memory_kib
                || wrap.iterations > limits.max_iterations
                || wrap.parallelism > limits.max_parallelism
            {
                return Err("archive password work limit exceeded".into());
            }
            total_work = total_work
                .checked_add(u64::from(wrap.memory_kib) * u64::from(wrap.iterations))
                .ok_or("archive password work overflow")?;
            if total_work > limits.max_total_kib_iterations {
                return Err("archive password work limit exceeded".into());
            }
        }
        offset = next;
    }
    Ok(())
}

/// Lists commit IDs from an archive reader without decrypting logical headers.
///
/// The caller must keep the archive unchanged for the duration of this call.
pub fn list_commit_ids_from_reader_with_limits(
    reader: &mut (impl Read + Seek),
    validation: CommitValidationLimits,
    max_commits: usize,
) -> Result<Vec<[u8; 4]>, Box<dyn std::error::Error>> {
    let mut offset = read_first_header_offset_from_reader(reader)?;
    let mut offsets = HashSet::new();
    let mut seen_ids = HashSet::new();
    let mut ids = Vec::new();
    while offset != 0 {
        if ids.len() >= max_commits {
            return Err("archive commit limit exceeded".into());
        }
        if !offsets.insert(offset) {
            return Err("archive commit chain contains a cycle".into());
        }
        let (header, _, next) = read_commit_at_offset_from_reader(reader, offset, validation)?;
        if !seen_ids.insert(header.commit_id) {
            return Err(crate::TocError::DuplicateCommitId(header.commit_id).into());
        }
        ids.push(header.commit_id);
        offset = next;
    }
    Ok(ids)
}

/// Resolves an exact commit name to its unique ID within a bounded archive.
///
/// Legacy encrypted headers without a public name require a password so that
/// missing or duplicate names cannot be mistaken for a unique match. The caller
/// must keep the archive unchanged for the duration of this call.
pub fn resolve_commit_name_from_reader_with_limits(
    reader: &mut (impl Read + Seek),
    name: &str,
    passwords: &PasswordSet,
    limits: ArchiveListingLimits,
) -> Result<[u8; 4], Box<dyn std::error::Error>> {
    let headers = load_selected_extraction_headers_with_limits(
        reader,
        super::CommitSelection::default(),
        passwords,
        None,
        Some(limits),
    )?;
    let mut matched = None;
    for commit in headers.commits {
        let stored_name = crate::commit_name::name(
            &commit.validated.extensions,
            commit.validated.logical_header.as_ref(),
        )?
        .ok_or("password required to resolve legacy commit names")?;
        if stored_name == Some(name)
            && matched
                .replace(commit.validated.commit_header.commit_id)
                .is_some()
        {
            return Err("commit name is ambiguous".into());
        }
    }
    matched.ok_or_else(|| "commit name was not found".into())
}

/// Builds a selected table of contents while enforcing cumulative resource limits.
///
/// The caller must keep the archive unchanged for the duration of this call.
pub fn list_archive_reader_with_selection_and_limits(
    reader: &mut (impl Read + Seek),
    selection: super::CommitSelection<'_>,
    passwords: &PasswordSet,
    limits: ArchiveListingLimits,
) -> Result<Toc, Box<dyn std::error::Error>> {
    let headers = load_selected_extraction_headers_with_limits(
        reader,
        selection,
        passwords,
        None,
        Some(limits),
    )?;
    if headers
        .commits
        .iter()
        .any(|commit| commit.selected && commit.validated.logical_header.is_none())
    {
        return Err("password required to list selected commit headers".into());
    }
    Ok(headers.toc)
}

/// Returns IDs of selected commits in archive order.
pub fn selected_commit_ids(
    archive: &str,
    selection: super::CommitSelection<'_>,
    passwords: &PasswordSet,
) -> Result<Vec<[u8; 4]>, Box<dyn std::error::Error>> {
    let mut file = File::open(archive)?;
    Ok(
        load_selected_extraction_headers(&mut file, selection, passwords, None)?
            .commits
            .into_iter()
            .filter(|commit| commit.selected)
            .map(|commit| commit.validated.commit_header.commit_id)
            .collect(),
    )
}

/// An unlocked, reusable archive header for searches.
///
/// The archive must remain unchanged while this value is in use. Data blocks
/// and file checksums are checked when the selected files are searched.
pub struct PreparedGrep {
    snapshot: PreparedExtraction,
    commits: Vec<ExtractionCommit>,
}

impl PreparedGrep {
    /// Reads the archive headers once, without decompressing file contents.
    pub fn new(
        archive: &str,
        to: Option<&str>,
        passwords: &PasswordSet,
        progress: Option<&dyn Progress>,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let progress = ProgressReporter::new(progress);
        progress.check_cancelled()?;
        let mut file = File::open(archive)?;
        let metadata = file.metadata()?;
        #[cfg(unix)]
        let identity = {
            use std::os::unix::fs::MetadataExt;
            (
                metadata.dev(),
                metadata.ino(),
                metadata.ctime(),
                metadata.ctime_nsec(),
            )
        };
        let headers = load_extraction_headers(&mut file, to, passwords, Some(&progress))?;
        if headers
            .commits
            .iter()
            .any(|commit| commit.validated.logical_header.is_none())
        {
            return Err("cannot prepare an archive with locked commit headers".into());
        }
        let snapshot = PreparedExtraction {
            archive: PathBuf::from(archive),
            size: metadata.len(),
            modified: metadata.modified()?,
            #[cfg(unix)]
            identity,
            to: to.map(str::to_owned),
            state: (headers.toc, BTreeMap::new(), BTreeMap::new()),
            range_cache: std::sync::Mutex::new(None),
            // No data blocks were validated here; with no identity snapshot
            // the cache is never trusted by extraction readers.
            shared_cache: std::sync::Arc::new(SharedBlockCache::new(SHARED_VALIDATION_CACHE_BYTES)),
        };
        snapshot.check_metadata(&file.metadata()?)?;
        snapshot.check_unchanged()?;
        Ok(Self {
            snapshot,
            commits: headers.commits,
        })
    }

    /// Returns the unlocked archive table of contents.
    pub fn toc(&self) -> &Toc {
        self.snapshot.toc()
    }

    /// Rejects a cached header if the archive has changed.
    pub fn check_unchanged(&self) -> Result<(), Box<dyn std::error::Error>> {
        self.snapshot.check_unchanged()
    }

    pub(super) fn selected_sources(
        &self,
        filters: &FilterSet,
        progress: &ProgressReporter<'_>,
    ) -> Result<ExtractionSources, Box<dyn std::error::Error>> {
        self.check_unchanged()?;
        let mut wanted = HashMap::<[u8; 4], HashSet<u32>>::new();
        let mut selected = Vec::new();
        for (path, entry) in self.toc().iter() {
            if let TocEntry::File(entry) = entry
                && filters.includes(path.as_str(), false)
            {
                let origin = self.toc().file_origin(path).ok_or("missing file origin")?;
                wanted
                    .entry(origin)
                    .or_default()
                    .extend(entry.block_indices.iter().copied());
                selected.push((path, entry, origin));
            }
        }
        let mut file = File::open(&self.snapshot.archive)?;
        self.snapshot.check_metadata(&file.metadata()?)?;
        let limits = CommitValidationLimits::default();
        let mut all_blocks = HashMap::new();
        let mut total_blocks = 0_u64;
        for commit in &self.commits {
            progress.check_cancelled()?;
            let header = commit
                .validated
                .logical_header
                .as_ref()
                .ok_or("locked header")?;
            let commit_header = &commit.validated.commit_header;
            if commit.validated.encryption.is_data_encrypted() && commit.dek.is_none() {
                return Err("cannot extract a data-encrypted commit without a password".into());
            }
            let wanted = wanted.get(&commit_header.commit_id);
            let mut indices = HashSet::new();
            let mut nonces = HashSet::new();
            if commit.validated.encryption.is_header_encrypted()
                && let Some(nonce) = extraction_content_nonce(&commit.validated.encryption)
            {
                nonces.insert(nonce);
            }
            let mut blocks = HashMap::new();
            let mut offset = 0_u64;
            let mut index_pos = 0;
            while offset < commit_header.data_section_size {
                progress.check_cancelled()?;
                let indexed = match &header.block_index {
                    Some(index) => Some(
                        *index
                            .get(index_pos)
                            .ok_or(crate::FramingError::InvalidSize)?,
                    ),
                    None => None,
                };
                let (block_index, encoded_size, metadata) = if let Some(index) = indexed {
                    if index.offset != offset || index.encoded_size < 20 {
                        return Err(crate::FramingError::InvalidSize.into());
                    }
                    let metadata = if wanted.is_some_and(|set| set.contains(&index.index)) {
                        file.seek(SeekFrom::Start(
                            commit
                                .data_start
                                .checked_add(offset)
                                .ok_or(crate::FramingError::InvalidSize)?,
                        ))?;
                        Some(BlockFrame::read_metadata_from(
                            &mut file,
                            limits.max_frame_payload_size,
                        )?)
                    } else {
                        None
                    };
                    (index.index, index.encoded_size, metadata)
                } else {
                    file.seek(SeekFrom::Start(
                        commit
                            .data_start
                            .checked_add(offset)
                            .ok_or(crate::FramingError::InvalidSize)?,
                    ))?;
                    let metadata =
                        BlockFrame::read_metadata_from(&mut file, limits.max_frame_payload_size)?;
                    (metadata.block_index, metadata.encoded_size, Some(metadata))
                };
                if encoded_size < 20 || !indices.insert(block_index) {
                    return Err(crate::FramingError::InvalidSize.into());
                }
                if let Some(metadata) = metadata {
                    if metadata.block_index != block_index
                        || metadata.encoded_size != encoded_size
                        || (metadata.flags & crate::BLOCK_FLAG_ENCRYPTED != 0)
                            != commit.validated.encryption.is_data_encrypted()
                    {
                        return Err(crate::FramingError::InvalidSize.into());
                    }
                    if let Some(nonce) = metadata.nonce
                        && !nonces.insert(nonce)
                    {
                        return Err(crate::FramingError::InvalidDescriptor.into());
                    }
                }
                if wanted.is_some_and(|set| set.contains(&block_index)) {
                    blocks.insert(
                        block_index,
                        ExtractedBlock {
                            offset: commit
                                .data_start
                                .checked_add(offset)
                                .ok_or(crate::FramingError::InvalidSize)?,
                            block_index,
                            encoded_size,
                            uncompressed_size: 0,
                            commit_header: commit_header.clone(),
                            algorithm: encryption_algorithm(&commit.validated.encryption),
                            dek: commit.dek.as_ref().map(|key| Zeroizing::new(**key)),
                        },
                    );
                }
                offset = offset
                    .checked_add(encoded_size)
                    .filter(|&end| end <= commit_header.data_section_size)
                    .ok_or(crate::FramingError::InvalidSize)?;
                index_pos += 1;
                total_blocks = total_blocks
                    .checked_add(1)
                    .ok_or("archive block count overflow")?;
                if total_blocks > limits.max_blocks {
                    return Err("archive exceeds the extraction block limit".into());
                }
            }
            if header
                .block_index
                .as_ref()
                .is_some_and(|index| index.len() != index_pos)
            {
                return Err(crate::FramingError::InvalidSize.into());
            }
            Toc::check_available_blocks(&header.changes, &indices)?;
            all_blocks.insert(commit_header.commit_id, blocks);
        }
        let mut sources = BTreeMap::new();
        for (path, entry, origin) in selected {
            let blocks = all_blocks
                .get(&origin)
                .ok_or("missing source commit blocks")?;
            let source_blocks = entry
                .block_indices
                .iter()
                .map(|index| {
                    blocks
                        .get(index)
                        .cloned()
                        .ok_or_else(|| format!("TOC references unavailable block {index}"))
                })
                .collect::<Result<Vec<_>, _>>()?;
            sources.insert(
                path.clone(),
                ExtractedSource {
                    entry: entry.clone(),
                    blocks: source_blocks,
                    metadata: None,
                    kind: ExtractedKind::File,
                    hard_link_group: None,
                },
            );
        }
        self.snapshot.check_metadata(&file.metadata()?)?;
        self.check_unchanged()?;
        Ok(sources)
    }

    pub(super) fn open_reader(&self) -> Result<GrepReader, Box<dyn std::error::Error>> {
        let file = File::open(&self.snapshot.archive)?;
        self.snapshot.check_metadata(&file.metadata()?)?;
        Ok(GrepReader { file, cache: None })
    }

    pub(super) fn write_source(
        &self,
        reader: &mut GrepReader,
        path: &ArchivePath,
        source: &ExtractedSource,
        writer: &mut impl Write,
    ) -> Result<(), Box<dyn std::error::Error>> {
        self.check_unchanged()?;
        self.snapshot.check_metadata(&reader.file.metadata()?)?;
        let mut checksum = Xxh3::new();
        let mut written = 0_u64;
        for block in &source.blocks {
            if reader
                .cache
                .as_ref()
                .is_none_or(|(offset, _)| *offset != block.offset)
            {
                let contents = decode_extraction_block(&mut reader.file, block)
                    .map_err(ExtractionFailure::from_send_sync)?;
                reader.cache = Some((block.offset, Zeroizing::new(contents)));
            }
            let contents = &reader.cache.as_ref().expect("block was cached").1;
            let range = entry_block_range(&source.entry, block.block_index, contents.len())?;
            let bytes = &contents[range];
            checksum.update(bytes);
            writer.write_all(bytes)?;
            written = written
                .checked_add(bytes.len() as u64)
                .ok_or("decoded file size overflow")?;
        }
        if written != source.entry.size {
            return Err(format!("decoded size mismatch for {path}").into());
        }
        if written != 0
            && source
                .entry
                .checksum
                .is_some_and(|expected| expected != checksum.digest())
        {
            return Err(format!("file checksum mismatch for {path}").into());
        }
        self.snapshot.check_metadata(&reader.file.metadata()?)?;
        self.check_unchanged()?;
        Ok(())
    }
}

pub(super) struct GrepReader {
    file: File,
    cache: DecodedBlockCache,
}

fn load_extraction_headers(
    file: &mut (impl Read + Seek),
    to: Option<&str>,
    passwords: &PasswordSet,
    progress: Option<&ProgressReporter<'_>>,
) -> Result<ExtractionHeaders, Box<dyn std::error::Error>> {
    load_selected_extraction_headers(
        file,
        super::CommitSelection {
            to,
            ..Default::default()
        },
        passwords,
        progress,
    )
}

fn load_selected_extraction_headers(
    file: &mut (impl Read + Seek),
    selection: super::CommitSelection<'_>,
    passwords: &PasswordSet,
    progress: Option<&ProgressReporter<'_>>,
) -> Result<ExtractionHeaders, Box<dyn std::error::Error>> {
    load_selected_extraction_headers_with_limits(file, selection, passwords, progress, None)
}

fn load_selected_extraction_headers_with_limits(
    file: &mut (impl Read + Seek),
    selection: super::CommitSelection<'_>,
    passwords: &PasswordSet,
    progress: Option<&ProgressReporter<'_>>,
    listing_limits: Option<ArchiveListingLimits>,
) -> Result<ExtractionHeaders, Box<dyn std::error::Error>> {
    let to = selection.to;
    let mut selector = super::commit_selection::CommitSelector::new(selection)?;
    let requested_id = to.map(parse_commit_id).transpose()?;
    let mut toc = Toc::default();
    let mut commits = Vec::new();
    let limits =
        listing_limits.map_or_else(CommitValidationLimits::default, |limits| limits.validation);
    let mut total_header_size = 0u64;
    let mut offset = read_first_header_offset_from_reader(file)?;
    let mut offsets = HashSet::new();
    let mut matched_to = false;
    let mut stopped_at_to = false;
    while offset != 0 {
        if listing_limits.is_some_and(|limits| offsets.len() >= limits.max_commits) {
            return Err("archive commit limit exceeded".into());
        }
        if !offsets.insert(offset) {
            return Err("archive commit chain contains a cycle".into());
        }
        if let Some(progress) = progress {
            progress.check_cancelled()?;
        }
        if stopped_at_to {
            let (commit, _, next) = read_commit_at_offset_from_reader(file, offset, limits)?;
            selector.observe(commit.commit_id, None, &[])?;
            if requested_id == Some(commit.commit_id) {
                return Err("--to commit ID is ambiguous".into());
            }
            offset = next;
            continue;
        }
        file.seek(SeekFrom::Start(offset))?;
        let (validated, dek) = read_header_with_passwords_from_reader(file, limits, passwords)?;
        total_header_size = total_header_size
            .checked_add(validated.header_uncompressed_size.unwrap_or(0))
            .ok_or("archive header size overflow")?;
        if listing_limits.is_some_and(|limits| total_header_size > limits.max_total_header_size) {
            return Err("archive header size limit exceeded".into());
        }
        let header_size = file.stream_position()?.saturating_sub(offset);
        let commit = &validated.commit_header;
        let _commit_end = offset
            .checked_add(u64::from(commit.header_frame_size))
            .and_then(|size| size.checked_add(HEADER_OFFSET_SIZE))
            .ok_or("commit end overflow")?;
        let data_start = offset
            .checked_sub(commit.data_section_size)
            .ok_or("data section offset underflow")?;
        let next_offset_pos = data_start
            .checked_sub(HEADER_OFFSET_SIZE)
            .ok_or("next_header_offset position underflow")?;
        file.seek(SeekFrom::Start(next_offset_pos))?;
        let mut next_bytes = [0; 8];
        file.read_exact(&mut next_bytes)?;
        if let Some(progress) = progress {
            progress.inc(header_size);
            progress.set_message(format!(
                "Reading header for commit {:08x}",
                u32::from_le_bytes(commit.commit_id)
            ));
        }
        let selected = selector.observe(
            commit.commit_id,
            validated.logical_header.as_ref(),
            &validated.extensions,
        )?;
        if let Some(header) = validated.logical_header.as_ref() {
            toc.apply_selected_archive_commit(commit.commit_id, &header.changes, selected)?;
        } else if !validated.encryption.is_header_encrypted() {
            return Err("commit header is missing its logical header".into());
        }
        if requested_id == Some(commit.commit_id) {
            matched_to = true;
            stopped_at_to = true;
        }
        commits.push(ExtractionCommit {
            validated,
            dek,
            data_start,
            header_size,
            selected,
        });
        offset = u64::from_le_bytes(next_bytes);
    }
    if requested_id.is_some() && !matched_to {
        return Err("--to commit ID was not found".into());
    }
    selector.finish()?;
    Ok(ExtractionHeaders { toc, commits })
}

fn referenced_blocks(
    commits: &[ExtractionCommit],
    filters: Option<&FilterSet>,
    hard_link_targets: &std::collections::HashSet<ArchivePath>,
) -> HashMap<[u8; 4], HashSet<u32>> {
    let mut references = HashMap::<[u8; 4], HashSet<u32>>::new();
    for commit in commits {
        if commit.selected
            && let Some(header) = commit.validated.logical_header.as_ref()
        {
            for change in &header.changes {
                if let TocChange::PutFile { path, entry } = change
                    && let Some(source) = entry.source_commit
                    && (filters.is_none_or(|filters| filters.includes(path.as_str(), false))
                        || hard_link_targets.contains(path))
                {
                    references
                        .entry(source)
                        .or_default()
                        .extend(entry.block_indices.iter().copied());
                }
            }
        }
    }
    references
}

fn hard_link_targets(
    commits: &[ExtractionCommit],
    filters: Option<&FilterSet>,
) -> std::collections::HashSet<ArchivePath> {
    let mut targets: std::collections::HashSet<ArchivePath> = commits
        .iter()
        .filter(|commit| commit.selected)
        .filter_map(|commit| commit.validated.logical_header.as_ref())
        .flat_map(|header| &header.changes)
        .filter_map(|change| match change {
            TocChange::PutHardLink { path, target }
                if filters.is_none_or(|filters| filters.includes(path.as_str(), false)) =>
            {
                Some(target.clone())
            }
            _ => None,
        })
        .collect();
    for commit in commits.iter().filter(|commit| commit.selected) {
        let Some(header) = commit.validated.logical_header.as_ref() else {
            continue;
        };
        for change in &header.changes {
            if let TocChange::PutHardLink { path, target } = change
                && targets.contains(path)
            {
                targets.insert(target.clone());
            }
        }
    }
    targets
}

/// Filtered file blocks are skipped unless needed by a selected hard-link target.
/// Cached headers and their TOC are reused without rereading the archive headers.
#[allow(clippy::too_many_arguments)]
fn load_extraction_state_impl(
    archive: &str,
    to: Option<&str>,
    passwords: &PasswordSet,
    progress: Option<&ProgressReporter<'_>>,
    filters: Option<&FilterSet>,
    headers: Option<ExtractionHeaders>,
    skip_unselected_frame_validation: bool,
    cache: Option<&SharedBlockCache>,
) -> Result<LoadedExtractionState, Box<dyn std::error::Error>> {
    let mut file = File::open(archive)?;
    if let Some(cache) = cache {
        // Snapshot the identity of the exact file being validated; extraction
        // workers only reuse cached blocks while their file matches it.
        cache.set_identity(ArchiveIdentity::capture(&file.metadata()?)?);
    }
    load_extraction_state_from_reader(
        &mut file,
        to,
        passwords,
        progress,
        filters,
        headers,
        ExtractionWork {
            skip_unselected_frame_validation,
            bounded_work: None,
        },
        cache,
    )
}

#[derive(Default)]
struct ExtractionWork {
    skip_unselected_frame_validation: bool,
    bounded_work: Option<(CommitValidationLimits, u64)>,
}

#[allow(clippy::too_many_arguments)]
fn load_extraction_state_from_reader(
    file: &mut (impl Read + Seek),
    to: Option<&str>,
    passwords: &PasswordSet,
    progress: Option<&ProgressReporter<'_>>,
    filters: Option<&FilterSet>,
    headers: Option<ExtractionHeaders>,
    work: ExtractionWork,
    cache: Option<&SharedBlockCache>,
) -> Result<LoadedExtractionState, Box<dyn std::error::Error>> {
    let use_block_index =
        filters.is_some() && (headers.is_none() || work.skip_unselected_frame_validation);
    let ExtractionHeaders { toc, commits } = match headers {
        Some(headers) => headers,
        None => load_extraction_headers(file, to, passwords, progress)?,
    };
    let hard_link_targets = hard_link_targets(&commits, filters);
    let references = referenced_blocks(&commits, filters, &hard_link_targets);
    let mut historical_blocks = HashMap::<[u8; 4], HashMap<u32, ExtractedBlock>>::new();
    let mut file_contents = BTreeMap::<ArchivePath, ExtractedSource>::new();
    let mut archived_special_entries = BTreeMap::<ArchivePath, ExtractedSource>::new();
    let mut archived_metadata = BTreeMap::<ArchivePath, EntryMetadata>::new();
    let mut header_bytes_read = 0_u64;
    let mut progressed_header_bytes = 0_u64;
    let mut total_blocks = 0_u64;
    let limits = work
        .bounded_work
        .map_or_else(CommitValidationLimits::default, |(limits, _)| limits);
    let mut budget = work.bounded_work.map(|(_, budget)| budget);
    #[cfg(not(target_os = "wasi"))]
    let priority_pool = match super::worker_priority::worker_priority() {
        Some(priority) => Some(super::worker_priority::worker_pool(
            compression_worker_count(CREATE_BLOCK_SIZE),
            "zarc-validate",
            Some(priority),
        )?),
        None => None,
    };
    #[cfg(target_os = "wasi")]
    let _ = super::worker_priority::worker_priority();

    for ExtractionCommit {
        validated,
        dek,
        data_start,
        header_size,
        selected,
    } in commits
    {
        if let Some(progress) = progress {
            progress.check_cancelled()?;
        }
        let commit_header = &validated.commit_header;
        header_bytes_read = header_bytes_read
            .checked_add(header_size)
            .ok_or("extraction progress size overflow")?;
        let Some(header) = validated.logical_header.as_ref() else {
            if !validated.encryption.is_header_encrypted() {
                return Err("commit header is missing its logical header".into());
            }
            if let Some(progress) = progress {
                if let Some(callback) = progress.0 {
                    callback.warning(&format!(
                        "skipping header-encrypted commit {:08x} without its password",
                        u32::from_le_bytes(commit_header.commit_id)
                    ));
                }
                progress.inc(header_bytes_read.saturating_sub(progressed_header_bytes));
                progress.inc(commit_header.data_section_size);
            }
            progressed_header_bytes = header_bytes_read;
            continue;
        };
        if !selected && !references.contains_key(&commit_header.commit_id) {
            if let Some(progress) = progress {
                progress.inc(header_bytes_read.saturating_sub(progressed_header_bytes));
                progress.inc(commit_header.data_section_size);
            }
            progressed_header_bytes = header_bytes_read;
            continue;
        }
        if validated.encryption.is_data_encrypted() && dek.is_none() {
            return Err("cannot extract a data-encrypted commit without a password".into());
        }
        let mut block_indices = std::collections::HashSet::new();
        let mut nonces = std::collections::HashSet::new();
        if validated.encryption.is_header_encrypted()
            && let Some(nonce) = extraction_content_nonce(&validated.encryption)
        {
            nonces.insert(nonce);
        }
        let algorithm = encryption_algorithm(&validated.encryption);
        file.seek(SeekFrom::Start(data_start))?;
        let mut remaining = commit_header.data_section_size;
        let mut block_offset = data_start;
        let mut blocks = HashMap::new();
        let mut pending_blocks = Vec::new();
        let workers = if work.bounded_work.is_some() {
            available_compression_workers().min(2)
        } else {
            available_compression_workers()
        };
        let wanted_blocks: Option<HashSet<u32>> = filters.map(|filters| {
            let mut wanted: HashSet<u32> = header
                .changes
                .iter()
                .filter_map(|change| match change {
                    TocChange::PutFile { path, entry }
                        if entry.source_commit.is_none()
                            && (filters.includes(path.as_str(), false)
                                || hard_link_targets.contains(path)) =>
                    {
                        Some(entry.block_indices.iter().copied())
                    }
                    _ => None,
                })
                .flatten()
                .collect();
            if let Some(referenced) = references.get(&commit_header.commit_id) {
                wanted.extend(referenced);
            }
            wanted
        });
        if let (true, Some(index), Some(wanted)) = (
            use_block_index,
            header.block_index.as_ref(),
            wanted_blocks.as_ref(),
        ) {
            if index.len() as u64 > limits.max_blocks.saturating_sub(total_blocks) {
                return Err("archive exceeds the extraction block limit".into());
            }
            let mut expected_offset = 0_u64;
            for entry in index {
                if let Some(progress) = progress {
                    progress.check_cancelled()?;
                }
                if entry.offset != expected_offset
                    || entry.encoded_size < 20
                    || !block_indices.insert(entry.index)
                {
                    return Err(crate::FramingError::InvalidSize.into());
                }
                expected_offset = expected_offset
                    .checked_add(entry.encoded_size)
                    .filter(|&end| end <= commit_header.data_section_size)
                    .ok_or(crate::FramingError::InvalidSize)?;
                if wanted.contains(&entry.index) {
                    let offset = data_start
                        .checked_add(entry.offset)
                        .ok_or(crate::FramingError::InvalidSize)?;
                    file.seek(SeekFrom::Start(offset))?;
                    let size = usize::try_from(entry.encoded_size)?;
                    if size
                        > limits
                            .max_frame_payload_size
                            .saturating_add(20 + crate::frames::BLOCK_NONCE_SIZE)
                    {
                        return Err(crate::FramingError::InvalidSize.into());
                    }
                    let mut bytes = vec![0; size];
                    file.read_exact(&mut bytes)?;
                    let metadata = BlockFrame::read_metadata_from(
                        &mut io::Cursor::new(&bytes),
                        limits.max_frame_payload_size,
                    )?;
                    if metadata.encoded_size != entry.encoded_size
                        || metadata.block_index != entry.index
                        || (metadata.flags & crate::BLOCK_FLAG_ENCRYPTED != 0)
                            != validated.encryption.is_data_encrypted()
                    {
                        return Err(crate::FramingError::InvalidSize.into());
                    }
                    if let Some(nonce) = metadata.nonce
                        && !nonces.insert(nonce)
                    {
                        return Err(crate::FramingError::InvalidDescriptor.into());
                    }
                    pending_blocks.push((offset, metadata, bytes));
                    if pending_blocks.len() >= workers {
                        blocks.extend(validate_extraction_block_batch(
                            std::mem::take(&mut pending_blocks),
                            commit_header,
                            algorithm,
                            dek.as_ref(),
                            limits,
                            budget.as_mut(),
                            cache,
                            #[cfg(not(target_os = "wasi"))]
                            priority_pool.as_ref(),
                        )?);
                    }
                }
            }
            if expected_offset != commit_header.data_section_size {
                return Err(crate::FramingError::InvalidSize.into());
            }
        } else {
            let mut data = RelativeSeekReader::new(&mut *file)?;
            while remaining > 0 {
                if let Some(progress) = progress {
                    progress.check_cancelled()?;
                }
                let remaining_before = remaining;
                let offset = block_offset;
                let metadata =
                    BlockFrame::read_metadata_from(&mut data, limits.max_frame_payload_size)?;
                let block_index = metadata.block_index;
                let flags = metadata.flags;
                let nonce = metadata.nonce;
                let encoded_size = metadata.encoded_size;
                if encoded_size == 0
                    || encoded_size > remaining_before
                    || !block_indices.insert(block_index)
                    || (flags & crate::BLOCK_FLAG_ENCRYPTED != 0)
                        != validated.encryption.is_data_encrypted()
                {
                    return Err(crate::FramingError::InvalidSize.into());
                }
                if block_indices.len() as u64 > limits.max_blocks.saturating_sub(total_blocks) {
                    return Err("archive exceeds the extraction block limit".into());
                }
                if let Some(nonce) = nonce
                    && !nonces.insert(nonce)
                {
                    return Err(crate::FramingError::InvalidDescriptor.into());
                }
                block_offset = block_offset
                    .checked_add(encoded_size)
                    .ok_or("archive offset overflow")?;
                remaining -= encoded_size;
                if wanted_blocks
                    .as_ref()
                    .is_none_or(|wanted| wanted.contains(&block_index))
                {
                    data.seek(SeekFrom::Start(offset))?;
                    let mut bytes = vec![0; usize::try_from(encoded_size)?];
                    data.read_exact(&mut bytes)?;
                    pending_blocks.push((offset, metadata, bytes));
                    if pending_blocks.len() >= workers {
                        blocks.extend(validate_extraction_block_batch(
                            std::mem::take(&mut pending_blocks),
                            commit_header,
                            algorithm,
                            dek.as_ref(),
                            limits,
                            budget.as_mut(),
                            cache,
                            #[cfg(not(target_os = "wasi"))]
                            priority_pool.as_ref(),
                        )?);
                    }
                }
                if let Some(progress) = progress {
                    progress.inc(encoded_size);
                }
            }
        }
        if !pending_blocks.is_empty() {
            blocks.extend(validate_extraction_block_batch(
                pending_blocks,
                commit_header,
                algorithm,
                dek.as_ref(),
                limits,
                budget.as_mut(),
                cache,
                #[cfg(not(target_os = "wasi"))]
                priority_pool.as_ref(),
            )?);
        }
        if let Some(progress) = progress {
            progress.inc(header_bytes_read.saturating_sub(progressed_header_bytes));
        }
        progressed_header_bytes = header_bytes_read;
        total_blocks = total_blocks
            .checked_add(block_indices.len() as u64)
            .ok_or("archive block count overflow")?;
        if total_blocks > limits.max_blocks {
            return Err("archive exceeds the extraction block limit".into());
        }

        Toc::check_available_blocks(&header.changes, &block_indices)?;
        if !selected {
            if let Some(wanted) = references.get(&commit_header.commit_id) {
                historical_blocks.insert(
                    commit_header.commit_id,
                    blocks
                        .into_iter()
                        .filter(|(index, _)| wanted.contains(index))
                        .collect(),
                );
            }
            continue;
        }
        {
            for change in &header.changes {
                if let TocChange::PutFile { path, entry } = change {
                    if filters.is_some_and(|filters| !filters.includes(path.as_str(), false))
                        && !hard_link_targets.contains(path)
                    {
                        continue;
                    }
                    let source_blocks = match entry.source_commit {
                        Some(source) => historical_blocks
                            .get(&source)
                            .ok_or("missing source commit blocks")?,
                        None => &blocks,
                    };
                    let decoded_size = if let Some(offset) = entry.offset_in_block {
                        if entry.block_indices.len() != 1 {
                            None
                        } else {
                            source_blocks
                                .get(&entry.block_indices[0])
                                .and_then(|block| {
                                    u64::from(offset)
                                        .checked_add(entry.size)
                                        .filter(|&end| end <= block.uncompressed_size as u64)
                                        .map(|_| entry.size)
                                })
                        }
                    } else {
                        Some(entry.block_indices.iter().try_fold(0_u64, |size, index| {
                            size.checked_add(
                                source_blocks
                                    .get(index)
                                    .ok_or("missing decoded block")?
                                    .uncompressed_size as u64,
                            )
                            .ok_or("decoded file size overflow")
                        })?)
                    };
                    if decoded_size != Some(entry.size) {
                        return Err(format!(
                            "decoded size mismatch for {path}: expected {} bytes, got {decoded_size:?}",
                            entry.size
                        ).into());
                    }
                }
            }
        }
        for change in &header.changes {
            match change {
                TocChange::PutFile { path, .. }
                | TocChange::PutDirectory { path }
                | TocChange::PutSymlink { path, .. }
                | TocChange::PutWindowsReparsePoint { path, .. }
                | TocChange::PutNamedPipe { path }
                | TocChange::PutUnixSocket { path }
                | TocChange::PutDevice { path, .. }
                | TocChange::PutHardLink { path, .. }
                | TocChange::RemoveFile { path } => {
                    archived_metadata.remove(path);
                    archived_special_entries.remove(path);
                    file_contents.remove(path);
                }
                TocChange::RemoveDirectory { path } => {
                    archived_metadata.retain(|existing, _| {
                        existing != path
                            && !existing
                                .as_str()
                                .starts_with(&format!("{}/", path.as_str()))
                    });
                    archived_special_entries.retain(|existing, _| {
                        existing != path
                            && !existing
                                .as_str()
                                .starts_with(&format!("{}/", path.as_str()))
                    });
                    file_contents.retain(|existing, _| {
                        existing != path
                            && !existing
                                .as_str()
                                .starts_with(&format!("{}/", path.as_str()))
                    });
                }
            }
        }
        for metadata in &header.entry_metadata {
            archived_metadata.insert(metadata.path.clone(), metadata.clone());
        }
        for change in &header.changes {
            match change {
                TocChange::PutFile { path, entry } => {
                    if filters.is_some_and(|filters| !filters.includes(path.as_str(), false))
                        && !hard_link_targets.contains(path)
                    {
                        continue;
                    }
                    let mut source_blocks = Vec::with_capacity(entry.block_indices.len());
                    let available = match entry.source_commit {
                        Some(source) => historical_blocks
                            .get(&source)
                            .ok_or("missing source commit blocks")?,
                        None => &blocks,
                    };
                    for index in &entry.block_indices {
                        let block = available
                            .get(index)
                            .ok_or_else(|| format!("TOC references unavailable block {index}"))?
                            .clone();
                        source_blocks.push(block);
                    }
                    let archived_metadata = archived_metadata.get(path).cloned();
                    file_contents.insert(
                        path.clone(),
                        ExtractedSource {
                            entry: entry.clone(),
                            blocks: source_blocks,
                            metadata: archived_metadata,
                            kind: ExtractedKind::File,
                            hard_link_group: None,
                        },
                    );
                }
                TocChange::PutHardLink { path, target } => {
                    if filters.is_some_and(|filters| !filters.includes(path.as_str(), false))
                        && !hard_link_targets.contains(path)
                    {
                        continue;
                    }
                    let mut source = file_contents.get(target).cloned().ok_or_else(|| {
                        format!("missing extraction source for hard-link target {target}")
                    })?;
                    source.metadata = archived_metadata.get(path).cloned();
                    source.hard_link_group = toc.hard_link_group(path);
                    file_contents.insert(path.clone(), source);
                }
                TocChange::RemoveFile { path } => {
                    file_contents.remove(path);
                }
                TocChange::RemoveDirectory { path } => {
                    let prefix = format!("{}/", path.as_str());
                    file_contents.retain(|existing, _| {
                        existing != path && !existing.as_str().starts_with(&prefix)
                    });
                }
                TocChange::PutDirectory { .. } => {}
                TocChange::PutSymlink { path, target } => {
                    archived_special_entries.insert(
                        path.clone(),
                        ExtractedSource::symlink(
                            target.clone(),
                            archived_metadata.get(path).cloned(),
                        ),
                    );
                }
                TocChange::PutWindowsReparsePoint {
                    path,
                    tag,
                    data,
                    is_directory,
                } => {
                    archived_special_entries.insert(
                        path.clone(),
                        ExtractedSource::windows_reparse_point(
                            *tag,
                            data.clone(),
                            *is_directory,
                            false,
                            archived_metadata.get(path).cloned(),
                        ),
                    );
                }
                TocChange::PutNamedPipe { path } => {
                    archived_special_entries.insert(
                        path.clone(),
                        ExtractedSource::named_pipe(archived_metadata.get(path).cloned()),
                    );
                }
                TocChange::PutUnixSocket { path } => {
                    archived_special_entries.insert(
                        path.clone(),
                        ExtractedSource::unix_socket(archived_metadata.get(path).cloned()),
                    );
                }
                TocChange::PutDevice {
                    path,
                    kind,
                    major,
                    minor,
                } => {
                    archived_special_entries.insert(
                        path.clone(),
                        ExtractedSource::device(
                            *kind,
                            *major,
                            *minor,
                            archived_metadata.get(path).cloned(),
                        ),
                    );
                }
            }
        }
        for metadata in &header.entry_metadata {
            archived_metadata.insert(metadata.path.clone(), metadata.clone());
        }
        if let Some(wanted) = references.get(&commit_header.commit_id) {
            historical_blocks.insert(
                commit_header.commit_id,
                blocks
                    .into_iter()
                    .filter(|(index, _)| wanted.contains(index))
                    .collect(),
            );
        }
    }
    for (path, metadata) in &archived_metadata {
        if let Some(source) = file_contents.get_mut(path) {
            source.metadata = Some(metadata.clone());
        }
        if let Some(source) = archived_special_entries.get_mut(path) {
            source.metadata = Some(metadata.clone());
        }
    }
    file_contents.extend(archived_special_entries);
    Ok((toc, file_contents, archived_metadata))
}

#[cfg(not(unix))]
fn has_timestamps(metadata: &EntryMetadata) -> bool {
    metadata.modified_unix_millis.is_some()
        || metadata.accessed_unix_millis.is_some()
        || metadata.created_unix_millis.is_some()
}

fn timestamp_from_millis(millis: i64) -> io::Result<std::time::SystemTime> {
    let duration = std::time::Duration::from_millis(millis.unsigned_abs());
    let time = if millis < 0 {
        std::time::UNIX_EPOCH.checked_sub(duration)
    } else {
        std::time::UNIX_EPOCH.checked_add(duration)
    };
    time.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "timestamp out of range"))
}

fn warn_creation_time(target: &Path, progress: Option<&dyn Progress>) {
    let message = format!(
        "warning: creation time could not be restored for {}",
        target.display()
    );
    if let Some(progress) = progress {
        progress.warning(&message);
    } else {
        eprintln!("{message}");
    }
}

fn restore_file_timestamps(
    file: &File,
    metadata: Option<&EntryMetadata>,
    target: &Path,
    progress: Option<&dyn Progress>,
) -> io::Result<()> {
    let Some(metadata) = metadata else {
        return Ok(());
    };
    let mut times = std::fs::FileTimes::new();
    if let Some(modified) = metadata.modified_unix_millis {
        times = times.set_modified(timestamp_from_millis(modified)?);
    }
    if let Some(accessed) = metadata.accessed_unix_millis {
        times = times.set_accessed(timestamp_from_millis(accessed)?);
    }
    if metadata.modified_unix_millis.is_some() || metadata.accessed_unix_millis.is_some() {
        file.set_times(times)?;
    }
    if let Some(created) = metadata.created_unix_millis {
        #[cfg(any(windows, target_vendor = "apple"))]
        {
            #[cfg(target_vendor = "apple")]
            use std::os::darwin::fs::FileTimesExt;
            #[cfg(windows)]
            use std::os::windows::fs::FileTimesExt;
            let times = std::fs::FileTimes::new().set_created(timestamp_from_millis(created)?);
            if let Err(error) = file.set_times(times) {
                if error.kind() == io::ErrorKind::Unsupported
                    || cfg!(windows) && matches!(error.raw_os_error(), Some(1 | 50))
                {
                    warn_creation_time(target, progress);
                } else {
                    return Err(error);
                }
            }
        }
        #[cfg(not(any(windows, target_vendor = "apple")))]
        {
            let _ = created;
            warn_creation_time(target, progress);
        }
    }
    Ok(())
}

#[cfg(unix)]
fn restore_special_timestamps(
    destination: &Path,
    target: &Path,
    metadata: Option<&EntryMetadata>,
    progress: Option<&dyn Progress>,
) -> io::Result<()> {
    let Some(metadata) = metadata else {
        return Ok(());
    };
    if metadata.modified_unix_millis.is_some() || metadata.accessed_unix_millis.is_some() {
        fn timespec(millis: Option<i64>) -> io::Result<libc::timespec> {
            match millis {
                #[allow(clippy::useless_conversion)]
                Some(millis) => Ok(libc::timespec {
                    tv_sec: millis.div_euclid(1000).try_into().map_err(|_| {
                        io::Error::new(io::ErrorKind::InvalidData, "timestamp out of range")
                    })?,
                    tv_nsec: (millis.rem_euclid(1000) * 1_000_000) as _,
                }),
                None => Ok(libc::timespec {
                    tv_sec: 0,
                    tv_nsec: libc::UTIME_OMIT,
                }),
            }
        }
        let times = [
            timespec(metadata.accessed_unix_millis)?,
            timespec(metadata.modified_unix_millis)?,
        ];
        let parent = open_parent_directory(destination, target, false)?;
        let name = CString::new(
            target
                .file_name()
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "missing filename"))?
                .as_bytes(),
        )?;
        if unsafe {
            libc::utimensat(
                parent.as_raw_fd(),
                name.as_ptr(),
                times.as_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
            )
        } < 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    if metadata.created_unix_millis.is_some() {
        warn_creation_time(target, progress);
    }
    Ok(())
}

#[cfg(not(unix))]
fn restore_special_timestamps(
    _destination: &Path,
    _target: &Path,
    _metadata: Option<&EntryMetadata>,
    _progress: Option<&dyn Progress>,
) -> io::Result<()> {
    Ok(())
}

#[cfg(unix)]
fn restore_directory_metadata(
    destination: &Path,
    directories: &[(PathBuf, Option<EntryMetadata>)],
    progress: Option<&dyn Progress>,
) -> Result<(), Box<dyn std::error::Error>> {
    for (directory, metadata) in directories.iter().rev() {
        let Some(metadata) = metadata else {
            continue;
        };
        let parent = open_parent_directory(destination, directory, false)?;
        let name = CString::new(
            directory
                .file_name()
                .ok_or("directory path has no leaf")?
                .as_bytes(),
        )
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid directory name"))?;
        let fd = unsafe {
            libc::openat(
                parent.as_raw_fd(),
                name.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )
        };
        if fd < 0 {
            return Err(io::Error::last_os_error().into());
        }
        let directory_handle = unsafe { File::from_raw_fd(fd) };
        apply_metadata(&directory_handle, Some(metadata), directory, progress)?;
        restore_file_timestamps(&directory_handle, Some(metadata), directory, progress)?;
    }
    Ok(())
}

#[cfg(windows)]
fn restore_directory_metadata(
    _destination: &Path,
    directories: &[(PathBuf, Option<EntryMetadata>)],
    progress: Option<&dyn Progress>,
) -> Result<(), Box<dyn std::error::Error>> {
    for (directory, metadata) in directories.iter().rev() {
        let Some(metadata) = metadata else {
            continue;
        };
        let directory_handle = if has_timestamps(metadata) {
            use std::os::windows::fs::OpenOptionsExt;
            Some(
                OpenOptions::new()
                    .access_mode(0x100)
                    .custom_flags(0x0200_0000 | 0x0020_0000)
                    .open(directory)?,
            )
        } else {
            None
        };
        if let Some(handle) = &directory_handle {
            restore_file_timestamps(handle, Some(metadata), directory, progress)?;
        }
        if metadata.platform != platform_identifier() {
            if let Some(progress) = progress {
                progress.warning(&format!(
                    "warning: skipping metadata for {} from platform {}",
                    directory.display(),
                    metadata.platform
                ));
            }
        } else if let Some(readonly) = metadata.permissions {
            let mut permissions = std::fs::metadata(directory)?.permissions();
            permissions.set_readonly(readonly != 0);
            std::fs::set_permissions(directory, permissions)?;
        }
    }
    Ok(())
}

#[cfg(not(any(unix, windows)))]
fn restore_directory_metadata(
    _destination: &Path,
    directories: &[(PathBuf, Option<EntryMetadata>)],
    progress: Option<&dyn Progress>,
) -> Result<(), Box<dyn std::error::Error>> {
    for (directory, metadata) in directories.iter().rev() {
        if let Some(metadata) = metadata
            && has_timestamps(metadata)
        {
            let file = File::open(directory)?;
            restore_file_timestamps(&file, Some(metadata), directory, progress)?;
        }
    }
    Ok(())
}

#[cfg(unix)]
fn apply_metadata(
    file: &File,
    metadata: Option<&EntryMetadata>,
    target: &Path,
    progress: Option<&dyn Progress>,
) -> Result<(), Box<dyn std::error::Error>> {
    let Some(metadata) = metadata else {
        return Ok(());
    };
    if metadata.platform != platform_identifier() {
        if let Some(progress) = progress {
            progress.warning(&format!(
                "warning: skipping metadata for {} from platform {}",
                target.display(),
                metadata.platform
            ));
        }
        return Ok(());
    }
    let mut ownership_error = None;
    if metadata.owner.is_some() || metadata.group.is_some() {
        let owner = metadata.owner.unwrap_or(u32::MAX);
        let group = metadata.group.unwrap_or(u32::MAX);
        if unsafe { libc::fchown(file.as_raw_fd(), owner, group) } < 0 {
            ownership_error = Some(io::Error::last_os_error());
        }
    }
    if let Some(permissions) = metadata.permissions
        && unsafe { libc::fchmod(file.as_raw_fd(), permissions as libc::mode_t) } < 0
    {
        return Err(io::Error::last_os_error().into());
    }
    if let Some(error) = ownership_error
        && let Some(progress) = progress
    {
        progress.warning(&format!(
            "warning: could not restore owner/group for {}: {error}",
            target.display()
        ));
    }
    Ok(())
}

#[cfg(windows)]
fn apply_metadata(
    _file: &File,
    metadata: Option<&EntryMetadata>,
    target: &Path,
    progress: Option<&dyn Progress>,
) -> Result<(), Box<dyn std::error::Error>> {
    let Some(metadata) = metadata else {
        return Ok(());
    };
    if metadata.platform != platform_identifier() {
        if let Some(progress) = progress {
            progress.warning(&format!(
                "warning: skipping metadata for {} from platform {}",
                target.display(),
                metadata.platform
            ));
        }
        return Ok(());
    }
    if let Some(readonly) = metadata.permissions {
        let mut permissions = std::fs::metadata(target)?.permissions();
        permissions.set_readonly(readonly != 0);
        std::fs::set_permissions(target, permissions)?;
    }
    Ok(())
}

#[cfg(not(any(unix, windows)))]
fn apply_metadata(
    _file: &File,
    metadata: Option<&EntryMetadata>,
    target: &Path,
    progress: Option<&dyn Progress>,
) -> Result<(), Box<dyn std::error::Error>> {
    if metadata.is_some()
        && let Some(progress) = progress
    {
        progress.warning(&format!(
            "warning: metadata restoration unsupported for {}",
            target.display()
        ));
    }
    Ok(())
}

pub fn validate_interactive_policies(
    is_terminal: bool,
    collision_policy: CollisionPolicy,
    existing_policy: ExistingPolicy,
) -> Result<(), Box<dyn std::error::Error>> {
    if !is_terminal
        && (collision_policy == CollisionPolicy::Ask || existing_policy == ExistingPolicy::Ask)
    {
        return Err("the `ask` policy requires an interactive terminal".into());
    }
    Ok(())
}

fn next_renamed_path(
    path: &Path,
    reserved_paths: &mut HashSet<String>,
    case_sensitive: bool,
) -> PathBuf {
    let parent = path.parent().unwrap_or(Path::new("."));
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let extension = path.extension().map(|ext| ext.to_string_lossy());
    for index in 1_u64.. {
        let name = match &extension {
            Some(extension) => format!("{stem} ({index}).{extension}"),
            None => format!("{stem} ({index})"),
        };
        let candidate = parent.join(name);
        let candidate_string = candidate.to_string_lossy();
        let key = extraction_collision_key(&candidate_string, case_sensitive);
        if !candidate.exists() && reserved_paths.insert(key) {
            return candidate;
        }
    }
    unreachable!()
}

fn extraction_collision_key(path: &str, case_sensitive: bool) -> String {
    if case_sensitive {
        path.to_owned()
    } else {
        path.to_lowercase()
    }
}

pub(super) fn is_case_sensitive(dir: &Path) -> io::Result<bool> {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_nanos();
    let lower = dir.join(format!(".case-check-{nonce}"));
    let upper = dir.join(format!(".CASE-CHECK-{nonce}"));
    let probe = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&lower)?;
    drop(probe);
    let upper_exists = upper.exists();
    std::fs::remove_file(lower)?;
    Ok(!upper_exists)
}

fn create_destination_directory(destination: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        if let Ok(metadata) = std::fs::symlink_metadata(destination)
            && metadata.file_type().is_symlink()
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("refusing destination symlink: {}", destination.display()),
            ));
        }
    }
    std::fs::create_dir_all(destination)
}

#[cfg(unix)]
fn open_destination_root(destination: &Path) -> io::Result<File> {
    let path = CString::new(destination.as_os_str().as_bytes()).map_err(|_| {
        io::Error::new(io::ErrorKind::InvalidInput, "destination path contains NUL")
    })?;
    let fd = unsafe {
        libc::open(
            path.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { File::from_raw_fd(fd) })
}

#[cfg(unix)]
fn open_directory_at(parent: &File, name: &std::ffi::OsStr) -> io::Result<File> {
    let name = CString::new(name.as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path component contains NUL"))?;
    let fd = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            name.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { File::from_raw_fd(fd) })
}

#[cfg(unix)]
fn ensure_directory_at(parent: &File, name: &std::ffi::OsStr) -> io::Result<File> {
    let name = CString::new(name.as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path component contains NUL"))?;
    let result = unsafe { libc::mkdirat(parent.as_raw_fd(), name.as_ptr(), 0o777) };
    if result < 0 {
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::AlreadyExists {
            return Err(error);
        }
    }
    let fd = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            name.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { File::from_raw_fd(fd) })
}

#[cfg(unix)]
fn open_parent_directory(destination: &Path, target: &Path, create: bool) -> io::Result<File> {
    let relative = target.strip_prefix(destination).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "extraction target escaped destination",
        )
    })?;
    let mut directory = open_destination_root(destination)?;
    let components = relative.components().collect::<Vec<_>>();
    for component in components.iter().take(components.len().saturating_sub(1)) {
        let std::path::Component::Normal(name) = component else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid extraction path",
            ));
        };
        directory = if create {
            ensure_directory_at(&directory, name)?
        } else {
            open_directory_at(&directory, name)?
        };
    }
    Ok(directory)
}

#[cfg(unix)]
fn ensure_directory_no_follow(
    destination: &Path,
    target: &Path,
    ensured_directories: &mut std::collections::HashSet<PathBuf>,
) -> io::Result<()> {
    let relative = target.strip_prefix(destination).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "extraction target escaped destination",
        )
    })?;
    let mut directory = open_destination_root(destination)?;
    let mut current = destination.to_path_buf();
    for component in relative.components() {
        let std::path::Component::Normal(name) = component else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid extraction path",
            ));
        };
        current.push(name);
        directory = if ensured_directories.contains(&current) {
            open_directory_at(&directory, name)?
        } else {
            let directory = ensure_directory_at(&directory, name)?;
            ensured_directories.insert(current.clone());
            directory
        };
    }
    Ok(())
}

#[cfg(not(unix))]
fn ensure_directory_no_follow(
    _destination: &Path,
    target: &Path,
    _ensured_directories: &mut std::collections::HashSet<PathBuf>,
) -> io::Result<()> {
    std::fs::create_dir_all(target)
}

#[cfg(unix)]
fn open_parent_directory_for_creation(destination: &Path, target: &Path) -> io::Result<File> {
    match open_parent_directory(destination, target, false) {
        Ok(parent) => Ok(parent),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            open_parent_directory(destination, target, true)
        }
        Err(error) => Err(error),
    }
}

#[cfg(unix)]
fn create_special_entry(
    destination: &Path,
    target: &Path,
    kind: &ExtractedKind,
    policy: ExistingPolicy,
) -> Result<(), Box<dyn std::error::Error>> {
    let parent = open_parent_directory_for_creation(destination, target)?;
    let name = CString::new(
        target
            .file_name()
            .ok_or("special file has no leaf name")?
            .as_bytes(),
    )?;
    let exists = unsafe {
        let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
        if libc::fstatat(
            parent.as_raw_fd(),
            name.as_ptr(),
            stat.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        ) == 0
        {
            true
        } else {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::NotFound {
                false
            } else {
                return Err(error.into());
            }
        }
    };
    if exists {
        if matches!(policy, ExistingPolicy::Error | ExistingPolicy::Skip) {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "special output already exists",
            )
            .into());
        }
        let remove_directory = unsafe {
            let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
            if libc::fstatat(
                parent.as_raw_fd(),
                name.as_ptr(),
                stat.as_mut_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
            ) < 0
            {
                return Err(io::Error::last_os_error().into());
            }
            let stat = stat.assume_init();
            stat.st_mode & libc::S_IFMT == libc::S_IFDIR
        };
        if unsafe {
            libc::unlinkat(
                parent.as_raw_fd(),
                name.as_ptr(),
                if remove_directory {
                    libc::AT_REMOVEDIR
                } else {
                    0
                },
            )
        } < 0
        {
            return Err(io::Error::last_os_error().into());
        }
    }
    match kind {
        ExtractedKind::File => unreachable!(),
        ExtractedKind::Symlink(link_target) => {
            validate_link_target(link_target, destination, target)?;
            let link_target = CString::new(link_target.as_bytes())?;
            if unsafe { libc::symlinkat(link_target.as_ptr(), parent.as_raw_fd(), name.as_ptr()) }
                < 0
            {
                return Err(io::Error::last_os_error().into());
            }
        }
        ExtractedKind::WindowsReparsePoint { .. } => {
            return Err("Windows reparse-point extraction is unsupported on this platform".into());
        }
        ExtractedKind::NamedPipe => {
            #[cfg(not(target_os = "android"))]
            let result = unsafe { libc::mkfifoat(parent.as_raw_fd(), name.as_ptr(), 0o666) };
            // The libc crate has no mkfifoat binding for Android; mknodat with
            // S_IFIFO is the equivalent POSIX call.
            #[cfg(target_os = "android")]
            let result = unsafe {
                libc::mknodat(parent.as_raw_fd(), name.as_ptr(), libc::S_IFIFO | 0o666, 0)
            };
            if result < 0 {
                return Err(io::Error::last_os_error().into());
            }
        }
        ExtractedKind::UnixSocket => {
            #[cfg(any(target_os = "linux", target_os = "android"))]
            let descriptor_root = "/proc/self/fd";
            #[cfg(not(any(target_os = "linux", target_os = "android")))]
            let descriptor_root = "/dev/fd";
            let socket_path = PathBuf::from(format!("{descriptor_root}/{}", parent.as_raw_fd()))
                .join(target.file_name().ok_or("special file has no leaf name")?);
            drop(std::os::unix::net::UnixListener::bind(socket_path)?);
        }
        ExtractedKind::Device { kind, major, minor } => {
            let mode = match kind {
                DeviceKind::Character => libc::S_IFCHR,
                DeviceKind::Block => libc::S_IFBLK,
            } | 0o600;
            let device = {
                #[allow(clippy::useless_conversion)]
                libc::makedev((*major).try_into().unwrap(), (*minor).try_into().unwrap())
            };
            if unsafe { libc::mknodat(parent.as_raw_fd(), name.as_ptr(), mode, device) } < 0 {
                return Err(io::Error::last_os_error().into());
            }
        }
    }
    Ok(())
}

#[cfg(windows)]
fn create_special_entry(
    _destination: &Path,
    target: &Path,
    kind: &ExtractedKind,
    policy: ExistingPolicy,
) -> Result<(), Box<dyn std::error::Error>> {
    use std::os::windows::fs::{symlink_dir, symlink_file};

    match kind {
        ExtractedKind::WindowsReparsePoint {
            tag,
            data,
            is_directory,
            ..
        } => {
            let link_target = crate::windows_reparse::link_targets(*tag, data)?
                .into_iter()
                .next()
                .ok_or("Windows reparse point has no target")?;
            match std::fs::symlink_metadata(target) {
                Ok(_) if matches!(policy, ExistingPolicy::Error | ExistingPolicy::Skip) => {
                    return Err(io::Error::new(
                        io::ErrorKind::AlreadyExists,
                        "reparse-point output already exists",
                    )
                    .into());
                }
                Ok(_) => {
                    if *is_directory {
                        std::fs::remove_dir(target)?;
                    } else {
                        std::fs::remove_file(target)?;
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)?;
            }
            match *tag {
                crate::windows_reparse::SYMLINK_TAG => {
                    if *is_directory {
                        symlink_dir(link_target, target)?;
                    } else {
                        symlink_file(link_target, target)?;
                    }
                }
                crate::windows_reparse::MOUNT_POINT_TAG => {
                    crate::windows_reparse::create_mount_point(target, data)?;
                }
                _ => return Err("unsupported Windows reparse tag".into()),
            }
            Ok(())
        }
        ExtractedKind::Symlink(_) => {
            Err("symbolic-link extraction requires a Windows reparse-point record".into())
        }
        ExtractedKind::NamedPipe | ExtractedKind::UnixSocket | ExtractedKind::Device { .. } => {
            Err("special-file extraction is unsupported on this platform".into())
        }
        ExtractedKind::File => unreachable!(),
    }
}

#[cfg(not(any(unix, windows)))]
fn create_special_entry(
    _destination: &Path,
    _target: &Path,
    kind: &ExtractedKind,
    _policy: ExistingPolicy,
) -> Result<(), Box<dyn std::error::Error>> {
    match kind {
        ExtractedKind::WindowsReparsePoint { .. } => {
            Err("Windows reparse-point extraction is unsupported on this platform".into())
        }
        ExtractedKind::Symlink(_) => {
            Err("symbolic-link extraction is unsupported on this platform".into())
        }
        ExtractedKind::NamedPipe => {
            Err("named-pipe extraction is unsupported on this platform".into())
        }
        ExtractedKind::UnixSocket => {
            Err("Unix-domain socket extraction is unsupported on this platform".into())
        }
        ExtractedKind::Device { .. } => {
            Err("device extraction is unsupported on this platform".into())
        }
        ExtractedKind::File => unreachable!(),
    }
}

fn validate_special_target(
    target: &Path,
    destination: &Path,
    kind: &ExtractedKind,
) -> Result<(), Box<dyn std::error::Error>> {
    match kind {
        ExtractedKind::Symlink(link_target) => {
            validate_link_target(link_target, destination, target)?
        }
        ExtractedKind::WindowsReparsePoint {
            tag,
            data,
            allow_external_targets,
            ..
        } => {
            validate_windows_link_targets(*tag, data, destination, target, *allow_external_targets)?
        }
        ExtractedKind::File
        | ExtractedKind::NamedPipe
        | ExtractedKind::UnixSocket
        | ExtractedKind::Device { .. } => {}
    }
    Ok(())
}

fn apply_special_metadata(
    target: &Path,
    metadata: Option<&EntryMetadata>,
    enabled: bool,
    progress: Option<&dyn Progress>,
) -> Result<(), Box<dyn std::error::Error>> {
    if !enabled {
        return Ok(());
    }
    let Some(metadata) = metadata else {
        return Ok(());
    };
    if metadata.platform != platform_identifier() {
        if let Some(progress) = progress {
            progress.warning(&format!(
                "warning: skipping metadata for {} from platform {}",
                target.display(),
                metadata.platform
            ));
        }
        return Ok(());
    }
    #[cfg(unix)]
    {
        let mut ownership_error = None;
        if metadata.owner.is_some() || metadata.group.is_some() {
            let c_path = CString::new(target.as_os_str().as_bytes())?;
            let owner = metadata.owner.unwrap_or(u32::MAX);
            let group = metadata.group.unwrap_or(u32::MAX);
            if unsafe { libc::lchown(c_path.as_ptr(), owner, group) } < 0 {
                ownership_error = Some(io::Error::last_os_error());
            }
        }
        if let Some(error) = ownership_error
            && let Some(progress) = progress
        {
            progress.warning(&format!(
                "warning: could not restore owner/group for {}: {error}",
                target.display()
            ));
        }
        if let Some(mode) = metadata.permissions
            && !std::fs::symlink_metadata(target)?.file_type().is_symlink()
        {
            let parent = target.parent().ok_or("special path has no parent")?;
            let parent_handle = open_parent_directory(parent, target, false)?;
            let name = CString::new(
                target
                    .file_name()
                    .ok_or("special path has no leaf")?
                    .as_bytes(),
            )?;
            let flags = 0;
            if unsafe {
                libc::fchmodat(
                    parent_handle.as_raw_fd(),
                    name.as_ptr(),
                    mode as libc::mode_t,
                    flags,
                )
            } < 0
            {
                return Err(io::Error::last_os_error().into());
            }
        }
    }
    #[cfg(windows)]
    if let Some(readonly) = metadata.permissions {
        let mut permissions = std::fs::symlink_metadata(target)?.permissions();
        permissions.set_readonly(readonly != 0);
        std::fs::set_permissions(target, permissions)?;
    }
    Ok(())
}

#[cfg(unix)]
pub fn create_extraction_file(
    destination: &Path,
    target: &Path,
    policy: ExistingPolicy,
) -> io::Result<File> {
    let parent = open_parent_directory_for_creation(destination, target)?;
    let name = target
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "missing output filename"))?;
    create_extraction_file_at(&parent, name, policy)
}

#[cfg(unix)]
fn create_extraction_file_at(
    parent: &File,
    name: &std::ffi::OsStr,
    policy: ExistingPolicy,
) -> io::Result<File> {
    let name = CString::new(name.as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "filename contains NUL"))?;
    let mut flags = libc::O_WRONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK;
    flags |= match policy {
        ExistingPolicy::Overwrite | ExistingPolicy::Ask => libc::O_CREAT | libc::O_TRUNC,
        ExistingPolicy::Skip | ExistingPolicy::Error => libc::O_CREAT | libc::O_EXCL,
    };
    let fd = unsafe { libc::openat(parent.as_raw_fd(), name.as_ptr(), flags, 0o666) };
    if fd < 0 {
        let error = io::Error::last_os_error();
        if policy == ExistingPolicy::Skip && error.kind() == io::ErrorKind::AlreadyExists {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "skip existing output",
            ));
        }
        return Err(error);
    }
    let output = unsafe { File::from_raw_fd(fd) };
    let mut metadata = std::mem::MaybeUninit::<libc::stat>::uninit();
    if unsafe { libc::fstat(output.as_raw_fd(), metadata.as_mut_ptr()) } < 0 {
        return Err(io::Error::last_os_error());
    }
    let metadata = unsafe { metadata.assume_init() };
    if metadata.st_mode & libc::S_IFMT != libc::S_IFREG {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "extraction target is not a regular file",
        ));
    }
    Ok(output)
}

#[cfg(windows)]
pub fn create_extraction_file(
    _destination: &Path,
    target: &Path,
    policy: ExistingPolicy,
) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    let mut options = OpenOptions::new();
    options.write(true);
    match policy {
        ExistingPolicy::Overwrite | ExistingPolicy::Ask => {
            options.create(true).truncate(true);
        }
        ExistingPolicy::Skip | ExistingPolicy::Error => {
            options.create_new(true);
        }
    }
    options.custom_flags(0x0800_0000); // FILE_FLAG_SEQUENTIAL_SCAN
    options.access_mode(0x4000_0000); // GENERIC_WRITE only
    options.open(target)
}

#[cfg(not(any(unix, windows)))]
pub fn create_extraction_file(
    _destination: &Path,
    target: &Path,
    policy: ExistingPolicy,
) -> io::Result<File> {
    match policy {
        ExistingPolicy::Overwrite | ExistingPolicy::Ask => File::create(target),
        ExistingPolicy::Skip | ExistingPolicy::Error => {
            OpenOptions::new().write(true).create_new(true).open(target)
        }
    }
}

fn validate_destination_paths(
    destination: &Path,
    directories: &[PathBuf],
    files: &[(PathBuf, ExtractedSource)],
    existing_policy: ExistingPolicy,
) -> Result<(), Box<dyn std::error::Error>> {
    if destination.exists() && !destination.is_dir() {
        return Err(format!("destination is not a directory: {}", destination.display()).into());
    }
    let mut unique_dirs = std::collections::BTreeSet::new();
    for d in directories {
        unique_dirs.insert(d.as_path());
    }
    for (target, _) in files {
        if let Some(parent) = target.parent() {
            unique_dirs.insert(parent);
        }
    }
    let mut checked_dirs = std::collections::HashSet::new();
    for target in unique_dirs {
        reject_symlink_components_cached(destination, target, &mut checked_dirs)?;
        if let Ok(metadata) = std::fs::symlink_metadata(target)
            && !metadata.file_type().is_dir()
        {
            return Err(format!("destination is not a directory: {}", target.display()).into());
        }
    }
    for (target, source) in files {
        if existing_policy == ExistingPolicy::Overwrite
            && matches!(source.kind, ExtractedKind::File)
        {
            continue;
        }
        if let Ok(metadata) = std::fs::symlink_metadata(target) {
            let file_type = metadata.file_type();
            let compatible = match source.kind {
                ExtractedKind::File => file_type.is_file(),
                ExtractedKind::Symlink(_) => file_type.is_symlink(),
                ExtractedKind::WindowsReparsePoint { is_directory, .. } => {
                    file_type.is_symlink() || (is_directory && file_type.is_dir())
                }
                ExtractedKind::NamedPipe => {
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::FileTypeExt;
                        file_type.is_fifo()
                    }
                    #[cfg(not(unix))]
                    {
                        false
                    }
                }
                ExtractedKind::UnixSocket => {
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::FileTypeExt;
                        file_type.is_socket()
                    }
                    #[cfg(not(unix))]
                    {
                        false
                    }
                }
                ExtractedKind::Device { .. } => {
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::FileTypeExt;
                        file_type.is_char_device() || file_type.is_block_device()
                    }
                    #[cfg(not(unix))]
                    {
                        false
                    }
                }
            };
            if !compatible {
                return Err(format!(
                    "destination type does not match archive entry: {}",
                    target.display()
                )
                .into());
            }
        }
    }
    Ok(())
}

fn reject_symlink_components_cached(
    destination: &Path,
    target: &Path,
    checked_dirs: &mut std::collections::HashSet<PathBuf>,
) -> Result<(), Box<dyn std::error::Error>> {
    let relative = target
        .strip_prefix(destination)
        .map_err(|_| "extraction target escaped the destination")?;
    let mut current = destination.to_path_buf();
    for component in relative.components() {
        current.push(component);
        if checked_dirs.contains(&current) {
            continue;
        }
        if let Ok(metadata) = std::fs::symlink_metadata(&current)
            && metadata.file_type().is_symlink()
        {
            return Err(format!(
                "refusing to follow destination symlink: {}",
                current.display()
            )
            .into());
        }
        checked_dirs.insert(current.clone());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::OpenOptions;

    #[cfg(unix)]
    #[test]
    fn special_entry_timestamps_do_not_follow_symlinks() {
        use std::os::unix::fs::symlink;
        use std::time::{Duration, UNIX_EPOCH};

        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("target");
        let link = dir.path().join("link");
        std::fs::write(&file, b"target").unwrap();
        symlink("target", &link).unwrap();
        let before = std::fs::metadata(&file).unwrap().modified().unwrap();
        let metadata = entry_date_metadata(
            &ArchivePath::new("link").unwrap(),
            Some(1_600_000_000_123),
            None,
            Some(1_500_000_000_456),
        );
        restore_special_timestamps(dir.path(), &link, Some(&metadata), None).unwrap();
        let link_metadata = std::fs::symlink_metadata(&link).unwrap();
        assert_eq!(
            link_metadata.modified().unwrap(),
            UNIX_EPOCH + Duration::from_millis(1_600_000_000_123)
        );
        assert_eq!(
            link_metadata.accessed().unwrap(),
            UNIX_EPOCH + Duration::from_millis(1_500_000_000_456)
        );
        assert_eq!(std::fs::metadata(file).unwrap().modified().unwrap(), before);
    }

    #[cfg(all(unix, not(target_vendor = "apple")))]
    #[test]
    fn unsupported_creation_time_warns_and_other_times_are_restored() {
        #[derive(Default)]
        struct Warnings(std::sync::Mutex<Vec<String>>);
        impl Progress for Warnings {
            fn message(&self, _: &str) {}
            fn advance(&self, _: u64) {}
            fn warning(&self, message: &str) {
                self.0.lock().unwrap().push(message.to_owned());
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("file");
        std::fs::write(&target, b"test").unwrap();
        let file = File::open(&target).unwrap();
        let mut metadata = entry_date_metadata(
            &ArchivePath::new("file").unwrap(),
            Some(-1_500),
            Some(1_600_000_000_000),
            None,
        );
        metadata.platform = "another-platform".to_owned();
        let warnings = Warnings::default();
        restore_file_timestamps(&file, Some(&metadata), &target, Some(&warnings)).unwrap();
        assert_eq!(
            file.metadata().unwrap().modified().unwrap(),
            std::time::UNIX_EPOCH - std::time::Duration::from_millis(1_500)
        );
        assert_eq!(warnings.0.lock().unwrap().len(), 1);
        assert!(warnings.0.lock().unwrap()[0].contains("creation time"));
    }

    #[cfg(any(windows, target_vendor = "apple"))]
    #[test]
    fn creation_time_is_restored_for_files() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("file");
        std::fs::write(&target, b"test").unwrap();
        let file = OpenOptions::new().write(true).open(&target).unwrap();
        let metadata = entry_date_metadata(
            &ArchivePath::new("file").unwrap(),
            Some(1_600_000_100_000),
            Some(1_600_000_000_000),
            None,
        );
        restore_file_timestamps(&file, Some(&metadata), &target, None).unwrap();
        let restored = file.metadata().unwrap();
        assert_eq!(
            restored.created().unwrap(),
            std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000)
        );
        assert_eq!(
            restored.modified().unwrap(),
            std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_100)
        );
    }

    #[cfg(unix)]
    #[test]
    fn foreign_metadata_is_skipped_with_warnings() {
        use std::os::unix::fs::PermissionsExt;

        #[derive(Default)]
        struct WarningProgress(std::sync::Mutex<Vec<String>>);
        impl Progress for WarningProgress {
            fn message(&self, _: &str) {}
            fn advance(&self, _: u64) {}
            fn warning(&self, message: &str) {
                self.0.lock().unwrap().push(message.to_owned());
            }
        }

        let directory = tempfile::tempdir().unwrap();
        let target = directory.path().join("file");
        std::fs::write(&target, b"content").unwrap();
        let original_mode = std::fs::metadata(&target).unwrap().permissions().mode();
        let file = File::open(&target).unwrap();
        let metadata = EntryMetadata {
            path: ArchivePath::new("file").unwrap(),
            platform: "foreign-platform".to_owned(),
            owner: None,
            owner_name: None,
            group: None,
            group_name: None,
            permissions: Some(0),
            modified_unix_millis: None,
            created_unix_millis: None,
            accessed_unix_millis: None,
        };
        let progress = WarningProgress::default();
        apply_metadata(&file, Some(&metadata), &target, Some(&progress)).unwrap();
        apply_special_metadata(&target, Some(&metadata), true, Some(&progress)).unwrap();
        let warnings = progress.0.lock().unwrap();
        assert_eq!(warnings.len(), 2);
        assert!(
            warnings
                .iter()
                .all(|warning| warning.contains("foreign-platform"))
        );
        assert_eq!(
            std::fs::metadata(&target).unwrap().permissions().mode(),
            original_mode
        );
        assert_eq!(std::fs::read(&target).unwrap(), b"content");
    }

    #[cfg(unix)]
    #[test]
    fn special_entry_creation_handles_existing_directories_and_rejects_escape() {
        use std::os::unix::fs::FileTypeExt;

        let directory = tempfile::tempdir().unwrap();
        let destination = directory.path();
        let target = destination.join("existing");
        std::fs::create_dir(&target).unwrap();
        let error = create_special_entry(
            destination,
            &target,
            &ExtractedKind::NamedPipe,
            ExistingPolicy::Error,
        )
        .unwrap_err();
        assert_eq!(
            error.downcast_ref::<io::Error>().unwrap().kind(),
            io::ErrorKind::AlreadyExists
        );
        create_special_entry(
            destination,
            &target,
            &ExtractedKind::NamedPipe,
            ExistingPolicy::Overwrite,
        )
        .unwrap();
        assert!(
            std::fs::symlink_metadata(&target)
                .unwrap()
                .file_type()
                .is_fifo()
        );
        let socket_target = destination.join("archived.sock");
        create_special_entry(
            destination,
            &socket_target,
            &ExtractedKind::UnixSocket,
            ExistingPolicy::Error,
        )
        .unwrap();
        assert!(
            std::fs::symlink_metadata(&socket_target)
                .unwrap()
                .file_type()
                .is_socket()
        );
        let error = create_special_entry(
            destination,
            &destination.join("escape"),
            &ExtractedKind::Symlink("../outside".into()),
            ExistingPolicy::Error,
        )
        .unwrap_err();
        assert!(error.to_string().contains("outside") || error.to_string().contains("escape"));
        assert!(!destination.join("escape").exists());
    }

    #[test]
    fn cached_headers_preserve_references_and_still_validate_selected_data() {
        for to in [None, Some("00000001")] {
            for corrupt_data in [false, true] {
                let directory = tempfile::tempdir().unwrap();
                let input = directory.path().join("input.txt");
                let archive = directory.path().join("archive.zar");
                let contents = b"contents from the original commit";
                std::fs::write(&input, contents).unwrap();
                let archive_name = archive.to_str().unwrap();
                crate::operations::create_archive(archive_name, &[input]).unwrap();
                crate::operations::rename_archive_entry(
                    archive_name,
                    &ArchivePath::new("input.txt").unwrap(),
                    &ArchivePath::new("renamed.txt").unwrap(),
                )
                .unwrap();
                let path = if to.is_some() {
                    "input.txt"
                } else {
                    "renamed.txt"
                };
                let filters =
                    FilterSet::from_patterns(&[path.to_owned()], &[], &[], &[], &[] as &[PathBuf])
                        .unwrap();
                let passwords = PasswordSet::default();
                let mut file = OpenOptions::new()
                    .read(true)
                    .write(true)
                    .open(&archive)
                    .unwrap();
                let headers = load_extraction_headers(&mut file, to, &passwords, None).unwrap();
                let expected_toc = headers.toc.clone();
                let data_start = headers.commits[0].data_start;
                let header_offset =
                    data_start + headers.commits[0].validated.commit_header.data_section_size;
                // Preparation must use its validated snapshot, not reread this header.
                file.seek(SeekFrom::Start(header_offset)).unwrap();
                file.write_all(&[0]).unwrap();
                if corrupt_data {
                    file.seek(SeekFrom::Start(data_start + 12)).unwrap();
                    let mut byte = [0];
                    file.read_exact(&mut byte).unwrap();
                    file.seek(SeekFrom::Start(data_start + 12)).unwrap();
                    file.write_all(&[byte[0] ^ 1]).unwrap();
                }
                drop(file);
                let state = load_extraction_state_impl(
                    archive_name,
                    to,
                    &passwords,
                    None,
                    Some(&filters),
                    Some(headers),
                    false,
                    None,
                );
                if corrupt_data {
                    assert!(state.is_err());
                } else {
                    let (toc, sources, _) = state.unwrap();
                    assert_eq!(toc, expected_toc);
                    assert_eq!(sources.len(), 1);
                    let entry = &sources[&ArchivePath::new(path).unwrap()].entry;
                    assert_eq!(entry.source_commit.is_some(), to.is_none());
                    let output = directory.path().join("output.txt");
                    extract_single_file_from_state(
                        archive_name,
                        path,
                        &output,
                        &toc,
                        &sources,
                        true,
                    )
                    .unwrap();
                    assert_eq!(std::fs::read(output).unwrap(), contents);
                }
            }
        }
    }

    #[test]
    fn prepared_extraction_honors_cancellation() {
        struct Cancelled;
        impl Progress for Cancelled {
            fn message(&self, _: &str) {}
            fn advance(&self, _: u64) {}
            fn is_cancelled(&self) -> bool {
                true
            }
        }
        let directory = tempfile::tempdir().unwrap();
        let archive = directory.path().join("archive.zar");
        std::fs::write(&archive, b"archive").unwrap();
        let result = PreparedExtraction::new_with_progress(
            archive.to_str().unwrap(),
            None,
            &PasswordSet::default(),
            Some(&Cancelled),
        );
        assert!(result.unwrap_err().to_string().contains("cancelled"));
    }

    #[test]
    fn prepared_extraction_rejects_archive_changes() {
        let directory = tempfile::tempdir().unwrap();
        let input = directory.path().join("input.txt");
        let archive = directory.path().join("archive.zar");
        std::fs::write(&input, b"original").unwrap();
        super::super::create_archive(archive.to_str().unwrap(), &[input]).unwrap();
        let prepared =
            PreparedExtraction::new(archive.to_str().unwrap(), None, &PasswordSet::default())
                .unwrap();
        let output = directory.path().join("single.txt");
        prepared.extract_single_file("input.txt", &output).unwrap();
        assert_eq!(std::fs::read(output).unwrap(), b"original");

        std::fs::write(&archive, b"changed archive").unwrap();
        assert!(
            prepared
                .extract_single_file("input.txt", &directory.path().join("changed.txt"))
                .is_err()
        );

        let destination = directory.path().join("extracted");
        let options = ExtractionOptions {
            dry_run: false,
            to: None,
            collision_policy: CollisionPolicy::Error,
            existing_policy: ExistingPolicy::Error,
            restore_metadata: false,
            restore_symlinks: false,
            allow_external_link_targets: false,
            restore_devices: false,
            strip_top_level: false,
        };
        assert!(
            prepared
                .extract(&destination, options, None, &FilterSet::default())
                .is_err()
        );
    }

    #[test]
    fn prepared_extraction_rejects_modification_time_change() {
        let directory = tempfile::tempdir().unwrap();
        let input = directory.path().join("input.txt");
        let archive = directory.path().join("archive.zar");
        std::fs::write(&input, b"original").unwrap();
        super::super::create_archive(archive.to_str().unwrap(), &[input]).unwrap();
        let prepared =
            PreparedExtraction::new(archive.to_str().unwrap(), None, &PasswordSet::default())
                .unwrap();
        let modified = std::fs::metadata(&archive).unwrap().modified().unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(&archive)
            .unwrap()
            .set_times(
                std::fs::FileTimes::new()
                    .set_modified(modified + std::time::Duration::from_secs(2)),
            )
            .unwrap();
        assert!(
            prepared
                .extract_single_file("input.txt", &directory.path().join("output.txt"))
                .is_err()
        );
    }

    #[cfg(unix)]
    #[test]
    fn prepared_extraction_rejects_same_size_replacement_with_same_mtime() {
        let directory = tempfile::tempdir().unwrap();
        let input = directory.path().join("input.txt");
        let archive = directory.path().join("archive.zar");
        let replacement = directory.path().join("replacement.zar");
        std::fs::write(&input, b"original").unwrap();
        super::super::create_archive(archive.to_str().unwrap(), &[input]).unwrap();
        let prepared =
            PreparedExtraction::new(archive.to_str().unwrap(), None, &PasswordSet::default())
                .unwrap();
        let metadata = std::fs::metadata(&archive).unwrap();
        std::fs::copy(&archive, &replacement).unwrap();
        OpenOptions::new()
            .write(true)
            .open(&replacement)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(metadata.modified().unwrap()))
            .unwrap();
        std::fs::rename(&replacement, &archive).unwrap();
        let new_metadata = std::fs::metadata(&archive).unwrap();
        assert_eq!(new_metadata.len(), metadata.len());
        assert_eq!(
            new_metadata.modified().unwrap(),
            metadata.modified().unwrap()
        );
        let error = prepared.read_file_range("input.txt", 0, 8).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("archive changed since validation")
        );
    }

    #[cfg(unix)]
    #[test]
    fn destination_directory_creation_refuses_symlink() {
        use std::os::unix::fs::symlink;

        let directory = tempfile::tempdir().unwrap();
        let actual = directory.path().join("actual");
        let link = directory.path().join("link");
        std::fs::create_dir(&actual).unwrap();
        symlink(&actual, &link).unwrap();
        let error = create_destination_directory(&link).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        assert!(error.to_string().contains("refusing destination symlink"));
        assert!(std::fs::read_dir(actual).unwrap().next().is_none());
    }

    #[test]
    fn special_targets_reject_links_outside_extraction_root() {
        let directory = tempfile::tempdir().unwrap();
        let destination = directory.path().join("destination");
        let target = destination.join("nested/link");
        for safe in ["file", "./file", "../sibling"] {
            let source = ExtractedSource::symlink(safe.to_owned(), None);
            validate_special_target(&target, &destination, &source.kind).unwrap();
        }
        for unsafe_target in ["../../escape", "/absolute"] {
            let source = ExtractedSource::symlink(unsafe_target.to_owned(), None);
            assert!(validate_special_target(&target, &destination, &source.kind).is_err());
        }
        assert!(
            validate_special_target(
                &directory.path().join("outside/link"),
                &destination,
                &ExtractedSource::symlink("file".to_owned(), None).kind,
            )
            .is_err()
        );
        for source in [
            ExtractedSource::named_pipe(None),
            ExtractedSource::device(DeviceKind::Character, 1, 2, None),
        ] {
            validate_special_target(&target, &destination, &source.kind).unwrap();
        }
    }

    #[test]
    fn windows_reparse_targets_require_explicit_external_target_opt_in() {
        let directory = tempfile::tempdir().unwrap();
        let destination = directory.path().join("destination");
        let target_path = destination.join("link");
        let encode_target = |target: &str| {
            let words = target.encode_utf16().collect::<Vec<_>>();
            let length = (words.len() * 2) as u16;
            let mut data = Vec::new();
            data.extend_from_slice(&0_u16.to_le_bytes());
            data.extend_from_slice(&length.to_le_bytes());
            data.extend_from_slice(&length.to_le_bytes());
            data.extend_from_slice(&length.to_le_bytes());
            data.extend_from_slice(&1_u32.to_le_bytes());
            for word in words.iter().copied().chain(words.iter().copied()) {
                data.extend_from_slice(&word.to_le_bytes());
            }
            data
        };
        for unsafe_target in [r"..\..\escape", r"\??\C:\outside"] {
            let data = encode_target(unsafe_target);
            let source = ExtractedSource::windows_reparse_point(
                crate::windows_reparse::SYMLINK_TAG,
                data.clone(),
                false,
                false,
                None,
            );
            assert!(
                validate_special_target(&target_path, &destination, &source.kind).is_err(),
                "expected {unsafe_target} to be rejected by default"
            );
            let allowed = ExtractedSource::windows_reparse_point(
                crate::windows_reparse::SYMLINK_TAG,
                data,
                false,
                true,
                None,
            );
            validate_special_target(&target_path, &destination, &allowed.kind).unwrap();
        }
    }

    #[test]
    fn block_validation_enforces_size_limits_and_encryption_keys() {
        let header = CommitHeader::new(0, [1; 4], 0, 64).unwrap();
        let limits = CommitValidationLimits::default();
        let small_limits = CommitValidationLimits {
            max_uncompressed_block_size: 4,
            ..limits
        };
        let stored = BlockFrame::from_stored(1, b"plain text").unwrap();
        assert!(
            validate_extraction_frame(0, stored.clone(), &header, None, None, small_limits, None)
                .is_err()
        );
        let (_, block) =
            validate_extraction_frame(0, stored, &header, None, None, limits, None).unwrap();
        assert_eq!(block.uncompressed_size, 10);

        let contents = vec![b'x'; 1024];
        let compressed = BlockFrame::from_uncompressed(2, &contents, 3).unwrap();
        assert_eq!(compressed.flags & crate::BLOCK_FLAG_UNCOMPRESSED, 0);
        assert!(
            validate_extraction_frame(
                0,
                compressed.clone(),
                &header,
                None,
                None,
                small_limits,
                None,
            )
            .is_err()
        );
        let (_, block) =
            validate_extraction_frame(0, compressed, &header, None, None, limits, None).unwrap();
        assert_eq!(block.uncompressed_size, contents.len());

        let key = Zeroizing::new([7; DEK_SIZE]);
        let algorithm = ContentAead::Aes256Gcm;
        let encrypted =
            BlockFrame::from_uncompressed_encrypted(3, &contents, 3, &header, &key, algorithm)
                .unwrap();
        assert!(
            validate_extraction_frame(0, encrypted.clone(), &header, None, None, limits, None)
                .is_err()
        );
        let wrong_key = Zeroizing::new([8; DEK_SIZE]);
        assert!(
            validate_extraction_frame(
                0,
                encrypted.clone(),
                &header,
                Some(algorithm),
                Some(&wrong_key),
                limits,
                None,
            )
            .is_err()
        );
        let (_, block) = validate_extraction_frame(
            0,
            encrypted.clone(),
            &header,
            Some(algorithm),
            Some(&key),
            limits,
            None,
        )
        .unwrap();
        let mut file = tempfile::tempfile().unwrap();
        encrypted.write_to(&mut file).unwrap();
        assert_eq!(
            decode_extraction_block(&mut file, &block).unwrap(),
            contents
        );
        let mut missing_algorithm = block.clone();
        missing_algorithm.algorithm = None;
        assert!(
            decode_extraction_block(&mut file, &missing_algorithm)
                .unwrap_err()
                .to_string()
                .contains("no content algorithm")
        );
        let mut missing_key = block;
        missing_key.dek = None;
        assert!(
            decode_extraction_block(&mut file, &missing_key)
                .unwrap_err()
                .to_string()
                .contains("not been unlocked")
        );
    }

    #[cfg(not(unix))]
    #[test]
    fn unsupported_special_entries_are_not_created() {
        let directory = tempfile::tempdir().unwrap();
        let target = directory.path().join("special");
        for kind in [
            ExtractedKind::Symlink("file".to_owned()),
            ExtractedKind::NamedPipe,
            ExtractedKind::Device {
                kind: DeviceKind::Block,
                major: 1,
                minor: 2,
            },
        ] {
            assert!(
                create_special_entry(directory.path(), &target, &kind, ExistingPolicy::Error)
                    .is_err()
            );
            assert!(!target.exists());
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_metadata_skips_foreign_platform_and_restores_readonly() {
        #[derive(Default)]
        struct WarningProgress(std::sync::Mutex<Vec<String>>);

        impl Progress for WarningProgress {
            fn message(&self, _: &str) {}

            fn advance(&self, _: u64) {}

            fn warning(&self, message: &str) {
                self.0.lock().unwrap().push(message.to_owned());
            }
        }

        let directory = tempfile::tempdir().unwrap();
        let target = directory.path().join("output");
        std::fs::write(&target, b"content").unwrap();
        let file = File::open(&target).unwrap();
        let mut metadata = EntryMetadata {
            path: ArchivePath::new("output").unwrap(),
            platform: "foreign-platform".to_owned(),
            owner: None,
            owner_name: None,
            group: None,
            group_name: None,
            permissions: Some(1),
            modified_unix_millis: None,
            created_unix_millis: None,
            accessed_unix_millis: None,
        };
        let progress = WarningProgress::default();
        apply_metadata(&file, Some(&metadata), &target, Some(&progress)).unwrap();
        apply_special_metadata(&target, Some(&metadata), true, Some(&progress)).unwrap();
        restore_directory_metadata(
            directory.path(),
            &[
                (directory.path().to_path_buf(), Some(metadata.clone())),
                (target.clone(), None),
            ],
            Some(&progress),
        )
        .unwrap();
        let warnings = progress.0.lock().unwrap();
        assert_eq!(warnings.len(), 3);
        assert!(
            warnings
                .iter()
                .all(|warning| warning.contains("foreign-platform"))
        );
        drop(warnings);
        assert!(!std::fs::metadata(&target).unwrap().permissions().readonly());
        assert!(
            !std::fs::metadata(directory.path())
                .unwrap()
                .permissions()
                .readonly()
        );

        metadata.platform = platform_identifier().to_owned();
        apply_special_metadata(&target, Some(&metadata), false, None).unwrap();
        apply_special_metadata(&target, None, true, None).unwrap();
        assert!(!std::fs::metadata(&target).unwrap().permissions().readonly());
        apply_special_metadata(&target, Some(&metadata), true, None).unwrap();
        assert!(std::fs::metadata(&target).unwrap().permissions().readonly());
        metadata.permissions = Some(0);
        apply_metadata(&file, Some(&metadata), &target, None).unwrap();
        assert!(!std::fs::metadata(&target).unwrap().permissions().readonly());
    }

    #[test]
    fn regular_extraction_rejects_changed_sources_and_skips_existing_files() {
        let directory = tempfile::tempdir().unwrap();
        let input = directory.path().join("sample.bin");
        let archive = directory.path().join("sample.zar");
        std::fs::write(&input, b"sample file contents").unwrap();
        crate::operations::create_archive(archive.to_str().unwrap(), &[input]).unwrap();
        let archive_path = archive.to_str().unwrap();
        let (_, sources, _) = load_extraction_state(archive_path, None, None).unwrap();
        let source = &sources[&ArchivePath::new("sample.bin").unwrap()];
        assert!(!source.blocks.is_empty());
        assert!(source.entry.checksum.is_some());
        let output = directory.path().join("output.bin");
        let mut reader = ExtractionReader::open(archive_path, true).unwrap();

        let mut changed = source.clone();
        changed.blocks[0].uncompressed_size += 1;
        let error = extract_regular_file(
            &mut reader,
            directory.path(),
            &output,
            &changed,
            ExistingPolicy::Overwrite,
            false,
            None,
        )
        .unwrap_err();
        assert!(error.to_string().contains("block changed"));

        reader.clear_block_cache();
        let mut changed = source.clone();
        changed.blocks[0].block_index += 1;
        let error = extract_regular_file(
            &mut reader,
            directory.path(),
            &output,
            &changed,
            ExistingPolicy::Overwrite,
            false,
            None,
        )
        .unwrap_err();
        assert!(error.to_string().contains("block index changed"));

        let mut changed = source.clone();
        changed.entry.checksum = changed.entry.checksum.map(|checksum| checksum ^ 1);
        reader.validate_blocks = false;
        let error = extract_regular_file(
            &mut reader,
            directory.path(),
            &output,
            &changed,
            ExistingPolicy::Overwrite,
            false,
            None,
        )
        .unwrap_err();
        assert!(error.to_string().contains("checksum mismatch"));
        reader.validate_blocks = true;

        let mut changed = source.clone();
        changed.blocks.clear();
        let error = extract_regular_file(
            &mut reader,
            directory.path(),
            &output,
            &changed,
            ExistingPolicy::Overwrite,
            false,
            None,
        )
        .unwrap_err();
        assert!(error.to_string().contains("decoded size mismatch"));

        reader.clear_block_cache();
        let mut changed = source.clone();
        changed.entry.offset_in_block = Some(u32::MAX);
        let error = extract_regular_file(
            &mut reader,
            directory.path(),
            &output,
            &changed,
            ExistingPolicy::Overwrite,
            false,
            None,
        )
        .unwrap_err();
        assert!(error.to_string().contains("packed file range"));

        std::fs::write(&output, b"keep existing").unwrap();
        extract_regular_file(
            &mut reader,
            directory.path(),
            &output,
            source,
            ExistingPolicy::Skip,
            false,
            None,
        )
        .unwrap();
        assert_eq!(std::fs::read(output).unwrap(), b"keep existing");
    }

    #[test]
    fn extraction_reader_caches_decoded_blocks_by_offset() {
        let directory = tempfile::tempdir().unwrap();
        let archive_path = directory.path().join("archive.zar");
        let mut archive = File::create(&archive_path).unwrap();
        let frame = BlockFrame::from_stored(7, b"shared block").unwrap();
        let offset = archive.stream_position().unwrap();
        frame.write_to(&mut archive).unwrap();
        archive.flush().unwrap();

        let block = ExtractedBlock {
            offset,
            block_index: 7,
            encoded_size: frame.encoded_size().unwrap() as u64,
            uncompressed_size: b"shared block".len(),
            commit_header: CommitHeader::new(0, [1; 4], 0, 64).unwrap(),
            algorithm: None,
            dek: None,
        };
        let mut reader = ExtractionReader::open(archive_path.to_str().unwrap(), true).unwrap();
        let decoded = decode_extraction_block_with_validation(
            &mut reader.archive,
            &block,
            reader.validate_blocks,
        )
        .unwrap();
        reader
            .cache_decoded_block(block.offset, decoded, false)
            .unwrap();
        assert!(reader.block_cache.contains_key(&offset));
        assert_eq!(reader.block_cache.len(), 1);
        assert_eq!(reader.block_cache_bytes, b"shared block".len());
        assert_eq!(
            reader.block_cache.get(&offset).unwrap().contents.as_slice(),
            b"shared block"
        );
    }

    #[test]
    fn extraction_reader_evicts_blocks_to_respect_worker_cache_limit() {
        let directory = tempfile::tempdir().unwrap();
        let archive_path = directory.path().join("archive.zar");
        let contents = vec![b'x'; 20 * 1024 * 1024];
        let first_frame = BlockFrame::from_stored(8, &contents).unwrap();
        let second_frame = BlockFrame::from_stored(9, &contents).unwrap();
        let mut archive = File::create(&archive_path).unwrap();
        let first_offset = archive.stream_position().unwrap();
        first_frame.write_to(&mut archive).unwrap();
        let second_offset = archive.stream_position().unwrap();
        second_frame.write_to(&mut archive).unwrap();
        archive.flush().unwrap();

        let make_block = |offset, block_index, frame: &BlockFrame| ExtractedBlock {
            offset,
            block_index,
            encoded_size: frame.encoded_size().unwrap() as u64,
            uncompressed_size: contents.len(),
            commit_header: CommitHeader::new(0, [2; 4], 0, 64).unwrap(),
            algorithm: None,
            dek: None,
        };
        let first = make_block(first_offset, 8, &first_frame);
        let second = make_block(second_offset, 9, &second_frame);
        let mut reader = ExtractionReader::open(archive_path.to_str().unwrap(), true).unwrap();
        for block in [&first, &second] {
            let decoded = decode_extraction_block_with_validation(
                &mut reader.archive,
                block,
                reader.validate_blocks,
            )
            .unwrap();
            reader
                .cache_decoded_block(block.offset, decoded, false)
                .unwrap();
        }
        assert!(!reader.block_cache.contains_key(&first_offset));
        assert!(reader.block_cache.contains_key(&second_offset));
        assert!(reader.block_cache_bytes <= MAX_WORKER_EXTRACTION_CACHE_BYTES);
    }

    #[test]
    fn shared_cache_replacement_keeps_lru_accounting_consistent() {
        let cache = SharedBlockCache::new(16);
        let block = |size| SharedBlock {
            contents: vec![0; size],
            wipe: false,
            fully_decoded: true,
        };
        cache.insert(1, block(4));
        cache.insert(2, block(4));
        cache.insert(2, block(4));
        {
            let inner = cache.inner.lock().unwrap();
            assert_eq!(inner.bytes, 8);
            assert_eq!(inner.order.len(), inner.blocks.len());
            assert_eq!(inner.order.back(), Some(&2));
        }

        cache.insert(3, block(12));
        assert!(cache.get(1).is_none());
        assert!(cache.get(2).is_some());
        assert!(cache.get(3).is_some());
        let inner = cache.inner.lock().unwrap();
        assert_eq!(inner.bytes, 16);
        assert_eq!(inner.order.len(), inner.blocks.len());
    }

    #[cfg(not(target_os = "wasi"))]
    #[test]
    fn extraction_group_chunking_bounds_duplicate_decoding() {
        let source = |block_size: usize, encrypted: bool| ExtractedSource {
            entry: FileEntry::new(block_size as u64, vec![0]).unwrap(),
            blocks: vec![ExtractedBlock {
                offset: 0,
                block_index: 0,
                encoded_size: 1,
                uncompressed_size: block_size,
                commit_header: CommitHeader::new(0, [0; 4], 0, 64).unwrap(),
                algorithm: None,
                dek: encrypted.then(|| Zeroizing::new([0; DEK_SIZE])),
            }],
            metadata: None,
            kind: ExtractedKind::File,
            hard_link_group: None,
        };
        let group = |block_size: usize, encrypted: bool| {
            (0..128)
                .map(|index| {
                    (
                        PathBuf::from(format!("file-{index}")),
                        source(block_size, encrypted),
                    )
                })
                .collect::<Vec<_>>()
        };

        let plain = group(4096, false);
        assert_eq!(extraction_group_chunk_size(&plain, 1), plain.len());
        assert_eq!(
            extraction_group_chunk_size(&plain[..MIN_GROUP_SPLIT_FILES - 1], 8),
            MIN_GROUP_SPLIT_FILES - 1
        );
        let plain_chunk = extraction_group_chunk_size(&plain, 8);
        assert!(plain_chunk < plain.len());
        let encrypted = group(4096, true);
        assert!(extraction_group_chunk_size(&encrypted, 8) >= plain_chunk);
        let huge = group(MAX_GROUP_DECODE_BYTES * 2, false);
        assert_eq!(extraction_group_chunk_size(&huge, 8), huge.len());
    }

    #[test]
    fn packed_small_files_extract_correctly_in_parallel_groups() {
        let directory = tempfile::tempdir().unwrap();
        let archive = directory.path().join("archive.zar");
        let mut inputs = Vec::new();
        let mut expected = Vec::new();
        for index in 0..512 {
            let name = format!("file-{index:04}.txt");
            let contents = format!("value-{index}-").repeat(2).into_bytes();
            let input = directory.path().join(&name);
            std::fs::write(&input, &contents).unwrap();
            inputs.push(input);
            expected.push((name, contents));
        }
        crate::operations::create_archive_with_encoding(
            archive.to_str().unwrap(),
            &inputs,
            false,
            EncodingOptions {
                block_size: 64 * 1024,
                compression_level: 1,
            },
        )
        .unwrap();

        let destination = directory.path().join("output");
        extract_archive(archive.to_str().unwrap(), &destination, false).unwrap();
        for (name, contents) in expected {
            assert_eq!(std::fs::read(destination.join(name)).unwrap(), contents);
        }
    }

    #[test]
    fn validation_cache_retains_decoded_blocks_and_enforces_identity() {
        let directory = tempfile::tempdir().unwrap();
        let input = directory.path().join("input.bin");
        let archive = directory.path().join("archive.zar");
        // Incompressible data is stored with BLOCK_FLAG_UNCOMPRESSED, which
        // validation can retain without any extra decoding work.
        let mut state = 0x1234_5678_9abc_def0_u64;
        let contents: Vec<u8> = (0..65_536)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                state as u8
            })
            .collect();
        std::fs::write(&input, &contents).unwrap();
        crate::operations::create_archive(archive.to_str().unwrap(), &[input]).unwrap();

        let cache = std::sync::Arc::new(SharedBlockCache::new(SHARED_VALIDATION_CACHE_BYTES));
        let (_, sources, _) = load_extraction_state_impl(
            archive.to_str().unwrap(),
            None,
            &PasswordSet::default(),
            None,
            None,
            None,
            false,
            Some(cache.as_ref()),
        )
        .unwrap();
        let source = &sources[&ArchivePath::new("input.bin").unwrap()];
        assert_eq!(source.blocks.len(), 1);
        let shared = cache.get(source.blocks[0].offset).expect("block retained");
        assert!(shared.fully_decoded);
        assert!(!shared.wipe);
        assert_eq!(shared.contents, contents);

        // A reader over the unchanged archive trusts the retained block.
        let mut reader = ExtractionReader::open_with_shared_cache(
            archive.to_str().unwrap(),
            true,
            cache.clone(),
        )
        .unwrap();
        assert!(reader.shared_cache.is_some());
        let output = directory.path().join("output.bin");
        extract_regular_file(
            &mut reader,
            directory.path(),
            &output,
            source,
            ExistingPolicy::Error,
            false,
            None,
        )
        .unwrap();
        assert_eq!(std::fs::read(&output).unwrap(), contents);

        // Once the archive changes, the retained blocks are no longer trusted.
        let mut file = OpenOptions::new().append(true).open(&archive).unwrap();
        file.write_all(&[0]).unwrap();
        drop(file);
        let reader =
            ExtractionReader::open_with_shared_cache(archive.to_str().unwrap(), true, cache)
                .unwrap();
        assert!(reader.shared_cache.is_none());
    }

    #[test]
    fn encrypted_validation_cache_reuses_decrypted_payloads() {
        let directory = tempfile::tempdir().unwrap();
        let input = directory.path().join("input.bin");
        let archive = directory.path().join("archive.zar");
        let contents = vec![b'x'; 65_536];
        std::fs::write(&input, &contents).unwrap();
        let password = b"test password";
        crate::operations::create_archive_with_password(
            archive.to_str().unwrap(),
            &[input],
            false,
            EncodingOptions::default(),
            Some(password),
        )
        .unwrap();
        let passwords = PasswordSet::new(Some(password.to_vec()));

        let cache = std::sync::Arc::new(SharedBlockCache::new(SHARED_VALIDATION_CACHE_BYTES));
        let (_, sources, _) = load_extraction_state_impl(
            archive.to_str().unwrap(),
            None,
            &passwords,
            None,
            None,
            None,
            false,
            Some(cache.as_ref()),
        )
        .unwrap();
        let source = &sources[&ArchivePath::new("input.bin").unwrap()];
        assert_eq!(source.blocks.len(), 1);
        let shared = cache.get(source.blocks[0].offset).expect("block retained");
        assert!(shared.wipe);
        // Compressible data keeps its zstd frame header size, so validation
        // only decrypted the payload and extraction just decompresses it.
        assert!(!shared.fully_decoded);

        let mut reader =
            ExtractionReader::open_with_shared_cache(archive.to_str().unwrap(), true, cache)
                .unwrap();
        assert!(reader.shared_cache.is_some());
        let output = directory.path().join("output.bin");
        extract_regular_file(
            &mut reader,
            directory.path(),
            &output,
            source,
            ExistingPolicy::Error,
            false,
            None,
        )
        .unwrap();
        assert_eq!(std::fs::read(&output).unwrap(), contents);

        // The public extraction path uses the same cache end to end.
        let destination = directory.path().join("full");
        extract_archive_with_passwords_progress_and_filters(
            archive.to_str().unwrap(),
            &destination,
            ExtractionOptions {
                dry_run: false,
                to: None,
                collision_policy: CollisionPolicy::Error,
                existing_policy: ExistingPolicy::Error,
                restore_metadata: false,
                restore_symlinks: false,
                allow_external_link_targets: false,
                restore_devices: false,
                strip_top_level: false,
            },
            &passwords,
            None,
            &FilterSet::default(),
        )
        .unwrap();
        assert_eq!(
            std::fs::read(destination.join("input.bin")).unwrap(),
            contents
        );
    }

    #[test]
    fn extraction_option_controls_output_block_checksum() {
        struct ChangeChecksum {
            archive: PathBuf,
            offset: u64,
        }

        impl Progress for ChangeChecksum {
            fn message(&self, _: &str) {}
            fn advance(&self, _: u64) {}
            fn reset_phase(&self, message: &str, _: u64) {
                if message == "Extracting files" {
                    let mut file = OpenOptions::new()
                        .read(true)
                        .write(true)
                        .open(&self.archive)
                        .unwrap();
                    file.seek(SeekFrom::Start(self.offset + 12)).unwrap();
                    let mut byte = [0];
                    file.read_exact(&mut byte).unwrap();
                    file.seek(SeekFrom::Start(self.offset + 12)).unwrap();
                    file.write_all(&[byte[0] ^ 1]).unwrap();
                }
            }
        }

        for prepared in [false, true] {
            for validate in [false, true] {
                let directory = tempfile::tempdir().unwrap();
                let input = directory.path().join("input.txt");
                let archive = directory.path().join("archive.zar");
                std::fs::write(&input, b"sample contents").unwrap();
                crate::operations::create_archive(archive.to_str().unwrap(), &[input]).unwrap();
                let archive_path = archive.to_str().unwrap();
                let (_, sources, _) = load_extraction_state(archive_path, None, None).unwrap();
                let offset = sources[&ArchivePath::new("input.txt").unwrap()].blocks[0].offset;
                let state = prepared.then(|| {
                    PreparedExtraction::new(archive_path, None, &PasswordSet::default()).unwrap()
                });
                let progress = ChangeChecksum {
                    archive: archive.clone(),
                    offset,
                };
                let destination = directory.path().join("output");
                let options = ExtractionOptions {
                    dry_run: false,
                    to: None,
                    collision_policy: CollisionPolicy::Error,
                    existing_policy: ExistingPolicy::Error,
                    restore_metadata: false,
                    restore_symlinks: false,
                    allow_external_link_targets: false,
                    restore_devices: false,
                    strip_top_level: false,
                };
                let filters = FilterSet::default();
                let result = if let Some(state) = state {
                    state.extract_with_block_validation(
                        &destination,
                        options,
                        Some(&progress),
                        &filters,
                        validate,
                    )
                } else {
                    extract_archive_with_validation_options(
                        archive_path,
                        &destination,
                        options,
                        &PasswordSet::default(),
                        Some(&progress),
                        &filters,
                        ExtractionFrameValidation {
                            skip_unselected: false,
                            validate_on_read: validate,
                        },
                    )
                };
                if validate {
                    assert!(result.is_err());
                } else {
                    result.unwrap();
                    assert_eq!(
                        std::fs::read(destination.join("input.txt")).unwrap(),
                        b"sample contents"
                    );
                }
            }
        }
    }

    #[test]
    fn single_block_references_reuse_decoded_data() {
        let directory = tempfile::tempdir().unwrap();
        let input = directory.path().join("input.bin");
        let archive = directory.path().join("archive.zar");
        let contents = vec![b'x'; 65_536];
        std::fs::write(&input, &contents).unwrap();
        crate::operations::create_archive_with_encoding(
            archive.to_str().unwrap(),
            &[input],
            false,
            EncodingOptions {
                block_size: 65_536,
                compression_level: 1,
            },
        )
        .unwrap();
        let (_, sources, _) = load_extraction_state(archive.to_str().unwrap(), None, None).unwrap();
        let source = &sources[&ArchivePath::new("input.bin").unwrap()];
        assert_eq!(source.blocks.len(), 1);
        assert!(source.entry.offset_in_block.is_none());
        let mut reader = ExtractionReader::open(archive.to_str().unwrap(), true).unwrap();
        let first = directory.path().join("first.bin");
        extract_regular_file(
            &mut reader,
            directory.path(),
            &first,
            source,
            ExistingPolicy::Error,
            false,
            None,
        )
        .unwrap();
        let mut writer = OpenOptions::new().write(true).open(&archive).unwrap();
        writer
            .seek(SeekFrom::Start(source.blocks[0].offset))
            .unwrap();
        writer.write_all(&[0]).unwrap();
        drop(writer);
        let second = directory.path().join("second.bin");
        extract_regular_file(
            &mut reader,
            directory.path(),
            &second,
            source,
            ExistingPolicy::Error,
            false,
            None,
        )
        .unwrap();
        assert_eq!(std::fs::read(first).unwrap(), contents);
        assert_eq!(std::fs::read(second).unwrap(), contents);
    }

    #[test]
    fn extraction_reuses_single_block_for_multiple_files() {
        use std::sync::atomic::{AtomicBool, Ordering};

        struct CorruptAfterFirstRead {
            archive: PathBuf,
            offset: u64,
            extracting: AtomicBool,
            corrupted: AtomicBool,
        }

        impl Progress for CorruptAfterFirstRead {
            fn message(&self, _: &str) {}

            fn reset_phase(&self, message: &str, _: u64) {
                self.extracting
                    .store(message == "Extracting files", Ordering::SeqCst);
            }

            fn advance(&self, amount: u64) {
                if self.extracting.load(Ordering::SeqCst)
                    && amount == 3
                    && !self.corrupted.swap(true, Ordering::SeqCst)
                {
                    let mut file = OpenOptions::new().write(true).open(&self.archive).unwrap();
                    file.seek(SeekFrom::Start(self.offset)).unwrap();
                    file.write_all(&[0]).unwrap();
                }
            }
        }

        let directory = tempfile::tempdir().unwrap();
        let archive = directory.path().join("archive.zar");
        let inputs = ["first", "second", "third"].map(|name| {
            let path = directory.path().join(name);
            std::fs::write(&path, b"abc").unwrap();
            path
        });
        crate::operations::create_archive(archive.to_str().unwrap(), &inputs).unwrap();
        let (_, sources, _) = load_extraction_state(archive.to_str().unwrap(), None, None).unwrap();
        let blocks: Vec<_> = sources
            .values()
            .map(|source| {
                assert!(source.entry.offset_in_block.is_some());
                assert_eq!(source.blocks.len(), 1);
                source.blocks[0].offset
            })
            .collect();
        assert_eq!(blocks.len(), 3);
        assert!(blocks.iter().all(|offset| *offset == blocks[0]));
        let progress = CorruptAfterFirstRead {
            archive: archive.clone(),
            offset: blocks[0],
            extracting: AtomicBool::new(false),
            corrupted: AtomicBool::new(false),
        };
        let destination = directory.path().join("output");
        extract_archive_with_progress(
            archive.to_str().unwrap(),
            &destination,
            ExtractionOptions {
                dry_run: false,
                to: None,
                collision_policy: CollisionPolicy::Error,
                existing_policy: ExistingPolicy::Error,
                restore_metadata: false,
                restore_symlinks: false,
                allow_external_link_targets: false,
                restore_devices: false,
                strip_top_level: false,
            },
            None,
            Some(&progress),
        )
        .unwrap();
        assert!(progress.corrupted.load(Ordering::SeqCst));
        for name in ["first", "second", "third"] {
            assert_eq!(std::fs::read(destination.join(name)).unwrap(), b"abc");
        }
    }

    #[test]
    fn extraction_summary_and_internal_error_helpers_cover_boundaries() {
        let mut toc = Toc::default();
        let path = |value| ArchivePath::new(value).unwrap();
        toc.apply_commit(&[
            TocChange::PutDirectory { path: path("dir") },
            TocChange::PutFile {
                path: path("empty"),
                entry: FileEntry::new(0, Vec::new()).unwrap(),
            },
            TocChange::PutFile {
                path: path("tiny"),
                entry: FileEntry::new(8, vec![0]).unwrap(),
            },
            TocChange::PutFile {
                path: path("small"),
                entry: FileEntry::new(9, vec![1]).unwrap(),
            },
            TocChange::PutFile {
                path: path("big"),
                entry: FileEntry::new(8 * 1024 * 1024, vec![2]).unwrap(),
            },
            TocChange::PutSymlink {
                path: path("link"),
                target: "target".to_owned(),
            },
            TocChange::PutWindowsReparsePoint {
                path: path("reparse"),
                tag: crate::windows_reparse::SYMLINK_TAG,
                data: crate::windows_reparse::payload_from_target(
                    crate::windows_reparse::SYMLINK_TAG,
                    "target",
                )
                .unwrap(),
                is_directory: false,
            },
            TocChange::PutNamedPipe { path: path("pipe") },
            TocChange::PutUnixSocket {
                path: path("socket"),
            },
            TocChange::PutDevice {
                path: path("device"),
                kind: DeviceKind::Character,
                major: 1,
                minor: 2,
            },
        ])
        .unwrap();
        let summary = summarize_toc(&toc, true, true).unwrap();
        assert_eq!(summary.empty_files, 1);
        assert_eq!(summary.tiny_files, 1);
        assert_eq!(summary.small_files, 1);
        assert_eq!(summary.big_files, 1);
        assert_eq!(summary.directories, 1);
        assert_eq!(summary.symlinks, 2);
        assert_eq!(summary.named_pipes, 1);
        assert_eq!(summary.other_special, 1);
        assert_eq!(summary.devices, 1);
        assert_eq!(summarize_toc(&toc, false, false).unwrap().symlinks, 0);

        let wrapped = ExtractionFailure::wrap(io::Error::other("wrapped"));
        assert_eq!(wrapped.to_string(), "wrapped");
        assert!(std::error::Error::source(&wrapped).is_some());
        let plain = ExtractionFailure::from_error("plain failure".into());
        assert_eq!(plain.to_string(), "plain failure");
        assert!(std::error::Error::source(&plain).is_none());
        let io_failure = ExtractionFailure::from_error(
            io::Error::new(io::ErrorKind::NotFound, "missing").into(),
        );
        assert!(std::error::Error::source(&io_failure).is_some());
        assert_eq!(escape_glob("a*[b]?{c}"), "a[*][[]b][?][{]c}");
    }

    #[test]
    fn extraction_path_helpers_validate_ranges_and_preserve_policies() {
        assert_eq!(
            entry_block_range(&FileEntry::new(4, vec![1]).unwrap(), 1, 8).unwrap(),
            0..8
        );
        assert_eq!(
            entry_block_range(
                &FileEntry::new(3, vec![1]).unwrap().with_block_offset(2),
                1,
                8,
            )
            .unwrap(),
            2..5
        );
        assert!(
            entry_block_range(
                &FileEntry::new(3, vec![1]).unwrap().with_block_offset(2),
                2,
                8,
            )
            .is_err()
        );
        assert!(
            entry_block_range(
                &FileEntry::new(8, vec![1])
                    .unwrap()
                    .with_block_offset(u32::MAX),
                1,
                8,
            )
            .is_err()
        );
        assert_eq!(extraction_collision_key("A/File", true), "A/File");
        assert_eq!(extraction_collision_key("A/File", false), "a/file");
        let mut reserved = ["out/file (1).txt".to_owned()].into();
        assert_eq!(
            next_renamed_path(Path::new("out/file.txt"), &mut reserved, true),
            Path::new("out/file (2).txt")
        );
        assert_eq!(
            next_renamed_path(Path::new("out/README"), &mut reserved, true),
            Path::new("out/README (1)")
        );
        assert!(
            validate_interactive_policies(true, CollisionPolicy::Ask, ExistingPolicy::Ask).is_ok()
        );

        let directory = tempfile::tempdir().unwrap();
        let destination = directory.path().join("destination");
        std::fs::create_dir(&destination).unwrap();
        let target = destination.join("file");
        std::fs::write(&target, b"original").unwrap();
        let mut output =
            create_extraction_file(&destination, &target, ExistingPolicy::Overwrite).unwrap();
        output.write_all(b"new").unwrap();
        drop(output);
        assert_eq!(std::fs::read(&target).unwrap(), b"new");
        assert!(create_extraction_file(&destination, &target, ExistingPolicy::Error).is_err());
        assert!(create_extraction_file(&destination, &target, ExistingPolicy::Skip).is_err());

        let source = ExtractedSource::symlink("target".to_owned(), None);
        assert!(
            validate_destination_paths(
                &destination,
                &[],
                &[(target.clone(), source.clone())],
                ExistingPolicy::Error,
            )
            .is_err()
        );
        std::fs::remove_file(&target).unwrap();
        assert!(
            validate_destination_paths(
                &directory.path().join("not-a-dir"),
                &[],
                &[],
                ExistingPolicy::Error,
            )
            .is_ok()
        );
        assert!(
            validate_destination_paths(
                &destination,
                &[],
                &[(target.clone(), source)],
                ExistingPolicy::Error,
            )
            .is_ok()
        );
    }

    #[cfg(unix)]
    #[test]
    fn path_validation_and_destination_walk_reject_escape_and_symlink_components() {
        use std::os::unix::fs::symlink;

        let directory = tempfile::tempdir().unwrap();
        let destination = directory.path().join("destination");
        let outside = directory.path().join("outside");
        std::fs::create_dir(&destination).unwrap();
        std::fs::create_dir(&outside).unwrap();
        for safe in ["file", "./file", "../neighbor/file"] {
            validate_link_target(safe, &destination, &destination.join("nested/link")).unwrap();
        }
        for unsafe_target in ["/absolute", "../../escape"] {
            assert!(
                validate_link_target(unsafe_target, &destination, &destination.join("link"))
                    .is_err()
            );
        }
        assert!(validate_link_target("file", &destination, &outside.join("link")).is_err());

        let link = destination.join("linked-dir");
        symlink(&outside, &link).unwrap();
        let error = open_destination_root(&link).unwrap_err();
        assert!(matches!(
            error.raw_os_error(),
            Some(libc::ELOOP | libc::ENOTDIR)
        ));
        assert!(open_parent_directory(&destination, &outside.join("file"), false).is_err());
        assert!(
            open_parent_directory_for_creation(&destination, &destination.join("nested/file"))
                .is_ok()
        );

        let mut checked = HashSet::new();
        assert!(
            reject_symlink_components_cached(&destination, &link.join("file"), &mut checked,)
                .is_err()
        );
        let valid = destination.join("safe");
        std::fs::create_dir(&valid).unwrap();
        assert!(
            reject_symlink_components_cached(&destination, &valid.join("file"), &mut checked)
                .is_ok()
        );
    }

    #[test]
    fn windows_link_and_destination_type_validation_cover_distinct_cases() {
        let directory = tempfile::tempdir().unwrap();
        let destination = directory.path().join("destination");
        std::fs::create_dir(&destination).unwrap();
        let target = destination.join("link");
        let encode = |name: &str| {
            let words = name.encode_utf16().collect::<Vec<_>>();
            let length = (words.len() * 2) as u16;
            let mut data = Vec::new();
            data.extend_from_slice(&0_u16.to_le_bytes());
            data.extend_from_slice(&length.to_le_bytes());
            data.extend_from_slice(&length.to_le_bytes());
            data.extend_from_slice(&length.to_le_bytes());
            data.extend_from_slice(&1_u32.to_le_bytes());
            for word in words.iter().copied().chain(words.iter().copied()) {
                data.extend_from_slice(&word.to_le_bytes());
            }
            data
        };
        let relative = encode("target");
        validate_windows_link_targets(
            crate::windows_reparse::SYMLINK_TAG,
            &relative,
            &destination,
            &target,
            false,
        )
        .unwrap();
        for external in [r"C:\outside", r"\rooted"] {
            let data = encode(external);
            assert!(
                validate_windows_link_targets(
                    crate::windows_reparse::SYMLINK_TAG,
                    &data,
                    &destination,
                    &target,
                    false,
                )
                .is_err()
            );
            validate_windows_link_targets(
                crate::windows_reparse::SYMLINK_TAG,
                &data,
                &destination,
                &target,
                true,
            )
            .unwrap();
        }

        let existing = directory.path().join("existing");
        std::fs::write(&existing, b"file").unwrap();
        let pipe = ExtractedSource::named_pipe(None);
        assert!(
            validate_destination_paths(
                directory.path(),
                &[],
                &[(existing.clone(), pipe)],
                ExistingPolicy::Overwrite,
            )
            .is_err()
        );
        let regular = ExtractedSource {
            entry: FileEntry::new(4, vec![1]).unwrap(),
            blocks: Vec::new(),
            metadata: None,
            kind: ExtractedKind::File,
            hard_link_group: None,
        };
        validate_destination_paths(
            directory.path(),
            &[],
            &[(existing.clone(), regular.clone())],
            ExistingPolicy::Overwrite,
        )
        .unwrap();
        validate_destination_paths(
            directory.path(),
            &[],
            &[(existing, regular)],
            ExistingPolicy::Error,
        )
        .unwrap();
        let existing_directory = directory.path().join("existing-directory");
        std::fs::create_dir(&existing_directory).unwrap();
        assert!(
            validate_destination_paths(
                directory.path(),
                &[],
                &[(
                    existing_directory,
                    ExtractedSource {
                        entry: FileEntry::new(0, Vec::new()).unwrap(),
                        blocks: Vec::new(),
                        metadata: None,
                        kind: ExtractedKind::File,
                        hard_link_group: None,
                    }
                )],
                ExistingPolicy::Error,
            )
            .is_err()
        );
    }

    #[cfg(unix)]
    #[test]
    fn high_level_external_zip_extraction_restores_special_entries_and_policies() {
        use std::io::Write;

        let directory = tempfile::tempdir().unwrap();
        let external = directory.path().join("source.zip");
        let mut zip = zip::ZipWriter::new(File::create(&external).unwrap());
        zip.add_directory("nested/", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.start_file("nested/data.txt", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"external archive data").unwrap();
        zip.add_symlink(
            "nested/link",
            "data.txt",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        zip.finish().unwrap();

        let destination = directory.path().join("out");
        let options = ExtractionOptions {
            dry_run: false,
            to: None,
            collision_policy: CollisionPolicy::Rename,
            existing_policy: ExistingPolicy::Error,
            restore_metadata: false,
            restore_symlinks: true,
            allow_external_link_targets: false,
            restore_devices: true,
            strip_top_level: false,
        };
        let plan = extract_archive_with_progress_and_filters(
            external.to_str().unwrap(),
            &destination,
            options,
            None,
            None,
            &FilterSet::default(),
        )
        .unwrap();
        assert_eq!(
            std::fs::read(destination.join("nested/data.txt")).unwrap(),
            b"external archive data"
        );
        assert_eq!(
            std::fs::read_link(destination.join("nested/link")).unwrap(),
            Path::new("data.txt")
        );
        assert!(plan.directories.contains(&destination.join("nested")));

        let error = extract_archive_with_progress_and_filters(
            external.to_str().unwrap(),
            &destination,
            options,
            None,
            None,
            &FilterSet::default(),
        )
        .err()
        .unwrap();
        assert!(
            error.to_string().contains("already exists")
                || error.to_string().contains("without overwriting")
        );

        let missing = directory.path().join("missing.zip");
        assert!(
            extract_archive_with_progress_and_filters(
                missing.to_str().unwrap(),
                &directory.path().join("missing-out"),
                options,
                None,
                None,
                &FilterSet::default(),
            )
            .is_err()
        );
    }

    #[test]
    fn external_archive_skip_and_confirmation_decisions_preserve_files() {
        use std::io::Write;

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
        let archive = directory.path().join("input.zip");
        let mut zip = zip::ZipWriter::new(File::create(&archive).unwrap());
        zip.start_file("file.txt", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"archive data").unwrap();
        zip.finish().unwrap();

        for decision in [OverwriteDecision::No, OverwriteDecision::Never] {
            let destination = directory.path().join(format!("skip-{decision:?}"));
            std::fs::create_dir(&destination).unwrap();
            std::fs::write(destination.join("file.txt"), b"existing").unwrap();
            let progress = Decide(decision);
            extract_archive_with_progress_and_filters(
                archive.to_str().unwrap(),
                &destination,
                ExtractionOptions {
                    dry_run: false,
                    to: None,
                    collision_policy: CollisionPolicy::Error,
                    existing_policy: ExistingPolicy::Ask,
                    restore_metadata: false,
                    restore_symlinks: false,
                    allow_external_link_targets: false,
                    restore_devices: false,
                    strip_top_level: false,
                },
                None,
                Some(&progress),
                &FilterSet::default(),
            )
            .unwrap();
            assert_eq!(
                std::fs::read(destination.join("file.txt")).unwrap(),
                b"existing"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn direct_tar_extraction_preserves_files_and_cleans_errors() {
        fn append_file<W: Write>(archive: &mut tar::Builder<W>, path: &str, contents: &[u8]) {
            let mut header = tar::Header::new_gnu();
            header.set_path(path).unwrap();
            header.set_size(contents.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            archive.append(&header, contents).unwrap();
        }

        fn append_link<W: Write>(
            archive: &mut tar::Builder<W>,
            kind: tar::EntryType,
            path: &str,
            target: &str,
        ) {
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(kind);
            header.set_path(path).unwrap();
            header.set_link_name(target).unwrap();
            header.set_size(0);
            header.set_mode(0o777);
            header.set_cksum();
            archive.append(&header, io::empty()).unwrap();
        }

        let directory = tempfile::tempdir().unwrap();
        let valid = directory.path().join("valid.tar");
        let mut builder = tar::Builder::new(File::create(&valid).unwrap());
        append_file(&mut builder, "nested/data.txt", b"payload");
        append_link(
            &mut builder,
            tar::EntryType::Symlink,
            "nested/link",
            "data.txt",
        );
        append_link(
            &mut builder,
            tar::EntryType::Link,
            "nested/hard",
            "nested/data.txt",
        );
        builder.finish().unwrap();

        let duplicate = directory.path().join("duplicate.tar");
        let mut builder = tar::Builder::new(File::create(&duplicate).unwrap());
        append_file(&mut builder, "duplicate.txt", b"first");
        append_file(&mut builder, "duplicate.txt", b"second");
        builder.finish().unwrap();

        let options = || ExtractionOptions {
            dry_run: false,
            to: None,
            collision_policy: CollisionPolicy::Error,
            existing_policy: ExistingPolicy::Error,
            restore_metadata: false,
            restore_symlinks: false,
            allow_external_link_targets: false,
            restore_devices: false,
            strip_top_level: false,
        };
        for (name, existing) in [("new", false), ("empty", true)] {
            let destination = directory.path().join(name);
            if existing {
                std::fs::create_dir(&destination).unwrap();
            }
            let plan = extract_archive_with_progress_and_filters(
                valid.to_str().unwrap(),
                &destination,
                options(),
                None,
                None,
                &FilterSet::default(),
            )
            .unwrap();
            assert_eq!(
                std::fs::read(destination.join("nested/data.txt")).unwrap(),
                b"payload"
            );
            assert_eq!(
                std::fs::read(destination.join("nested/hard")).unwrap(),
                b"payload"
            );
            assert!(!destination.join("nested/link").exists());
            assert!(plan.directories.contains(&destination.join("nested")));
        }

        for (name, existing) in [("error-new", false), ("error-empty", true)] {
            let destination = directory.path().join(name);
            if existing {
                std::fs::create_dir(&destination).unwrap();
            }
            assert!(
                extract_archive_with_progress_and_filters(
                    duplicate.to_str().unwrap(),
                    &destination,
                    options(),
                    None,
                    None,
                    &FilterSet::default(),
                )
                .is_err()
            );
            if existing {
                assert_eq!(std::fs::read_dir(&destination).unwrap().count(), 0);
            } else {
                assert!(!destination.exists());
            }
        }
    }

    #[test]
    fn direct_tar_destination_rejects_nonempty_and_restored_links() {
        let directory = tempfile::tempdir().unwrap();
        let options = ExtractionOptions {
            dry_run: false,
            to: None,
            collision_policy: CollisionPolicy::Error,
            existing_policy: ExistingPolicy::Error,
            restore_metadata: false,
            restore_symlinks: false,
            allow_external_link_targets: false,
            restore_devices: false,
            strip_top_level: false,
        };
        let destination = directory.path().join("out");
        assert!(
            direct_tar_destination(
                &destination,
                options,
                &FilterSet::default(),
                ImportArchiveKind::Tar,
            )
            .unwrap()
            .is_some()
        );
        std::fs::write(destination.join("keep"), b"existing").unwrap();
        assert!(
            direct_tar_destination(
                &destination,
                options,
                &FilterSet::default(),
                ImportArchiveKind::Tar,
            )
            .unwrap()
            .is_none()
        );

        let links = directory.path().join("links");
        assert!(
            direct_tar_destination(
                &links,
                ExtractionOptions {
                    restore_symlinks: true,
                    ..options
                },
                &FilterSet::default(),
                ImportArchiveKind::Tar,
            )
            .unwrap()
            .is_none()
        );
        assert!(!links.exists());
    }
}
