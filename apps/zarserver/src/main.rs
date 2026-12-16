mod archives;
mod journal;
#[path = "../../protocol.rs"]
mod protocol;
mod recovery;

use cap_fs_ext::DirExt;
use cap_std::{ambient_authority, fs::Dir};
use clap::Parser;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::fs;
use std::io::{self, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};
use std::time::{Duration, Instant};
use zarlib::{TocEntry, auth, operations, tls};

const DEFAULT_MAX_TRANSFER_BYTES: u64 = 32 * 1024 * 1024;
const MAX_CONFIGURED_TRANSFER_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_ARCHIVE_BLOCKS: u64 = 1_000_000;
const MAX_FRAME_PAYLOAD_BYTES: usize = 64 * 1024 * 1024;
const MAX_LOGICAL_HEADER_BYTES: usize = 64 * 1024 * 1024;
const MAX_UNCOMPRESSED_BLOCK_BYTES: usize = 32 * 1024 * 1024;
const MAX_TOTAL_HEADER_BYTES: u64 = 256 * 1024 * 1024;
const MAX_SNAPSHOTS: usize = 2;
const STAGING_CLEANUP_INTERVAL: Duration = Duration::from_secs(60 * 60);
const CAPABILITIES: &[&str] = &[
    "info",
    "list-archives",
    "list-entries",
    "list-commits",
    "read-metadata",
    "download",
    "raw-download-v1",
    "block-stream-v1",
    "download-resume-v1",
    "archive-passwords-v1",
    "delete-archive",
    "rename-archive",
    "delete-entries",
    "rename-entry",
    "encrypted-entries-v1",
    "update-metadata",
    "encrypted-metadata-v1",
    "update-commit-details",
    "encrypted-commit-details-v1",
    "remove-commits",
    "encrypted-remove-commits-v1",
    "join-commits",
    "encrypted-join-commits-v1",
    "operation-status",
    "upload-archive",
    "upload-resume-v1",
    "append-upload-v1",
    "upload-commit-details-v1",
    "encrypted-upload-v1",
    "encrypted-metadata-upload-v1",
    "encrypted-append-upload-v1",
    "change-encryption-v1",
    "download-metadata-v1",
    "directory-download-v1",
];

type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[derive(Parser)]
#[command(about = "Serve ZAR archives over authenticated TLS")]
struct Args {
    #[arg(long, default_value = "zarserver.json")]
    config: PathBuf,
    #[arg(long)]
    data: Option<PathBuf>,
    #[arg(long)]
    user_data: Option<PathBuf>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    name: String,
    bind: String,
    tls_cert: PathBuf,
    tls_key: PathBuf,
    data: Option<PathBuf>,
    user_data: Option<PathBuf>,
    users: Vec<User>,
    #[serde(default)]
    requests_per_minute: u32,
    #[serde(default)]
    max_connections: usize,
    #[serde(default = "default_timeout")]
    timeout_seconds: u64,
    #[serde(default = "default_login_attempts")]
    login_attempts: u32,
    #[serde(default = "default_login_interval")]
    login_interval_seconds: u64,
    #[serde(default = "default_max_transfer_bytes")]
    max_transfer_bytes: u64,
}

fn default_timeout() -> u64 {
    30
}
fn default_login_attempts() -> u32 {
    5
}
fn default_login_interval() -> u64 {
    60
}
fn default_max_transfer_bytes() -> u64 {
    DEFAULT_MAX_TRANSFER_BYTES
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct User {
    username: String,
    password_hash: String,
    #[serde(default)]
    permissions: Permissions,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
struct Permissions {
    list: bool,
    read: bool,
    write: bool,
    read_metadata: bool,
    write_metadata: bool,
}

struct State {
    name: String,
    public: Option<PublicSource>,
    user_data: Option<Dir>,
    users: auth::Users,
    permissions: HashMap<String, Permissions>,
    limiter: auth::AttemptLimiter,
    tls: tls::ServerConfig,
    timeout: Duration,
    requests_per_minute: u32,
    requests: Mutex<(Instant, u32)>,
    max_connections: usize,
    max_transfer_bytes: u64,
    connections: AtomicUsize,
    snapshots: AtomicUsize,
    transfers: recovery::Registry,
    journal: journal::Journal,
    mutations: Mutex<()>,
}

enum PublicSource {
    Directory(Dir),
    File { directory: Dir, name: String },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListArchives {
    namespace: Namespace,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListCommits {
    namespace: Namespace,
    archive: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListEntries {
    namespace: Namespace,
    archive: Option<String>,
    from: Option<String>,
    to: Option<String>,
    last_name: Option<String>,
    #[serde(default)]
    commit_names: Vec<String>,
    #[serde(default)]
    patterns: Vec<String>,
    passwords: Option<protocol::PasswordManifest>,
    #[serde(default)]
    include_metadata: bool,
    #[serde(default)]
    directory: bool,
    #[serde(default)]
    raw_archive: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Hello {
    capabilities: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AttachDownload {
    transfer_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DeleteArchive {
    namespace: Namespace,
    archive: Option<String>,
    operation_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RenameArchive {
    namespace: Namespace,
    archive: Option<String>,
    destination: String,
    operation_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DeleteEntries {
    namespace: Namespace,
    archive: Option<String>,
    operation_id: String,
    paths: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RenameEntry {
    namespace: Namespace,
    archive: Option<String>,
    operation_id: String,
    from: String,
    to: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EncryptedEntries {
    namespace: Namespace,
    archive: Option<String>,
    operation_id: String,
    paths: Option<Vec<String>>,
    from: Option<String>,
    to: Option<String>,
    passwords: Option<protocol::PasswordManifest>,
}

fn validate_encrypted_entries(
    username: &str,
    permissions: &Permissions,
    request: &EncryptedEntries,
    rename: bool,
) -> std::result::Result<(), (&'static str, &'static str)> {
    if !permissions.write || matches!(request.namespace, Namespace::Public) {
        return Err(("unauthorized", "permission denied"));
    }
    let default_name = format!("{username}.zar");
    if !archives::portable_archive_name(request.archive.as_deref().unwrap_or(&default_name))
        || !journal::valid_id(&request.operation_id)
    {
        return Err(("invalid_request", "invalid archive or operation ID"));
    }
    if rename {
        if request.paths.is_some() || request.from.is_none() || request.to.is_none() {
            return Err(("invalid_request", "invalid entry rename parameters"));
        }
        for path in [request.from.as_deref(), request.to.as_deref()]
            .into_iter()
            .flatten()
        {
            zarlib::ArchivePath::new(path)
                .map_err(|_| ("invalid_request", "invalid archive path"))?;
        }
    } else {
        let paths = request
            .paths
            .as_ref()
            .ok_or(("invalid_request", "invalid entry deletion parameters"))?;
        if request.from.is_some() || request.to.is_some() || paths.is_empty() || paths.len() > 256 {
            return Err(("invalid_request", "invalid entry deletion parameters"));
        }
        for path in paths {
            zarlib::ArchivePath::new(path)
                .map_err(|_| ("invalid_request", "invalid archive path"))?;
        }
    }
    if let Some(manifest) = &request.passwords {
        validate_password_manifest(manifest)?;
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MetadataAssignment {
    key: String,
    value: serde_json::Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdateMetadata {
    namespace: Namespace,
    archive: Option<String>,
    operation_id: String,
    set: Vec<MetadataAssignment>,
    remove: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EncryptedMetadata {
    namespace: Namespace,
    archive: Option<String>,
    operation_id: String,
    set: Vec<MetadataAssignment>,
    remove: Vec<String>,
    passwords: Option<protocol::PasswordManifest>,
}

fn validate_encrypted_metadata(
    username: &str,
    permissions: &Permissions,
    request: &EncryptedMetadata,
) -> std::result::Result<(), (&'static str, &'static str)> {
    if !permissions.write
        || !permissions.write_metadata
        || matches!(request.namespace, Namespace::Public)
    {
        return Err(("unauthorized", "permission denied"));
    }
    let default_name = format!("{username}.zar");
    if !archives::portable_archive_name(request.archive.as_deref().unwrap_or(&default_name))
        || !journal::valid_id(&request.operation_id)
        || request.set.len() + request.remove.len() == 0
        || request.set.len() + request.remove.len() > 256
    {
        return Err((
            "invalid_request",
            "invalid archive, operation ID, or metadata changes",
        ));
    }
    if let Some(manifest) = &request.passwords {
        validate_password_manifest(manifest)?;
    }
    Ok(())
}

fn request_mutation_passwords(
    connection: &mut tls::Connection,
    request_id: u64,
    manifest: Option<&protocol::PasswordManifest>,
) -> Result<(operations::PasswordSet, zeroize::Zeroizing<Vec<u8>>)> {
    let passwords = request_archive_passwords(connection, request_id, manifest)?;
    Ok((passwords, protocol::read_secret(connection)?))
}

fn request_archive_passwords(
    connection: &mut tls::Connection,
    request_id: u64,
    manifest: Option<&protocol::PasswordManifest>,
) -> Result<operations::PasswordSet> {
    protocol::write_message(
        connection,
        &response(request_id, Ok(serde_json::json!({"send_passwords": true}))),
    )?;
    let mut passwords = operations::PasswordSet::default();
    if let Some(manifest) = manifest {
        if manifest.default {
            let mut password = protocol::read_secret(connection)?;
            passwords = operations::PasswordSet::new(Some(std::mem::take(&mut *password)));
        }
        for commit in &manifest.commits {
            let id = operations::parse_commit_id(commit)?;
            let mut password = protocol::read_secret(connection)?;
            passwords.insert_for_commit(id, std::mem::take(&mut *password));
        }
    }
    Ok(passwords)
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum EncryptionMode {
    Encrypt,
    Reencrypt,
    Decrypt,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ChangeEncryption {
    namespace: Namespace,
    archive: Option<String>,
    operation_id: String,
    from: String,
    to: String,
    mode: EncryptionMode,
    passwords: Option<protocol::PasswordManifest>,
}

fn validate_change_encryption(
    username: &str,
    permissions: &Permissions,
    request: &ChangeEncryption,
) -> std::result::Result<(), (&'static str, &'static str)> {
    if !permissions.write || matches!(request.namespace, Namespace::Public) {
        return Err(("unauthorized", "permission denied"));
    }
    let default_name = format!("{username}.zar");
    if !archives::portable_archive_name(request.archive.as_deref().unwrap_or(&default_name))
        || !journal::valid_id(&request.operation_id)
        || operations::parse_commit_id(&request.from).is_err()
        || operations::parse_commit_id(&request.to).is_err()
    {
        return Err(("invalid_request", "invalid encryption change parameters"));
    }
    if let Some(manifest) = &request.passwords {
        validate_password_manifest(manifest)?;
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdateCommitDetails {
    namespace: Namespace,
    archive: Option<String>,
    operation_id: String,
    commit_id: String,
    name: Option<String>,
    description: Option<String>,
    #[serde(default)]
    clear_name: bool,
    #[serde(default)]
    clear_description: bool,
    #[serde(default)]
    passwords: Option<protocol::PasswordManifest>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RemoveCommits {
    namespace: Namespace,
    archive: Option<String>,
    operation_id: String,
    commit_ids: Vec<String>,
    #[serde(default)]
    passwords: Option<protocol::PasswordManifest>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct JoinCommits {
    namespace: Namespace,
    archive: Option<String>,
    operation_id: String,
    from: String,
    to: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EncryptedJoinCommits {
    namespace: Namespace,
    archive: Option<String>,
    operation_id: String,
    from: String,
    to: String,
    passwords: Option<protocol::PasswordManifest>,
}

fn validate_encrypted_join(
    username: &str,
    permissions: &Permissions,
    request: &EncryptedJoinCommits,
) -> std::result::Result<(), (&'static str, &'static str)> {
    if !permissions.write || matches!(request.namespace, Namespace::Public) {
        return Err(("unauthorized", "permission denied"));
    }
    let default_name = format!("{username}.zar");
    if !archives::portable_archive_name(request.archive.as_deref().unwrap_or(&default_name))
        || !journal::valid_id(&request.operation_id)
        || operations::parse_commit_id(&request.from).is_err()
        || operations::parse_commit_id(&request.to).is_err()
    {
        return Err(("invalid_request", "invalid commit join parameters"));
    }
    if let Some(manifest) = &request.passwords {
        validate_password_manifest(manifest)?;
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OperationStatus {
    operation_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UploadArchive {
    namespace: Namespace,
    archive: Option<String>,
    operation_id: String,
    include_metadata: bool,
    #[serde(default)]
    append: bool,
    #[serde(default)]
    commit_name: Option<String>,
    #[serde(default)]
    commit_description: Option<String>,
    #[serde(default)]
    encrypt: bool,
    #[serde(default)]
    passwords: Option<protocol::PasswordManifest>,
}

struct LimitedUpload(Vec<u8>, u64);

impl Write for LimitedUpload {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() as u64 > self.1.saturating_sub(self.0.len() as u64) {
            return Err(io::Error::other("upload size limit exceeded"));
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn supports_hello(parameters: serde_json::Value) -> bool {
    serde_json::from_value::<Hello>(parameters).is_ok_and(|hello| {
        hello.capabilities.len() <= CAPABILITIES.len()
            && hello
                .capabilities
                .iter()
                .all(|capability| CAPABILITIES.contains(&capability.as_str()))
    })
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Namespace {
    Public,
    User,
}

fn list_archives(
    state: &State,
    username: &str,
    namespace: Namespace,
) -> std::io::Result<Vec<String>> {
    match namespace {
        Namespace::Public => match &state.public {
            None => Ok(Vec::new()),
            Some(PublicSource::Directory(directory)) => archives::list(directory),
            Some(PublicSource::File { directory, name }) => {
                let metadata = directory.symlink_metadata(name)?;
                if !metadata.is_file() {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "public archive is not a regular file",
                    ));
                }
                Ok(vec![name.clone()])
            }
        },
        Namespace::User => match &state.user_data {
            None => Ok(Vec::new()),
            Some(root) => match root.open_dir_nofollow(format!("user_{username}")) {
                Ok(directory) => archives::list(&directory),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
                Err(error) => Err(error),
            },
        },
    }
}

struct SnapshotSlot<'a>(&'a AtomicUsize);

#[derive(Clone, Copy, PartialEq, Eq)]
enum ListingKind {
    Entries,
    Metadata,
    Download,
}

impl Drop for SnapshotSlot<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

fn list_entries(
    state: &State,
    username: &str,
    permissions: &Permissions,
    request: ListEntries,
    passwords: &operations::PasswordSet,
    kind: ListingKind,
) -> std::result::Result<serde_json::Value, (&'static str, &'static str)> {
    validate_list_entries(permissions, &request, kind)?;
    let filters = operations::FilterSet::from_patterns(
        &request.patterns,
        &[],
        &request.patterns,
        &[],
        &[] as &[&str],
    )
    .map_err(|_| ("invalid_request", "invalid file pattern"))?;
    let (snapshot, _slot) = snapshot_archive(state, username, request.namespace, request.archive)?;
    let validation = zarlib::CommitValidationLimits {
        max_frame_payload_size: MAX_FRAME_PAYLOAD_BYTES,
        max_logical_header_size: MAX_LOGICAL_HEADER_BYTES,
        ..Default::default()
    };
    let limits = operations::ArchiveListingLimits {
        validation,
        max_commits: 512,
        max_total_header_size: MAX_TOTAL_HEADER_BYTES,
    };
    let mut reader = std::io::Cursor::new(snapshot);
    if request.passwords.is_some() {
        operations::validate_archive_password_work(
            &mut reader,
            validation,
            limits.max_commits,
            operations::PasswordWorkLimits {
                max_memory_kib: 131_072,
                max_iterations: 4,
                max_parallelism: 4,
                max_total_kib_iterations: 65_536 * 3 * 32,
            },
        )
        .map_err(|_| ("resource_limit", "archive password work limit exceeded"))?;
        reader.set_position(0);
    }
    let last_id = request
        .last_name
        .as_deref()
        .map(|name| {
            operations::resolve_commit_name_from_reader_with_limits(
                &mut reader,
                name,
                passwords,
                limits,
            )
            .map(|id| format!("{:08x}", u32::from_le_bytes(id)))
            .map_err(|_| ("invalid_archive", "archive or selection cannot be read"))
        })
        .transpose()?;
    let selection = operations::CommitSelection {
        from: request.from.as_deref(),
        to: last_id.as_deref().or(request.to.as_deref()),
        names: &request.commit_names,
    };
    reader.set_position(0);
    if kind == ListingKind::Metadata {
        let metadata = operations::read_selected_custom_metadata_from_reader_with_limits(
            &mut reader,
            selection,
            passwords,
            limits,
        )
        .map_err(|_| ("invalid_archive", "archive or selection cannot be read"))?;
        let mut values = serde_json::Map::new();
        let mut response_size = 0usize;
        for (key, value) in metadata {
            let value = match value {
                zarlib::MetadataType::String(value) => {
                    serde_json::json!({"type": "string", "value": value})
                }
                zarlib::MetadataType::I64(value) => {
                    serde_json::json!({"type": "i64", "value": value})
                }
                zarlib::MetadataType::F64(value) if value.is_finite() => {
                    serde_json::json!({"type": "f64", "value": value})
                }
                zarlib::MetadataType::F64(_) => {
                    return Err(("unsupported", "non-finite metadata is unsupported"));
                }
            };
            response_size = response_size
                .saturating_add(
                    serde_json::to_vec(&key).map_or(protocol::MAX_MESSAGE, |bytes| bytes.len()),
                )
                .saturating_add(
                    serde_json::to_vec(&value)
                        .map_or(protocol::MAX_MESSAGE, |bytes| bytes.len() + 2),
                );
            if response_size > protocol::MAX_MESSAGE - 256 {
                return Err(("resource_limit", "metadata response is too large"));
            }
            values.insert(key, value);
        }
        return Ok(serde_json::json!({"metadata": values}));
    }
    let toc = operations::list_archive_reader_with_selection_and_limits(
        &mut reader,
        selection,
        passwords,
        limits,
    )
    .map_err(|_| ("invalid_archive", "archive or selection cannot be read"))?;
    let mut entries = Vec::new();
    let mut response_size = 0usize;
    for (path, entry) in toc.iter() {
        if !filters.includes(path.as_str(), matches!(entry, TocEntry::Directory)) {
            continue;
        }
        let kind = match entry {
            TocEntry::File(_) => "file",
            TocEntry::Directory => "directory",
            TocEntry::Symlink { .. } => "symlink",
            TocEntry::WindowsReparsePoint { .. } => "windows-reparse-point",
            TocEntry::NamedPipe => "named-pipe",
            TocEntry::UnixSocket => "unix-socket",
            TocEntry::Device { .. } => "device",
        };
        let value = serde_json::json!({"path": path.as_str(), "type": kind});
        response_size = response_size.saturating_add(
            serde_json::to_vec(&value).map_or(protocol::MAX_MESSAGE, |bytes| bytes.len() + 1),
        );
        if response_size > protocol::MAX_MESSAGE - 256 {
            return Err(("resource_limit", "entry listing is too large"));
        }
        entries.push(value);
    }
    let result = serde_json::json!({"entries": entries});
    if serde_json::to_vec(&result).map_or(true, |bytes| bytes.len() > protocol::MAX_MESSAGE - 256) {
        return Err(("resource_limit", "entry listing is too large"));
    }
    Ok(result)
}

fn validate_list_entries(
    permissions: &Permissions,
    request: &ListEntries,
    kind: ListingKind,
) -> std::result::Result<(), (&'static str, &'static str)> {
    if (kind == ListingKind::Entries && !permissions.list)
        || (kind == ListingKind::Metadata && !permissions.read_metadata)
        || (kind == ListingKind::Download && !permissions.read)
    {
        return Err(("unauthorized", "permission denied"));
    }
    if (!request.commit_names.is_empty() || request.last_name.is_some())
        && !permissions.read_metadata
    {
        return Err(("unauthorized", "permission denied"));
    }
    if request.include_metadata && (kind != ListingKind::Download || !permissions.read_metadata) {
        return Err(("unauthorized", "permission denied"));
    }
    if request.directory && kind != ListingKind::Download {
        return Err(("invalid_request", "invalid selection"));
    }
    if request.raw_archive && kind != ListingKind::Download {
        return Err(("invalid_request", "invalid selection"));
    }
    if request.patterns.len() > 64
        || (kind == ListingKind::Metadata && !request.patterns.is_empty())
        || request.commit_names.len() > 64
        || (!request.commit_names.is_empty() && (request.from.is_some() || request.to.is_some()))
        || (request.last_name.is_some()
            && (request.from.is_some() || request.to.is_some() || !request.commit_names.is_empty()))
        || request
            .last_name
            .as_ref()
            .is_some_and(|name| name.is_empty() || name.len() > 64)
    {
        return Err(("invalid_request", "invalid selection"));
    }
    operations::FilterSet::from_patterns(
        &request.patterns,
        &[],
        &request.patterns,
        &[],
        &[] as &[&str],
    )
    .map_err(|_| ("invalid_request", "invalid file pattern"))?;
    if let Some(manifest) = &request.passwords {
        validate_password_manifest(manifest)?;
    }
    Ok(())
}

fn validate_password_manifest(
    manifest: &protocol::PasswordManifest,
) -> std::result::Result<(), (&'static str, &'static str)> {
    if (!manifest.default && manifest.commits.is_empty())
        || manifest.commits.len() > protocol::MAX_PASSWORD_COMMITS
    {
        return Err(("invalid_request", "invalid password manifest"));
    }
    let mut ids = HashSet::new();
    for id in &manifest.commits {
        let id = operations::parse_commit_id(id)
            .map_err(|_| ("invalid_request", "invalid password manifest"))?;
        if !ids.insert(id) {
            return Err(("invalid_request", "invalid password manifest"));
        }
    }
    Ok(())
}

struct PreparedDownload<'a> {
    archive: Option<Vec<u8>>,
    source: Vec<u8>,
    raw: bool,
    skipped_files: usize,
    _slot: SnapshotSlot<'a>,
}

fn prepare_download<'a>(
    state: &'a State,
    username: &str,
    permissions: &Permissions,
    request: &ListEntries,
    passwords: &operations::PasswordSet,
) -> std::result::Result<PreparedDownload<'a>, (&'static str, &'static str)> {
    validate_list_entries(permissions, request, ListingKind::Download)?;
    let filters = operations::FilterSet::from_patterns(
        &request.patterns,
        &[],
        &request.patterns,
        &[],
        &[] as &[&str],
    )
    .map_err(|_| ("invalid_request", "invalid file pattern"))?;
    let (snapshot, slot) = snapshot_archive(
        state,
        username,
        request.namespace.clone(),
        request.archive.clone(),
    )?;
    let validation = zarlib::CommitValidationLimits {
        max_frame_payload_size: MAX_FRAME_PAYLOAD_BYTES,
        max_logical_header_size: MAX_LOGICAL_HEADER_BYTES,
        max_uncompressed_block_size: MAX_UNCOMPRESSED_BLOCK_BYTES,
        max_blocks: MAX_ARCHIVE_BLOCKS,
    };
    let limits = operations::ArchiveListingLimits {
        validation,
        max_commits: 512,
        max_total_header_size: MAX_TOTAL_HEADER_BYTES,
    };
    let mut reader = std::io::Cursor::new(&snapshot);
    if request.passwords.is_some() {
        operations::validate_archive_password_work(
            &mut reader,
            validation,
            limits.max_commits,
            operations::PasswordWorkLimits {
                max_memory_kib: 131_072,
                max_iterations: 4,
                max_parallelism: 4,
                max_total_kib_iterations: 65_536 * 3 * 32,
            },
        )
        .map_err(|_| ("resource_limit", "archive password work limit exceeded"))?;
        reader.set_position(0);
    }
    let last_id = request
        .last_name
        .as_deref()
        .map(|name| {
            operations::resolve_commit_name_from_reader_with_limits(
                &mut reader,
                name,
                passwords,
                limits,
            )
            .map(|id| format!("{:08x}", u32::from_le_bytes(id)))
            .map_err(|_| ("invalid_archive", "archive or selection cannot be read"))
        })
        .transpose()?;
    let selection = operations::CommitSelection {
        from: request.from.as_deref(),
        to: last_id.as_deref().or(request.to.as_deref()),
        names: &request.commit_names,
    };
    if request.raw_archive && request.patterns.is_empty() && permissions.read_metadata {
        if selection.from.is_none() && selection.to.is_none() && selection.names.is_empty() {
            operations::validate_raw_archive_headers(&snapshot, passwords, limits)
                .map_err(|_| ("invalid_archive", "archive or selection cannot be read"))?;
            return Ok(PreparedDownload {
                archive: None,
                source: snapshot,
                raw: true,
                skipped_files: 0,
                _slot: slot,
            });
        }
        let copied = operations::copy_selected_commits_from_bytes_with_limits(
            &snapshot,
            selection,
            passwords,
            limits,
            state.max_transfer_bytes,
        )
        .map_err(|_| ("invalid_archive", "archive or selection cannot be read"))?;
        return Ok(PreparedDownload {
            archive: Some(copied.archive),
            source: snapshot,
            raw: true,
            skipped_files: copied.skipped_files,
            _slot: slot,
        });
    }
    reader.set_position(0);
    let toc = operations::list_archive_reader_with_selection_and_limits(
        &mut reader,
        selection,
        passwords,
        limits,
    )
    .map_err(|_| ("invalid_archive", "archive or selection cannot be read"))?;
    let toc = filters
        .filter_toc(&toc)
        .map_err(|_| ("invalid_archive", "archive or selection cannot be read"))?;
    let mut directories = HashSet::new();
    for (path, entry) in toc.iter() {
        if matches!(entry, TocEntry::File(_)) {
            let mut parent = path.as_str();
            while let Some((prefix, _)) = parent.rsplit_once('/') {
                directories.insert(prefix.to_owned());
                parent = prefix;
            }
        }
    }
    if !request.directory {
        for (path, entry) in toc.iter() {
            match entry {
                TocEntry::File(_) => {}
                TocEntry::Directory if directories.contains(path.as_str()) => {}
                _ => {
                    return Err((
                        "unsupported",
                        "selected entries cannot be represented in a streamed archive",
                    ));
                }
            }
        }
    }
    reader.set_position(0);
    let files = operations::extract_archive_reader_to_memory_with_limits(
        &mut reader,
        selection,
        passwords,
        &filters,
        limits,
        state.max_transfer_bytes,
    )
    .map_err(|_| {
        (
            "invalid_archive",
            "archive or selected content cannot be read",
        )
    })?;
    let mut files: Vec<_> = files
        .into_iter()
        .map(|(path, bytes)| (path, std::io::Cursor::new(bytes)))
        .collect();
    files.sort_unstable_by(|left, right| left.0.cmp(&right.0));
    let mut inputs: Vec<_> = files
        .iter_mut()
        .map(|(path, reader)| operations::StreamInput { path, reader })
        .collect();
    let mut output = std::io::Cursor::new(Vec::new());
    operations::create_archive_from_readers(
        &mut output,
        &mut inputs,
        operations::EncodingOptions::default(),
        None,
    )
    .map_err(|_| ("resource_limit", "selected archive cannot be created"))?;
    if request.include_metadata || request.directory {
        reader.set_position(0);
        let archive = operations::apply_selected_view_to_archive_from_reader_with_limits(
            &mut reader,
            selection,
            passwords,
            &filters,
            output.get_ref(),
            operations::MaterializedArchiveOptions {
                include_metadata: request.include_metadata,
                include_special_entries: request.directory,
            },
            limits,
            state.max_transfer_bytes,
        )
        .map_err(|_| {
            (
                "invalid_archive",
                "selected metadata cannot be materialized",
            )
        })?;
        output = std::io::Cursor::new(archive);
    }
    if output.get_ref().len() as u64 > state.max_transfer_bytes {
        return Err(("resource_limit", "selected archive is too large"));
    }
    Ok(PreparedDownload {
        archive: Some(output.into_inner()),
        source: snapshot,
        raw: false,
        skipped_files: 0,
        _slot: slot,
    })
}

fn snapshot_archive<'a>(
    state: &'a State,
    username: &str,
    namespace: Namespace,
    archive: Option<String>,
) -> std::result::Result<(Vec<u8>, SnapshotSlot<'a>), (&'static str, &'static str)> {
    state
        .snapshots
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |count| {
            (count < MAX_SNAPSHOTS).then_some(count + 1)
        })
        .map_err(|_| ("resource_limit", "too many archive snapshots"))?;
    let slot = SnapshotSlot(&state.snapshots);
    let snapshot = snapshot_from_source(state, username, namespace, archive)?;
    Ok((snapshot, slot))
}

fn snapshot_from_source(
    state: &State,
    username: &str,
    namespace: Namespace,
    archive: Option<String>,
) -> std::result::Result<Vec<u8>, (&'static str, &'static str)> {
    let snapshot = match namespace {
        Namespace::Public => match &state.public {
            Some(PublicSource::Directory(directory)) => {
                let name = archive
                    .as_deref()
                    .ok_or(("invalid_request", "archive name is required"))?;
                archives::snapshot(directory, name, state.max_transfer_bytes)
            }
            Some(PublicSource::File { directory, name }) => {
                if archive.is_some() {
                    return Err(("invalid_request", "archive name is not allowed"));
                }
                archives::snapshot(directory, name, state.max_transfer_bytes)
            }
            None => return Err(("not_found", "archive not found")),
        },
        Namespace::User => {
            let root = state
                .user_data
                .as_ref()
                .ok_or(("not_found", "archive not found"))?;
            let directory = root
                .open_dir_nofollow(format!("user_{username}"))
                .map_err(|_| ("not_found", "archive not found"))?;
            let name = archive.unwrap_or_else(|| format!("{username}.zar"));
            archives::snapshot(&directory, &name, state.max_transfer_bytes)
        }
    }
    .map_err(|error| match error.kind() {
        std::io::ErrorKind::NotFound => ("not_found", "archive not found"),
        std::io::ErrorKind::InvalidInput => ("invalid_request", "invalid archive name"),
        _ => ("invalid_archive", "archive unavailable or changed"),
    })?;
    Ok(snapshot)
}

fn list_commits(
    state: &State,
    username: &str,
    permissions: &Permissions,
    request: ListCommits,
) -> std::result::Result<serde_json::Value, (&'static str, &'static str)> {
    if !permissions.list {
        return Err(("unauthorized", "permission denied"));
    }
    let (snapshot, _slot) = snapshot_archive(state, username, request.namespace, request.archive)?;
    let validation = zarlib::CommitValidationLimits {
        max_frame_payload_size: MAX_FRAME_PAYLOAD_BYTES,
        ..Default::default()
    };
    let ids = operations::list_commit_ids_from_reader_with_limits(
        &mut std::io::Cursor::new(snapshot),
        validation,
        512,
    )
    .map_err(|_| ("invalid_archive", "archive cannot be read"))?;
    let commits: Vec<_> = ids
        .iter()
        .map(|id| format!("{:08x}", u32::from_le_bytes(*id)))
        .collect();
    Ok(serde_json::json!({"commits": commits}))
}

struct ConnectionSlot(Arc<State>);

impl Drop for ConnectionSlot {
    fn drop(&mut self) {
        self.0.connections.fetch_sub(1, Ordering::Relaxed);
    }
}

fn portable_username(name: &str) -> bool {
    if !auth::valid_username(name) || name.ends_with('.') || matches!(name, "." | "..") {
        return false;
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    !matches!(
        stem.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

fn build_state(config: Config) -> Result<(String, Arc<State>)> {
    if config.name.is_empty() || config.timeout_seconds == 0 {
        return Err("server name and timeout must be nonempty".into());
    }
    if config.max_transfer_bytes == 0 || config.max_transfer_bytes > MAX_CONFIGURED_TRANSFER_BYTES {
        return Err("max_transfer_bytes must be between 1 byte and 2 GiB".into());
    }
    if config.data.is_none() && config.user_data.is_none() {
        return Err("at least one data source is required".into());
    }
    let data = config.data.as_ref().map(fs::canonicalize).transpose()?;
    let user_data = config
        .user_data
        .as_ref()
        .map(fs::canonicalize)
        .transpose()?;
    if let Some(path) = &data
        && !path.is_file()
        && !path.is_dir()
    {
        return Err("public data source must be a file or directory".into());
    }
    if let Some(path) = &user_data
        && !path.is_dir()
    {
        return Err("user data source must be a directory".into());
    }
    if let (Some(data), Some(user_data)) = (&data, &user_data)
        && (data.starts_with(user_data) || user_data.starts_with(data))
    {
        return Err("data sources must not overlap".into());
    }
    let public = match &data {
        Some(path) if path.is_dir() => Some(PublicSource::Directory(Dir::open_ambient_dir(
            path,
            ambient_authority(),
        )?)),
        Some(path) => {
            if fs::symlink_metadata(config.data.as_ref().ok_or("missing public data")?)?
                .file_type()
                .is_symlink()
            {
                return Err("public archive must not be a symlink".into());
            }
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .ok_or("invalid public archive name")?
                .to_owned();
            if !archives::portable_archive_name(&name) {
                return Err("invalid public archive name".into());
            }
            let parent = path.parent().ok_or("invalid public archive parent")?;
            Some(PublicSource::File {
                directory: Dir::open_ambient_dir(parent, ambient_authority())?,
                name,
            })
        }
        None => None,
    };
    let user_data = user_data
        .as_ref()
        .map(|path| Dir::open_ambient_dir(path, ambient_authority()))
        .transpose()?;
    let mut names = HashSet::new();
    let mut records = String::new();
    let mut permissions = HashMap::new();
    for user in config.users {
        if !portable_username(&user.username) || !names.insert(user.username.to_ascii_lowercase()) {
            return Err("invalid or duplicate username".into());
        }
        records.push_str(&user.username);
        records.push(':');
        records.push_str(&user.password_hash);
        records.push('\n');
        permissions.insert(user.username, user.permissions);
    }
    let users = auth::Users::from_reader(records.as_bytes()).map_err(|error| error.to_string())?;
    let limiter = auth::AttemptLimiter::new(
        config.login_attempts,
        Duration::from_secs(config.login_interval_seconds),
    )
    .map_err(|error| error.to_string())?;
    let tls = tls::server_config(&config.tls_cert, &config.tls_key)?;
    Ok((
        config.bind,
        Arc::new(State {
            name: config.name,
            public,
            user_data,
            users,
            permissions,
            limiter,
            tls,
            timeout: Duration::from_secs(config.timeout_seconds),
            requests_per_minute: config.requests_per_minute,
            requests: Mutex::new((Instant::now(), 0)),
            max_connections: config.max_connections,
            max_transfer_bytes: config.max_transfer_bytes,
            connections: AtomicUsize::new(0),
            snapshots: AtomicUsize::new(0),
            transfers: recovery::Registry::default(),
            journal: journal::Journal::default(),
            mutations: Mutex::new(()),
        }),
    ))
}

fn allow_request(state: &State) -> bool {
    if state.requests_per_minute == 0 {
        return true;
    }
    let Ok(mut window) = state.requests.lock() else {
        return false;
    };
    if window.0.elapsed() >= Duration::from_secs(60) {
        *window = (Instant::now(), 0);
    }
    if window.1 >= state.requests_per_minute {
        return false;
    }
    window.1 += 1;
    true
}

fn delete_archive(
    state: &State,
    username: &str,
    permissions: &Permissions,
    request: DeleteArchive,
) -> std::result::Result<serde_json::Value, (&'static str, &'static str)> {
    if !permissions.write || matches!(request.namespace, Namespace::Public) {
        return Err(("unauthorized", "permission denied"));
    }
    let name = request.archive.unwrap_or_else(|| format!("{username}.zar"));
    if !archives::portable_archive_name(&name) {
        return Err(("invalid_request", "invalid archive name"));
    }
    let _guard = state
        .mutations
        .lock()
        .map_err(|_| ("internal", "mutation unavailable"))?;
    let root = state
        .user_data
        .as_ref()
        .ok_or(("not_found", "archive not found"))?;
    let directory = root
        .open_dir_nofollow(format!("user_{username}"))
        .map_err(|_| ("not_found", "archive not found"))?;
    archives::snapshot(&directory, &name, state.max_transfer_bytes).map_err(|error| match error
        .kind()
    {
        std::io::ErrorKind::NotFound => ("not_found", "archive not found"),
        _ => ("invalid_archive", "archive unavailable or changed"),
    })?;
    journal::sync_directory(&directory)
        .map_err(|_| ("unsupported", "durable publication unavailable"))?;
    let operation = state
        .journal
        .begin(&directory, username, &request.operation_id)
        .map_err(|error| match error.kind() {
            std::io::ErrorKind::InvalidInput => ("invalid_request", "invalid operation ID"),
            std::io::ErrorKind::AlreadyExists => ("conflict", "operation ID already used"),
            _ => ("internal", "operation journal unavailable"),
        })?;
    operation
        .prepared()
        .map_err(|_| ("internal", "operation journal unavailable"))?;
    operation
        .publishing()
        .map_err(|_| ("unknown", "operation outcome is unknown"))?;
    directory
        .remove_file(&name)
        .map_err(|_| ("unknown", "operation outcome is unknown"))?;
    journal::sync_directory(&directory).map_err(|_| ("unknown", "operation outcome is unknown"))?;
    operation
        .committed()
        .map_err(|_| ("unknown", "operation outcome is unknown"))?;
    Ok(serde_json::json!({"operation_id": request.operation_id, "status": "committed"}))
}

fn delete_entries(
    state: &State,
    username: &str,
    permissions: &Permissions,
    request: DeleteEntries,
) -> std::result::Result<serde_json::Value, (&'static str, &'static str)> {
    if !permissions.write || matches!(request.namespace, Namespace::Public) {
        return Err(("unauthorized", "permission denied"));
    }
    let name = request.archive.unwrap_or_else(|| format!("{username}.zar"));
    if !archives::portable_archive_name(&name)
        || !journal::valid_id(&request.operation_id)
        || request.paths.is_empty()
        || request.paths.len() > 256
    {
        return Err(("invalid_request", "invalid archive, operation ID, or paths"));
    }
    let paths = request
        .paths
        .into_iter()
        .map(zarlib::ArchivePath::new)
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|_| ("invalid_request", "invalid archive path"))?;
    mutate_entries(
        state,
        username,
        &name,
        &request.operation_id,
        EntryMutation::Delete(paths),
    )
}

fn rename_archive(
    state: &State,
    username: &str,
    permissions: &Permissions,
    request: RenameArchive,
) -> std::result::Result<serde_json::Value, (&'static str, &'static str)> {
    if !permissions.write || matches!(request.namespace, Namespace::Public) {
        return Err(("unauthorized", "permission denied"));
    }
    let source = request.archive.unwrap_or_else(|| format!("{username}.zar"));
    if !archives::portable_archive_name(&source)
        || !archives::portable_archive_name(&request.destination)
        || !journal::valid_id(&request.operation_id)
    {
        return Err(("invalid_request", "invalid archive name or operation ID"));
    }
    let _guard = state
        .mutations
        .lock()
        .map_err(|_| ("internal", "mutation unavailable"))?;
    let root = state
        .user_data
        .as_ref()
        .ok_or(("not_found", "archive not found"))?;
    let directory = root
        .open_dir_nofollow(format!("user_{username}"))
        .map_err(|_| ("not_found", "archive not found"))?;
    let original = archives::snapshot(&directory, &source, state.max_transfer_bytes)
        .map_err(|_| ("invalid_archive", "archive unavailable or changed"))?;
    if list_archives(state, username, Namespace::Public)
        .map_err(|_| ("internal", "archive listing unavailable"))?
        .into_iter()
        .chain(archives::list(&directory).map_err(|_| ("internal", "archive listing unavailable"))?)
        .any(|existing| existing.to_lowercase() == request.destination.to_lowercase())
    {
        return Err(("conflict", "archive name already exists"));
    }
    journal::sync_directory(&directory)
        .map_err(|_| ("unsupported", "durable publication unavailable"))?;
    let operation = state
        .journal
        .begin(&directory, username, &request.operation_id)
        .map_err(|error| match error.kind() {
            io::ErrorKind::AlreadyExists => ("conflict", "operation ID already used"),
            _ => ("internal", "operation journal unavailable"),
        })?;
    operation
        .prepared()
        .map_err(|_| ("internal", "operation journal unavailable"))?;
    if !archives::snapshot(&directory, &source, state.max_transfer_bytes)
        .is_ok_and(|current| current == original)
    {
        operation
            .failed()
            .map_err(|_| ("unknown", "operation outcome is unknown"))?;
        return Err(("conflict", "archive changed during mutation"));
    }
    operation
        .publishing()
        .map_err(|_| ("unknown", "operation outcome is unknown"))?;
    archives::link_archive(&directory, &source, &request.destination)
        .map_err(|_| ("unknown", "operation outcome is unknown"))?;
    if !archives::snapshot(&directory, &request.destination, state.max_transfer_bytes)
        .is_ok_and(|current| current == original)
        || !archives::snapshot(&directory, &source, state.max_transfer_bytes)
            .is_ok_and(|current| current == original)
    {
        return Err(("unknown", "operation outcome is unknown"));
    }
    directory
        .remove_file(&source)
        .map_err(|_| ("unknown", "operation outcome is unknown"))?;
    journal::sync_directory(&directory).map_err(|_| ("unknown", "operation outcome is unknown"))?;
    operation
        .committed()
        .map_err(|_| ("unknown", "operation outcome is unknown"))?;
    Ok(serde_json::json!({"operation_id": request.operation_id, "status": "committed"}))
}

enum EntryMutation {
    Delete(Vec<zarlib::ArchivePath>),
    Rename(Vec<(zarlib::ArchivePath, zarlib::ArchivePath)>),
    EncryptedDelete {
        paths: Vec<zarlib::ArchivePath>,
        passwords: operations::PasswordSet,
        new_password: zeroize::Zeroizing<Vec<u8>>,
    },
    EncryptedRename {
        paths: Vec<(zarlib::ArchivePath, zarlib::ArchivePath)>,
        passwords: operations::PasswordSet,
        new_password: zeroize::Zeroizing<Vec<u8>>,
    },
    RemoveCommits {
        commit_ids: Vec<String>,
        passwords: operations::PasswordSet,
    },
    JoinCommits {
        from: String,
        to: String,
    },
    EncryptedJoin {
        from: String,
        to: String,
        passwords: operations::PasswordSet,
        new_password: zeroize::Zeroizing<Vec<u8>>,
    },
    ChangeEncryption {
        from: String,
        to: String,
        mode: EncryptionMode,
        passwords: operations::PasswordSet,
        new_password: Option<zeroize::Zeroizing<Vec<u8>>>,
    },
    Metadata {
        set: Vec<(String, zarlib::MetadataType)>,
        remove: Vec<String>,
    },
    EncryptedMetadata {
        set: Vec<(String, zarlib::MetadataType)>,
        remove: Vec<String>,
        passwords: operations::PasswordSet,
        new_password: zeroize::Zeroizing<Vec<u8>>,
    },
    CommitDetails {
        commit_id: String,
        name: Option<String>,
        description: Option<String>,
        clear_name: bool,
        clear_description: bool,
        passwords: operations::PasswordSet,
    },
}

fn join_commits(
    state: &State,
    username: &str,
    permissions: &Permissions,
    request: JoinCommits,
) -> std::result::Result<serde_json::Value, (&'static str, &'static str)> {
    if !permissions.write || matches!(request.namespace, Namespace::Public) {
        return Err(("unauthorized", "permission denied"));
    }
    let name = request.archive.unwrap_or_else(|| format!("{username}.zar"));
    if !archives::portable_archive_name(&name) || !journal::valid_id(&request.operation_id) {
        return Err(("invalid_request", "invalid commit join parameters"));
    }
    mutate_entries(
        state,
        username,
        &name,
        &request.operation_id,
        EntryMutation::JoinCommits {
            from: request.from,
            to: request.to,
        },
    )
}

fn remove_commits(
    state: &State,
    username: &str,
    permissions: &Permissions,
    request: RemoveCommits,
    passwords: operations::PasswordSet,
) -> std::result::Result<serde_json::Value, (&'static str, &'static str)> {
    validate_remove_commits_request(username, permissions, &request)?;
    let name = request.archive.unwrap_or_else(|| format!("{username}.zar"));
    mutate_entries(
        state,
        username,
        &name,
        &request.operation_id,
        EntryMutation::RemoveCommits {
            commit_ids: request.commit_ids,
            passwords,
        },
    )
}

fn validate_remove_commits_request(
    username: &str,
    permissions: &Permissions,
    request: &RemoveCommits,
) -> std::result::Result<(), (&'static str, &'static str)> {
    if !permissions.write || matches!(request.namespace, Namespace::Public) {
        return Err(("unauthorized", "permission denied"));
    }
    let default_name = format!("{username}.zar");
    let name = request.archive.as_deref().unwrap_or(&default_name);
    if !archives::portable_archive_name(name)
        || !journal::valid_id(&request.operation_id)
        || request.commit_ids.is_empty()
        || request.commit_ids.len() > 512
    {
        return Err(("invalid_request", "invalid commit removal parameters"));
    }
    if let Some(manifest) = &request.passwords {
        validate_password_manifest(manifest)?;
    }
    Ok(())
}

fn update_commit_details(
    state: &State,
    username: &str,
    permissions: &Permissions,
    request: UpdateCommitDetails,
    passwords: operations::PasswordSet,
) -> std::result::Result<serde_json::Value, (&'static str, &'static str)> {
    validate_commit_details_request(username, permissions, &request)?;
    let name = request.archive.unwrap_or_else(|| format!("{username}.zar"));
    mutate_entries(
        state,
        username,
        &name,
        &request.operation_id,
        EntryMutation::CommitDetails {
            commit_id: request.commit_id,
            name: request.name,
            description: request.description,
            clear_name: request.clear_name,
            clear_description: request.clear_description,
            passwords,
        },
    )
}

fn validate_commit_details_request(
    username: &str,
    permissions: &Permissions,
    request: &UpdateCommitDetails,
) -> std::result::Result<(), (&'static str, &'static str)> {
    if !permissions.write || matches!(request.namespace, Namespace::Public) {
        return Err(("unauthorized", "permission denied"));
    }
    let default_name = format!("{username}.zar");
    let name = request.archive.as_deref().unwrap_or(&default_name);
    if !archives::portable_archive_name(name)
        || !journal::valid_id(&request.operation_id)
        || (request.clear_name && request.name.is_some())
        || (request.clear_description && request.description.is_some())
        || (request.name.is_none()
            && request.description.is_none()
            && !request.clear_name
            && !request.clear_description)
    {
        return Err(("invalid_request", "invalid commit detail parameters"));
    }
    operations::parse_commit_id(&request.commit_id)
        .map_err(|_| ("invalid_request", "invalid commit detail parameters"))?;
    if let Some(manifest) = &request.passwords {
        validate_password_manifest(manifest)?;
    }
    Ok(())
}

fn update_metadata(
    state: &State,
    username: &str,
    permissions: &Permissions,
    request: UpdateMetadata,
) -> std::result::Result<serde_json::Value, (&'static str, &'static str)> {
    if !permissions.write
        || !permissions.write_metadata
        || matches!(request.namespace, Namespace::Public)
    {
        return Err(("unauthorized", "permission denied"));
    }
    let name = request.archive.unwrap_or_else(|| format!("{username}.zar"));
    if !archives::portable_archive_name(&name)
        || !journal::valid_id(&request.operation_id)
        || request.set.len() + request.remove.len() == 0
        || request.set.len() + request.remove.len() > 256
    {
        return Err((
            "invalid_request",
            "invalid archive, operation ID, or metadata changes",
        ));
    }
    let set = parse_metadata_assignments(request.set)?;
    mutate_entries(
        state,
        username,
        &name,
        &request.operation_id,
        EntryMutation::Metadata {
            set,
            remove: request.remove,
        },
    )
}

fn parse_metadata_assignments(
    assignments: Vec<MetadataAssignment>,
) -> std::result::Result<Vec<(String, zarlib::MetadataType)>, (&'static str, &'static str)> {
    assignments
        .into_iter()
        .map(|assignment| {
            let value = match assignment.value {
                serde_json::Value::String(value) => zarlib::MetadataType::String(value),
                serde_json::Value::Number(value) if value.is_i64() => zarlib::MetadataType::I64(
                    value
                        .as_i64()
                        .ok_or(("invalid_request", "invalid metadata value"))?,
                ),
                serde_json::Value::Number(value) if value.is_f64() => zarlib::MetadataType::F64(
                    value
                        .as_f64()
                        .filter(|value| value.is_finite())
                        .ok_or(("invalid_request", "invalid metadata value"))?,
                ),
                _ => {
                    return Err((
                        "invalid_request",
                        "metadata values must be strings or finite numbers",
                    ));
                }
            };
            Ok((assignment.key, value))
        })
        .collect()
}

fn rename_entry(
    state: &State,
    username: &str,
    permissions: &Permissions,
    request: RenameEntry,
) -> std::result::Result<serde_json::Value, (&'static str, &'static str)> {
    if !permissions.write || matches!(request.namespace, Namespace::Public) {
        return Err(("unauthorized", "permission denied"));
    }
    let name = request.archive.unwrap_or_else(|| format!("{username}.zar"));
    if !archives::portable_archive_name(&name) || !journal::valid_id(&request.operation_id) {
        return Err(("invalid_request", "invalid archive or operation ID"));
    }
    let from = zarlib::ArchivePath::new(request.from)
        .map_err(|_| ("invalid_request", "invalid archive path"))?;
    let to = zarlib::ArchivePath::new(request.to)
        .map_err(|_| ("invalid_request", "invalid archive path"))?;
    mutate_entries(
        state,
        username,
        &name,
        &request.operation_id,
        EntryMutation::Rename(vec![(from, to)]),
    )
}

fn mutate_entries(
    state: &State,
    username: &str,
    name: &str,
    operation_id: &str,
    mutation: EntryMutation,
) -> std::result::Result<serde_json::Value, (&'static str, &'static str)> {
    let _guard = state
        .mutations
        .lock()
        .map_err(|_| ("internal", "mutation unavailable"))?;
    let root = state
        .user_data
        .as_ref()
        .ok_or(("not_found", "archive not found"))?;
    let directory = root
        .open_dir_nofollow(format!("user_{username}"))
        .map_err(|_| ("not_found", "archive not found"))?;
    let original = archives::snapshot(&directory, name, state.max_transfer_bytes)
        .map_err(|_| ("invalid_archive", "archive unavailable or changed"))?;
    journal::sync_directory(&directory)
        .map_err(|_| ("unsupported", "durable publication unavailable"))?;
    archives::cleanup_uploads(&directory).map_err(|_| ("internal", "staging unavailable"))?;
    let operation = state
        .journal
        .begin(&directory, username, operation_id)
        .map_err(|error| match error.kind() {
            io::ErrorKind::AlreadyExists => ("conflict", "operation ID already used"),
            _ => ("internal", "operation journal unavailable"),
        })?;
    operation
        .prepared()
        .map_err(|_| ("internal", "operation journal unavailable"))?;
    let prepare = || -> std::result::Result<(), (&'static str, &'static str)> {
        let limits = operations::ArchiveListingLimits {
            validation: zarlib::CommitValidationLimits {
                max_frame_payload_size: MAX_FRAME_PAYLOAD_BYTES,
                max_logical_header_size: MAX_LOGICAL_HEADER_BYTES,
                max_uncompressed_block_size: MAX_UNCOMPRESSED_BLOCK_BYTES,
                max_blocks: MAX_ARCHIVE_BLOCKS,
            },
            max_commits: 512,
            max_total_header_size: MAX_TOTAL_HEADER_BYTES,
        };
        let passwords = match &mutation {
            EntryMutation::CommitDetails { passwords, .. }
            | EntryMutation::RemoveCommits { passwords, .. }
            | EntryMutation::EncryptedDelete { passwords, .. }
            | EntryMutation::EncryptedRename { passwords, .. }
            | EntryMutation::EncryptedMetadata { passwords, .. }
            | EntryMutation::EncryptedJoin { passwords, .. }
            | EntryMutation::ChangeEncryption { passwords, .. } => passwords,
            _ => &operations::PasswordSet::default(),
        };
        let work = operations::PasswordWorkLimits {
            max_memory_kib: 131_072,
            max_iterations: 4,
            max_parallelism: 4,
            max_total_kib_iterations: 65_536 * 3 * 8,
        };
        operations::validate_archive_password_work(
            &mut std::io::Cursor::new(&original),
            limits.validation,
            limits.max_commits,
            work,
        )
        .map_err(|_| ("resource_limit", "archive password work limit exceeded"))?;
        operations::extract_archive_reader_to_memory_with_limits(
            &mut std::io::Cursor::new(&original),
            operations::CommitSelection::default(),
            passwords,
            &operations::FilterSet::default(),
            limits,
            state.max_transfer_bytes,
        )
        .map_err(|_| ("invalid_archive", "archive cannot be validated"))?;
        let updated = match &mutation {
            EntryMutation::Delete(paths) => {
                operations::remove_archive_entries_from_bytes_with_limits(
                    &original,
                    paths,
                    limits,
                    state.max_transfer_bytes,
                )
            }
            EntryMutation::Rename(paths) => {
                operations::rename_archive_entries_from_bytes_with_limits(
                    &original,
                    paths,
                    limits,
                    state.max_transfer_bytes,
                )
            }
            EntryMutation::EncryptedDelete {
                paths,
                passwords,
                new_password,
            } => operations::remove_archive_entries_from_bytes_with_passwords_and_limits(
                &original,
                paths,
                passwords,
                Some((
                    new_password.as_slice(),
                    zarlib::ContentAead::Aes256Gcm,
                    zarlib::EncryptionScope::HeaderAndData,
                )),
                limits,
                state.max_transfer_bytes,
                work,
            ),
            EntryMutation::EncryptedRename {
                paths,
                passwords,
                new_password,
            } => operations::rename_archive_entries_from_bytes_with_passwords_and_limits(
                &original,
                paths,
                passwords,
                Some((
                    new_password.as_slice(),
                    zarlib::ContentAead::Aes256Gcm,
                    zarlib::EncryptionScope::HeaderAndData,
                )),
                limits,
                state.max_transfer_bytes,
                work,
            ),
            EntryMutation::RemoveCommits {
                commit_ids,
                passwords,
            } => operations::remove_archive_commits_from_bytes_with_passwords_and_limits(
                &original,
                commit_ids,
                passwords,
                limits,
                state.max_transfer_bytes,
                work,
            ),
            EntryMutation::JoinCommits { from, to } => {
                operations::join_archive_from_bytes_with_limits(
                    &original,
                    from,
                    to,
                    limits,
                    state.max_transfer_bytes,
                )
            }
            EntryMutation::EncryptedJoin {
                from,
                to,
                passwords,
                new_password,
            } => operations::join_archive_from_bytes_with_passwords_and_limits(
                &original,
                from,
                to,
                passwords,
                Some((
                    new_password.as_slice(),
                    zarlib::ContentAead::Aes256Gcm,
                    zarlib::EncryptionScope::HeaderAndData,
                )),
                limits,
                state.max_transfer_bytes,
                work,
            ),
            EntryMutation::ChangeEncryption {
                from,
                to,
                mode,
                passwords,
                new_password,
            } => {
                let change = match mode {
                    EncryptionMode::Encrypt => operations::CommitEncryptionChange::Encrypt {
                        password: new_password
                            .as_deref()
                            .ok_or(("invalid_request", "new password required"))?,
                        algorithm: zarlib::ContentAead::Aes256Gcm,
                        scope: zarlib::EncryptionScope::HeaderAndData,
                    },
                    EncryptionMode::Reencrypt => operations::CommitEncryptionChange::Reencrypt {
                        password: new_password
                            .as_deref()
                            .ok_or(("invalid_request", "new password required"))?,
                        algorithm: zarlib::ContentAead::Aes256Gcm,
                        scope: zarlib::EncryptionScope::HeaderAndData,
                    },
                    EncryptionMode::Decrypt => operations::CommitEncryptionChange::Decrypt,
                };
                operations::change_commit_encryption_from_bytes_with_limits(
                    &original,
                    from,
                    to,
                    passwords,
                    change,
                    limits,
                    state.max_transfer_bytes,
                    work,
                )
            }
            EntryMutation::Metadata { set, remove } => {
                operations::update_custom_metadata_from_bytes_with_limits(
                    &original,
                    set,
                    remove,
                    limits,
                    state.max_transfer_bytes,
                )
            }
            EntryMutation::EncryptedMetadata {
                set,
                remove,
                passwords,
                new_password,
            } => operations::update_custom_metadata_from_bytes_with_passwords_and_limits(
                &original,
                set,
                remove,
                passwords,
                Some((
                    new_password.as_slice(),
                    zarlib::ContentAead::Aes256Gcm,
                    zarlib::EncryptionScope::HeaderAndData,
                )),
                limits,
                state.max_transfer_bytes,
                work,
            ),
            EntryMutation::CommitDetails {
                commit_id,
                name,
                description,
                clear_name,
                clear_description,
                passwords,
            } => {
                let name = if *clear_name {
                    operations::CommitField::Remove
                } else {
                    name.as_deref().map_or(
                        operations::CommitField::Unchanged,
                        operations::CommitField::Set,
                    )
                };
                let description = if *clear_description {
                    operations::CommitField::Remove
                } else {
                    description.as_deref().map_or(
                        operations::CommitField::Unchanged,
                        operations::CommitField::Set,
                    )
                };
                operations::update_commit_details_from_bytes_with_passwords_and_limits(
                    &original,
                    commit_id,
                    operations::CommitDetailsUpdate { name, description },
                    passwords,
                    limits,
                    state.max_transfer_bytes,
                    work,
                )
            }
        }
        .map_err(|_| ("invalid_request", "archive or paths cannot be updated"))?;
        archives::stage_upload(&directory, operation_id, &updated, state.max_transfer_bytes)
            .map_err(|error| {
                if error.kind() == std::io::ErrorKind::StorageFull {
                    ("resource_limit", "user storage limit exceeded")
                } else {
                    ("internal", "staging unavailable")
                }
            })?;
        if !archives::snapshot(&directory, name, state.max_transfer_bytes)
            .is_ok_and(|current| current == original)
        {
            let _ = archives::remove_staging(&directory, operation_id);
            return Err(("conflict", "archive changed during mutation"));
        }
        Ok(())
    };
    if let Err(error) = prepare() {
        operation
            .failed()
            .map_err(|_| ("unknown", "operation outcome is unknown"))?;
        return Err(error);
    }
    operation
        .publishing()
        .map_err(|_| ("unknown", "operation outcome is unknown"))?;
    archives::replace_with_staged(&directory, operation_id, name)
        .map_err(|_| ("unknown", "operation outcome is unknown"))?;
    operation
        .committed()
        .map_err(|_| ("unknown", "operation outcome is unknown"))?;
    Ok(serde_json::json!({"operation_id": operation_id, "status": "committed"}))
}

fn operation_status(
    state: &State,
    username: &str,
    permissions: &Permissions,
    request: OperationStatus,
) -> std::result::Result<serde_json::Value, (&'static str, &'static str)> {
    if !permissions.write {
        return Err(("unauthorized", "permission denied"));
    }
    let Some(root) = &state.user_data else {
        return Ok(serde_json::json!({"status": "unknown"}));
    };
    let directory = match root.open_dir_nofollow(format!("user_{username}")) {
        Ok(directory) => directory,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(serde_json::json!({"status": "unknown"}));
        }
        Err(_) => return Err(("internal", "operation status unavailable")),
    };
    let status = state
        .journal
        .status(&directory, username, &request.operation_id)
        .map_err(|error| match error.kind() {
            std::io::ErrorKind::InvalidInput => ("invalid_request", "invalid operation ID"),
            _ => ("internal", "operation status unavailable"),
        })?;
    let status = match status {
        journal::Status::InProgress => "in-progress",
        journal::Status::Committed => "committed",
        journal::Status::Failed => "failed",
        journal::Status::Unknown => "unknown",
    };
    Ok(serde_json::json!({"status": status}))
}

fn validate_upload(
    bytes: Vec<u8>,
    include_metadata: bool,
    new_password: Option<&[u8]>,
    max_transfer_bytes: u64,
) -> std::result::Result<Vec<u8>, (&'static str, &'static str)> {
    let limits = operations::ArchiveListingLimits {
        validation: zarlib::CommitValidationLimits {
            max_frame_payload_size: MAX_FRAME_PAYLOAD_BYTES,
            max_logical_header_size: MAX_LOGICAL_HEADER_BYTES,
            max_uncompressed_block_size: MAX_UNCOMPRESSED_BLOCK_BYTES,
            max_blocks: MAX_ARCHIVE_BLOCKS,
        },
        max_commits: 1,
        max_total_header_size: MAX_TOTAL_HEADER_BYTES,
    };
    let mut reader = std::io::Cursor::new(&bytes);
    let files = operations::extract_archive_reader_to_memory_with_limits(
        &mut reader,
        operations::CommitSelection::default(),
        &operations::PasswordSet::default(),
        &operations::FilterSet::default(),
        limits,
        max_transfer_bytes,
    )
    .map_err(|_| ("invalid_archive", "uploaded archive cannot be validated"))?;
    if include_metadata {
        return match new_password {
            Some(password) => operations::encrypt_single_commit_from_bytes_with_limits(
                &bytes,
                password,
                zarlib::ContentAead::Aes256Gcm,
                zarlib::EncryptionScope::HeaderAndData,
                limits,
                max_transfer_bytes,
            )
            .map_err(|_| ("invalid_archive", "uploaded archive cannot be encrypted")),
            None => Ok(bytes),
        };
    }
    reader.set_position(0);
    let toc = operations::list_archive_reader_with_selection_and_limits(
        &mut reader,
        operations::CommitSelection::default(),
        &operations::PasswordSet::default(),
        limits,
    )
    .map_err(|_| ("invalid_archive", "uploaded archive cannot be validated"))?;
    let mut entries = Vec::new();
    for (path, entry) in toc.iter() {
        match entry {
            TocEntry::File(_) => (),
            TocEntry::Directory => {
                entries.push(zarlib::TocChange::PutDirectory { path: path.clone() })
            }
            TocEntry::Symlink { target } => entries.push(zarlib::TocChange::PutSymlink {
                path: path.clone(),
                target: target.clone(),
            }),
            TocEntry::WindowsReparsePoint {
                tag,
                data,
                is_directory,
            } => entries.push(zarlib::TocChange::PutWindowsReparsePoint {
                path: path.clone(),
                tag: *tag,
                data: data.clone(),
                is_directory: *is_directory,
            }),
            TocEntry::NamedPipe => {
                entries.push(zarlib::TocChange::PutNamedPipe { path: path.clone() })
            }
            TocEntry::UnixSocket => {
                entries.push(zarlib::TocChange::PutUnixSocket { path: path.clone() })
            }
            TocEntry::Device { kind, major, minor } => entries.push(zarlib::TocChange::PutDevice {
                path: path.clone(),
                kind: *kind,
                major: *major,
                minor: *minor,
            }),
        }
    }
    let mut files: Vec<_> = files
        .into_iter()
        .map(|(path, bytes)| (path, std::io::Cursor::new(bytes)))
        .collect();
    files.sort_unstable_by(|left, right| left.0.cmp(&right.0));
    let mut inputs: Vec<_> = files
        .iter_mut()
        .map(|(path, reader)| operations::StreamInput { path, reader })
        .collect();
    let mut archive = std::io::Cursor::new(Vec::new());
    operations::create_archive_from_readers_with_entries(
        &mut archive,
        &mut inputs,
        &entries,
        &[],
        operations::EncodingOptions::default(),
        new_password.map(|password| operations::StreamEncryption {
            password,
            algorithm: zarlib::ContentAead::Aes256Gcm,
            scope: zarlib::EncryptionScope::HeaderAndData,
        }),
    )
    .map_err(|_| ("invalid_archive", "uploaded archive cannot be rebuilt"))?;
    if archive.get_ref().len() as u64 > max_transfer_bytes {
        return Err(("resource_limit", "upload size limit exceeded"));
    }
    Ok(archive.into_inner())
}

struct UploadCapabilities {
    resume: bool,
    append: bool,
    commit_details: bool,
    encryption: bool,
    encrypted_metadata: bool,
    encrypted_append: bool,
}

fn upload_archive(
    mut connection: tls::Connection,
    state: &State,
    username: &str,
    permissions: &Permissions,
    request: UploadArchive,
    request_id: u64,
    capabilities: UploadCapabilities,
) -> Result<()> {
    let setup = || -> std::result::Result<_, (&'static str, &'static str)> {
        if !permissions.write
            || (request.include_metadata && !permissions.write_metadata)
            || matches!(request.namespace, Namespace::Public)
        {
            return Err(("unauthorized", "permission denied"));
        }
        if request.append && !capabilities.append {
            return Err(("unsupported", "append upload was not negotiated"));
        }
        if (request.commit_name.is_some() || request.commit_description.is_some())
            && !capabilities.commit_details
        {
            return Err(("unsupported", "upload commit details were not negotiated"));
        }
        if request.encrypt
            && (!capabilities.encryption
                || (request.append && !capabilities.encrypted_append)
                || (request.include_metadata && !capabilities.encrypted_metadata))
        {
            return Err((
                "unsupported",
                "encrypted upload is unavailable for this request",
            ));
        }
        if request.passwords.is_some()
            && !(request.encrypt && request.append && capabilities.encrypted_append)
        {
            return Err((
                "unsupported",
                "historical passwords require encrypted append",
            ));
        }
        if let Some(manifest) = &request.passwords {
            validate_password_manifest(manifest)?;
        }
        let name = request
            .archive
            .clone()
            .unwrap_or_else(|| format!("{username}.zar"));
        if !archives::portable_archive_name(&name) || !journal::valid_id(&request.operation_id) {
            return Err(("invalid_request", "invalid archive name or operation ID"));
        }
        if capabilities.resume && state.max_connections == 1 {
            return Err((
                "unsupported",
                "upload recovery requires multiple connections",
            ));
        }
        let guard = state
            .mutations
            .lock()
            .map_err(|_| ("internal", "mutation unavailable"))?;
        let root = state
            .user_data
            .as_ref()
            .ok_or(("unsupported", "user storage unavailable"))?;
        let user_dir = format!("user_{username}");
        let builder = {
            let builder = cap_std::fs::DirBuilder::new();
            #[cfg(unix)]
            let builder = {
                use cap_std::fs::DirBuilderExt;
                let mut builder = builder;
                builder.mode(0o700);
                builder
            };
            builder
        };
        match root.create_dir_with(&user_dir, &builder) {
            Ok(()) => journal::sync_directory(root)
                .map_err(|_| ("internal", "user storage unavailable"))?,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => (),
            Err(_) => return Err(("internal", "user storage unavailable")),
        }
        let directory = root
            .open_dir_nofollow(&user_dir)
            .map_err(|_| ("internal", "user storage unavailable"))?;
        journal::sync_directory(&directory)
            .map_err(|_| ("unsupported", "durable publication unavailable"))?;
        archives::cleanup_uploads(&directory)
            .map_err(|_| ("internal", "upload staging unavailable"))?;
        let original = if request.append {
            Some(
                archives::snapshot(&directory, &name, state.max_transfer_bytes)
                    .map_err(|_| ("invalid_archive", "archive unavailable or changed"))?,
            )
        } else {
            None
        };
        if !request.append {
            let existing_user_archives = archives::list(&directory)
                .map_err(|_| ("internal", "archive listing unavailable"))?;
            if existing_user_archives.len() >= archives::MAX_ARCHIVES {
                return Err(("resource_limit", "too many user archives"));
            }
            if list_archives(state, username, Namespace::Public)
                .map_err(|_| ("internal", "archive listing unavailable"))?
                .into_iter()
                .chain(existing_user_archives)
                .any(|existing| existing.to_lowercase() == name.to_lowercase())
            {
                return Err(("conflict", "archive name already exists"));
            }
        }
        let operation = state
            .journal
            .begin(&directory, username, &request.operation_id)
            .map_err(|error| match error.kind() {
                io::ErrorKind::AlreadyExists => ("conflict", "operation ID already used"),
                _ => ("internal", "operation journal unavailable"),
            })?;
        operation
            .prepared()
            .map_err(|_| ("internal", "operation journal unavailable"))?;
        let transfer = state
            .transfers
            .register(
                username,
                if request.include_metadata {
                    "upload-metadata"
                } else {
                    "upload-data"
                },
            )
            .map_err(|_| ("resource_limit", "too many transfers"))?;
        Ok((guard, directory, operation, transfer, name, original))
    };
    let (_guard, directory, operation, transfer, name, original) = match setup() {
        Ok(value) => value,
        Err(error) => {
            protocol::write_message(&mut connection, &response(request_id, Err(error)))?;
            return Ok(());
        }
    };
    let (passwords, new_password) = if request.encrypt && request.append {
        match request_mutation_passwords(&mut connection, request_id, request.passwords.as_ref()) {
            Ok((passwords, password)) => (passwords, Some(password)),
            Err(error) => {
                let _ = operation.failed();
                return Err(error);
            }
        }
    } else if request.encrypt {
        protocol::write_message(
            &mut connection,
            &response(
                request_id,
                Ok(serde_json::json!({"send_new_password": true})),
            ),
        )?;
        match protocol::read_secret(&mut connection) {
            Ok(password) => (operations::PasswordSet::default(), Some(password)),
            Err(error) => {
                let _ = operation.failed();
                return Err(error.into());
            }
        }
    } else {
        (operations::PasswordSet::default(), None)
    };
    protocol::write_message(
        &mut connection,
        &response(
            request_id,
            Ok(serde_json::json!({"stream": "ZARREC01", "transfer_id": transfer.id})),
        ),
    )?;
    let first = recovery::Connection::new(connection, None);
    let mut stream = Some(first.clone());
    let mut last = first;
    let mut output = LimitedUpload(Vec::new(), state.max_transfer_bytes);
    let received = operations::receive_recoverable_stream(
        &mut output,
        operations::StreamRecoveryOptions {
            max_reconnects: if capabilities.resume { 8 } else { 0 },
            reconnect_delay: Duration::ZERO,
        },
        || {
            let connection = match stream.take() {
                Some(connection) => connection,
                None => transfer.receiver.recv_timeout(state.timeout).map_err(|_| {
                    io::Error::new(io::ErrorKind::TimedOut, "upload reconnect timed out")
                })?,
            };
            last = connection.clone();
            Ok(connection)
        },
    );
    if let Err(error) = received {
        let _ = operation.failed();
        return Err(error.into());
    }
    let validated = validate_upload(
        output.0,
        request.include_metadata,
        if request.append {
            None
        } else {
            new_password.as_deref().map(Vec::as_slice)
        },
        state.max_transfer_bytes,
    )
    .and_then(|mut archive| {
        if request.commit_name.is_some() || request.commit_description.is_some() {
            let limits = operations::ArchiveListingLimits {
                validation: zarlib::CommitValidationLimits {
                    max_frame_payload_size: MAX_FRAME_PAYLOAD_BYTES,
                    max_logical_header_size: MAX_LOGICAL_HEADER_BYTES,
                    max_uncompressed_block_size: MAX_UNCOMPRESSED_BLOCK_BYTES,
                    max_blocks: MAX_ARCHIVE_BLOCKS,
                },
                max_commits: 1,
                max_total_header_size: MAX_TOTAL_HEADER_BYTES,
            };
            let ids = operations::list_commit_ids_from_reader_with_limits(
                &mut std::io::Cursor::new(&archive),
                limits.validation,
                1,
            )
            .map_err(|_| ("invalid_archive", "uploaded archive cannot be validated"))?;
            let id = ids
                .first()
                .ok_or(("invalid_archive", "uploaded archive has no commit"))?;
            let update = operations::CommitDetailsUpdate {
                name: request.commit_name.as_deref().map_or(
                    operations::CommitField::Unchanged,
                    operations::CommitField::Set,
                ),
                description: request.commit_description.as_deref().map_or(
                    operations::CommitField::Unchanged,
                    operations::CommitField::Set,
                ),
            };
            archive = operations::update_commit_details_from_bytes_with_passwords_and_limits(
                &archive,
                &format!("{:08x}", u32::from_le_bytes(*id)),
                update,
                &operations::PasswordSet::new(if request.append {
                    None
                } else {
                    new_password.as_deref().cloned()
                }),
                limits,
                state.max_transfer_bytes,
                operations::PasswordWorkLimits {
                    max_memory_kib: 131_072,
                    max_iterations: 4,
                    max_parallelism: 4,
                    max_total_kib_iterations: 65_536 * 3 * 8,
                },
            )
            .map_err(|_| ("invalid_request", "upload commit details cannot be applied"))?;
        }
        if let Some(original) = &original {
            let limits = operations::ArchiveListingLimits {
                validation: zarlib::CommitValidationLimits {
                    max_frame_payload_size: MAX_FRAME_PAYLOAD_BYTES,
                    max_logical_header_size: MAX_LOGICAL_HEADER_BYTES,
                    max_uncompressed_block_size: MAX_UNCOMPRESSED_BLOCK_BYTES,
                    max_blocks: MAX_ARCHIVE_BLOCKS,
                },
                max_commits: 512,
                max_total_header_size: MAX_TOTAL_HEADER_BYTES,
            };
            let updated = if let Some(password) = &new_password {
                operations::append_encrypted_archive_from_bytes_with_limits(
                    original,
                    &archive,
                    &passwords,
                    password,
                    zarlib::ContentAead::Aes256Gcm,
                    limits,
                    state.max_transfer_bytes,
                    operations::PasswordWorkLimits {
                        max_memory_kib: 131_072,
                        max_iterations: 4,
                        max_parallelism: 4,
                        max_total_kib_iterations: 65_536 * 3 * 8,
                    },
                )
            } else {
                operations::append_archive_from_bytes_with_limits(
                    original,
                    &archive,
                    limits,
                    state.max_transfer_bytes,
                )
            }
            .map_err(|_| ("invalid_archive", "archive cannot be appended"))?;
            let mut output_passwords = passwords.clone();
            if let Some(password) = &new_password {
                let ids = operations::list_commit_ids_from_reader_with_limits(
                    &mut std::io::Cursor::new(&updated),
                    limits.validation,
                    limits.max_commits,
                )
                .map_err(|_| ("invalid_archive", "appended archive cannot be validated"))?;
                let id = ids
                    .last()
                    .ok_or(("invalid_archive", "appended archive has no commit"))?;
                output_passwords.insert_for_commit(*id, password.to_vec());
            }
            operations::extract_archive_reader_to_memory_with_limits(
                &mut std::io::Cursor::new(&updated),
                operations::CommitSelection::default(),
                &output_passwords,
                &operations::FilterSet::default(),
                limits,
                state.max_transfer_bytes,
            )
            .map_err(|_| ("invalid_archive", "appended archive cannot be validated"))?;
            return Ok(updated);
        }
        if list_archives(state, username, Namespace::Public)
            .map_err(|_| ("internal", "archive listing unavailable"))?
            .into_iter()
            .chain(
                archives::list(&directory)
                    .map_err(|_| ("internal", "archive listing unavailable"))?,
            )
            .any(|existing| existing.to_lowercase() == name.to_lowercase())
        {
            return Err(("conflict", "archive name already exists"));
        }
        Ok(archive)
    });
    let result = match validated {
        Err(error) => match operation.failed() {
            Ok(()) => Err(error),
            Err(_) => Err(("unknown", "operation outcome is unknown")),
        },
        Ok(archive) => (|| {
            if let Err(error) = archives::stage_upload(
                &directory,
                &request.operation_id,
                &archive,
                state.max_transfer_bytes,
            ) {
                operation
                    .failed()
                    .map_err(|_| ("unknown", "operation outcome is unknown"))?;
                return Err(if error.kind() == std::io::ErrorKind::StorageFull {
                    ("resource_limit", "user storage limit exceeded")
                } else {
                    ("internal", "upload staging unavailable")
                });
            }
            if let Some(original) = &original
                && !archives::snapshot(&directory, &name, state.max_transfer_bytes)
                    .is_ok_and(|current| current == *original)
            {
                let _ = archives::remove_staging(&directory, &request.operation_id);
                operation
                    .failed()
                    .map_err(|_| ("unknown", "operation outcome is unknown"))?;
                return Err(("conflict", "archive changed during upload"));
            }
            operation
                .publishing()
                .map_err(|_| ("unknown", "operation outcome is unknown"))?;
            if request.append {
                archives::replace_with_staged(&directory, &request.operation_id, &name)
                    .map_err(|_| ("unknown", "operation outcome is unknown"))?;
            } else {
                archives::publish_staged(&directory, &request.operation_id, &name)
                    .map_err(|_| ("unknown", "operation outcome is unknown"))?;
            }
            operation
                .committed()
                .map_err(|_| ("unknown", "operation outcome is unknown"))?;
            let _ = archives::remove_staging(&directory, &request.operation_id);
            Ok(serde_json::json!({"operation_id": request.operation_id, "status": "committed"}))
        })(),
    };
    protocol::write_message(&mut last, &response(request_id, result))?;
    Ok(())
}

fn response(
    id: u64,
    result: std::result::Result<serde_json::Value, (&str, &str)>,
) -> protocol::Response {
    let (result, error) = match result {
        Ok(value) => (Some(value), None),
        Err((code, message)) => (
            None,
            Some(protocol::ProtocolError {
                code: code.into(),
                message: message.into(),
            }),
        ),
    };
    protocol::Response {
        version: protocol::VERSION,
        id,
        result,
        error,
    }
}

fn handle(socket: TcpStream, state: &State) -> Result<()> {
    socket.set_read_timeout(Some(state.timeout))?;
    socket.set_write_timeout(Some(state.timeout))?;
    let mut connection = tls::server(socket, state.tls.clone())?;
    let username = auth::authenticate_server(&mut connection, &state.users, &state.limiter)
        .map_err(|error| error.to_string())?;
    let permissions = state
        .permissions
        .get(&username)
        .ok_or("authentication failed")?;
    let hello: protocol::Request = protocol::read_message(&mut connection)?;
    let archive_passwords_negotiated = hello
        .parameters
        .get("capabilities")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|capabilities| {
            capabilities
                .iter()
                .any(|value| value.as_str() == Some("archive-passwords-v1"))
        });
    let download_negotiated = hello
        .parameters
        .get("capabilities")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|capabilities| {
            ["download", "block-stream-v1"].iter().all(|required| {
                capabilities
                    .iter()
                    .any(|value| value.as_str() == Some(required))
            })
        });
    let resume_negotiated = hello
        .parameters
        .get("capabilities")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|capabilities| {
            capabilities
                .iter()
                .any(|value| value.as_str() == Some("download-resume-v1"))
        });
    let delete_negotiated = hello
        .parameters
        .get("capabilities")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|capabilities| {
            capabilities
                .iter()
                .any(|value| value.as_str() == Some("delete-archive"))
        });
    let delete_entries_negotiated = hello
        .parameters
        .get("capabilities")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|capabilities| {
            capabilities
                .iter()
                .any(|value| value.as_str() == Some("delete-entries"))
        });
    let rename_archive_negotiated = hello
        .parameters
        .get("capabilities")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|capabilities| {
            capabilities
                .iter()
                .any(|value| value.as_str() == Some("rename-archive"))
        });
    let rename_entry_negotiated = hello
        .parameters
        .get("capabilities")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|capabilities| {
            capabilities
                .iter()
                .any(|value| value.as_str() == Some("rename-entry"))
        });
    let update_metadata_negotiated = hello
        .parameters
        .get("capabilities")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|capabilities| {
            capabilities
                .iter()
                .any(|value| value.as_str() == Some("update-metadata"))
        });
    let update_commit_details_negotiated = hello
        .parameters
        .get("capabilities")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|capabilities| {
            capabilities
                .iter()
                .any(|value| value.as_str() == Some("update-commit-details"))
        });
    let encrypted_commit_details_negotiated = archive_passwords_negotiated
        && hello
            .parameters
            .get("capabilities")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|capabilities| {
                capabilities
                    .iter()
                    .any(|value| value.as_str() == Some("encrypted-commit-details-v1"))
            });
    let remove_commits_negotiated = hello
        .parameters
        .get("capabilities")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|capabilities| {
            capabilities
                .iter()
                .any(|value| value.as_str() == Some("remove-commits"))
        });
    let encrypted_entries_negotiated = archive_passwords_negotiated
        && hello
            .parameters
            .get("capabilities")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|capabilities| {
                capabilities
                    .iter()
                    .any(|value| value.as_str() == Some("encrypted-entries-v1"))
            });
    let encrypted_remove_commits_negotiated = archive_passwords_negotiated
        && hello
            .parameters
            .get("capabilities")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|capabilities| {
                capabilities
                    .iter()
                    .any(|value| value.as_str() == Some("encrypted-remove-commits-v1"))
            });
    let join_commits_negotiated = hello
        .parameters
        .get("capabilities")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|capabilities| {
            capabilities
                .iter()
                .any(|value| value.as_str() == Some("join-commits"))
        });
    let encrypted_metadata_negotiated = archive_passwords_negotiated
        && hello
            .parameters
            .get("capabilities")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|capabilities| {
                capabilities
                    .iter()
                    .any(|value| value.as_str() == Some("encrypted-metadata-v1"))
            });
    let status_negotiated = hello
        .parameters
        .get("capabilities")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|capabilities| {
            capabilities
                .iter()
                .any(|value| value.as_str() == Some("operation-status"))
        });
    let encrypted_join_negotiated = archive_passwords_negotiated
        && hello
            .parameters
            .get("capabilities")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|capabilities| {
                capabilities
                    .iter()
                    .any(|value| value.as_str() == Some("encrypted-join-commits-v1"))
            });
    let upload_negotiated = hello
        .parameters
        .get("capabilities")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|capabilities| {
            ["upload-archive", "block-stream-v1"]
                .iter()
                .all(|required| {
                    capabilities
                        .iter()
                        .any(|value| value.as_str() == Some(required))
                })
        });
    let append_upload_negotiated = hello
        .parameters
        .get("capabilities")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|capabilities| {
            capabilities
                .iter()
                .any(|value| value.as_str() == Some("append-upload-v1"))
        });
    let upload_commit_details_negotiated = hello
        .parameters
        .get("capabilities")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|capabilities| {
            capabilities
                .iter()
                .any(|value| value.as_str() == Some("upload-commit-details-v1"))
        });
    let encrypted_upload_negotiated = hello
        .parameters
        .get("capabilities")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|capabilities| {
            capabilities
                .iter()
                .any(|value| value.as_str() == Some("encrypted-upload-v1"))
        });
    let encrypted_metadata_upload_negotiated = hello
        .parameters
        .get("capabilities")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|capabilities| {
            capabilities
                .iter()
                .any(|value| value.as_str() == Some("encrypted-metadata-upload-v1"))
        });
    let encrypted_append_upload_negotiated = archive_passwords_negotiated
        && hello
            .parameters
            .get("capabilities")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|capabilities| {
                capabilities
                    .iter()
                    .any(|value| value.as_str() == Some("encrypted-append-upload-v1"))
            });
    let directory_download_negotiated = hello
        .parameters
        .get("capabilities")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|capabilities| {
            capabilities
                .iter()
                .any(|value| value.as_str() == Some("directory-download-v1"))
        });
    let download_metadata_negotiated = hello
        .parameters
        .get("capabilities")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|capabilities| {
            capabilities
                .iter()
                .any(|value| value.as_str() == Some("download-metadata-v1"))
        });
    let raw_download_negotiated = hello
        .parameters
        .get("capabilities")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|capabilities| {
            capabilities
                .iter()
                .any(|value| value.as_str() == Some("raw-download-v1"))
        });
    let change_encryption_negotiated = archive_passwords_negotiated
        && hello
            .parameters
            .get("capabilities")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|capabilities| {
                capabilities
                    .iter()
                    .any(|value| value.as_str() == Some("change-encryption-v1"))
            });
    let upload_resume_negotiated = hello
        .parameters
        .get("capabilities")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|capabilities| {
            capabilities
                .iter()
                .any(|value| value.as_str() == Some("upload-resume-v1"))
        });
    if hello.version != protocol::VERSION
        || hello.operation != "hello"
        || !supports_hello(hello.parameters)
    {
        protocol::write_message(
            &mut connection,
            &response(
                hello.id,
                Err(("unsupported", "unsupported protocol or capabilities")),
            ),
        )?;
        return Ok(());
    }
    if !allow_request(state) {
        protocol::write_message(
            &mut connection,
            &response(hello.id, Err(("rate_limit", "request limit exceeded"))),
        )?;
        return Ok(());
    }
    protocol::write_message(
        &mut connection,
        &response(
            hello.id,
            Ok(serde_json::json!({"capabilities": CAPABILITIES})),
        ),
    )?;
    loop {
        let request: protocol::Request = match protocol::read_message(&mut connection) {
            Ok(request) => request,
            Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(()),
            Err(error) => return Err(error.into()),
        };
        let result = if request.version != protocol::VERSION {
            Err(("unsupported", "unsupported protocol version"))
        } else if !allow_request(state) {
            Err(("rate_limit", "request limit exceeded"))
        } else if request.operation == "info" && request.parameters.is_null() {
            if permissions.list {
                match (
                    list_archives(state, &username, Namespace::Public),
                    list_archives(state, &username, Namespace::User),
                ) {
                    (Ok(public), Ok(user)) => Ok(
                        serde_json::json!({"name": state.name, "version": env!("CARGO_PKG_VERSION"), "capabilities": CAPABILITIES, "permissions": permissions, "archives": {"public": public, "user": user}}),
                    ),
                    _ => Err(("internal", "archive listing unavailable")),
                }
            } else {
                Ok(
                    serde_json::json!({"name": state.name, "version": env!("CARGO_PKG_VERSION"), "capabilities": CAPABILITIES, "permissions": permissions}),
                )
            }
        } else if request.operation == "list-archives" {
            if !permissions.list {
                Err(("unauthorized", "permission denied"))
            } else if let Ok(parameters) =
                serde_json::from_value::<ListArchives>(request.parameters)
            {
                match list_archives(state, &username, parameters.namespace) {
                    Ok(names) => Ok(serde_json::json!({"archives": names})),
                    Err(_) => Err(("internal", "archive listing unavailable")),
                }
            } else {
                Err(("invalid_request", "invalid archive listing parameters"))
            }
        } else if request.operation == "delete-archive" {
            if !delete_negotiated {
                Err(("unsupported", "deletion was not negotiated"))
            } else {
                match serde_json::from_value::<DeleteArchive>(request.parameters) {
                    Ok(parameters) => delete_archive(state, &username, permissions, parameters),
                    Err(_) => Err(("invalid_request", "invalid deletion parameters")),
                }
            }
        } else if request.operation == "rename-archive" {
            if !rename_archive_negotiated {
                Err(("unsupported", "archive rename was not negotiated"))
            } else {
                match serde_json::from_value::<RenameArchive>(request.parameters) {
                    Ok(parameters) => rename_archive(state, &username, permissions, parameters),
                    Err(_) => Err(("invalid_request", "invalid archive rename parameters")),
                }
            }
        } else if request.operation == "change-encryption" {
            if !change_encryption_negotiated {
                Err(("unsupported", "encryption change was not negotiated"))
            } else {
                match serde_json::from_value::<ChangeEncryption>(request.parameters) {
                    Err(_) => Err(("invalid_request", "invalid encryption change parameters")),
                    Ok(parameters) => {
                        match validate_change_encryption(&username, permissions, &parameters) {
                            Err(error) => Err(error),
                            Ok(()) => {
                                let (passwords, new_password) =
                                    if matches!(parameters.mode, EncryptionMode::Decrypt) {
                                        (
                                            request_archive_passwords(
                                                &mut connection,
                                                request.id,
                                                parameters.passwords.as_ref(),
                                            )?,
                                            None,
                                        )
                                    } else {
                                        let (passwords, password) = request_mutation_passwords(
                                            &mut connection,
                                            request.id,
                                            parameters.passwords.as_ref(),
                                        )?;
                                        (passwords, Some(password))
                                    };
                                let name = parameters
                                    .archive
                                    .unwrap_or_else(|| format!("{username}.zar"));
                                mutate_entries(
                                    state,
                                    &username,
                                    &name,
                                    &parameters.operation_id,
                                    EntryMutation::ChangeEncryption {
                                        from: parameters.from,
                                        to: parameters.to,
                                        mode: parameters.mode,
                                        passwords,
                                        new_password,
                                    },
                                )
                            }
                        }
                    }
                }
            }
        } else if request.operation == "delete-entries-encrypted"
            || request.operation == "rename-entry-encrypted"
        {
            let rename = request.operation == "rename-entry-encrypted";
            if !encrypted_entries_negotiated
                || (rename && !rename_entry_negotiated)
                || (!rename && !delete_entries_negotiated)
            {
                Err(("unsupported", "encrypted entry mutation was not negotiated"))
            } else {
                match serde_json::from_value::<EncryptedEntries>(request.parameters) {
                    Err(_) => Err((
                        "invalid_request",
                        "invalid encrypted entry mutation parameters",
                    )),
                    Ok(parameters) => match validate_encrypted_entries(
                        &username,
                        permissions,
                        &parameters,
                        rename,
                    ) {
                        Err(error) => Err(error),
                        Ok(()) => {
                            let (passwords, new_password) = request_mutation_passwords(
                                &mut connection,
                                request.id,
                                parameters.passwords.as_ref(),
                            )?;
                            let name = parameters
                                .archive
                                .unwrap_or_else(|| format!("{username}.zar"));
                            let mutation = if rename {
                                let from = zarlib::ArchivePath::new(
                                    parameters.from.ok_or("missing source")?,
                                )?;
                                let to = zarlib::ArchivePath::new(
                                    parameters.to.ok_or("missing destination")?,
                                )?;
                                EntryMutation::EncryptedRename {
                                    paths: vec![(from, to)],
                                    passwords,
                                    new_password,
                                }
                            } else {
                                let paths = parameters
                                    .paths
                                    .ok_or("missing paths")?
                                    .into_iter()
                                    .map(zarlib::ArchivePath::new)
                                    .collect::<std::result::Result<Vec<_>, _>>()?;
                                EntryMutation::EncryptedDelete {
                                    paths,
                                    passwords,
                                    new_password,
                                }
                            };
                            mutate_entries(
                                state,
                                &username,
                                &name,
                                &parameters.operation_id,
                                mutation,
                            )
                        }
                    },
                }
            }
        } else if request.operation == "delete-entries" {
            if !delete_entries_negotiated {
                Err(("unsupported", "entry deletion was not negotiated"))
            } else {
                match serde_json::from_value::<DeleteEntries>(request.parameters) {
                    Ok(parameters) => delete_entries(state, &username, permissions, parameters),
                    Err(_) => Err(("invalid_request", "invalid entry deletion parameters")),
                }
            }
        } else if request.operation == "rename-entry" {
            if !rename_entry_negotiated {
                Err(("unsupported", "entry rename was not negotiated"))
            } else {
                match serde_json::from_value::<RenameEntry>(request.parameters) {
                    Ok(parameters) => rename_entry(state, &username, permissions, parameters),
                    Err(_) => Err(("invalid_request", "invalid entry rename parameters")),
                }
            }
        } else if request.operation == "update-metadata-encrypted" {
            if !update_metadata_negotiated || !encrypted_metadata_negotiated {
                Err((
                    "unsupported",
                    "encrypted metadata update was not negotiated",
                ))
            } else {
                match serde_json::from_value::<EncryptedMetadata>(request.parameters) {
                    Err(_) => Err(("invalid_request", "invalid metadata update parameters")),
                    Ok(mut parameters) => {
                        match validate_encrypted_metadata(&username, permissions, &parameters) {
                            Err(error) => Err(error),
                            Ok(()) => match parse_metadata_assignments(std::mem::take(
                                &mut parameters.set,
                            )) {
                                Err(error) => Err(error),
                                Ok(set) => {
                                    let (passwords, new_password) = request_mutation_passwords(
                                        &mut connection,
                                        request.id,
                                        parameters.passwords.as_ref(),
                                    )?;
                                    let name = parameters
                                        .archive
                                        .unwrap_or_else(|| format!("{username}.zar"));
                                    mutate_entries(
                                        state,
                                        &username,
                                        &name,
                                        &parameters.operation_id,
                                        EntryMutation::EncryptedMetadata {
                                            set,
                                            remove: parameters.remove,
                                            passwords,
                                            new_password,
                                        },
                                    )
                                }
                            },
                        }
                    }
                }
            }
        } else if request.operation == "update-metadata" {
            if !update_metadata_negotiated {
                Err(("unsupported", "metadata update was not negotiated"))
            } else {
                match serde_json::from_value::<UpdateMetadata>(request.parameters) {
                    Ok(parameters) => update_metadata(state, &username, permissions, parameters),
                    Err(_) => Err(("invalid_request", "invalid metadata update parameters")),
                }
            }
        } else if request.operation == "update-commit-details" {
            if !update_commit_details_negotiated {
                Err(("unsupported", "commit detail update was not negotiated"))
            } else {
                match serde_json::from_value::<UpdateCommitDetails>(request.parameters) {
                    Ok(parameters) => {
                        match validate_commit_details_request(&username, permissions, &parameters) {
                            Err(error) => Err(error),
                            Ok(())
                                if parameters.passwords.is_some()
                                    && !encrypted_commit_details_negotiated =>
                            {
                                Err((
                                    "unsupported",
                                    "encrypted commit details were not negotiated",
                                ))
                            }
                            Ok(()) => {
                                let mut passwords = operations::PasswordSet::default();
                                if let Some(manifest) = &parameters.passwords {
                                    protocol::write_message(
                                        &mut connection,
                                        &response(
                                            request.id,
                                            Ok(serde_json::json!({"send_passwords": true})),
                                        ),
                                    )?;
                                    if manifest.default {
                                        let mut password = protocol::read_secret(&mut connection)?;
                                        passwords = operations::PasswordSet::new(Some(
                                            std::mem::take(&mut *password),
                                        ));
                                    }
                                    for commit in &manifest.commits {
                                        let id = operations::parse_commit_id(commit)
                                            .map_err(|error| error.to_string())?;
                                        let mut password = protocol::read_secret(&mut connection)?;
                                        passwords
                                            .insert_for_commit(id, std::mem::take(&mut *password));
                                    }
                                }
                                update_commit_details(
                                    state,
                                    &username,
                                    permissions,
                                    parameters,
                                    passwords,
                                )
                            }
                        }
                    }
                    Err(_) => Err(("invalid_request", "invalid commit detail parameters")),
                }
            }
        } else if request.operation == "remove-commits" {
            if !remove_commits_negotiated {
                Err(("unsupported", "commit removal was not negotiated"))
            } else {
                match serde_json::from_value::<RemoveCommits>(request.parameters) {
                    Ok(parameters) => {
                        match validate_remove_commits_request(&username, permissions, &parameters) {
                            Err(error) => Err(error),
                            Ok(())
                                if parameters.passwords.is_some()
                                    && !encrypted_remove_commits_negotiated =>
                            {
                                Err(("unsupported", "encrypted commit removal was not negotiated"))
                            }
                            Ok(()) => {
                                let mut passwords = operations::PasswordSet::default();
                                if let Some(manifest) = &parameters.passwords {
                                    protocol::write_message(
                                        &mut connection,
                                        &response(
                                            request.id,
                                            Ok(serde_json::json!({"send_passwords": true})),
                                        ),
                                    )?;
                                    if manifest.default {
                                        let mut password = protocol::read_secret(&mut connection)?;
                                        passwords = operations::PasswordSet::new(Some(
                                            std::mem::take(&mut *password),
                                        ));
                                    }
                                    for commit in &manifest.commits {
                                        let id = operations::parse_commit_id(commit)
                                            .map_err(|error| error.to_string())?;
                                        let mut password = protocol::read_secret(&mut connection)?;
                                        passwords
                                            .insert_for_commit(id, std::mem::take(&mut *password));
                                    }
                                }
                                remove_commits(state, &username, permissions, parameters, passwords)
                            }
                        }
                    }
                    Err(_) => Err(("invalid_request", "invalid commit removal parameters")),
                }
            }
        } else if request.operation == "join-commits-encrypted" {
            if !join_commits_negotiated || !encrypted_join_negotiated {
                Err(("unsupported", "encrypted commit joining was not negotiated"))
            } else {
                match serde_json::from_value::<EncryptedJoinCommits>(request.parameters) {
                    Err(_) => Err(("invalid_request", "invalid commit join parameters")),
                    Ok(parameters) => {
                        match validate_encrypted_join(&username, permissions, &parameters) {
                            Err(error) => Err(error),
                            Ok(()) => {
                                let (passwords, new_password) = request_mutation_passwords(
                                    &mut connection,
                                    request.id,
                                    parameters.passwords.as_ref(),
                                )?;
                                let name = parameters
                                    .archive
                                    .unwrap_or_else(|| format!("{username}.zar"));
                                mutate_entries(
                                    state,
                                    &username,
                                    &name,
                                    &parameters.operation_id,
                                    EntryMutation::EncryptedJoin {
                                        from: parameters.from,
                                        to: parameters.to,
                                        passwords,
                                        new_password,
                                    },
                                )
                            }
                        }
                    }
                }
            }
        } else if request.operation == "join-commits" {
            if !join_commits_negotiated {
                Err(("unsupported", "commit join was not negotiated"))
            } else {
                match serde_json::from_value::<JoinCommits>(request.parameters) {
                    Ok(parameters) => join_commits(state, &username, permissions, parameters),
                    Err(_) => Err(("invalid_request", "invalid commit join parameters")),
                }
            }
        } else if request.operation == "operation-status" {
            if !status_negotiated {
                Err(("unsupported", "operation status was not negotiated"))
            } else {
                match serde_json::from_value::<OperationStatus>(request.parameters) {
                    Ok(parameters) => operation_status(state, &username, permissions, parameters),
                    Err(_) => Err(("invalid_request", "invalid operation parameters")),
                }
            }
        } else if request.operation == "upload-archive" {
            if !upload_negotiated {
                Err(("unsupported", "upload capabilities were not negotiated"))
            } else {
                match serde_json::from_value::<UploadArchive>(request.parameters) {
                    Ok(parameters) => {
                        return upload_archive(
                            connection,
                            state,
                            &username,
                            permissions,
                            parameters,
                            request.id,
                            UploadCapabilities {
                                resume: upload_resume_negotiated,
                                append: append_upload_negotiated,
                                commit_details: upload_commit_details_negotiated,
                                encryption: encrypted_upload_negotiated,
                                encrypted_metadata: encrypted_metadata_upload_negotiated,
                                encrypted_append: encrypted_append_upload_negotiated,
                            },
                        );
                    }
                    Err(_) => Err(("invalid_request", "invalid upload parameters")),
                }
            }
        } else if request.operation == "download-attach" || request.operation == "upload-attach" {
            let upload = request.operation == "upload-attach";
            if (upload && !permissions.write) || (!upload && !permissions.read) {
                Err(("unauthorized", "permission denied"))
            } else if (upload && !upload_resume_negotiated) || (!upload && !resume_negotiated) {
                Err(("unsupported", "transfer resume was not negotiated"))
            } else if let Ok(parameters) =
                serde_json::from_value::<AttachDownload>(request.parameters)
            {
                let sender = if upload {
                    state
                        .transfers
                        .sender(&username, &parameters.transfer_id, "upload-data")
                        .or_else(|| {
                            permissions
                                .write_metadata
                                .then(|| {
                                    state.transfers.sender(
                                        &username,
                                        &parameters.transfer_id,
                                        "upload-metadata",
                                    )
                                })
                                .flatten()
                        })
                } else {
                    state
                        .transfers
                        .sender(&username, &parameters.transfer_id, "download")
                };
                if let Some(sender) = sender {
                    protocol::write_message(
                        &mut connection,
                        &response(request.id, Ok(serde_json::json!({"attached": true}))),
                    )?;
                    let (done_sender, done_receiver) = std::sync::mpsc::sync_channel(1);
                    sender
                        .try_send(recovery::Connection::new(connection, Some(done_sender)))
                        .map_err(|_| "download is not accepting a connection")?;
                    let _ = done_receiver.recv();
                    return Ok(());
                }
                Err(("not_found", "transfer not found"))
            } else {
                Err(("invalid_request", "invalid transfer parameters"))
            }
        } else if request.operation == "download" {
            match serde_json::from_value::<ListEntries>(request.parameters) {
                Ok(parameters) => {
                    match validate_list_entries(permissions, &parameters, ListingKind::Download) {
                        Err(error) => Err(error),
                        Ok(())
                            if !download_negotiated
                                || (parameters.include_metadata
                                    && !download_metadata_negotiated)
                                || (parameters.directory && !directory_download_negotiated)
                                || (parameters.raw_archive && !raw_download_negotiated)
                                || (parameters.passwords.is_some()
                                    && !archive_passwords_negotiated) =>
                        {
                            Err(("unsupported", "download capabilities were not negotiated"))
                        }
                        Ok(()) => {
                            let mut passwords = operations::PasswordSet::default();
                            if let Some(manifest) = &parameters.passwords {
                                protocol::write_message(
                                    &mut connection,
                                    &response(
                                        request.id,
                                        Ok(serde_json::json!({"send_passwords": true})),
                                    ),
                                )?;
                                if manifest.default {
                                    let mut password = protocol::read_secret(&mut connection)?;
                                    passwords = operations::PasswordSet::new(Some(std::mem::take(
                                        &mut *password,
                                    )));
                                }
                                for commit in &manifest.commits {
                                    let id = operations::parse_commit_id(commit)
                                        .map_err(|error| error.to_string())?;
                                    let mut password = protocol::read_secret(&mut connection)?;
                                    passwords.insert_for_commit(id, std::mem::take(&mut *password));
                                }
                            }
                            match prepare_download(
                                state,
                                &username,
                                permissions,
                                &parameters,
                                &passwords,
                            ) {
                                Err(error) => Err(error),
                                Ok(PreparedDownload {
                                    archive: bytes,
                                    source: snapshot,
                                    raw,
                                    skipped_files,
                                    _slot,
                                }) => {
                                    let transfer = match state
                                        .transfers
                                        .register(&username, "download")
                                    {
                                        Ok(transfer) => transfer,
                                        Err(_) => {
                                            protocol::write_message(
                                                &mut connection,
                                                &response(
                                                    request.id,
                                                    Err(("resource_limit", "too many transfers")),
                                                ),
                                            )?;
                                            return Ok(());
                                        }
                                    };
                                    let mut transfer_response = serde_json::json!({"stream": "ZARREC01", "transfer_id": transfer.id});
                                    if raw {
                                        transfer_response["raw_archive"] = true.into();
                                        transfer_response["skipped_files"] = skipped_files.into();
                                    }
                                    protocol::write_message(
                                        &mut connection,
                                        &response(request.id, Ok(transfer_response)),
                                    )?;
                                    let first = recovery::Connection::new(connection, None);
                                    let mut stream = Some(first.clone());
                                    let mut last = first;
                                    operations::send_recoverable_stream(
                                        &mut std::io::Cursor::new(
                                            bytes.as_deref().unwrap_or(&snapshot),
                                        ),
                                        operations::StreamRecoveryOptions {
                                            max_reconnects: if resume_negotiated { 8 } else { 0 },
                                            reconnect_delay: Duration::ZERO,
                                        },
                                        || {
                                            let connection = match stream.take() {
                                                Some(connection) => connection,
                                                None => transfer
                                                    .receiver
                                                    .recv_timeout(state.timeout)
                                                    .map_err(|_| {
                                                        std::io::Error::new(
                                                            std::io::ErrorKind::TimedOut,
                                                            "download reconnect timed out",
                                                        )
                                                    })?,
                                            };
                                            last = connection.clone();
                                            Ok(connection)
                                        },
                                    )?;
                                    let unchanged = snapshot_from_source(
                                        state,
                                        &username,
                                        parameters.namespace,
                                        parameters.archive,
                                    )
                                    .is_ok_and(|current| current == snapshot);
                                    let result = if unchanged {
                                        Ok(serde_json::json!({"complete": true}))
                                    } else {
                                        Err(("conflict", "archive changed during download"))
                                    };
                                    protocol::write_message(
                                        &mut last,
                                        &response(request.id, result),
                                    )?;
                                    return Ok(());
                                }
                            }
                        }
                    }
                }
                Err(_) => Err(("invalid_request", "invalid download parameters")),
            }
        } else if request.operation == "list-entries" || request.operation == "read-metadata" {
            let kind = if request.operation == "read-metadata" {
                ListingKind::Metadata
            } else {
                ListingKind::Entries
            };
            match serde_json::from_value::<ListEntries>(request.parameters) {
                Ok(parameters) => match validate_list_entries(permissions, &parameters, kind) {
                    Err(error) => Err(error),
                    Ok(()) if parameters.passwords.is_some() && !archive_passwords_negotiated => {
                        Err(("unsupported", "archive passwords were not negotiated"))
                    }
                    Ok(()) => {
                        let mut passwords = operations::PasswordSet::default();
                        if let Some(manifest) = &parameters.passwords {
                            protocol::write_message(
                                &mut connection,
                                &response(
                                    request.id,
                                    Ok(serde_json::json!({"send_passwords": true})),
                                ),
                            )?;
                            if manifest.default {
                                let mut password = protocol::read_secret(&mut connection)?;
                                passwords = operations::PasswordSet::new(Some(std::mem::take(
                                    &mut *password,
                                )));
                            }
                            for commit in &manifest.commits {
                                let id = operations::parse_commit_id(commit)
                                    .map_err(|error| error.to_string())?;
                                let mut password = protocol::read_secret(&mut connection)?;
                                passwords.insert_for_commit(id, std::mem::take(&mut *password));
                            }
                        }
                        list_entries(state, &username, permissions, parameters, &passwords, kind)
                    }
                },
                Err(_) => Err(("invalid_request", "invalid entry listing parameters")),
            }
        } else if request.operation == "list-commits" {
            match serde_json::from_value::<ListCommits>(request.parameters) {
                Ok(parameters) => list_commits(state, &username, permissions, parameters),
                Err(_) => Err(("invalid_request", "invalid commit listing parameters")),
            }
        } else {
            Err(("unsupported", "operation is not supported"))
        };
        protocol::write_message(&mut connection, &response(request.id, result))?;
    }
}

fn run() -> Result<()> {
    let args = Args::parse();
    let mut config: Config = serde_json::from_slice(&fs::read(args.config)?)?;
    if args.data.is_some() {
        config.data = args.data;
    }
    if args.user_data.is_some() {
        config.user_data = args.user_data;
    }
    let (bind, state) = build_state(config)?;
    let _storage_lock = state
        .user_data
        .as_ref()
        .map(journal::lock_storage)
        .transpose()?;
    let listener = TcpListener::bind(bind)?;
    cleanup_staging(&state);
    let cleanup_state = Arc::downgrade(&state);
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(STAGING_CLEANUP_INTERVAL);
            let Some(state) = cleanup_state.upgrade() else {
                break;
            };
            cleanup_staging(&state);
        }
    });
    for incoming in listener.incoming() {
        let socket = match incoming {
            Ok(socket) => socket,
            Err(_) => continue,
        };
        let acquired = state
            .connections
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |count| {
                if state.max_connections != 0 && count >= state.max_connections {
                    None
                } else {
                    count.checked_add(1)
                }
            })
            .is_ok();
        if !acquired {
            continue;
        }
        let state = Arc::clone(&state);
        std::thread::spawn(move || {
            let _slot = ConnectionSlot(Arc::clone(&state));
            if handle(socket, &state).is_err() {
                eprintln!("connection failed");
            }
        });
    }
    Ok(())
}

fn cleanup_staging(state: &State) {
    let Some(root) = &state.user_data else { return };
    let Ok(_guard) = state.mutations.try_lock() else {
        return;
    };
    if archives::cleanup_user_staging(root).is_err() {
        eprintln!("staging cleanup failed");
    }
}

fn main() {
    if let Err(error) = run() {
        eprintln!("zarserver: {error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upload_limit_uses_configured_transfer_size() {
        let mut upload = LimitedUpload(Vec::new(), 3);
        assert!(upload.write_all(b"123").is_ok());
        assert!(upload.write_all(b"4").is_err());
    }

    #[test]
    fn raw_download_respects_permissions_and_file_filters() {
        let temp = tempfile::tempdir().unwrap();
        let archive = temp.path().join("public.zar");
        let first = temp.path().join("one.txt");
        let second = temp.path().join("two.log");
        fs::write(&first, b"first").unwrap();
        fs::write(&second, b"second").unwrap();
        operations::create_archive(archive.to_str().unwrap(), &[first]).unwrap();
        operations::add_archive(archive.to_str().unwrap(), &[second]).unwrap();
        let original = fs::read(&archive).unwrap();
        let cert = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
        let cert_path = temp.path().join("cert.pem");
        let key_path = temp.path().join("key.pem");
        fs::write(&cert_path, cert.cert.pem()).unwrap();
        fs::write(&key_path, cert.signing_key.serialize_pem()).unwrap();
        let (_, state) = build_state(Config {
            name: "test".into(),
            bind: "127.0.0.1:0".into(),
            tls_cert: cert_path,
            tls_key: key_path,
            data: Some(archive),
            user_data: None,
            users: vec![User {
                username: "user".into(),
                password_hash: auth::hash_password(b"password").unwrap(),
                permissions: Permissions::default(),
            }],
            requests_per_minute: 0,
            max_connections: 0,
            timeout_seconds: 30,
            login_attempts: 50,
            login_interval_seconds: 60,
            max_transfer_bytes: DEFAULT_MAX_TRANSFER_BYTES,
        })
        .unwrap();
        let mut request: ListEntries = serde_json::from_value(serde_json::json!({
            "namespace": "public", "raw_archive": true
        }))
        .unwrap();
        let authorized = Permissions {
            read: true,
            read_metadata: true,
            ..Permissions::default()
        };
        let passwords = operations::PasswordSet::default();
        let result = prepare_download(&state, "user", &authorized, &request, &passwords).unwrap();
        assert!(result.raw);
        assert!(result.archive.is_none());
        assert_eq!(result.source, original);
        drop(result);

        request.from = Some("00000002".into());
        let result = prepare_download(&state, "user", &authorized, &request, &passwords).unwrap();
        assert!(result.raw);
        let ids = operations::list_commit_ids_from_reader_with_limits(
            &mut std::io::Cursor::new(result.archive.as_ref().unwrap()),
            zarlib::CommitValidationLimits::default(),
            512,
        )
        .unwrap();
        assert_eq!(ids, vec![2_u32.to_le_bytes()]);
        drop(result);

        request.from = None;
        request.patterns.push("*.txt".into());
        let result = prepare_download(&state, "user", &authorized, &request, &passwords).unwrap();
        assert!(!result.raw);
        drop(result);
        request.patterns.clear();
        let restricted = Permissions {
            read: true,
            ..Permissions::default()
        };
        let result = prepare_download(&state, "user", &restricted, &request, &passwords).unwrap();
        assert!(!result.raw);
    }

    #[test]
    fn upload_reconstruction_preserves_special_entries_without_metadata() {
        let link_path = zarlib::ArchivePath::new("link").unwrap();
        let pipe_path = zarlib::ArchivePath::new("pipe").unwrap();
        let changes = [
            zarlib::TocChange::PutSymlink {
                path: link_path.clone(),
                target: "file".into(),
            },
            zarlib::TocChange::PutNamedPipe {
                path: pipe_path.clone(),
            },
        ];
        let metadata = [zarlib::EntryMetadata {
            path: link_path.clone(),
            platform: "test".into(),
            owner: Some(12),
            owner_name: Some("alice".to_owned()),
            group: None,
            group_name: None,
            permissions: None,
            modified_unix_millis: None,
            created_unix_millis: None,
            accessed_unix_millis: None,
        }];
        let mut archive = std::io::Cursor::new(Vec::new());
        operations::create_archive_from_readers_with_entries(
            &mut archive,
            &mut [],
            &changes,
            &metadata,
            operations::EncodingOptions::default(),
            None,
        )
        .unwrap();
        for password in [None, Some(b"secret".as_slice())] {
            let rebuilt = validate_upload(
                archive.get_ref().clone(),
                false,
                password,
                DEFAULT_MAX_TRANSFER_BYTES,
            )
            .unwrap();
            let passwords = operations::PasswordSet::new(password.map(<[u8]>::to_vec));
            let limits = operations::ArchiveListingLimits {
                validation: zarlib::CommitValidationLimits::default(),
                max_commits: 1,
                max_total_header_size: 4 * 1024 * 1024,
            };
            let toc = operations::list_archive_reader_with_selection_and_limits(
                &mut std::io::Cursor::new(&rebuilt),
                operations::CommitSelection::default(),
                &passwords,
                limits,
            )
            .unwrap();
            assert_eq!(
                toc.get(&link_path),
                Some(&TocEntry::Symlink {
                    target: "file".into()
                })
            );
            assert_eq!(toc.get(&pipe_path), Some(&TocEntry::NamedPipe));
            if password.is_none() {
                let offset = u64::from_le_bytes(rebuilt[4..12].try_into().unwrap());
                let mut reader = std::io::Cursor::new(&rebuilt);
                reader.set_position(offset);
                let frame = zarlib::HeaderFrame::read_from(&mut reader, 4 * 1024 * 1024).unwrap();
                let header =
                    zarlib::LogicalHeader::decode(&frame.uncompressed(4 * 1024 * 1024).unwrap())
                        .unwrap();
                assert!(header.entry_metadata.is_empty());
            }
        }
    }

    #[test]
    fn authenticated_upload_validates_and_persists_status() {
        let temp = tempfile::tempdir().unwrap();
        let user_root = temp.path().join("users");
        fs::create_dir(&user_root).unwrap();
        let cert = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
        let cert_path = temp.path().join("cert.pem");
        let key_path = temp.path().join("key.pem");
        fs::write(&cert_path, cert.cert.pem()).unwrap();
        fs::write(&key_path, cert.signing_key.serialize_pem()).unwrap();
        let hash = auth::hash_password(b"password").unwrap();
        let config = || Config {
            name: "upload test".into(),
            bind: "127.0.0.1:0".into(),
            tls_cert: cert_path.clone(),
            tls_key: key_path.clone(),
            data: None,
            user_data: Some(user_root.clone()),
            users: vec![
                User {
                    username: "alice".into(),
                    password_hash: hash.clone(),
                    permissions: Permissions {
                        read: true,
                        read_metadata: true,
                        write: true,
                        write_metadata: true,
                        ..Permissions::default()
                    },
                },
                User {
                    username: "bob".into(),
                    password_hash: hash.clone(),
                    permissions: Permissions {
                        write: true,
                        ..Permissions::default()
                    },
                },
                User {
                    username: "charlie".into(),
                    password_hash: hash.clone(),
                    permissions: Permissions {
                        read: true,
                        ..Permissions::default()
                    },
                },
            ],
            requests_per_minute: 0,
            max_connections: 0,
            timeout_seconds: 30,
            login_attempts: 50,
            login_interval_seconds: 60,
            max_transfer_bytes: DEFAULT_MAX_TRANSFER_BYTES,
        };
        let (_, state) = build_state(config()).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server_state = Arc::clone(&state);
        let client_binary = std::env::var_os("ZARCLIENT_TEST_BIN");
        let client_tested = client_binary.is_some();
        let connection_count = if client_binary.is_some() { 57 } else { 30 };
        let worker = std::thread::spawn(move || {
            let mut workers = Vec::new();
            for _ in 0..connection_count {
                let (socket, _) = listener.accept().unwrap();
                let state = Arc::clone(&server_state);
                workers.push(std::thread::spawn(move || handle(socket, &state).unwrap()));
            }
            for worker in workers {
                worker.join().unwrap();
            }
        });
        let mut contents = std::io::Cursor::new(b"hello upload".as_slice());
        let mut archive = std::io::Cursor::new(Vec::new());
        operations::create_archive_from_readers(
            &mut archive,
            &mut [operations::StreamInput {
                path: "hello.txt",
                reader: &mut contents,
            }],
            operations::EncodingOptions::default(),
            None,
        )
        .unwrap();
        let archive = archive.into_inner();
        let encrypted = validate_upload(
            archive.clone(),
            false,
            Some(b"new archive password"),
            DEFAULT_MAX_TRANSFER_BYTES,
        )
        .unwrap();
        let limits = operations::ArchiveListingLimits {
            validation: zarlib::CommitValidationLimits::default(),
            max_commits: 1,
            max_total_header_size: 4 * 1024 * 1024,
        };
        let extract = |passwords: &operations::PasswordSet| {
            operations::extract_archive_reader_to_memory_with_limits(
                &mut std::io::Cursor::new(&encrypted),
                operations::CommitSelection::default(),
                passwords,
                &operations::FilterSet::default(),
                limits,
                1024,
            )
        };
        assert!(extract(&operations::PasswordSet::default()).is_err());
        assert!(extract(&operations::PasswordSet::new(Some(b"wrong".to_vec()))).is_err());
        assert_eq!(
            extract(&operations::PasswordSet::new(Some(
                b"new archive password".to_vec()
            )))
            .unwrap()["hello.txt"],
            b"hello upload"
        );
        let encrypted_metadata = validate_upload(
            archive.clone(),
            true,
            Some(b"password"),
            DEFAULT_MAX_TRANSFER_BYTES,
        )
        .unwrap();
        let files = operations::extract_archive_reader_to_memory_with_limits(
            &mut std::io::Cursor::new(encrypted_metadata),
            operations::CommitSelection::default(),
            &operations::PasswordSet::new(Some(b"password".to_vec())),
            &operations::FilterSet::default(),
            limits,
            1024,
        )
        .unwrap();
        assert_eq!(files["hello.txt"], b"hello upload");
        let send = |username: &str,
                    name: &str,
                    operation_id: &str,
                    bytes: &[u8],
                    metadata: bool| {
            let socket = TcpStream::connect(address).unwrap();
            let tls_config = tls::client_config(&cert_path).unwrap();
            let mut connection = tls::client(socket, tls_config, "localhost").unwrap();
            auth::authenticate_client(&mut connection, username, b"password").unwrap();
            let hello = protocol::Request {
                version: protocol::VERSION,
                id: 1,
                operation: "hello".into(),
                parameters: serde_json::json!({"capabilities": ["upload-archive", "block-stream-v1", "upload-commit-details-v1", "encrypted-upload-v1"]}),
            };
            protocol::write_message(&mut connection, &hello).unwrap();
            assert!(
                protocol::read_message::<protocol::Response>(&mut connection)
                    .unwrap()
                    .error
                    .is_none()
            );
            let mut parameters = serde_json::json!({"namespace": "user", "archive": name, "operation_id": operation_id, "include_metadata": metadata});
            if name == "clean.zar" {
                parameters["commit_name"] = "first_upload".into();
                parameters["commit_description"] = "initial contents".into();
            } else if name == "invalid-details.zar" {
                parameters["commit_name"] = "invalid name".into();
            } else if name == "encrypted.zar" {
                parameters["encrypt"] = true.into();
                parameters["commit_name"] = "encrypted_upload".into();
            }
            let request = protocol::Request {
                version: protocol::VERSION,
                id: 2,
                operation: "upload-archive".into(),
                parameters,
            };
            protocol::write_message(&mut connection, &request).unwrap();
            let mut ready = protocol::read_message::<protocol::Response>(&mut connection).unwrap();
            if ready.error.is_some() {
                return ready;
            }
            if name == "encrypted.zar" {
                assert_eq!(ready.result.unwrap()["send_new_password"], true);
                protocol::write_secret(&mut connection, b"new archive password").unwrap();
                ready = protocol::read_message::<protocol::Response>(&mut connection).unwrap();
                assert!(ready.error.is_none());
            }
            let mut shared = recovery::Connection::new(connection, None);
            operations::send_recoverable_stream(
                &mut std::io::Cursor::new(bytes),
                operations::StreamRecoveryOptions {
                    max_reconnects: 0,
                    reconnect_delay: Duration::ZERO,
                },
                || Ok(shared.clone()),
            )
            .unwrap();
            protocol::read_message::<protocol::Response>(&mut shared).unwrap()
        };
        let id = "11111111111111111111111111111111";
        let response = send("alice", "good.zar", id, &archive, true);
        assert!(
            response.error.is_none(),
            "upload failed: {:?}",
            response.error
        );
        assert_eq!(response.result.unwrap()["status"], "committed");
        assert_eq!(
            send(
                "alice",
                "bad.zar",
                "22222222222222222222222222222222",
                b"invalid",
                true
            )
            .error
            .unwrap()
            .code,
            "invalid_archive"
        );
        assert_eq!(
            send(
                "bob",
                "denied.zar",
                "55555555555555555555555555555555",
                &archive,
                true
            )
            .error
            .unwrap()
            .code,
            "unauthorized"
        );
        assert_eq!(
            send(
                "bob",
                "clean.zar",
                "66666666666666666666666666666666",
                &archive,
                false
            )
            .result
            .unwrap()["status"],
            "committed"
        );
        assert!(user_root.join("user_bob/clean.zar").exists());
        let info = operations::info_archive_with_passwords(
            user_root.join("user_bob/clean.zar").to_str().unwrap(),
            false,
            &operations::PasswordSet::default(),
        )
        .unwrap();
        assert_eq!(info[0].name.as_deref(), Some("first_upload"));
        assert_eq!(info[0].description.as_deref(), Some("initial contents"));
        assert_eq!(
            send(
                "alice",
                "invalid-details.zar",
                "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
                &archive,
                false
            )
            .error
            .unwrap()
            .code,
            "invalid_request"
        );
        assert!(!user_root.join("user_alice/invalid-details.zar").exists());
        assert_eq!(
            send(
                "alice",
                "encrypted.zar",
                "cccccccccccccccccccccccccccccccc",
                &archive,
                false
            )
            .result
            .unwrap()["status"],
            "committed"
        );
        let encrypted_path = user_root.join("user_alice/encrypted.zar");
        let encrypted_info = operations::info_archive_with_passwords(
            encrypted_path.to_str().unwrap(),
            false,
            &operations::PasswordSet::new(Some(b"new archive password".to_vec())),
        )
        .unwrap();
        assert_eq!(encrypted_info[0].name.as_deref(), Some("encrypted_upload"));
        let encrypted_bytes = fs::read(encrypted_path).unwrap();
        let files = operations::extract_archive_reader_to_memory_with_limits(
            &mut std::io::Cursor::new(encrypted_bytes),
            operations::CommitSelection::default(),
            &operations::PasswordSet::new(Some(b"new archive password".to_vec())),
            &operations::FilterSet::default(),
            limits,
            1024,
        )
        .unwrap();
        assert_eq!(files["hello.txt"], b"hello upload");
        if let Some(binary) = client_binary {
            let source = temp.path().join("source.zar");
            let password_file = temp.path().join("password");
            let client_config = temp.path().join("client.json");
            fs::write(&source, &archive).unwrap();
            fs::write(&password_file, b"password").unwrap();
            fs::write(&client_config, serde_json::to_vec(&serde_json::json!({"address": address.to_string(), "tls_ca": cert_path, "tls_server_name": "localhost", "username": "alice", "password_file": password_file, "retry_count": 0})).unwrap()).unwrap();
            let result = std::process::Command::new(&binary)
                .arg("--config")
                .arg(&client_config)
                .args([
                    "upload-archive",
                    "--namespace",
                    "user",
                    "--archive",
                    "client.zar",
                    "--operation-id",
                    "33333333333333333333333333333333",
                    "--include-metadata",
                    "--source",
                ])
                .arg(&source)
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            assert_eq!(
                fs::read(user_root.join("user_alice/client.zar")).unwrap(),
                archive
            );
            let folder = temp.path().join("folder");
            fs::create_dir(&folder).unwrap();
            fs::write(folder.join("input.txt"), b"folder data").unwrap();
            let result = std::process::Command::new(&binary)
                .arg("--config")
                .arg(&client_config)
                .args([
                    "upload",
                    "--namespace",
                    "user",
                    "--archive",
                    "folder.zar",
                    "--operation-id",
                    "77777777777777777777777777777777",
                    "--commit-name",
                    "folder_initial",
                    "--commit-description",
                    "first version",
                    "--source",
                ])
                .arg(&folder)
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            let folder_archive = fs::read(user_root.join("user_alice/folder.zar")).unwrap();
            let files = operations::extract_archive_reader_to_memory_with_limits(
                &mut std::io::Cursor::new(&folder_archive),
                operations::CommitSelection::default(),
                &operations::PasswordSet::default(),
                &operations::FilterSet::default(),
                operations::ArchiveListingLimits {
                    validation: zarlib::CommitValidationLimits::default(),
                    max_commits: 1,
                    max_total_header_size: 4 * 1024 * 1024,
                },
                1024,
            )
            .unwrap();
            assert_eq!(files["input.txt"], b"folder data");
            let download_dir = temp.path().join("downloaded");
            fs::create_dir(&download_dir).unwrap();
            let result = std::process::Command::new(&binary)
                .arg("--config")
                .arg(&client_config)
                .args([
                    "download",
                    "--namespace",
                    "user",
                    "--archive",
                    "folder.zar",
                    "--directory",
                    "--destination",
                ])
                .arg(&download_dir)
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            assert_eq!(
                fs::read(download_dir.join("input.txt")).unwrap(),
                b"folder data"
            );
            let append_target = temp.path().join("local-append.zar");
            fs::write(&append_target, &archive).unwrap();
            let result = std::process::Command::new(&binary)
                .arg("--config")
                .arg(&client_config)
                .args([
                    "download",
                    "--namespace",
                    "user",
                    "--archive",
                    "folder.zar",
                    "--new-commit-name",
                    "appended",
                    "--destination",
                ])
                .arg(&append_target)
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            let info = operations::info_archive_with_passwords(
                append_target.to_str().unwrap(),
                false,
                &operations::PasswordSet::default(),
            )
            .unwrap();
            assert_eq!(info.len(), 2);
            assert_eq!(info[1].name.as_deref(), Some("appended"));
            let new_password = temp.path().join("new-archive-password");
            fs::write(&new_password, b"client archive password").unwrap();
            let metadata_folder = temp.path().join("metadata-folder");
            fs::create_dir(&metadata_folder).unwrap();
            fs::create_dir(metadata_folder.join("empty")).unwrap();
            fs::write(metadata_folder.join("file.txt"), b"folder metadata").unwrap();
            #[cfg(windows)]
            fs::write(
                format!(r"\\?\{}", metadata_folder.join("aux.h").display()),
                b"reserved filename",
            )
            .unwrap();
            #[cfg(unix)]
            let link_result = std::os::unix::fs::symlink("file.txt", metadata_folder.join("link"));
            #[cfg(windows)]
            let link_result =
                std::os::windows::fs::symlink_file("file.txt", metadata_folder.join("link"));
            #[cfg(any(unix, windows))]
            let link_supported = match link_result {
                Ok(()) => true,
                Err(error)
                    if cfg!(windows)
                        && (error.kind() == std::io::ErrorKind::PermissionDenied
                            || error.raw_os_error() == Some(1314)) =>
                {
                    false
                }
                Err(error) => panic!("cannot create fixture link: {error}"),
            };
            #[cfg(not(any(unix, windows)))]
            let link_supported = false;
            let result = std::process::Command::new(&binary)
                .arg("--config")
                .arg(&client_config)
                .args([
                    "upload",
                    "--namespace",
                    "user",
                    "--archive",
                    "folder-no-metadata.zar",
                    "--operation-id",
                    "fafafafafafafafafafafafafafafafa",
                    "--source",
                ])
                .arg(&metadata_folder)
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            let without_metadata =
                fs::read(user_root.join("user_alice/folder-no-metadata.zar")).unwrap();
            let toc = operations::list_archive_reader_with_selection_and_limits(
                &mut std::io::Cursor::new(&without_metadata),
                operations::CommitSelection::default(),
                &operations::PasswordSet::default(),
                limits,
            )
            .unwrap();
            assert_eq!(
                toc.get(&zarlib::ArchivePath::new("empty").unwrap()),
                Some(&zarlib::TocEntry::Directory)
            );
            #[cfg(windows)]
            assert!(matches!(
                toc.get(&zarlib::ArchivePath::new("aux.h").unwrap()),
                Some(TocEntry::File(_))
            ));
            if link_supported {
                assert_eq!(
                    toc.get(&zarlib::ArchivePath::new("link").unwrap()),
                    Some(&TocEntry::Symlink {
                        target: "file.txt".into()
                    })
                );
            }
            let folder_archive_download = temp.path().join("folder-download.zar");
            let result = std::process::Command::new(&binary)
                .arg("--config")
                .arg(&client_config)
                .args([
                    "download",
                    "--namespace",
                    "user",
                    "--archive",
                    "folder-no-metadata.zar",
                    "--destination",
                ])
                .arg(&folder_archive_download)
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            let downloaded = fs::read(&folder_archive_download).unwrap();
            let downloaded_toc = operations::list_archive_reader_with_selection_and_limits(
                &mut std::io::Cursor::new(downloaded),
                operations::CommitSelection::default(),
                &operations::PasswordSet::default(),
                limits,
            )
            .unwrap();
            assert_eq!(
                downloaded_toc.get(&zarlib::ArchivePath::new("empty").unwrap()),
                Some(&zarlib::TocEntry::Directory)
            );
            if link_supported {
                assert_eq!(
                    downloaded_toc.get(&zarlib::ArchivePath::new("link").unwrap()),
                    Some(&TocEntry::Symlink {
                        target: "file.txt".into()
                    })
                );
            }
            {
                use std::io::{Seek, SeekFrom};
                let offset = u64::from_le_bytes(without_metadata[4..12].try_into().unwrap());
                let mut reader = std::io::Cursor::new(without_metadata);
                reader.seek(SeekFrom::Start(offset)).unwrap();
                let frame = zarlib::HeaderFrame::read_from(&mut reader, 4 * 1024 * 1024).unwrap();
                let header =
                    zarlib::LogicalHeader::decode(&frame.uncompressed(4 * 1024 * 1024).unwrap())
                        .unwrap();
                assert!(header.entry_metadata.is_empty());
            }
            let result = std::process::Command::new(&binary)
                .arg("--config")
                .arg(&client_config)
                .args([
                    "upload",
                    "--namespace",
                    "user",
                    "--archive",
                    "folder-metadata.zar",
                    "--operation-id",
                    "f9f9f9f9f9f9f9f9f9f9f9f9f9f9f9f9",
                    "--include-metadata",
                    "--new-commit-password-file",
                ])
                .arg(&new_password)
                .arg("--source")
                .arg(&metadata_folder)
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            let encrypted_folder =
                fs::read(user_root.join("user_alice/folder-metadata.zar")).unwrap();
            let mut file_data = std::io::Cursor::new(b"folder metadata".to_vec());
            #[cfg(windows)]
            let mut reserved_data = std::io::Cursor::new(b"reserved filename".to_vec());
            let mut inputs = vec![operations::StreamInput {
                path: "file.txt",
                reader: &mut file_data,
            }];
            #[cfg(windows)]
            inputs.push(operations::StreamInput {
                path: "aux.h",
                reader: &mut reserved_data,
            });
            let mut target = std::io::Cursor::new(Vec::new());
            operations::create_archive_from_readers(
                &mut target,
                &mut inputs,
                operations::EncodingOptions::default(),
                None,
            )
            .unwrap();
            let materialized = operations::apply_selected_view_to_archive_from_reader_with_limits(
                &mut std::io::Cursor::new(encrypted_folder),
                operations::CommitSelection::default(),
                &operations::PasswordSet::new(Some(b"client archive password".to_vec())),
                &operations::FilterSet::default(),
                target.get_ref(),
                operations::MaterializedArchiveOptions {
                    include_metadata: true,
                    include_special_entries: true,
                },
                limits,
                32 * 1024 * 1024,
            )
            .unwrap();
            {
                use std::io::{Seek, SeekFrom};
                let offset = u64::from_le_bytes(materialized[4..12].try_into().unwrap());
                let mut reader = std::io::Cursor::new(materialized);
                reader.seek(SeekFrom::Start(offset)).unwrap();
                let frame = zarlib::HeaderFrame::read_from(&mut reader, 4 * 1024 * 1024).unwrap();
                let header =
                    zarlib::LogicalHeader::decode(&frame.uncompressed(4 * 1024 * 1024).unwrap())
                        .unwrap();
                assert!(
                    header
                        .entry_metadata
                        .iter()
                        .any(|entry| entry.path.as_str() == "file.txt"
                            && entry.modified_unix_millis.is_some())
                );
                assert!(
                    header
                        .entry_metadata
                        .iter()
                        .any(|entry| entry.path.as_str() == "empty" && entry.permissions.is_some())
                );
                if link_supported {
                    assert!(
                        header
                            .entry_metadata
                            .iter()
                            .any(|entry| entry.path.as_str() == "link")
                    );
                }
            }
            let metadata_folder_download = temp.path().join("metadata-folder-download");
            fs::create_dir(&metadata_folder_download).unwrap();
            let result = std::process::Command::new(&binary)
                .arg("--config")
                .arg(&client_config)
                .args([
                    "download",
                    "--namespace",
                    "user",
                    "--archive",
                    "folder-metadata.zar",
                    "--archive-password-file",
                ])
                .arg(&new_password)
                .args(["--directory", "--destination"])
                .arg(&metadata_folder_download)
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            assert!(metadata_folder_download.join("empty").is_dir());
            assert_eq!(
                fs::read(metadata_folder_download.join("file.txt")).unwrap(),
                b"folder metadata"
            );
            if link_supported {
                assert_eq!(
                    fs::read(metadata_folder_download.join("link")).unwrap(),
                    b"folder metadata"
                );
            }
            let metadata_source = temp.path().join("metadata-source.zar");
            {
                use std::io::{Seek, SeekFrom};
                let mut source = std::io::Cursor::new(archive.clone());
                let offset = u64::from_le_bytes(source.get_ref()[4..12].try_into().unwrap());
                source.seek(SeekFrom::Start(offset)).unwrap();
                let frame = zarlib::HeaderFrame::read_from(&mut source, 4 * 1024 * 1024).unwrap();
                let mut logical =
                    zarlib::LogicalHeader::decode(&frame.uncompressed(4 * 1024 * 1024).unwrap())
                        .unwrap();
                logical.metadata.insert(
                    "classification".into(),
                    zarlib::MetadataType::String("private".into()),
                );
                logical.entry_metadata.push(zarlib::EntryMetadata {
                    path: zarlib::ArchivePath::new("hello.txt").unwrap(),
                    platform: "test".into(),
                    owner: Some(12),
                    owner_name: Some("alice".to_owned()),
                    group: None,
                    group_name: None,
                    permissions: Some(0o600),
                    modified_unix_millis: Some(42),
                    created_unix_millis: None,
                    accessed_unix_millis: None,
                });
                let make_frame = |size| {
                    zarlib::HeaderFrame::from_uncompressed(
                        zarlib::CommitHeader::new(
                            frame.commit_header.flags,
                            frame.commit_header.commit_id,
                            frame.commit_header.data_section_size,
                            size,
                        )
                        .unwrap(),
                        &logical.encode().unwrap(),
                        frame.encryption_descriptor.clone(),
                        3,
                    )
                    .unwrap()
                };
                let rewritten =
                    make_frame(u32::try_from(make_frame(0).encoded_size().unwrap()).unwrap());
                source.seek(SeekFrom::Start(offset)).unwrap();
                rewritten.write_to(&mut source).unwrap();
                source.write_all(&offset.to_le_bytes()).unwrap();
                let size = source.position() as usize;
                source.get_mut().truncate(size);
                fs::write(&metadata_source, source.into_inner()).unwrap();
            }
            fs::write(
                user_root.join("user_alice/plain-target.zar"),
                &folder_archive,
            )
            .unwrap();
            let result = std::process::Command::new(&binary)
                .arg("--config")
                .arg(&client_config)
                .args([
                    "upload",
                    "--namespace",
                    "user",
                    "--archive",
                    "plain-target.zar",
                    "--operation-id",
                    "f8f8f8f8f8f8f8f8f8f8f8f8f8f8f8f8",
                    "--append",
                    "--new-commit-password-file",
                ])
                .arg(&new_password)
                .arg("--source")
                .arg(&metadata_source)
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            let appended = fs::read(user_root.join("user_alice/plain-target.zar")).unwrap();
            let files = operations::extract_archive_reader_to_memory_with_limits(
                &mut std::io::Cursor::new(appended),
                operations::CommitSelection::default(),
                &operations::PasswordSet::new(Some(b"client archive password".to_vec())),
                &operations::FilterSet::default(),
                operations::ArchiveListingLimits {
                    max_commits: 2,
                    ..limits
                },
                1024,
            )
            .unwrap();
            assert_eq!(files["input.txt"], b"folder data");
            assert_eq!(files["hello.txt"], b"hello upload");
            let result = std::process::Command::new(&binary)
                .arg("--config")
                .arg(&client_config)
                .args([
                    "upload",
                    "--namespace",
                    "user",
                    "--archive",
                    "metadata-encrypted.zar",
                    "--operation-id",
                    "f1f1f1f1f1f1f1f1f1f1f1f1f1f1f1f1",
                    "--include-metadata",
                    "--new-commit-password-file",
                ])
                .arg(&new_password)
                .arg("--source")
                .arg(&metadata_source)
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            let append_password = temp.path().join("append-password");
            fs::write(&append_password, b"different new password").unwrap();
            let metadata_download = temp.path().join("metadata-download.zar");
            let result = std::process::Command::new(&binary)
                .arg("--config")
                .arg(&client_config)
                .args([
                    "download",
                    "--namespace",
                    "user",
                    "--archive",
                    "metadata-encrypted.zar",
                    "--include-metadata",
                    "--archive-password-file",
                ])
                .arg(&new_password)
                .arg("--new-commit-password-file")
                .arg(&append_password)
                .arg("--destination")
                .arg(&metadata_download)
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            let downloaded = fs::read(&metadata_download).unwrap();
            let metadata = operations::read_selected_custom_metadata_from_reader_with_limits(
                &mut std::io::Cursor::new(&downloaded),
                operations::CommitSelection::default(),
                &operations::PasswordSet::new(Some(b"different new password".to_vec())),
                limits,
            )
            .unwrap();
            assert_eq!(
                metadata.get("classification"),
                Some(&zarlib::MetadataType::String("private".into()))
            );
            {
                use std::io::{Seek, SeekFrom};
                let offset = u64::from_le_bytes(downloaded[4..12].try_into().unwrap());
                let mut reader = std::io::Cursor::new(&downloaded);
                reader.seek(SeekFrom::Start(offset)).unwrap();
                let frame = zarlib::HeaderFrame::read_from(&mut reader, 4 * 1024 * 1024).unwrap();
                let (descriptor, _) =
                    zarlib::EncryptionDescriptor::decode(&frame.encryption_descriptor).unwrap();
                let zarlib::EncryptionDescriptor::Password { key_wrap, .. } = descriptor else {
                    panic!("expected encrypted header")
                };
                let key = zarlib::unwrap_dek_with_password_zeroizing(
                    b"different new password",
                    &key_wrap,
                )
                .unwrap();
                let header = zarlib::LogicalHeader::decode(
                    &frame.uncompressed_encrypted(&key, 4 * 1024 * 1024).unwrap(),
                )
                .unwrap();
                assert_eq!(header.entry_metadata.len(), 1);
                assert_eq!(header.entry_metadata[0].permissions, Some(0o600));
            }
            let plain_download = temp.path().join("without-metadata.zar");
            let result = std::process::Command::new(&binary)
                .arg("--config")
                .arg(&client_config)
                .args([
                    "download",
                    "--namespace",
                    "user",
                    "--archive",
                    "metadata-encrypted.zar",
                    "--archive-password-file",
                ])
                .arg(&new_password)
                .arg("--destination")
                .arg(&plain_download)
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            let plain_download = fs::read(plain_download).unwrap();
            assert_eq!(
                plain_download,
                fs::read(user_root.join("user_alice/metadata-encrypted.zar")).unwrap()
            );
            let metadata = operations::read_selected_custom_metadata_from_reader_with_limits(
                &mut std::io::Cursor::new(plain_download),
                operations::CommitSelection::default(),
                &operations::PasswordSet::new(Some(b"client archive password".to_vec())),
                limits,
            )
            .unwrap();
            assert_eq!(
                metadata.get("classification"),
                Some(&zarlib::MetadataType::String("private".into()))
            );
            {
                use std::io::{Seek, SeekFrom};
                let mut special = std::io::Cursor::new(fs::read(&metadata_source).unwrap());
                let offset = u64::from_le_bytes(special.get_ref()[4..12].try_into().unwrap());
                special.seek(SeekFrom::Start(offset)).unwrap();
                let frame = zarlib::HeaderFrame::read_from(&mut special, 4 * 1024 * 1024).unwrap();
                let mut logical =
                    zarlib::LogicalHeader::decode(&frame.uncompressed(4 * 1024 * 1024).unwrap())
                        .unwrap();
                logical.changes.extend([
                    zarlib::TocChange::PutDirectory {
                        path: zarlib::ArchivePath::new("empty").unwrap(),
                    },
                    zarlib::TocChange::PutSymlink {
                        path: zarlib::ArchivePath::new("link").unwrap(),
                        target: "hello.txt".into(),
                    },
                    zarlib::TocChange::PutNamedPipe {
                        path: zarlib::ArchivePath::new("pipe").unwrap(),
                    },
                ]);
                let make_frame = |size| {
                    zarlib::HeaderFrame::from_uncompressed(
                        zarlib::CommitHeader::new(
                            frame.commit_header.flags,
                            frame.commit_header.commit_id,
                            frame.commit_header.data_section_size,
                            size,
                        )
                        .unwrap(),
                        &logical.encode().unwrap(),
                        frame.encryption_descriptor.clone(),
                        3,
                    )
                    .unwrap()
                };
                let rewritten =
                    make_frame(u32::try_from(make_frame(0).encoded_size().unwrap()).unwrap());
                special.seek(SeekFrom::Start(offset)).unwrap();
                rewritten.write_to(&mut special).unwrap();
                special.write_all(&offset.to_le_bytes()).unwrap();
                let size = special.position() as usize;
                special.get_mut().truncate(size);
                fs::write(
                    user_root.join("user_alice/special.zar"),
                    special.into_inner(),
                )
                .unwrap();
            }
            let special_directory = temp.path().join("special-download");
            fs::create_dir(&special_directory).unwrap();
            let result = std::process::Command::new(&binary)
                .arg("--config")
                .arg(&client_config)
                .args([
                    "download",
                    "--namespace",
                    "user",
                    "--archive",
                    "special.zar",
                    "--directory",
                    "--destination",
                ])
                .arg(&special_directory)
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            assert!(special_directory.join("empty").is_dir());
            assert_eq!(
                fs::read(special_directory.join("link")).unwrap(),
                b"hello upload"
            );
            assert!(!special_directory.join("pipe").exists());
            assert!(
                String::from_utf8_lossy(&result.stderr)
                    .contains("skipping unsupported special entry")
            );
            let stored = fs::read(user_root.join("user_alice/metadata-encrypted.zar")).unwrap();
            let passwords = operations::PasswordSet::new(Some(b"client archive password".to_vec()));
            let files = operations::extract_archive_reader_to_memory_with_limits(
                &mut std::io::Cursor::new(stored),
                operations::CommitSelection::default(),
                &passwords,
                &operations::FilterSet::default(),
                limits,
                1024,
            )
            .unwrap();
            assert_eq!(files["hello.txt"], b"hello upload");
            let result = std::process::Command::new(&binary)
                .arg("--config")
                .arg(&client_config)
                .args([
                    "upload",
                    "--namespace",
                    "user",
                    "--archive",
                    "metadata-encrypted.zar",
                    "--operation-id",
                    "f2f2f2f2f2f2f2f2f2f2f2f2f2f2f2f2",
                    "--append",
                    "--archive-password-file",
                ])
                .arg(&new_password)
                .arg("--new-commit-password-file")
                .arg(&append_password)
                .arg("--source")
                .arg(&folder)
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            let stored = fs::read(user_root.join("user_alice/metadata-encrypted.zar")).unwrap();
            let mut passwords =
                operations::PasswordSet::new(Some(b"client archive password".to_vec()));
            passwords.insert_for_commit(2_u32.to_le_bytes(), b"different new password".to_vec());
            let files = operations::extract_archive_reader_to_memory_with_limits(
                &mut std::io::Cursor::new(stored),
                operations::CommitSelection::default(),
                &passwords,
                &operations::FilterSet::default(),
                operations::ArchiveListingLimits {
                    max_commits: 2,
                    ..limits
                },
                1024,
            )
            .unwrap();
            assert_eq!(files["hello.txt"], b"hello upload");
            assert_eq!(files["input.txt"], b"folder data");
            let before_failed_append =
                fs::read(user_root.join("user_alice/metadata-encrypted.zar")).unwrap();
            let result = std::process::Command::new(&binary)
                .arg("--config")
                .arg(&client_config)
                .args([
                    "upload",
                    "--namespace",
                    "user",
                    "--archive",
                    "metadata-encrypted.zar",
                    "--operation-id",
                    "f3f3f3f3f3f3f3f3f3f3f3f3f3f3f3f3",
                    "--append",
                    "--archive-password-file",
                ])
                .arg(&append_password)
                .arg("--new-commit-password-file")
                .arg(&append_password)
                .arg("--source")
                .arg(&folder)
                .output()
                .unwrap();
            assert!(!result.status.success());
            assert!(String::from_utf8_lossy(&result.stderr).contains("archive cannot be appended"));
            assert_eq!(
                fs::read(user_root.join("user_alice/metadata-encrypted.zar")).unwrap(),
                before_failed_append
            );
            let local_encrypted = temp.path().join("local-encrypted-append.zar");
            fs::write(&local_encrypted, &before_failed_append).unwrap();
            let local_override = format!("00000002={}", append_password.display());
            let result = std::process::Command::new(&binary)
                .arg("--config")
                .arg(&client_config)
                .args([
                    "download",
                    "--namespace",
                    "user",
                    "--archive",
                    "folder.zar",
                    "--append",
                    "--local-archive-password-file",
                ])
                .arg(&new_password)
                .arg("--local-password-for")
                .arg(&local_override)
                .arg("--new-commit-password-file")
                .arg(&new_password)
                .arg("--destination")
                .arg(&local_encrypted)
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            let locally_appended = fs::read(&local_encrypted).unwrap();
            let mut local_passwords = passwords.clone();
            local_passwords
                .insert_for_commit(3_u32.to_le_bytes(), b"client archive password".to_vec());
            let files = operations::extract_archive_reader_to_memory_with_limits(
                &mut std::io::Cursor::new(&locally_appended),
                operations::CommitSelection::default(),
                &local_passwords,
                &operations::FilterSet::default(),
                operations::ArchiveListingLimits {
                    max_commits: 3,
                    ..limits
                },
                1024,
            )
            .unwrap();
            assert_eq!(files["hello.txt"], b"hello upload");
            assert_eq!(files["input.txt"], b"folder data");
            let result = std::process::Command::new(&binary)
                .arg("--config")
                .arg(&client_config)
                .args([
                    "download",
                    "--namespace",
                    "user",
                    "--archive",
                    "folder.zar",
                    "--append",
                    "--local-archive-password-file",
                ])
                .arg(&append_password)
                .arg("--new-commit-password-file")
                .arg(&new_password)
                .arg("--destination")
                .arg(&local_encrypted)
                .output()
                .unwrap();
            assert!(!result.status.success());
            assert_eq!(fs::read(&local_encrypted).unwrap(), locally_appended);
            let result = std::process::Command::new(&binary)
                .arg("--config")
                .arg(&client_config)
                .args([
                    "change-encryption",
                    "--namespace",
                    "user",
                    "--archive",
                    "metadata-encrypted.zar",
                    "--operation-id",
                    "f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4",
                    "--from",
                    "00000001",
                    "--to",
                    "00000002",
                    "--mode",
                    "reencrypt",
                    "--yes",
                    "--archive-password-file",
                ])
                .arg(&new_password)
                .arg("--password-for")
                .arg(&local_override)
                .arg("--new-commit-password-file")
                .arg(&append_password)
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            let result = std::process::Command::new(&binary)
                .arg("--config")
                .arg(&client_config)
                .args([
                    "change-encryption",
                    "--namespace",
                    "user",
                    "--archive",
                    "metadata-encrypted.zar",
                    "--operation-id",
                    "f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5",
                    "--from",
                    "00000001",
                    "--to",
                    "00000002",
                    "--mode",
                    "decrypt",
                    "--yes",
                    "--archive-password-file",
                ])
                .arg(&append_password)
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            let plain = fs::read(user_root.join("user_alice/metadata-encrypted.zar")).unwrap();
            let files = operations::extract_archive_reader_to_memory_with_limits(
                &mut std::io::Cursor::new(&plain),
                operations::CommitSelection::default(),
                &operations::PasswordSet::default(),
                &operations::FilterSet::default(),
                operations::ArchiveListingLimits {
                    max_commits: 2,
                    ..limits
                },
                1024,
            )
            .unwrap();
            assert_eq!(files["hello.txt"], b"hello upload");
            assert_eq!(files["input.txt"], b"folder data");
            let result = std::process::Command::new(&binary)
                .arg("--config")
                .arg(&client_config)
                .args([
                    "change-encryption",
                    "--namespace",
                    "user",
                    "--archive",
                    "metadata-encrypted.zar",
                    "--operation-id",
                    "f6f6f6f6f6f6f6f6f6f6f6f6f6f6f6f6",
                    "--from",
                    "00000001",
                    "--to",
                    "00000002",
                    "--mode",
                    "encrypt",
                    "--yes",
                    "--new-commit-password-file",
                ])
                .arg(&new_password)
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            let encrypted_again =
                fs::read(user_root.join("user_alice/metadata-encrypted.zar")).unwrap();
            assert!(
                operations::extract_archive_reader_to_memory_with_limits(
                    &mut std::io::Cursor::new(&encrypted_again),
                    operations::CommitSelection::default(),
                    &operations::PasswordSet::default(),
                    &operations::FilterSet::default(),
                    operations::ArchiveListingLimits {
                        max_commits: 2,
                        ..limits
                    },
                    1024,
                )
                .is_err()
            );
            let local_archive = temp.path().join("downloaded.zar");
            let result = std::process::Command::new(&binary)
                .arg("--config")
                .arg(&client_config)
                .args([
                    "download",
                    "--namespace",
                    "user",
                    "--archive",
                    "folder.zar",
                    "--new-commit-name",
                    "local_copy",
                    "--new-commit-password-file",
                ])
                .arg(&new_password)
                .arg("--destination")
                .arg(&local_archive)
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            let info = operations::info_archive_with_passwords(
                local_archive.to_str().unwrap(),
                false,
                &operations::PasswordSet::new(Some(b"client archive password".to_vec())),
            )
            .unwrap();
            assert_eq!(info[0].name.as_deref(), Some("local_copy"));
            let result = std::process::Command::new(&binary)
                .arg("--config")
                .arg(&client_config)
                .args([
                    "upload",
                    "--namespace",
                    "user",
                    "--archive",
                    "client-encrypted.zar",
                    "--operation-id",
                    "dddddddddddddddddddddddddddddddd",
                    "--commit-name",
                    "encrypted_client",
                    "--new-commit-password-file",
                ])
                .arg(&new_password)
                .arg("--source")
                .arg(&folder)
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            let client_encrypted =
                fs::read(user_root.join("user_alice/client-encrypted.zar")).unwrap();
            let extract = |passwords: &operations::PasswordSet| {
                operations::extract_archive_reader_to_memory_with_limits(
                    &mut std::io::Cursor::new(&client_encrypted),
                    operations::CommitSelection::default(),
                    passwords,
                    &operations::FilterSet::default(),
                    limits,
                    1024,
                )
            };
            assert!(extract(&operations::PasswordSet::default()).is_err());
            assert_eq!(
                extract(&operations::PasswordSet::new(Some(
                    b"client archive password".to_vec()
                )))
                .unwrap()["input.txt"],
                b"folder data"
            );
            let mutation_password = temp.path().join("mutation-password");
            fs::write(&mutation_password, b"mutation password").unwrap();
            let result = std::process::Command::new(&binary)
                .arg("--config")
                .arg(&client_config)
                .args([
                    "rename-entry",
                    "--namespace",
                    "user",
                    "--archive",
                    "client-encrypted.zar",
                    "--operation-id",
                    "ffffffffffffffffffffffffffffffff",
                    "--from",
                    "input.txt",
                    "--to",
                    "renamed.txt",
                    "--archive-password-file",
                ])
                .arg(&new_password)
                .arg("--new-commit-password-file")
                .arg(&mutation_password)
                .arg("--yes")
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            let result = std::process::Command::new(&binary)
                .arg("--config")
                .arg(&client_config)
                .args([
                    "delete-entries",
                    "--namespace",
                    "user",
                    "--archive",
                    "client-encrypted.zar",
                    "--operation-id",
                    "abababababababababababababababab",
                    "--path",
                    "renamed.txt",
                    "--archive-password-file",
                ])
                .arg(&new_password)
                .arg("--password-for")
                .arg(format!("00000002={}", mutation_password.display()))
                .arg("--new-commit-password-file")
                .arg(&mutation_password)
                .arg("--yes")
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            let bytes = fs::read(user_root.join("user_alice/client-encrypted.zar")).unwrap();
            let mut passwords =
                operations::PasswordSet::new(Some(b"client archive password".to_vec()));
            passwords.insert_for_commit(2_u32.to_le_bytes(), b"mutation password".to_vec());
            passwords.insert_for_commit(3_u32.to_le_bytes(), b"mutation password".to_vec());
            let history_limits = operations::ArchiveListingLimits {
                max_commits: 3,
                ..limits
            };
            let current = operations::extract_archive_reader_to_memory_with_limits(
                &mut std::io::Cursor::new(&bytes),
                operations::CommitSelection::default(),
                &passwords,
                &operations::FilterSet::default(),
                history_limits,
                1024,
            )
            .unwrap();
            assert!(current.is_empty());
            let renamed = operations::extract_archive_reader_to_memory_with_limits(
                &mut std::io::Cursor::new(&bytes),
                operations::CommitSelection {
                    to: Some("00000002"),
                    ..Default::default()
                },
                &passwords,
                &operations::FilterSet::default(),
                history_limits,
                1024,
            )
            .unwrap();
            assert_eq!(renamed["renamed.txt"], b"folder data");
            let result = std::process::Command::new(&binary)
                .arg("--config")
                .arg(&client_config)
                .args([
                    "update-metadata",
                    "--namespace",
                    "user",
                    "--archive",
                    "client-encrypted.zar",
                    "--operation-id",
                    "cdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcd",
                    "--set-string",
                    "classification=private",
                    "--archive-password-file",
                ])
                .arg(&new_password)
                .arg("--password-for")
                .arg(format!("00000002={}", mutation_password.display()))
                .arg("--password-for")
                .arg(format!("00000003={}", mutation_password.display()))
                .arg("--new-commit-password-file")
                .arg(&mutation_password)
                .arg("--yes")
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            passwords.insert_for_commit(4_u32.to_le_bytes(), b"mutation password".to_vec());
            let bytes = fs::read(user_root.join("user_alice/client-encrypted.zar")).unwrap();
            let metadata = operations::read_selected_custom_metadata_from_reader_with_limits(
                &mut std::io::Cursor::new(bytes),
                operations::CommitSelection::default(),
                &passwords,
                operations::ArchiveListingLimits {
                    max_commits: 4,
                    ..limits
                },
            )
            .unwrap();
            assert_eq!(
                metadata["classification"],
                zarlib::MetadataType::String("private".into())
            );
            let result = std::process::Command::new(&binary)
                .arg("--config")
                .arg(&client_config)
                .args([
                    "join-commits",
                    "--namespace",
                    "user",
                    "--archive",
                    "client-encrypted.zar",
                    "--operation-id",
                    "acacacacacacacacacacacacacacacac",
                    "--from",
                    "00000001",
                    "--to",
                    "00000004",
                    "--archive-password-file",
                ])
                .arg(&new_password)
                .arg("--password-for")
                .arg(format!("00000002={}", mutation_password.display()))
                .arg("--password-for")
                .arg(format!("00000003={}", mutation_password.display()))
                .arg("--password-for")
                .arg(format!("00000004={}", mutation_password.display()))
                .arg("--new-commit-password-file")
                .arg(&mutation_password)
                .arg("--yes")
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            let joined = fs::read(user_root.join("user_alice/client-encrypted.zar")).unwrap();
            let joined_passwords =
                operations::PasswordSet::new(Some(b"mutation password".to_vec()));
            let joined_metadata =
                operations::read_selected_custom_metadata_from_reader_with_limits(
                    &mut std::io::Cursor::new(&joined),
                    operations::CommitSelection::default(),
                    &joined_passwords,
                    limits,
                )
                .unwrap();
            assert_eq!(
                joined_metadata["classification"],
                zarlib::MetadataType::String("private".into())
            );
            assert!(
                operations::extract_archive_reader_to_memory_with_limits(
                    &mut std::io::Cursor::new(&joined),
                    operations::CommitSelection::default(),
                    &operations::PasswordSet::default(),
                    &operations::FilterSet::default(),
                    limits,
                    1024,
                )
                .is_err()
            );
            fs::write(folder.join("input.txt"), b"new data").unwrap();
            fs::write(folder.join("another.txt"), b"additional").unwrap();
            let result = std::process::Command::new(&binary)
                .arg("--config")
                .arg(&client_config)
                .args([
                    "upload",
                    "--namespace",
                    "user",
                    "--archive",
                    "folder.zar",
                    "--operation-id",
                    "88888888888888888888888888888888",
                    "--append",
                    "--commit-name",
                    "folder_updated",
                    "--commit-description",
                    "second version",
                    "--source",
                ])
                .arg(&folder)
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            let path = user_root.join("user_alice/folder.zar");
            let info = operations::info_archive_with_passwords(
                path.to_str().unwrap(),
                false,
                &operations::PasswordSet::default(),
            )
            .unwrap();
            assert_eq!(info.len(), 2);
            assert_eq!(info[0].name.as_deref(), Some("folder_initial"));
            assert_eq!(info[0].description.as_deref(), Some("first version"));
            assert_eq!(info[1].name.as_deref(), Some("folder_updated"));
            assert_eq!(info[1].description.as_deref(), Some("second version"));
            let limits = operations::ArchiveListingLimits {
                validation: zarlib::CommitValidationLimits::default(),
                max_commits: 2,
                max_total_header_size: 4 * 1024 * 1024,
            };
            let bytes = fs::read(&path).unwrap();
            let read = |selection| {
                operations::extract_archive_reader_to_memory_with_limits(
                    &mut std::io::Cursor::new(&bytes),
                    selection,
                    &operations::PasswordSet::default(),
                    &operations::FilterSet::default(),
                    limits,
                    1024,
                )
                .unwrap()
            };
            assert_eq!(
                read(operations::CommitSelection::default())["input.txt"],
                b"new data"
            );
            assert_eq!(
                read(operations::CommitSelection::default())["another.txt"],
                b"additional"
            );
            assert_eq!(
                read(operations::CommitSelection {
                    to: Some("00000001"),
                    ..Default::default()
                })["input.txt"],
                b"folder data"
            );
        }
        let connect = |username: &str| {
            let socket = TcpStream::connect(address).unwrap();
            let shutdown = socket.try_clone().unwrap();
            let mut connection =
                tls::client(socket, tls::client_config(&cert_path).unwrap(), "localhost").unwrap();
            auth::authenticate_client(&mut connection, username, b"password").unwrap();
            (connection, shutdown)
        };
        let encrypted_path = user_root.join("user_alice/encrypted.zar");
        let original_encrypted = fs::read(&encrypted_path).unwrap();
        {
            let (mut connection, _) = connect("alice");
            protocol::write_message(&mut connection, &protocol::Request { version: protocol::VERSION, id: 1, operation: "hello".into(), parameters: serde_json::json!({"capabilities": ["download", "block-stream-v1", "archive-passwords-v1"]}) }).unwrap();
            assert!(
                protocol::read_message::<protocol::Response>(&mut connection)
                    .unwrap()
                    .error
                    .is_none()
            );
            protocol::write_message(&mut connection, &protocol::Request { version: protocol::VERSION, id: 2, operation: "download".into(), parameters: serde_json::json!({"namespace": "user", "archive": "encrypted.zar", "directory": true, "passwords": {"default": true, "commits": []}}) }).unwrap();
            assert_eq!(
                protocol::read_message::<protocol::Response>(&mut connection)
                    .unwrap()
                    .error
                    .unwrap()
                    .code,
                "unsupported"
            );
        }
        for (username, negotiate, expected) in [
            ("alice", false, "unsupported"),
            ("charlie", true, "unauthorized"),
        ] {
            let (mut connection, _) = connect(username);
            let mut capabilities = vec!["download", "block-stream-v1", "archive-passwords-v1"];
            if negotiate {
                capabilities.push("download-metadata-v1");
            }
            protocol::write_message(
                &mut connection,
                &protocol::Request {
                    version: protocol::VERSION,
                    id: 1,
                    operation: "hello".into(),
                    parameters: serde_json::json!({"capabilities": capabilities}),
                },
            )
            .unwrap();
            assert!(
                protocol::read_message::<protocol::Response>(&mut connection)
                    .unwrap()
                    .error
                    .is_none()
            );
            protocol::write_message(&mut connection, &protocol::Request { version: protocol::VERSION, id: 2, operation: "download".into(), parameters: serde_json::json!({"namespace": "user", "archive": "encrypted.zar", "include_metadata": true, "passwords": {"default": true, "commits": []}}) }).unwrap();
            assert_eq!(
                protocol::read_message::<protocol::Response>(&mut connection)
                    .unwrap()
                    .error
                    .unwrap()
                    .code,
                expected
            );
        }
        for (negotiate, namespace, expected) in [
            (false, "user", "unsupported"),
            (true, "public", "unauthorized"),
        ] {
            let (mut connection, _) = connect("alice");
            let mut capabilities = vec!["archive-passwords-v1"];
            if negotiate {
                capabilities.push("change-encryption-v1");
            }
            protocol::write_message(
                &mut connection,
                &protocol::Request {
                    version: protocol::VERSION,
                    id: 1,
                    operation: "hello".into(),
                    parameters: serde_json::json!({"capabilities": capabilities}),
                },
            )
            .unwrap();
            assert!(
                protocol::read_message::<protocol::Response>(&mut connection)
                    .unwrap()
                    .error
                    .is_none()
            );
            protocol::write_message(&mut connection, &protocol::Request { version: protocol::VERSION, id: 2, operation: "change-encryption".into(), parameters: serde_json::json!({"namespace": namespace, "archive": "encrypted.zar", "operation_id": "f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7", "from": "00000001", "to": "00000001", "mode": "reencrypt", "passwords": {"default": true, "commits": []}}) }).unwrap();
            assert_eq!(
                protocol::read_message::<protocol::Response>(&mut connection)
                    .unwrap()
                    .error
                    .unwrap()
                    .code,
                expected
            );
        }
        for (negotiate, namespace, expected) in [
            (false, "user", "unsupported"),
            (true, "public", "unauthorized"),
            (true, "user", "invalid_archive"),
        ] {
            let (mut connection, _) = connect("alice");
            let mut capabilities = vec!["delete-entries", "archive-passwords-v1"];
            if negotiate {
                capabilities.push("encrypted-entries-v1");
            }
            protocol::write_message(
                &mut connection,
                &protocol::Request {
                    version: protocol::VERSION,
                    id: 1,
                    operation: "hello".into(),
                    parameters: serde_json::json!({"capabilities": capabilities}),
                },
            )
            .unwrap();
            assert!(
                protocol::read_message::<protocol::Response>(&mut connection)
                    .unwrap()
                    .error
                    .is_none()
            );
            protocol::write_message(&mut connection, &protocol::Request { version: protocol::VERSION, id: 2, operation: "delete-entries-encrypted".into(), parameters: serde_json::json!({"namespace": namespace, "archive": "encrypted.zar", "operation_id": "dededededededededededededededede", "paths": ["hello.txt"], "passwords": {"default": true, "commits": []}}) }).unwrap();
            let mut reply: protocol::Response = protocol::read_message(&mut connection).unwrap();
            if negotiate && namespace == "user" {
                assert_eq!(reply.result.unwrap()["send_passwords"], true);
                protocol::write_secret(&mut connection, b"wrong password").unwrap();
                protocol::write_secret(&mut connection, b"new password").unwrap();
                reply = protocol::read_message(&mut connection).unwrap();
            }
            assert_eq!(reply.error.unwrap().code, expected);
            assert_eq!(fs::read(&encrypted_path).unwrap(), original_encrypted);
        }
        for (username, negotiate, expected) in [
            ("alice", false, "unsupported"),
            ("bob", true, "unauthorized"),
        ] {
            let (mut connection, _) = connect(username);
            let mut capabilities = vec!["update-metadata", "archive-passwords-v1"];
            if negotiate {
                capabilities.push("encrypted-metadata-v1");
            }
            protocol::write_message(
                &mut connection,
                &protocol::Request {
                    version: protocol::VERSION,
                    id: 1,
                    operation: "hello".into(),
                    parameters: serde_json::json!({"capabilities": capabilities}),
                },
            )
            .unwrap();
            assert!(
                protocol::read_message::<protocol::Response>(&mut connection)
                    .unwrap()
                    .error
                    .is_none()
            );
            protocol::write_message(&mut connection, &protocol::Request { version: protocol::VERSION, id: 2, operation: "update-metadata-encrypted".into(), parameters: serde_json::json!({"namespace": "user", "archive": "encrypted.zar", "operation_id": "edededededededededededededededed", "set": [{"key": "classification", "value": "private"}], "remove": [], "passwords": {"default": true, "commits": []}}) }).unwrap();
            assert_eq!(
                protocol::read_message::<protocol::Response>(&mut connection)
                    .unwrap()
                    .error
                    .unwrap()
                    .code,
                expected
            );
            assert_eq!(fs::read(&encrypted_path).unwrap(), original_encrypted);
        }
        for (negotiate, namespace, expected) in [
            (false, "user", "unsupported"),
            (true, "public", "unauthorized"),
            (true, "user", "invalid_archive"),
        ] {
            let (mut connection, _) = connect("alice");
            let mut capabilities = vec!["join-commits", "archive-passwords-v1"];
            if negotiate {
                capabilities.push("encrypted-join-commits-v1");
            }
            protocol::write_message(
                &mut connection,
                &protocol::Request {
                    version: protocol::VERSION,
                    id: 1,
                    operation: "hello".into(),
                    parameters: serde_json::json!({"capabilities": capabilities}),
                },
            )
            .unwrap();
            assert!(
                protocol::read_message::<protocol::Response>(&mut connection)
                    .unwrap()
                    .error
                    .is_none()
            );
            protocol::write_message(&mut connection, &protocol::Request { version: protocol::VERSION, id: 2, operation: "join-commits-encrypted".into(), parameters: serde_json::json!({"namespace": namespace, "archive": "encrypted.zar", "operation_id": "efefefefefefefefefefefefefefefef", "from": "00000001", "to": "00000001", "passwords": {"default": true, "commits": []}}) }).unwrap();
            let mut reply: protocol::Response = protocol::read_message(&mut connection).unwrap();
            if negotiate && namespace == "user" {
                assert_eq!(reply.result.unwrap()["send_passwords"], true);
                protocol::write_secret(&mut connection, b"wrong password").unwrap();
                protocol::write_secret(&mut connection, b"new password").unwrap();
                reply = protocol::read_message(&mut connection).unwrap();
            }
            assert_eq!(reply.error.unwrap().code, expected);
            assert_eq!(fs::read(&encrypted_path).unwrap(), original_encrypted);
        }
        for (negotiate_append, details, encrypt, expected) in [
            (false, false, false, "unsupported"),
            (true, false, false, "invalid_archive"),
            (false, true, false, "unsupported"),
            (false, false, true, "unsupported"),
        ] {
            let (mut connection, _) = connect("alice");
            let capabilities = if negotiate_append {
                vec!["upload-archive", "block-stream-v1", "append-upload-v1"]
            } else {
                vec!["upload-archive", "block-stream-v1"]
            };
            protocol::write_message(
                &mut connection,
                &protocol::Request {
                    version: protocol::VERSION,
                    id: 1,
                    operation: "hello".into(),
                    parameters: serde_json::json!({"capabilities": capabilities}),
                },
            )
            .unwrap();
            assert!(
                protocol::read_message::<protocol::Response>(&mut connection)
                    .unwrap()
                    .error
                    .is_none()
            );
            let mut parameters = serde_json::json!({"namespace": "user", "archive": "missing.zar", "operation_id": "99999999999999999999999999999999", "include_metadata": false, "append": !details && !encrypt, "encrypt": encrypt});
            if details {
                parameters["commit_name"] = "test".into();
            }
            protocol::write_message(
                &mut connection,
                &protocol::Request {
                    version: protocol::VERSION,
                    id: 2,
                    operation: "upload-archive".into(),
                    parameters,
                },
            )
            .unwrap();
            assert_eq!(
                protocol::read_message::<protocol::Response>(&mut connection)
                    .unwrap()
                    .error
                    .unwrap()
                    .code,
                expected
            );
        }
        for (append, include_metadata) in [(true, false), (false, true)] {
            let (mut connection, _) = connect("alice");
            protocol::write_message(&mut connection, &protocol::Request { version: protocol::VERSION, id: 1, operation: "hello".into(), parameters: serde_json::json!({"capabilities": ["upload-archive", "block-stream-v1", "append-upload-v1", "encrypted-upload-v1"]}) }).unwrap();
            assert!(
                protocol::read_message::<protocol::Response>(&mut connection)
                    .unwrap()
                    .error
                    .is_none()
            );
            protocol::write_message(&mut connection, &protocol::Request { version: protocol::VERSION, id: 2, operation: "upload-archive".into(), parameters: serde_json::json!({"namespace": "user", "archive": "good.zar", "operation_id": "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee", "include_metadata": include_metadata, "append": append, "encrypt": true}) }).unwrap();
            assert_eq!(
                protocol::read_message::<protocol::Response>(&mut connection)
                    .unwrap()
                    .error
                    .unwrap()
                    .code,
                "unsupported"
            );
        }
        let (mut connection, _) = connect("bob");
        protocol::write_message(&mut connection, &protocol::Request { version: protocol::VERSION, id: 1, operation: "hello".into(), parameters: serde_json::json!({"capabilities": ["upload-archive", "block-stream-v1", "encrypted-upload-v1", "encrypted-metadata-upload-v1"]}) }).unwrap();
        assert!(
            protocol::read_message::<protocol::Response>(&mut connection)
                .unwrap()
                .error
                .is_none()
        );
        protocol::write_message(&mut connection, &protocol::Request { version: protocol::VERSION, id: 2, operation: "upload-archive".into(), parameters: serde_json::json!({"namespace": "user", "archive": "metadata-encrypted.zar", "operation_id": "f1f1f1f1f1f1f1f1f1f1f1f1f1f1f1f1", "include_metadata": true, "encrypt": true}) }).unwrap();
        assert_eq!(
            protocol::read_message::<protocol::Response>(&mut connection)
                .unwrap()
                .error
                .unwrap()
                .code,
            "unauthorized"
        );
        let (mut connection, _) = connect("bob");
        protocol::write_message(&mut connection, &protocol::Request {
            version: protocol::VERSION, id: 1, operation: "hello".into(),
            parameters: serde_json::json!({"capabilities": ["upload-archive", "block-stream-v1", "append-upload-v1"]}),
        }).unwrap();
        assert!(
            protocol::read_message::<protocol::Response>(&mut connection)
                .unwrap()
                .error
                .is_none()
        );
        protocol::write_message(&mut connection, &protocol::Request {
            version: protocol::VERSION, id: 2, operation: "upload-archive".into(),
            parameters: serde_json::json!({"namespace": "user", "archive": "clean.zar", "operation_id": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "include_metadata": false, "append": true}),
        }).unwrap();
        assert!(
            protocol::read_message::<protocol::Response>(&mut connection)
                .unwrap()
                .error
                .is_none()
        );
        let changed_path = user_root.join("user_bob/clean.zar");
        let mut changed = fs::read(&changed_path).unwrap();
        changed.push(0);
        fs::write(&changed_path, &changed).unwrap();
        let mut connection = recovery::Connection::new(connection, None);
        operations::send_recoverable_stream(
            &mut std::io::Cursor::new(&archive),
            operations::StreamRecoveryOptions {
                max_reconnects: 0,
                reconnect_delay: Duration::ZERO,
            },
            || Ok(connection.clone()),
        )
        .unwrap();
        assert_eq!(
            protocol::read_message::<protocol::Response>(&mut connection)
                .unwrap()
                .error
                .unwrap()
                .code,
            "conflict"
        );
        assert_eq!(fs::read(&changed_path).unwrap(), changed);
        let (mut first, shutdown) = connect("alice");
        let hello = protocol::Request {
            version: protocol::VERSION,
            id: 1,
            operation: "hello".into(),
            parameters: serde_json::json!({"capabilities": ["upload-archive", "block-stream-v1", "upload-resume-v1"]}),
        };
        protocol::write_message(&mut first, &hello).unwrap();
        assert!(
            protocol::read_message::<protocol::Response>(&mut first)
                .unwrap()
                .error
                .is_none()
        );
        let request = protocol::Request {
            version: protocol::VERSION,
            id: 2,
            operation: "upload-archive".into(),
            parameters: serde_json::json!({"namespace": "user", "archive": "resumed.zar", "operation_id": "44444444444444444444444444444444", "include_metadata": true}),
        };
        protocol::write_message(&mut first, &request).unwrap();
        let ready = protocol::read_message::<protocol::Response>(&mut first)
            .unwrap()
            .result
            .unwrap();
        let transfer_id = ready["transfer_id"].as_str().unwrap();
        first.write_all(b"ZARREC01").unwrap();
        first.flush().unwrap();
        shutdown.shutdown(std::net::Shutdown::Both).unwrap();
        drop(first);
        let (mut intruder, _) = connect("bob");
        let hello = protocol::Request {
            version: protocol::VERSION,
            id: 1,
            operation: "hello".into(),
            parameters: serde_json::json!({"capabilities": ["upload-resume-v1"]}),
        };
        protocol::write_message(&mut intruder, &hello).unwrap();
        assert!(
            protocol::read_message::<protocol::Response>(&mut intruder)
                .unwrap()
                .error
                .is_none()
        );
        let attach = protocol::Request {
            version: protocol::VERSION,
            id: 3,
            operation: "upload-attach".into(),
            parameters: serde_json::json!({"transfer_id": transfer_id}),
        };
        protocol::write_message(&mut intruder, &attach).unwrap();
        assert_eq!(
            protocol::read_message::<protocol::Response>(&mut intruder)
                .unwrap()
                .error
                .unwrap()
                .code,
            "not_found"
        );
        drop(intruder);
        let (mut resumed, _) = connect("alice");
        let hello = protocol::Request {
            version: protocol::VERSION,
            id: 1,
            operation: "hello".into(),
            parameters: serde_json::json!({"capabilities": ["upload-resume-v1"]}),
        };
        protocol::write_message(&mut resumed, &hello).unwrap();
        assert!(
            protocol::read_message::<protocol::Response>(&mut resumed)
                .unwrap()
                .error
                .is_none()
        );
        let attach = protocol::Request {
            version: protocol::VERSION,
            id: 3,
            operation: "upload-attach".into(),
            parameters: serde_json::json!({"transfer_id": transfer_id}),
        };
        protocol::write_message(&mut resumed, &attach).unwrap();
        assert!(
            protocol::read_message::<protocol::Response>(&mut resumed)
                .unwrap()
                .error
                .is_none()
        );
        let mut resumed = recovery::Connection::new(resumed, None);
        operations::send_recoverable_stream(
            &mut std::io::Cursor::new(&archive),
            operations::StreamRecoveryOptions {
                max_reconnects: 0,
                reconnect_delay: Duration::ZERO,
            },
            || Ok(resumed.clone()),
        )
        .unwrap();
        assert_eq!(
            protocol::read_message::<protocol::Response>(&mut resumed)
                .unwrap()
                .result
                .unwrap()["status"],
            "committed"
        );
        drop(resumed);
        worker.join().unwrap();
        assert_eq!(
            fs::read(user_root.join("user_alice/good.zar")).unwrap(),
            archive
        );
        assert!(!user_root.join("user_alice/bad.zar").exists());
        drop(state);
        let (_, restarted) = build_state(config()).unwrap();
        let writer = Permissions {
            write: true,
            write_metadata: true,
            ..Permissions::default()
        };
        assert_eq!(
            operation_status(
                &restarted,
                "alice",
                &writer,
                OperationStatus {
                    operation_id: id.into()
                }
            )
            .unwrap()["status"],
            "committed"
        );
        assert_eq!(
            operation_status(
                &restarted,
                "alice",
                &writer,
                OperationStatus {
                    operation_id: "22222222222222222222222222222222".into()
                }
            )
            .unwrap()["status"],
            "failed"
        );
        assert_eq!(
            operation_status(
                &restarted,
                "alice",
                &writer,
                OperationStatus {
                    operation_id: "dededededededededededededededede".into()
                }
            )
            .unwrap()["status"],
            "failed"
        );
        assert_eq!(
            operation_status(
                &restarted,
                "bob",
                &writer,
                OperationStatus {
                    operation_id: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into()
                }
            )
            .unwrap()["status"],
            "failed"
        );
        assert_eq!(
            operation_status(
                &restarted,
                "alice",
                &writer,
                OperationStatus {
                    operation_id: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".into()
                }
            )
            .unwrap()["status"],
            "failed"
        );
        if client_tested {
            assert_eq!(
                operation_status(
                    &restarted,
                    "alice",
                    &writer,
                    OperationStatus {
                        operation_id: "88888888888888888888888888888888".into()
                    }
                )
                .unwrap()["status"],
                "committed"
            );
        }
    }

    #[test]
    fn archive_deletion_records_status_across_restart() {
        let temp = tempfile::tempdir().unwrap();
        let user_root = temp.path().join("users");
        fs::create_dir(&user_root).unwrap();
        fs::create_dir(user_root.join("user_alice")).unwrap();
        fs::create_dir(user_root.join("user_bob")).unwrap();
        let archive = user_root.join("user_alice").join("alice.zar");
        fs::write(&archive, b"archive").unwrap();
        let cert = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
        let cert_path = temp.path().join("cert.pem");
        let key_path = temp.path().join("key.pem");
        fs::write(&cert_path, cert.cert.pem()).unwrap();
        fs::write(&key_path, cert.signing_key.serialize_pem()).unwrap();
        let password_hash = auth::hash_password(b"password").unwrap();
        let config = || Config {
            name: "test".into(),
            bind: "127.0.0.1:0".into(),
            tls_cert: cert_path.clone(),
            tls_key: key_path.clone(),
            data: None,
            user_data: Some(user_root.clone()),
            users: vec![User {
                username: "alice".into(),
                password_hash: password_hash.clone(),
                permissions: Permissions {
                    write: true,
                    ..Permissions::default()
                },
            }],
            requests_per_minute: 0,
            max_connections: 0,
            timeout_seconds: 30,
            login_attempts: 5,
            login_interval_seconds: 60,
            max_transfer_bytes: DEFAULT_MAX_TRANSFER_BYTES,
        };
        let (_, state) = build_state(config()).unwrap();
        let writer = Permissions {
            write: true,
            ..Permissions::default()
        };
        let id = "0123456789abcdef0123456789abcdef";
        let rename = || RenameArchive {
            namespace: Namespace::User,
            archive: None,
            destination: "renamed.zar".into(),
            operation_id: "11111111111111111111111111111111".into(),
        };
        assert_eq!(
            rename_archive(&state, "alice", &Permissions::default(), rename())
                .unwrap_err()
                .0,
            "unauthorized"
        );
        assert_eq!(
            rename_archive(
                &state,
                "alice",
                &writer,
                RenameArchive {
                    namespace: Namespace::Public,
                    ..rename()
                }
            )
            .unwrap_err()
            .0,
            "unauthorized"
        );
        fs::write(user_root.join("user_alice/RENAMED.zar"), b"existing").unwrap();
        assert_eq!(
            rename_archive(&state, "alice", &writer, rename())
                .unwrap_err()
                .0,
            "conflict"
        );
        assert_eq!(fs::read(&archive).unwrap(), b"archive");
        fs::remove_file(user_root.join("user_alice/RENAMED.zar")).unwrap();
        let request = || DeleteArchive {
            namespace: Namespace::User,
            archive: None,
            operation_id: id.into(),
        };
        assert_eq!(
            delete_archive(&state, "alice", &Permissions::default(), request())
                .unwrap_err()
                .0,
            "unauthorized"
        );
        assert!(archive.exists());
        assert_eq!(
            delete_archive(
                &state,
                "alice",
                &writer,
                DeleteArchive {
                    namespace: Namespace::Public,
                    ..request()
                }
            )
            .unwrap_err()
            .0,
            "unauthorized"
        );
        assert_eq!(
            delete_archive(&state, "alice", &writer, request()).unwrap()["status"],
            "committed"
        );
        assert!(!archive.exists());
        let status = || OperationStatus {
            operation_id: id.into(),
        };
        assert_eq!(
            operation_status(&state, "bob", &writer, status()).unwrap()["status"],
            "unknown"
        );
        assert_eq!(
            operation_status(
                &state,
                "alice",
                &Permissions {
                    write_metadata: true,
                    ..Permissions::default()
                },
                status()
            )
            .unwrap_err()
            .0,
            "unauthorized"
        );
        drop(state);
        let (_, restarted) = build_state(config()).unwrap();
        assert_eq!(
            operation_status(&restarted, "alice", &writer, status()).unwrap()["status"],
            "committed"
        );
        fs::write(&archive, b"replacement").unwrap();
        assert_eq!(
            delete_archive(&restarted, "alice", &writer, request())
                .unwrap_err()
                .0,
            "conflict"
        );
        assert_eq!(fs::read(&archive).unwrap(), b"replacement");

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server_state = Arc::clone(&restarted);
        let worker = std::thread::spawn(move || {
            let (socket, _) = listener.accept().unwrap();
            handle(socket, &server_state).unwrap();
        });
        let socket = TcpStream::connect(address).unwrap();
        let tls_config = tls::client_config(&cert_path).unwrap();
        let mut connection = tls::client(socket, tls_config, "localhost").unwrap();
        auth::authenticate_client(&mut connection, "alice", b"password").unwrap();
        let exchange = |connection: &mut tls::Connection, id, operation: &str, parameters| {
            protocol::write_message(
                connection,
                &protocol::Request {
                    version: protocol::VERSION,
                    id,
                    operation: operation.into(),
                    parameters,
                },
            )
            .unwrap();
            protocol::read_message::<protocol::Response>(connection).unwrap()
        };
        assert!(
            exchange(
                &mut connection,
                1,
                "hello",
                serde_json::json!({"capabilities": ["delete-archive", "rename-archive", "operation-status"]})
            )
            .error
            .is_none()
        );
        let second_id = "fedcba9876543210fedcba9876543210";
        let renamed = exchange(
            &mut connection,
            4,
            "rename-archive",
            serde_json::json!({"namespace": "user", "archive": null, "destination": "renamed.zar", "operation_id": "11111111111111111111111111111111"}),
        );
        assert_eq!(renamed.result.unwrap()["status"], "committed");
        assert!(!archive.exists());
        assert_eq!(
            fs::read(user_root.join("user_alice/renamed.zar")).unwrap(),
            b"replacement"
        );
        let deleted = exchange(
            &mut connection,
            2,
            "delete-archive",
            serde_json::json!({"namespace": "user", "archive": "renamed.zar", "operation_id": second_id}),
        );
        assert_eq!(deleted.result.unwrap()["status"], "committed");
        let status = exchange(
            &mut connection,
            3,
            "operation-status",
            serde_json::json!({"operation_id": second_id}),
        );
        assert_eq!(status.result.unwrap()["status"], "committed");
        drop(connection);
        worker.join().unwrap();
        assert!(!archive.exists());
        assert!(!user_root.join("user_alice/renamed.zar").exists());
        drop(restarted);
        let (_, restarted_again) = build_state(config()).unwrap();
        assert_eq!(
            operation_status(
                &restarted_again,
                "alice",
                &writer,
                OperationStatus {
                    operation_id: "11111111111111111111111111111111".into()
                }
            )
            .unwrap()["status"],
            "committed"
        );
        if let Some(binary) = std::env::var_os("ZARCLIENT_TEST_BIN") {
            fs::write(&archive, b"client archive").unwrap();
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            let server_state = Arc::clone(&restarted_again);
            let worker = std::thread::spawn(move || {
                let (socket, _) = listener.accept().unwrap();
                handle(socket, &server_state).unwrap();
            });
            let password_file = temp.path().join("rename-password");
            let client_config = temp.path().join("archive-rename-client.json");
            fs::write(&password_file, b"password").unwrap();
            fs::write(&client_config, serde_json::to_vec(&serde_json::json!({
                "address": address.to_string(), "tls_ca": cert_path,
                "tls_server_name": "localhost", "username": "alice", "password_file": password_file
            })).unwrap()).unwrap();
            let output = std::process::Command::new(binary)
                .arg("--config")
                .arg(client_config)
                .args([
                    "rename-archive",
                    "--namespace",
                    "user",
                    "--destination",
                    "client.zar",
                    "--operation-id",
                    "22222222222222222222222222222222",
                    "--yes",
                ])
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            worker.join().unwrap();
            assert!(!archive.exists());
            assert_eq!(
                fs::read(user_root.join("user_alice/client.zar")).unwrap(),
                b"client archive"
            );
        }
    }

    #[test]
    fn encrypted_commit_details_are_negotiated_and_journaled() {
        let temp = tempfile::tempdir().unwrap();
        let user_root = temp.path().join("users");
        fs::create_dir(&user_root).unwrap();
        fs::create_dir(user_root.join("user_alice")).unwrap();
        let cert = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
        let cert_path = temp.path().join("cert.pem");
        let key_path = temp.path().join("key.pem");
        fs::write(&cert_path, cert.cert.pem()).unwrap();
        fs::write(&key_path, cert.signing_key.serialize_pem()).unwrap();
        let hash = auth::hash_password(b"password").unwrap();
        let config = || Config {
            name: "test".into(),
            bind: "127.0.0.1:0".into(),
            tls_cert: cert_path.clone(),
            tls_key: key_path.clone(),
            data: None,
            user_data: Some(user_root.clone()),
            users: vec![User {
                username: "alice".into(),
                password_hash: hash.clone(),
                permissions: Permissions {
                    write: true,
                    ..Permissions::default()
                },
            }],
            requests_per_minute: 0,
            max_connections: 0,
            timeout_seconds: 30,
            login_attempts: 10,
            login_interval_seconds: 60,
            max_transfer_bytes: DEFAULT_MAX_TRANSFER_BYTES,
        };
        let archive = user_root.join("user_alice/alice.zar");
        let source = temp.path().join("secret.txt");
        fs::write(&source, b"protected contents").unwrap();
        operations::create_archive_with_commit_details(
            archive.to_str().unwrap(),
            &[source],
            false,
            operations::EncodingOptions::default(),
            Some((
                b"archive password",
                zarlib::ContentAead::Aes256Gcm,
                zarlib::EncryptionScope::HeaderAndData,
            )),
            None,
            operations::CreateFilterOptions {
                input: operations::CreateInputOptions::default(),
                filters: &operations::FilterSet::default(),
            },
            operations::CommitDetails {
                name: Some("before"),
                description: None,
            },
        )
        .unwrap();
        for filename in ["second.txt", "third.txt"] {
            let source = temp.path().join(filename);
            fs::write(&source, filename.as_bytes()).unwrap();
            operations::add_archive_with_commit_details(
                archive.to_str().unwrap(),
                &[source],
                operations::EncodingOptions::default(),
                None,
                operations::AddInputOptions::default(),
                &operations::FilterSet::default(),
                Some((
                    b"archive password",
                    zarlib::ContentAead::Aes256Gcm,
                    zarlib::EncryptionScope::HeaderAndData,
                )),
                &operations::PasswordSet::new(Some(b"archive password".to_vec())),
                operations::CommitDetails {
                    name: None,
                    description: None,
                },
            )
            .unwrap();
        }
        let original = fs::read(&archive).unwrap();
        let (_, state) = build_state(config()).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server_state = Arc::clone(&state);
        let with_client = std::env::var_os("ZARCLIENT_TEST_BIN");
        let connections = if with_client.is_some() { 4 } else { 2 };
        let worker = std::thread::spawn(move || {
            for _ in 0..connections {
                let (socket, _) = listener.accept().unwrap();
                handle(socket, &server_state).unwrap();
            }
        });
        let connect = || {
            let socket = TcpStream::connect(address).unwrap();
            let mut connection =
                tls::client(socket, tls::client_config(&cert_path).unwrap(), "localhost").unwrap();
            auth::authenticate_client(&mut connection, "alice", b"password").unwrap();
            connection
        };
        let request = |id, namespace, operation_id| protocol::Request {
            version: protocol::VERSION,
            id,
            operation: "update-commit-details".into(),
            parameters: serde_json::json!({"namespace": namespace, "archive": null, "operation_id": operation_id, "commit_id": "00000001", "name": "after", "passwords": {"default": true, "commits": []}}),
        };
        let mut connection = connect();
        let hello = |capabilities| protocol::Request {
            version: protocol::VERSION,
            id: 1,
            operation: "hello".into(),
            parameters: serde_json::json!({"capabilities": capabilities}),
        };
        protocol::write_message(
            &mut connection,
            &hello(vec![
                "update-commit-details",
                "remove-commits",
                "archive-passwords-v1",
            ]),
        )
        .unwrap();
        let _: protocol::Response = protocol::read_message(&mut connection).unwrap();
        protocol::write_message(
            &mut connection,
            &request(2, "user", "11111111111111111111111111111111"),
        )
        .unwrap();
        let reply: protocol::Response = protocol::read_message(&mut connection).unwrap();
        assert_eq!(reply.error.unwrap().code, "unsupported");
        let removal = |id, operation_id| protocol::Request {
            version: protocol::VERSION,
            id,
            operation: "remove-commits".into(),
            parameters: serde_json::json!({"namespace": "user", "operation_id": operation_id, "commit_ids": ["00000002"], "passwords": {"default": true, "commits": []}}),
        };
        protocol::write_message(
            &mut connection,
            &removal(7, "66666666666666666666666666666666"),
        )
        .unwrap();
        let reply: protocol::Response = protocol::read_message(&mut connection).unwrap();
        assert_eq!(reply.error.unwrap().code, "unsupported");
        drop(connection);
        let mut connection = connect();
        protocol::write_message(
            &mut connection,
            &hello(vec![
                "update-commit-details",
                "archive-passwords-v1",
                "encrypted-commit-details-v1",
                "remove-commits",
                "encrypted-remove-commits-v1",
            ]),
        )
        .unwrap();
        let _: protocol::Response = protocol::read_message(&mut connection).unwrap();
        protocol::write_message(
            &mut connection,
            &request(3, "public", "11111111111111111111111111111111"),
        )
        .unwrap();
        let reply: protocol::Response = protocol::read_message(&mut connection).unwrap();
        assert_eq!(reply.error.unwrap().code, "unauthorized");
        for (id, operation_id, password, success) in [
            (
                4,
                "11111111111111111111111111111111",
                b"wrong".as_slice(),
                false,
            ),
            (
                5,
                "22222222222222222222222222222222",
                b"archive password".as_slice(),
                true,
            ),
        ] {
            protocol::write_message(&mut connection, &request(id, "user", operation_id)).unwrap();
            let reply: protocol::Response = protocol::read_message(&mut connection).unwrap();
            assert_eq!(
                reply.result.unwrap(),
                serde_json::json!({"send_passwords": true})
            );
            protocol::write_secret(&mut connection, password).unwrap();
            let reply: protocol::Response = protocol::read_message(&mut connection).unwrap();
            assert_eq!(reply.error.is_none(), success);
            if !success {
                assert_eq!(fs::read(&archive).unwrap(), original);
            }
        }
        let before_removal = fs::read(&archive).unwrap();
        for (id, operation_id, password, success) in [
            (
                6,
                "66666666666666666666666666666666",
                b"wrong".as_slice(),
                false,
            ),
            (
                8,
                "44444444444444444444444444444444",
                b"archive password".as_slice(),
                true,
            ),
        ] {
            protocol::write_message(&mut connection, &removal(id, operation_id)).unwrap();
            let reply: protocol::Response = protocol::read_message(&mut connection).unwrap();
            assert_eq!(
                reply.result.unwrap(),
                serde_json::json!({"send_passwords": true})
            );
            protocol::write_secret(&mut connection, password).unwrap();
            let reply: protocol::Response = protocol::read_message(&mut connection).unwrap();
            assert_eq!(reply.error.is_none(), success);
            if !success {
                assert_eq!(fs::read(&archive).unwrap(), before_removal);
            }
        }
        drop(connection);
        if let Some(binary) = with_client {
            let login_file = temp.path().join("login-password");
            let archive_password_file = temp.path().join("archive-password");
            let client_config = temp.path().join("client.json");
            fs::write(&login_file, b"password").unwrap();
            fs::write(&archive_password_file, b"archive password").unwrap();
            fs::write(&client_config, serde_json::to_vec(&serde_json::json!({"address": address.to_string(), "tls_ca": cert_path, "tls_server_name": "localhost", "username": "alice", "password_file": login_file})).unwrap()).unwrap();
            let output = std::process::Command::new(&binary)
                .arg("--config")
                .arg(&client_config)
                .args([
                    "update-commit-details",
                    "--namespace",
                    "user",
                    "--operation-id",
                    "33333333333333333333333333333333",
                    "--commit-id",
                    "00000001",
                    "--name",
                    "client",
                    "--archive-password-file",
                ])
                .arg(&archive_password_file)
                .arg("--yes")
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            let output = std::process::Command::new(binary)
                .arg("--config")
                .arg(client_config)
                .args([
                    "remove-commits",
                    "--namespace",
                    "user",
                    "--operation-id",
                    "55555555555555555555555555555555",
                    "--commit-id",
                    "00000003",
                    "--archive-password-file",
                ])
                .arg(archive_password_file)
                .arg("--yes")
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        worker.join().unwrap();
        let info = operations::info_archive_with_passwords(
            archive.to_str().unwrap(),
            false,
            &operations::PasswordSet::new(Some(b"archive password".to_vec())),
        )
        .unwrap();
        assert_eq!(
            info[0].name.as_deref(),
            Some(if connections == 4 { "client" } else { "after" })
        );
        assert_eq!(info.len(), if connections == 4 { 1 } else { 2 });
        let contents = operations::extract_archive_reader_to_memory_with_limits(
            &mut std::io::Cursor::new(fs::read(&archive).unwrap()),
            operations::CommitSelection::default(),
            &operations::PasswordSet::new(Some(b"archive password".to_vec())),
            &operations::FilterSet::default(),
            operations::ArchiveListingLimits {
                validation: zarlib::CommitValidationLimits::default(),
                max_commits: 10,
                max_total_header_size: 4 * 1024 * 1024,
            },
            1024,
        )
        .unwrap();
        assert_eq!(contents["secret.txt"], b"protected contents");
        assert!(!contents.contains_key("second.txt"));
        let (_, restarted) = build_state(config()).unwrap();
        let writer = Permissions {
            write: true,
            ..Permissions::default()
        };
        for (operation_id, expected) in [
            ("11111111111111111111111111111111", "failed"),
            ("22222222222222222222222222222222", "committed"),
            ("44444444444444444444444444444444", "committed"),
            ("66666666666666666666666666666666", "failed"),
        ] {
            assert_eq!(
                operation_status(
                    &restarted,
                    "alice",
                    &writer,
                    OperationStatus {
                        operation_id: operation_id.into()
                    }
                )
                .unwrap()["status"],
                expected
            );
        }
    }

    #[test]
    fn authenticated_entry_deletion_is_atomic_and_journaled() {
        let temp = tempfile::tempdir().unwrap();
        let user_root = temp.path().join("users");
        fs::create_dir(&user_root).unwrap();
        fs::create_dir(user_root.join("user_alice")).unwrap();
        let cert = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
        let cert_path = temp.path().join("cert.pem");
        let key_path = temp.path().join("key.pem");
        fs::write(&cert_path, cert.cert.pem()).unwrap();
        fs::write(&key_path, cert.signing_key.serialize_pem()).unwrap();
        let hash = auth::hash_password(b"password").unwrap();
        let config = || Config {
            name: "test".into(),
            bind: "127.0.0.1:0".into(),
            tls_cert: cert_path.clone(),
            tls_key: key_path.clone(),
            data: None,
            user_data: Some(user_root.clone()),
            users: vec![User {
                username: "alice".into(),
                password_hash: hash.clone(),
                permissions: Permissions {
                    write: true,
                    write_metadata: true,
                    ..Permissions::default()
                },
            }],
            requests_per_minute: 0,
            max_connections: 0,
            timeout_seconds: 30,
            login_attempts: 10,
            login_interval_seconds: 60,
            max_transfer_bytes: DEFAULT_MAX_TRANSFER_BYTES,
        };
        let mut first = std::io::Cursor::new(b"first".to_vec());
        let mut second = std::io::Cursor::new(b"second".to_vec());
        let mut archive = std::io::Cursor::new(Vec::new());
        operations::create_archive_from_readers(
            &mut archive,
            &mut [
                operations::StreamInput {
                    path: "first.txt",
                    reader: &mut first,
                },
                operations::StreamInput {
                    path: "second.txt",
                    reader: &mut second,
                },
            ],
            operations::EncodingOptions::default(),
            None,
        )
        .unwrap();
        let original = archive.into_inner();
        let archive_path = user_root.join("user_alice/alice.zar");
        fs::write(&archive_path, &original).unwrap();
        let (_, state) = build_state(config()).unwrap();
        let writer = Permissions {
            write: true,
            ..Permissions::default()
        };
        let metadata_writer = Permissions {
            write: true,
            write_metadata: true,
            ..Permissions::default()
        };
        let details_request = || UpdateCommitDetails {
            namespace: Namespace::User,
            archive: None,
            operation_id: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".into(),
            commit_id: "00000001".into(),
            name: Some("invalid-name".into()),
            description: None,
            clear_name: false,
            clear_description: false,
            passwords: None,
        };
        assert_eq!(
            update_commit_details(
                &state,
                "alice",
                &Permissions::default(),
                details_request(),
                operations::PasswordSet::default()
            )
            .unwrap_err()
            .0,
            "unauthorized"
        );
        assert_eq!(
            update_commit_details(
                &state,
                "alice",
                &writer,
                UpdateCommitDetails {
                    namespace: Namespace::Public,
                    ..details_request()
                },
                operations::PasswordSet::default()
            )
            .unwrap_err()
            .0,
            "unauthorized"
        );
        assert_eq!(
            update_commit_details(
                &state,
                "alice",
                &writer,
                details_request(),
                operations::PasswordSet::default()
            )
            .unwrap_err()
            .0,
            "invalid_request"
        );
        assert_eq!(fs::read(&archive_path).unwrap(), original);
        let metadata_request = || UpdateMetadata {
            namespace: Namespace::User,
            archive: None,
            operation_id: "77777777777777777777777777777777".into(),
            set: vec![MetadataAssignment {
                key: "zar.forbidden".into(),
                value: serde_json::json!(1),
            }],
            remove: Vec::new(),
        };
        assert_eq!(
            update_metadata(&state, "alice", &writer, metadata_request())
                .unwrap_err()
                .0,
            "unauthorized"
        );
        assert_eq!(
            update_metadata(
                &state,
                "alice",
                &Permissions {
                    write_metadata: true,
                    ..Permissions::default()
                },
                metadata_request()
            )
            .unwrap_err()
            .0,
            "unauthorized"
        );
        assert_eq!(
            update_metadata(
                &state,
                "alice",
                &metadata_writer,
                UpdateMetadata {
                    namespace: Namespace::Public,
                    ..metadata_request()
                }
            )
            .unwrap_err()
            .0,
            "unauthorized"
        );
        assert_eq!(
            update_metadata(&state, "alice", &metadata_writer, metadata_request())
                .unwrap_err()
                .0,
            "invalid_request"
        );
        for value in [serde_json::json!(true), serde_json::json!(u64::MAX)] {
            let request = UpdateMetadata {
                set: vec![MetadataAssignment {
                    key: "valid".into(),
                    value,
                }],
                ..metadata_request()
            };
            assert_eq!(
                update_metadata(&state, "alice", &metadata_writer, request)
                    .unwrap_err()
                    .0,
                "invalid_request"
            );
        }
        assert_eq!(fs::read(&archive_path).unwrap(), original);
        let invalid = || DeleteEntries {
            namespace: Namespace::User,
            archive: None,
            operation_id: "11111111111111111111111111111111".into(),
            paths: vec!["missing".into()],
        };
        assert_eq!(
            delete_entries(&state, "alice", &Permissions::default(), invalid())
                .unwrap_err()
                .0,
            "unauthorized"
        );
        assert_eq!(
            delete_entries(
                &state,
                "alice",
                &writer,
                DeleteEntries {
                    namespace: Namespace::Public,
                    ..invalid()
                }
            )
            .unwrap_err()
            .0,
            "unauthorized"
        );
        assert_eq!(
            delete_entries(&state, "alice", &writer, invalid())
                .unwrap_err()
                .0,
            "invalid_request"
        );
        assert_eq!(fs::read(&archive_path).unwrap(), original);
        let rename = || RenameEntry {
            namespace: Namespace::User,
            archive: None,
            operation_id: "44444444444444444444444444444444".into(),
            from: "first.txt".into(),
            to: "second.txt".into(),
        };
        assert_eq!(
            rename_entry(&state, "alice", &Permissions::default(), rename())
                .unwrap_err()
                .0,
            "unauthorized"
        );
        assert_eq!(
            rename_entry(
                &state,
                "alice",
                &writer,
                RenameEntry {
                    namespace: Namespace::Public,
                    ..rename()
                }
            )
            .unwrap_err()
            .0,
            "unauthorized"
        );
        assert_eq!(
            rename_entry(&state, "alice", &writer, rename())
                .unwrap_err()
                .0,
            "invalid_request"
        );
        assert_eq!(fs::read(&archive_path).unwrap(), original);
        assert_eq!(
            operation_status(
                &state,
                "alice",
                &writer,
                OperationStatus {
                    operation_id: "11111111111111111111111111111111".into()
                }
            )
            .unwrap()["status"],
            "failed"
        );

        update_commit_details(
            &state,
            "alice",
            &writer,
            UpdateCommitDetails {
                operation_id: "dddddddddddddddddddddddddddddddd".into(),
                name: Some("before".into()),
                ..details_request()
            },
            operations::PasswordSet::default(),
        )
        .unwrap();

        let removal_path = user_root.join("user_alice/removal.zar");
        fs::write(&removal_path, &original).unwrap();
        rename_entry(
            &state,
            "alice",
            &writer,
            RenameEntry {
                namespace: Namespace::User,
                archive: Some("removal.zar".into()),
                operation_id: "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee".into(),
                from: "first.txt".into(),
                to: "moved.txt".into(),
            },
        )
        .unwrap();
        let removal_request = || RemoveCommits {
            namespace: Namespace::User,
            archive: Some("removal.zar".into()),
            operation_id: "ffffffffffffffffffffffffffffffff".into(),
            commit_ids: vec!["00000001".into()],
            passwords: None,
        };
        assert_eq!(
            remove_commits(
                &state,
                "alice",
                &Permissions::default(),
                removal_request(),
                operations::PasswordSet::default()
            )
            .unwrap_err()
            .0,
            "unauthorized"
        );
        assert_eq!(
            remove_commits(
                &state,
                "alice",
                &writer,
                RemoveCommits {
                    namespace: Namespace::Public,
                    ..removal_request()
                },
                operations::PasswordSet::default()
            )
            .unwrap_err()
            .0,
            "unauthorized"
        );
        let before_removal = fs::read(&removal_path).unwrap();
        assert_eq!(
            remove_commits(
                &state,
                "alice",
                &writer,
                removal_request(),
                operations::PasswordSet::default()
            )
            .unwrap_err()
            .0,
            "invalid_request"
        );
        assert_eq!(fs::read(&removal_path).unwrap(), before_removal);
        let join_path = user_root.join("user_alice/join.zar");
        let client_join_path = user_root.join("user_alice/client-join.zar");
        fs::write(&join_path, &before_removal).unwrap();
        fs::write(&client_join_path, &before_removal).unwrap();
        let join_request = || JoinCommits {
            namespace: Namespace::User,
            archive: Some("join.zar".into()),
            operation_id: "abcdefabcdefabcdefabcdefabcdefab".into(),
            from: "00000002".into(),
            to: "00000001".into(),
        };
        assert_eq!(
            join_commits(&state, "alice", &Permissions::default(), join_request())
                .unwrap_err()
                .0,
            "unauthorized"
        );
        assert_eq!(
            join_commits(
                &state,
                "alice",
                &writer,
                JoinCommits {
                    namespace: Namespace::Public,
                    ..join_request()
                }
            )
            .unwrap_err()
            .0,
            "unauthorized"
        );
        assert_eq!(
            join_commits(&state, "alice", &writer, join_request())
                .unwrap_err()
                .0,
            "invalid_request"
        );
        assert_eq!(fs::read(&join_path).unwrap(), before_removal);

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server_state = Arc::clone(&state);
        let worker = std::thread::spawn(move || {
            let (socket, _) = listener.accept().unwrap();
            handle(socket, &server_state).unwrap();
        });
        let socket = TcpStream::connect(address).unwrap();
        let mut connection =
            tls::client(socket, tls::client_config(&cert_path).unwrap(), "localhost").unwrap();
        auth::authenticate_client(&mut connection, "alice", b"password").unwrap();
        for request in [
            protocol::Request {
                version: protocol::VERSION,
                id: 1,
                operation: "hello".into(),
                parameters: serde_json::json!({"capabilities": ["delete-entries", "rename-entry", "update-metadata", "update-commit-details", "remove-commits", "join-commits"]}),
            },
            protocol::Request {
                version: protocol::VERSION,
                id: 8,
                operation: "join-commits".into(),
                parameters: serde_json::json!({"namespace": "user", "archive": "join.zar", "operation_id": "abababababababababababababababab", "from": "00000001", "to": "00000002"}),
            },
            protocol::Request {
                version: protocol::VERSION,
                id: 7,
                operation: "remove-commits".into(),
                parameters: serde_json::json!({"namespace": "user", "archive": "removal.zar", "operation_id": "00000000000000000000000000000000", "commit_ids": ["00000002"]}),
            },
            protocol::Request {
                version: protocol::VERSION,
                id: 6,
                operation: "update-commit-details".into(),
                parameters: serde_json::json!({"namespace": "user", "archive": null, "operation_id": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "commit_id": "00000001", "name": "first", "description": "initial"}),
            },
            protocol::Request {
                version: protocol::VERSION,
                id: 5,
                operation: "update-metadata".into(),
                parameters: serde_json::json!({"namespace": "user", "archive": null, "operation_id": "88888888888888888888888888888888", "set": [{"key": "title", "value": "backup"}, {"key": "revision", "value": 1}], "remove": []}),
            },
            protocol::Request {
                version: protocol::VERSION,
                id: 3,
                operation: "rename-entry".into(),
                parameters: serde_json::json!({"namespace": "user", "archive": null, "operation_id": "55555555555555555555555555555555", "from": "first.txt", "to": "moved.txt"}),
            },
            protocol::Request {
                version: protocol::VERSION,
                id: 2,
                operation: "delete-entries".into(),
                parameters: serde_json::json!({"namespace": "user", "archive": null, "operation_id": "22222222222222222222222222222222", "paths": ["moved.txt"]}),
            },
        ] {
            protocol::write_message(&mut connection, &request).unwrap();
            let response = protocol::read_message::<protocol::Response>(&mut connection).unwrap();
            assert!(response.error.is_none());
        }
        drop(connection);
        worker.join().unwrap();
        let removal_info = operations::info_archive_with_passwords(
            removal_path.to_str().unwrap(),
            false,
            &operations::PasswordSet::default(),
        )
        .unwrap();
        assert_eq!(removal_info.len(), 1);
        let join_info = operations::info_archive_with_passwords(
            join_path.to_str().unwrap(),
            false,
            &operations::PasswordSet::default(),
        )
        .unwrap();
        assert_eq!(join_info.len(), 1);
        let bytes = fs::read(&archive_path).unwrap();
        let limits = operations::ArchiveListingLimits {
            validation: zarlib::CommitValidationLimits::default(),
            max_commits: 10,
            max_total_header_size: 4 * 1024 * 1024,
        };
        let files = operations::extract_archive_reader_to_memory_with_limits(
            &mut std::io::Cursor::new(bytes),
            operations::CommitSelection::default(),
            &operations::PasswordSet::default(),
            &operations::FilterSet::default(),
            limits,
            1024,
        )
        .unwrap();
        assert!(!files.contains_key("first.txt"));
        assert!(!files.contains_key("moved.txt"));
        assert_eq!(files["second.txt"], b"second");
        let info = operations::info_archive_with_passwords(
            archive_path.to_str().unwrap(),
            false,
            &operations::PasswordSet::default(),
        )
        .unwrap();
        assert_eq!(info[0].name.as_deref(), Some("first"));
        assert_eq!(info[0].description.as_deref(), Some("initial"));
        let metadata_bytes = fs::read(&archive_path).unwrap();
        let metadata = operations::read_selected_custom_metadata_from_reader_with_limits(
            &mut std::io::Cursor::new(&metadata_bytes),
            operations::CommitSelection::default(),
            &operations::PasswordSet::default(),
            limits,
        )
        .unwrap();
        assert_eq!(
            metadata["title"],
            zarlib::MetadataType::String("backup".into())
        );
        assert_eq!(metadata["revision"], zarlib::MetadataType::I64(1));
        if let Some(binary) = std::env::var_os("ZARCLIENT_TEST_BIN") {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            let server_state = Arc::clone(&state);
            let worker = std::thread::spawn(move || {
                let (socket, _) = listener.accept().unwrap();
                handle(socket, &server_state).unwrap();
            });
            let password_file = temp.path().join("join-password");
            let client_config = temp.path().join("join-client.json");
            fs::write(&password_file, b"password").unwrap();
            fs::write(&client_config, serde_json::to_vec(&serde_json::json!({
                "address": address.to_string(), "tls_ca": cert_path,
                "tls_server_name": "localhost", "username": "alice", "password_file": password_file
            })).unwrap()).unwrap();
            let output = std::process::Command::new(&binary)
                .arg("--config")
                .arg(client_config)
                .args([
                    "join-commits",
                    "--namespace",
                    "user",
                    "--archive",
                    "client-join.zar",
                    "--operation-id",
                    "cdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcd",
                    "--from",
                    "00000001",
                    "--to",
                    "00000002",
                    "--yes",
                ])
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            worker.join().unwrap();
            let files = operations::extract_archive_reader_to_memory_with_limits(
                &mut std::io::Cursor::new(fs::read(&client_join_path).unwrap()),
                operations::CommitSelection::default(),
                &operations::PasswordSet::default(),
                &operations::FilterSet::default(),
                limits,
                1024,
            )
            .unwrap();
            assert_eq!(files["moved.txt"], b"first");
            assert_eq!(files["second.txt"], b"second");
            assert!(!files.contains_key("first.txt"));
            rename_entry(
                &state,
                "alice",
                &writer,
                RenameEntry {
                    namespace: Namespace::User,
                    archive: Some("removal.zar".into()),
                    operation_id: "12345678901234567890123456789012".into(),
                    from: "first.txt".into(),
                    to: "moved.txt".into(),
                },
            )
            .unwrap();
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            let server_state = Arc::clone(&state);
            let worker = std::thread::spawn(move || {
                let (socket, _) = listener.accept().unwrap();
                handle(socket, &server_state).unwrap();
            });
            let password_file = temp.path().join("removal-password");
            let client_config = temp.path().join("removal-client.json");
            fs::write(&password_file, b"password").unwrap();
            fs::write(&client_config, serde_json::to_vec(&serde_json::json!({
                "address": address.to_string(), "tls_ca": cert_path,
                "tls_server_name": "localhost", "username": "alice", "password_file": password_file
            })).unwrap()).unwrap();
            let output = std::process::Command::new(&binary)
                .arg("--config")
                .arg(client_config)
                .args([
                    "remove-commits",
                    "--namespace",
                    "user",
                    "--archive",
                    "removal.zar",
                    "--operation-id",
                    "0123456789abcdef0123456789abcdef",
                    "--commit-id",
                    "00000002",
                    "--yes",
                ])
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            worker.join().unwrap();
            let files = operations::extract_archive_reader_to_memory_with_limits(
                &mut std::io::Cursor::new(fs::read(&removal_path).unwrap()),
                operations::CommitSelection::default(),
                &operations::PasswordSet::default(),
                &operations::FilterSet::default(),
                limits,
                1024,
            )
            .unwrap();
            assert_eq!(files["first.txt"], b"first");
            assert!(!files.contains_key("moved.txt"));
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            let server_state = Arc::clone(&state);
            let worker = std::thread::spawn(move || {
                let (socket, _) = listener.accept().unwrap();
                handle(socket, &server_state).unwrap();
            });
            let password_file = temp.path().join("details-password");
            let client_config = temp.path().join("details-client.json");
            fs::write(&password_file, b"password").unwrap();
            fs::write(&client_config, serde_json::to_vec(&serde_json::json!({
                "address": address.to_string(), "tls_ca": cert_path,
                "tls_server_name": "localhost", "username": "alice", "password_file": password_file
            })).unwrap()).unwrap();
            let output = std::process::Command::new(&binary)
                .arg("--config")
                .arg(client_config)
                .args([
                    "update-commit-details",
                    "--namespace",
                    "user",
                    "--operation-id",
                    "cccccccccccccccccccccccccccccccc",
                    "--commit-id",
                    "00000001",
                    "--clear-name",
                    "--description",
                    "revised",
                    "--yes",
                ])
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            worker.join().unwrap();
            let info = operations::info_archive_with_passwords(
                archive_path.to_str().unwrap(),
                false,
                &operations::PasswordSet::default(),
            )
            .unwrap();
            assert_eq!(info[0].name, None);
            assert_eq!(info[0].description.as_deref(), Some("revised"));
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            let server_state = Arc::clone(&state);
            let worker = std::thread::spawn(move || {
                let (socket, _) = listener.accept().unwrap();
                handle(socket, &server_state).unwrap();
            });
            let password_file = temp.path().join("metadata-password");
            let client_config = temp.path().join("metadata-client.json");
            fs::write(&password_file, b"password").unwrap();
            fs::write(&client_config, serde_json::to_vec(&serde_json::json!({
                "address": address.to_string(), "tls_ca": cert_path,
                "tls_server_name": "localhost", "username": "alice", "password_file": password_file
            })).unwrap()).unwrap();
            let output = std::process::Command::new(&binary)
                .arg("--config")
                .arg(client_config)
                .args([
                    "update-metadata",
                    "--namespace",
                    "user",
                    "--operation-id",
                    "99999999999999999999999999999999",
                    "--set",
                    "revision=2",
                    "--set-string",
                    "code=007",
                    "--remove",
                    "title",
                    "--yes",
                ])
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            worker.join().unwrap();
            let bytes = fs::read(&archive_path).unwrap();
            let metadata = operations::read_selected_custom_metadata_from_reader_with_limits(
                &mut std::io::Cursor::new(bytes),
                operations::CommitSelection::default(),
                &operations::PasswordSet::default(),
                limits,
            )
            .unwrap();
            assert!(!metadata.contains_key("title"));
            assert_eq!(metadata["revision"], zarlib::MetadataType::I64(2));
            assert_eq!(metadata["code"], zarlib::MetadataType::String("007".into()));
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            let server_state = Arc::clone(&state);
            let worker = std::thread::spawn(move || {
                let (socket, _) = listener.accept().unwrap();
                handle(socket, &server_state).unwrap();
            });
            let password_file = temp.path().join("password");
            let client_config = temp.path().join("rename-client.json");
            fs::write(&password_file, b"password").unwrap();
            fs::write(
                &client_config,
                serde_json::to_vec(&serde_json::json!({
                    "address": address.to_string(), "tls_ca": cert_path,
                    "tls_server_name": "localhost", "username": "alice",
                    "password_file": password_file
                }))
                .unwrap(),
            )
            .unwrap();
            let output = std::process::Command::new(&binary)
                .arg("--config")
                .arg(client_config)
                .args([
                    "rename-entry",
                    "--namespace",
                    "user",
                    "--operation-id",
                    "66666666666666666666666666666666",
                    "--from",
                    "second.txt",
                    "--to",
                    "client-renamed.txt",
                    "--yes",
                ])
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            worker.join().unwrap();
            let renamed = fs::read(&archive_path).unwrap();
            let renamed_files = operations::extract_archive_reader_to_memory_with_limits(
                &mut std::io::Cursor::new(renamed),
                operations::CommitSelection::default(),
                &operations::PasswordSet::default(),
                &operations::FilterSet::default(),
                limits,
                1024,
            )
            .unwrap();
            assert_eq!(renamed_files["client-renamed.txt"], b"second");
            assert!(!renamed_files.contains_key("second.txt"));
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            let server_state = Arc::clone(&state);
            let worker = std::thread::spawn(move || {
                let (socket, _) = listener.accept().unwrap();
                handle(socket, &server_state).unwrap();
            });
            let password_file = temp.path().join("password");
            let client_config = temp.path().join("client.json");
            fs::write(&password_file, b"password").unwrap();
            fs::write(
                &client_config,
                serde_json::to_vec(&serde_json::json!({
                    "address": address.to_string(), "tls_ca": cert_path,
                    "tls_server_name": "localhost", "username": "alice",
                    "password_file": password_file
                }))
                .unwrap(),
            )
            .unwrap();
            let output = std::process::Command::new(binary)
                .arg("--config")
                .arg(client_config)
                .args([
                    "delete-entries",
                    "--namespace",
                    "user",
                    "--operation-id",
                    "33333333333333333333333333333333",
                    "--path",
                    "client-renamed.txt",
                    "--yes",
                ])
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            worker.join().unwrap();
            let updated = fs::read(&archive_path).unwrap();
            let remaining = operations::extract_archive_reader_to_memory_with_limits(
                &mut std::io::Cursor::new(updated),
                operations::CommitSelection::default(),
                &operations::PasswordSet::default(),
                &operations::FilterSet::default(),
                limits,
                1024,
            )
            .unwrap();
            assert!(remaining.is_empty());
        }
        drop(state);
        let (_, restarted) = build_state(config()).unwrap();
        assert_eq!(
            operation_status(
                &restarted,
                "alice",
                &writer,
                OperationStatus {
                    operation_id: "abababababababababababababababab".into()
                }
            )
            .unwrap()["status"],
            "committed"
        );
        assert_eq!(
            operation_status(
                &restarted,
                "alice",
                &writer,
                OperationStatus {
                    operation_id: "abcdefabcdefabcdefabcdefabcdefab".into()
                }
            )
            .unwrap()["status"],
            "failed"
        );
        assert_eq!(
            operation_status(
                &restarted,
                "alice",
                &writer,
                OperationStatus {
                    operation_id: "00000000000000000000000000000000".into()
                }
            )
            .unwrap()["status"],
            "committed"
        );
        assert_eq!(
            operation_status(
                &restarted,
                "alice",
                &writer,
                OperationStatus {
                    operation_id: "ffffffffffffffffffffffffffffffff".into()
                }
            )
            .unwrap()["status"],
            "failed"
        );
        assert_eq!(
            operation_status(
                &restarted,
                "alice",
                &writer,
                OperationStatus {
                    operation_id: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into()
                }
            )
            .unwrap()["status"],
            "committed"
        );
        assert_eq!(
            operation_status(
                &restarted,
                "alice",
                &writer,
                OperationStatus {
                    operation_id: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".into()
                }
            )
            .unwrap()["status"],
            "failed"
        );
        assert_eq!(
            operation_status(
                &restarted,
                "alice",
                &writer,
                OperationStatus {
                    operation_id: "88888888888888888888888888888888".into()
                }
            )
            .unwrap()["status"],
            "committed"
        );
        assert_eq!(
            operation_status(
                &restarted,
                "alice",
                &writer,
                OperationStatus {
                    operation_id: "77777777777777777777777777777777".into()
                }
            )
            .unwrap()["status"],
            "failed"
        );
        assert_eq!(
            operation_status(
                &restarted,
                "alice",
                &writer,
                OperationStatus {
                    operation_id: "55555555555555555555555555555555".into()
                }
            )
            .unwrap()["status"],
            "committed"
        );
        assert_eq!(
            operation_status(
                &restarted,
                "alice",
                &writer,
                OperationStatus {
                    operation_id: "44444444444444444444444444444444".into()
                }
            )
            .unwrap()["status"],
            "failed"
        );
        assert_eq!(
            operation_status(
                &restarted,
                "alice",
                &writer,
                OperationStatus {
                    operation_id: "22222222222222222222222222222222".into()
                }
            )
            .unwrap()["status"],
            "committed"
        );
    }

    #[test]
    fn negotiates_only_known_capabilities() {
        assert!(supports_hello(
            serde_json::json!({"capabilities": ["list-entries"]})
        ));
        assert!(!supports_hello(
            serde_json::json!({"capabilities": ["unknown-capability"]})
        ));
        assert!(!supports_hello(
            serde_json::json!({"capabilities": [], "extra": true})
        ));
    }

    #[test]
    fn authenticated_info_and_unsupported_operation() {
        let directory = tempfile::tempdir().unwrap();
        let public = directory.path().join("public");
        let users = directory.path().join("users");
        fs::create_dir(&public).unwrap();
        fs::create_dir(&users).unwrap();
        fs::create_dir(users.join("user_alice")).unwrap();
        fs::create_dir(users.join("user_bob")).unwrap();
        let archive = include_bytes!("../../../testdata/small_archive.zar");
        let first = directory.path().join("first.txt");
        let second = directory.path().join("second.txt");
        fs::write(&first, b"first").unwrap();
        fs::write(&second, b"second").unwrap();
        let public_path = public.join("public.zar");
        let filters = operations::FilterSet::default();
        operations::create_archive_with_commit_details(
            public_path.to_str().unwrap(),
            &[first],
            false,
            operations::EncodingOptions::default(),
            None,
            None,
            operations::CreateFilterOptions {
                input: operations::CreateInputOptions::default(),
                filters: &filters,
            },
            operations::CommitDetails {
                name: Some("first"),
                description: None,
            },
        )
        .unwrap();
        operations::add_archive_with_commit_details(
            public_path.to_str().unwrap(),
            &[second],
            operations::EncodingOptions::default(),
            None,
            operations::AddInputOptions::default(),
            &filters,
            None,
            &operations::PasswordSet::default(),
            operations::CommitDetails {
                name: Some("second"),
                description: None,
            },
        )
        .unwrap();
        fs::write(users.join("user_alice").join("alice.zar"), archive).unwrap();
        fs::write(users.join("user_bob").join("private.zar"), []).unwrap();
        let cert = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
        let cert_path = directory.path().join("cert.pem");
        let key_path = directory.path().join("key.pem");
        fs::write(&cert_path, cert.cert.pem()).unwrap();
        fs::write(&key_path, cert.signing_key.serialize_pem()).unwrap();
        let config = Config {
            name: "test".into(),
            bind: "127.0.0.1:0".into(),
            tls_cert: cert_path.clone(),
            tls_key: key_path,
            data: Some(public),
            user_data: Some(users.clone()),
            users: vec![
                User {
                    username: "alice".into(),
                    password_hash: auth::hash_password(b"password").unwrap(),
                    permissions: Permissions {
                        list: true,
                        ..Permissions::default()
                    },
                },
                User {
                    username: "bob".into(),
                    password_hash: auth::hash_password(b"password").unwrap(),
                    permissions: Permissions::default(),
                },
                User {
                    username: "charlie".into(),
                    password_hash: auth::hash_password(b"password").unwrap(),
                    permissions: Permissions {
                        list: true,
                        read_metadata: true,
                        ..Permissions::default()
                    },
                },
                User {
                    username: "dana".into(),
                    password_hash: auth::hash_password(b"password").unwrap(),
                    permissions: Permissions {
                        read_metadata: true,
                        ..Permissions::default()
                    },
                },
                User {
                    username: "eve".into(),
                    password_hash: auth::hash_password(b"password").unwrap(),
                    permissions: Permissions {
                        read: true,
                        ..Permissions::default()
                    },
                },
                User {
                    username: "mallory".into(),
                    password_hash: auth::hash_password(b"password").unwrap(),
                    permissions: Permissions {
                        read: true,
                        ..Permissions::default()
                    },
                },
            ],
            requests_per_minute: 0,
            max_connections: 1,
            timeout_seconds: 5,
            login_attempts: 10,
            login_interval_seconds: 60,
            max_transfer_bytes: DEFAULT_MAX_TRANSFER_BYTES,
        };
        let (_, state) = build_state(config).unwrap();
        assert!(
            list_archives(&state, "nobody", Namespace::User)
                .unwrap()
                .is_empty()
        );
        assert!(!users.join("user_nobody").exists());
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let client_binary = std::env::var_os("ZARCLIENT_TEST_BIN");
        let total_connections = if client_binary.is_some() { 11 } else { 9 };
        let worker = std::thread::spawn(move || {
            let mut workers = Vec::new();
            for _ in 0..total_connections {
                let (socket, _) = listener.accept().unwrap();
                let state = Arc::clone(&state);
                workers.push(std::thread::spawn(move || handle(socket, &state).is_ok()));
            }
            for worker in workers {
                assert!(worker.join().unwrap());
            }
        });
        let socket = TcpStream::connect(address).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        socket
            .set_write_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut connection =
            tls::client(socket, tls::client_config(&cert_path).unwrap(), "localhost").unwrap();
        auth::authenticate_client(&mut connection, "alice", b"password").unwrap();
        let hello = protocol::Request {
            version: protocol::VERSION,
            id: 1,
            operation: "hello".into(),
            parameters: serde_json::json!({"capabilities": ["list-entries"]}),
        };
        protocol::write_message(&mut connection, &hello).unwrap();
        let reply: protocol::Response = protocol::read_message(&mut connection).unwrap();
        assert!(reply.error.is_none());
        let info = protocol::Request {
            version: protocol::VERSION,
            id: 2,
            operation: "info".into(),
            parameters: serde_json::Value::Null,
        };
        protocol::write_message(&mut connection, &info).unwrap();
        let reply: protocol::Response = protocol::read_message(&mut connection).unwrap();
        let result = reply.result.unwrap();
        assert_eq!(result["name"], "test");
        assert_eq!(result["permissions"]["list"], true);
        assert_eq!(result["permissions"]["write"], false);
        assert_eq!(
            result["archives"]["public"],
            serde_json::json!(["public.zar"])
        );
        assert_eq!(result["archives"]["user"], serde_json::json!(["alice.zar"]));
        let listing = protocol::Request {
            version: protocol::VERSION,
            id: 3,
            operation: "list-archives".into(),
            parameters: serde_json::json!({"namespace": "user"}),
        };
        protocol::write_message(&mut connection, &listing).unwrap();
        let reply: protocol::Response = protocol::read_message(&mut connection).unwrap();
        assert_eq!(
            reply.result.unwrap()["archives"],
            serde_json::json!(["alice.zar"])
        );
        let commits = protocol::Request {
            version: protocol::VERSION,
            id: 13,
            operation: "list-commits".into(),
            parameters: serde_json::json!({"namespace": "public", "archive": "public.zar"}),
        };
        protocol::write_message(&mut connection, &commits).unwrap();
        let reply: protocol::Response = protocol::read_message(&mut connection).unwrap();
        assert_eq!(
            reply.result.unwrap(),
            serde_json::json!({"commits": ["00000001", "00000002"]})
        );
        let invalid = protocol::Request {
            version: protocol::VERSION,
            id: 4,
            operation: "list-archives".into(),
            parameters: serde_json::json!({"namespace": "user", "username": "bob"}),
        };
        protocol::write_message(&mut connection, &invalid).unwrap();
        let reply: protocol::Response = protocol::read_message(&mut connection).unwrap();
        assert_eq!(reply.error.unwrap().code, "invalid_request");
        let entries = protocol::Request {
            version: protocol::VERSION,
            id: 6,
            operation: "list-entries".into(),
            parameters: serde_json::json!({"namespace": "user"}),
        };
        protocol::write_message(&mut connection, &entries).unwrap();
        let reply: protocol::Response = protocol::read_message(&mut connection).unwrap();
        let result = reply.result.unwrap();
        let listed = result["entries"].as_array().unwrap();
        assert!(!listed.is_empty());
        assert!(
            listed
                .iter()
                .all(|entry| entry.as_object().unwrap().len() == 2
                    && entry["path"].is_string()
                    && entry["type"].is_string())
        );
        let public_entries = protocol::Request {
            version: protocol::VERSION,
            id: 9,
            operation: "list-entries".into(),
            parameters: serde_json::json!({"namespace": "public", "archive": "public.zar", "patterns": ["__not_present__"]}),
        };
        protocol::write_message(&mut connection, &public_entries).unwrap();
        let reply: protocol::Response = protocol::read_message(&mut connection).unwrap();
        assert_eq!(reply.result.unwrap()["entries"], serde_json::json!([]));
        let invalid_selection = protocol::Request {
            version: protocol::VERSION,
            id: 10,
            operation: "list-entries".into(),
            parameters: serde_json::json!({"namespace": "user", "from": "00000000", "to": "missing"}),
        };
        protocol::write_message(&mut connection, &invalid_selection).unwrap();
        let reply: protocol::Response = protocol::read_message(&mut connection).unwrap();
        assert_eq!(reply.error.unwrap().code, "invalid_archive");
        let traversal = protocol::Request {
            version: protocol::VERSION,
            id: 7,
            operation: "list-entries".into(),
            parameters: serde_json::json!({"namespace": "public", "archive": "../alice.zar"}),
        };
        protocol::write_message(&mut connection, &traversal).unwrap();
        let reply: protocol::Response = protocol::read_message(&mut connection).unwrap();
        assert_eq!(reply.error.unwrap().code, "invalid_request");
        let name_selection = protocol::Request {
            version: protocol::VERSION,
            id: 8,
            operation: "list-entries".into(),
            parameters: serde_json::json!({"namespace": "user", "commit_names": ["*"]}),
        };
        protocol::write_message(&mut connection, &name_selection).unwrap();
        let reply: protocol::Response = protocol::read_message(&mut connection).unwrap();
        assert_eq!(reply.error.unwrap().code, "unauthorized");
        let last_name = protocol::Request {
            version: protocol::VERSION,
            id: 11,
            operation: "list-entries".into(),
            parameters: serde_json::json!({"namespace": "public", "archive": "public.zar", "last_name": "first"}),
        };
        protocol::write_message(&mut connection, &last_name).unwrap();
        let reply: protocol::Response = protocol::read_message(&mut connection).unwrap();
        assert_eq!(reply.error.unwrap().code, "unauthorized");
        let password_request = protocol::Request {
            version: protocol::VERSION,
            id: 14,
            operation: "list-entries".into(),
            parameters: serde_json::json!({"namespace": "public", "archive": "encrypted.zar", "passwords": {"default": true, "commits": ["00000002"]}}),
        };
        protocol::write_message(&mut connection, &password_request).unwrap();
        let reply: protocol::Response = protocol::read_message(&mut connection).unwrap();
        assert_eq!(reply.error.unwrap().code, "unsupported");
        let denied_metadata = protocol::Request {
            version: protocol::VERSION,
            id: 19,
            operation: "read-metadata".into(),
            parameters: serde_json::json!({"namespace": "public", "archive": "public.zar", "passwords": {"default": true, "commits": []}}),
        };
        protocol::write_message(&mut connection, &denied_metadata).unwrap();
        let reply: protocol::Response = protocol::read_message(&mut connection).unwrap();
        assert_eq!(reply.error.unwrap().code, "unauthorized");
        let unsupported = protocol::Request {
            version: protocol::VERSION,
            id: 5,
            operation: "upload".into(),
            parameters: serde_json::Value::Null,
        };
        protocol::write_message(&mut connection, &unsupported).unwrap();
        let reply: protocol::Response = protocol::read_message(&mut connection).unwrap();
        assert_eq!(reply.error.unwrap().code, "unsupported");
        drop(connection);
        let socket = TcpStream::connect(address).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        socket
            .set_write_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut connection =
            tls::client(socket, tls::client_config(&cert_path).unwrap(), "localhost").unwrap();
        auth::authenticate_client(&mut connection, "bob", b"password").unwrap();
        protocol::write_message(&mut connection, &hello).unwrap();
        let _: protocol::Response = protocol::read_message(&mut connection).unwrap();
        protocol::write_message(&mut connection, &info).unwrap();
        let reply: protocol::Response = protocol::read_message(&mut connection).unwrap();
        assert!(reply.result.unwrap().get("archives").is_none());
        protocol::write_message(&mut connection, &listing).unwrap();
        let reply: protocol::Response = protocol::read_message(&mut connection).unwrap();
        assert_eq!(reply.error.unwrap().code, "unauthorized");
        protocol::write_message(&mut connection, &entries).unwrap();
        let reply: protocol::Response = protocol::read_message(&mut connection).unwrap();
        assert_eq!(reply.error.unwrap().code, "unauthorized");
        protocol::write_message(&mut connection, &commits).unwrap();
        let reply: protocol::Response = protocol::read_message(&mut connection).unwrap();
        assert_eq!(reply.error.unwrap().code, "unauthorized");
        protocol::write_message(&mut connection, &password_request).unwrap();
        let reply: protocol::Response = protocol::read_message(&mut connection).unwrap();
        assert_eq!(reply.error.unwrap().code, "unauthorized");
        drop(connection);
        let public_path = directory.path().join("public").join("public.zar");
        operations::update_custom_metadata(
            public_path.to_str().unwrap(),
            &[
                (
                    "author".into(),
                    zarlib::MetadataType::String("alice".into()),
                ),
                ("revision".into(), zarlib::MetadataType::I64(4)),
                ("ratio".into(), zarlib::MetadataType::F64(1.25)),
            ],
            &[],
        )
        .unwrap();
        operations::update_custom_metadata(public_path.to_str().unwrap(), &[], &["author".into()])
            .unwrap();
        let encrypted_path = directory.path().join("public").join("encrypted.zar");
        let secret_first = directory.path().join("secret-first.txt");
        let secret_second = directory.path().join("secret-second.txt");
        fs::write(&secret_first, b"one").unwrap();
        fs::write(&secret_second, b"two").unwrap();
        let first_encryption = Some((
            b"first password".as_slice(),
            zarlib::ContentAead::Aes256Gcm,
            zarlib::EncryptionScope::Header,
        ));
        let second_encryption = Some((
            b"second password".as_slice(),
            zarlib::ContentAead::Aes256Gcm,
            zarlib::EncryptionScope::Header,
        ));
        operations::create_archive_with_commit_details(
            encrypted_path.to_str().unwrap(),
            &[secret_first],
            false,
            operations::EncodingOptions::default(),
            first_encryption,
            None,
            operations::CreateFilterOptions {
                input: operations::CreateInputOptions::default(),
                filters: &filters,
            },
            operations::CommitDetails {
                name: Some("first"),
                description: None,
            },
        )
        .unwrap();
        operations::add_archive_with_commit_details(
            encrypted_path.to_str().unwrap(),
            &[secret_second],
            operations::EncodingOptions::default(),
            None,
            operations::AddInputOptions::default(),
            &filters,
            second_encryption,
            &operations::PasswordSet::new(Some(b"first password".to_vec())),
            operations::CommitDetails {
                name: Some("second"),
                description: None,
            },
        )
        .unwrap();
        let socket = TcpStream::connect(address).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        socket
            .set_write_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut connection =
            tls::client(socket, tls::client_config(&cert_path).unwrap(), "localhost").unwrap();
        auth::authenticate_client(&mut connection, "charlie", b"password").unwrap();
        let password_hello = protocol::Request {
            version: protocol::VERSION,
            id: 1,
            operation: "hello".into(),
            parameters: serde_json::json!({"capabilities": ["list-entries", "archive-passwords-v1"]}),
        };
        protocol::write_message(&mut connection, &password_hello).unwrap();
        let _: protocol::Response = protocol::read_message(&mut connection).unwrap();
        let metadata = protocol::Request {
            version: protocol::VERSION,
            id: 20,
            operation: "read-metadata".into(),
            parameters: serde_json::json!({"namespace": "public", "archive": "public.zar"}),
        };
        protocol::write_message(&mut connection, &metadata).unwrap();
        let reply: protocol::Response = protocol::read_message(&mut connection).unwrap();
        assert_eq!(
            reply.result.unwrap(),
            serde_json::json!({"metadata": {
                "revision": {"type": "i64", "value": 4},
                "ratio": {"type": "f64", "value": 1.25}
            }})
        );
        let selected_metadata = protocol::Request {
            version: protocol::VERSION,
            id: 21,
            operation: "read-metadata".into(),
            parameters: serde_json::json!({"namespace": "public", "archive": "public.zar", "to": "00000003"}),
        };
        protocol::write_message(&mut connection, &selected_metadata).unwrap();
        let reply: protocol::Response = protocol::read_message(&mut connection).unwrap();
        assert_eq!(
            reply.result.unwrap()["metadata"]["author"],
            serde_json::json!({"type": "string", "value": "alice"})
        );
        let bad_metadata_filter = protocol::Request {
            version: protocol::VERSION,
            id: 24,
            operation: "read-metadata".into(),
            parameters: serde_json::json!({"namespace": "public", "archive": "public.zar", "patterns": ["*"]}),
        };
        protocol::write_message(&mut connection, &bad_metadata_filter).unwrap();
        let reply: protocol::Response = protocol::read_message(&mut connection).unwrap();
        assert_eq!(reply.error.unwrap().code, "invalid_request");
        let locked_metadata = protocol::Request {
            version: protocol::VERSION,
            id: 22,
            operation: "read-metadata".into(),
            parameters: serde_json::json!({"namespace": "public", "archive": "encrypted.zar"}),
        };
        protocol::write_message(&mut connection, &locked_metadata).unwrap();
        let reply: protocol::Response = protocol::read_message(&mut connection).unwrap();
        assert_eq!(reply.error.unwrap().code, "invalid_archive");
        let unlocked_metadata = protocol::Request {
            version: protocol::VERSION,
            id: 23,
            operation: "read-metadata".into(),
            parameters: serde_json::json!({"namespace": "public", "archive": "encrypted.zar", "passwords": {"default": true, "commits": ["00000002"]}}),
        };
        protocol::write_message(&mut connection, &unlocked_metadata).unwrap();
        let reply: protocol::Response = protocol::read_message(&mut connection).unwrap();
        assert_eq!(
            reply.result.unwrap(),
            serde_json::json!({"send_passwords": true})
        );
        protocol::write_secret(&mut connection, b"first password").unwrap();
        protocol::write_secret(&mut connection, b"second password").unwrap();
        let reply: protocol::Response = protocol::read_message(&mut connection).unwrap();
        assert_eq!(reply.result.unwrap(), serde_json::json!({"metadata": {}}));
        protocol::write_message(&mut connection, &last_name).unwrap();
        let reply: protocol::Response = protocol::read_message(&mut connection).unwrap();
        assert_eq!(
            reply.result.unwrap()["entries"],
            serde_json::json!([{"path": "first.txt", "type": "file"}])
        );
        let conflicting = protocol::Request {
            version: protocol::VERSION,
            id: 12,
            operation: "list-entries".into(),
            parameters: serde_json::json!({"namespace": "public", "archive": "public.zar", "last_name": "first", "from": "00000001"}),
        };
        protocol::write_message(&mut connection, &conflicting).unwrap();
        let reply: protocol::Response = protocol::read_message(&mut connection).unwrap();
        assert_eq!(reply.error.unwrap().code, "invalid_request");
        let locked = protocol::Request {
            version: protocol::VERSION,
            id: 15,
            operation: "list-entries".into(),
            parameters: serde_json::json!({"namespace": "public", "archive": "encrypted.zar"}),
        };
        protocol::write_message(&mut connection, &locked).unwrap();
        let reply: protocol::Response = protocol::read_message(&mut connection).unwrap();
        assert_eq!(reply.error.unwrap().code, "invalid_archive");
        protocol::write_message(&mut connection, &password_request).unwrap();
        let reply: protocol::Response = protocol::read_message(&mut connection).unwrap();
        assert_eq!(
            reply.result.unwrap(),
            serde_json::json!({"send_passwords": true})
        );
        protocol::write_secret(&mut connection, b"first password").unwrap();
        protocol::write_secret(&mut connection, b"second password").unwrap();
        let reply: protocol::Response = protocol::read_message(&mut connection).unwrap();
        assert_eq!(
            reply.result.unwrap()["entries"],
            serde_json::json!([
                {"path": "secret-first.txt", "type": "file"},
                {"path": "secret-second.txt", "type": "file"}
            ])
        );
        let named_with_overrides = protocol::Request {
            version: protocol::VERSION,
            id: 17,
            operation: "list-entries".into(),
            parameters: serde_json::json!({"namespace": "public", "archive": "encrypted.zar", "last_name": "first", "passwords": {"default": false, "commits": ["00000001", "00000002"]}}),
        };
        protocol::write_message(&mut connection, &named_with_overrides).unwrap();
        let reply: protocol::Response = protocol::read_message(&mut connection).unwrap();
        assert_eq!(
            reply.result.unwrap(),
            serde_json::json!({"send_passwords": true})
        );
        protocol::write_secret(&mut connection, b"first password").unwrap();
        protocol::write_secret(&mut connection, b"second password").unwrap();
        let reply: protocol::Response = protocol::read_message(&mut connection).unwrap();
        assert_eq!(
            reply.result.unwrap()["entries"],
            serde_json::json!([{"path": "secret-first.txt", "type": "file"}])
        );
        protocol::write_message(&mut connection, &password_request).unwrap();
        let _: protocol::Response = protocol::read_message(&mut connection).unwrap();
        protocol::write_secret(&mut connection, b"incorrect").unwrap();
        protocol::write_secret(&mut connection, b"second password").unwrap();
        let reply: protocol::Response = protocol::read_message(&mut connection).unwrap();
        assert_eq!(reply.error.unwrap().code, "invalid_archive");
        let duplicate_passwords = protocol::Request {
            version: protocol::VERSION,
            id: 16,
            operation: "list-entries".into(),
            parameters: serde_json::json!({"namespace": "public", "archive": "encrypted.zar", "passwords": {"default": false, "commits": ["00000001", "00000001"]}}),
        };
        protocol::write_message(&mut connection, &duplicate_passwords).unwrap();
        let reply: protocol::Response = protocol::read_message(&mut connection).unwrap();
        assert_eq!(reply.error.unwrap().code, "invalid_request");
        let invalid_pattern = protocol::Request {
            version: protocol::VERSION,
            id: 18,
            operation: "list-entries".into(),
            parameters: serde_json::json!({"namespace": "public", "archive": "encrypted.zar", "patterns": ["["], "passwords": {"default": true, "commits": []}}),
        };
        protocol::write_message(&mut connection, &invalid_pattern).unwrap();
        let reply: protocol::Response = protocol::read_message(&mut connection).unwrap();
        assert_eq!(reply.error.unwrap().code, "invalid_request");
        drop(connection);
        let socket = TcpStream::connect(address).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        socket
            .set_write_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut connection =
            tls::client(socket, tls::client_config(&cert_path).unwrap(), "localhost").unwrap();
        auth::authenticate_client(&mut connection, "dana", b"password").unwrap();
        protocol::write_message(&mut connection, &hello).unwrap();
        let _: protocol::Response = protocol::read_message(&mut connection).unwrap();
        protocol::write_message(&mut connection, &metadata).unwrap();
        let reply: protocol::Response = protocol::read_message(&mut connection).unwrap();
        assert_eq!(reply.result.unwrap()["metadata"]["revision"]["value"], 4);
        protocol::write_message(&mut connection, &public_entries).unwrap();
        let reply: protocol::Response = protocol::read_message(&mut connection).unwrap();
        assert_eq!(reply.error.unwrap().code, "unauthorized");
        drop(connection);
        let socket = TcpStream::connect(address).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        socket
            .set_write_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut connection =
            tls::client(socket, tls::client_config(&cert_path).unwrap(), "localhost").unwrap();
        auth::authenticate_client(&mut connection, "eve", b"password").unwrap();
        let download_hello = protocol::Request {
            version: protocol::VERSION,
            id: 1,
            operation: "hello".into(),
            parameters: serde_json::json!({"capabilities": ["download", "block-stream-v1"]}),
        };
        protocol::write_message(&mut connection, &download_hello).unwrap();
        let reply: protocol::Response = protocol::read_message(&mut connection).unwrap();
        assert!(reply.error.is_none());
        let download = protocol::Request {
            version: protocol::VERSION,
            id: 2,
            operation: "download".into(),
            parameters: serde_json::json!({"namespace": "public", "archive": "public.zar", "to": "00000001"}),
        };
        protocol::write_message(&mut connection, &download).unwrap();
        let reply: protocol::Response = protocol::read_message(&mut connection).unwrap();
        assert_eq!(reply.result.unwrap()["stream"], "ZARREC01");
        let mut bytes = Vec::new();
        let mut stream = Some(&mut connection);
        operations::receive_recoverable_stream(
            &mut bytes,
            operations::StreamRecoveryOptions {
                max_reconnects: 0,
                reconnect_delay: Duration::ZERO,
            },
            || {
                stream
                    .take()
                    .ok_or_else(|| std::io::Error::other("connection already used"))
            },
        )
        .unwrap();
        let reply: protocol::Response = protocol::read_message(&mut connection).unwrap();
        assert_eq!(reply.result.unwrap(), serde_json::json!({"complete": true}));
        let limits = operations::ArchiveListingLimits {
            validation: zarlib::CommitValidationLimits::default(),
            max_commits: 1,
            max_total_header_size: 16 * 1024 * 1024,
        };
        let extracted = operations::extract_archive_reader_to_memory_with_limits(
            &mut std::io::Cursor::new(&bytes),
            operations::CommitSelection::default(),
            &operations::PasswordSet::default(),
            &operations::FilterSet::default(),
            limits,
            32 * 1024 * 1024,
        )
        .unwrap();
        assert_eq!(extracted.len(), 1);
        assert_eq!(extracted["first.txt"], b"first");
        let metadata = operations::read_selected_custom_metadata_from_reader_with_limits(
            &mut std::io::Cursor::new(bytes),
            operations::CommitSelection::default(),
            &operations::PasswordSet::default(),
            limits,
        )
        .unwrap();
        assert!(metadata.is_empty());
        drop(connection);
        let changing_path = directory.path().join("public").join("changing.zar");
        fs::copy(&public_path, &changing_path).unwrap();
        let socket = TcpStream::connect(address).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        socket
            .set_write_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut connection =
            tls::client(socket, tls::client_config(&cert_path).unwrap(), "localhost").unwrap();
        auth::authenticate_client(&mut connection, "eve", b"password").unwrap();
        protocol::write_message(&mut connection, &download_hello).unwrap();
        let _: protocol::Response = protocol::read_message(&mut connection).unwrap();
        let changing = protocol::Request {
            version: protocol::VERSION,
            id: 2,
            operation: "download".into(),
            parameters: serde_json::json!({"namespace": "public", "archive": "changing.zar", "to": "00000001"}),
        };
        protocol::write_message(&mut connection, &changing).unwrap();
        let reply: protocol::Response = protocol::read_message(&mut connection).unwrap();
        assert_eq!(reply.result.unwrap()["stream"], "ZARREC01");
        struct ChangeBeforeFinalAck<'a> {
            connection: &'a mut tls::Connection,
            path: PathBuf,
        }
        impl std::io::Read for ChangeBeforeFinalAck<'_> {
            fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
                self.connection.read(bytes)
            }
        }
        impl std::io::Write for ChangeBeforeFinalAck<'_> {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                if bytes.len() == 25 && bytes[0] == 2 {
                    fs::write(&self.path, b"changed")?;
                }
                self.connection.write(bytes)
            }
            fn flush(&mut self) -> std::io::Result<()> {
                self.connection.flush()
            }
        }
        let mut wrapped = Some(ChangeBeforeFinalAck {
            connection: &mut connection,
            path: changing_path,
        });
        operations::receive_recoverable_stream(
            &mut Vec::new(),
            operations::StreamRecoveryOptions {
                max_reconnects: 0,
                reconnect_delay: Duration::ZERO,
            },
            || {
                wrapped
                    .take()
                    .ok_or_else(|| std::io::Error::other("connection already used"))
            },
        )
        .unwrap();
        let reply: protocol::Response = protocol::read_message(&mut connection).unwrap();
        assert_eq!(reply.error.unwrap().code, "conflict");
        drop(connection);
        let resume_hello = protocol::Request {
            version: protocol::VERSION,
            id: 1,
            operation: "hello".into(),
            parameters: serde_json::json!({"capabilities": ["download", "block-stream-v1", "download-resume-v1"]}),
        };
        let connect = |username: &str| {
            let socket = TcpStream::connect(address).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            socket
                .set_write_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut connection =
                tls::client(socket, tls::client_config(&cert_path).unwrap(), "localhost").unwrap();
            auth::authenticate_client(&mut connection, username, b"password").unwrap();
            protocol::write_message(&mut connection, &resume_hello).unwrap();
            let reply: protocol::Response = protocol::read_message(&mut connection).unwrap();
            assert!(reply.error.is_none());
            connection
        };
        let mut connection = connect("eve");
        protocol::write_message(&mut connection, &download).unwrap();
        let reply: protocol::Response = protocol::read_message(&mut connection).unwrap();
        let transfer_id = reply.result.unwrap()["transfer_id"]
            .as_str()
            .unwrap()
            .to_owned();
        drop(connection);
        let attach = protocol::Request {
            version: protocol::VERSION,
            id: 3,
            operation: "download-attach".into(),
            parameters: serde_json::json!({"transfer_id": transfer_id}),
        };
        let mut other = connect("mallory");
        protocol::write_message(&mut other, &attach).unwrap();
        let reply: protocol::Response = protocol::read_message(&mut other).unwrap();
        assert_eq!(reply.error.unwrap().code, "not_found");
        drop(other);
        let mut resumed = connect("eve");
        protocol::write_message(&mut resumed, &attach).unwrap();
        let reply: protocol::Response = protocol::read_message(&mut resumed).unwrap();
        assert_eq!(reply.result.unwrap(), serde_json::json!({"attached": true}));
        let mut stream = Some(&mut resumed);
        let mut bytes = Vec::new();
        operations::receive_recoverable_stream(
            &mut bytes,
            operations::StreamRecoveryOptions {
                max_reconnects: 0,
                reconnect_delay: Duration::ZERO,
            },
            || {
                stream
                    .take()
                    .ok_or_else(|| std::io::Error::other("connection already used"))
            },
        )
        .unwrap();
        let reply: protocol::Response = protocol::read_message(&mut resumed).unwrap();
        assert_eq!(reply.result.unwrap(), serde_json::json!({"complete": true}));
        let files = operations::extract_archive_reader_to_memory_with_limits(
            &mut std::io::Cursor::new(bytes),
            operations::CommitSelection::default(),
            &operations::PasswordSet::default(),
            &operations::FilterSet::default(),
            limits,
            32 * 1024 * 1024,
        )
        .unwrap();
        assert_eq!(files["first.txt"], b"first");
        drop(resumed);
        if let Some(client_binary) = client_binary {
            let password_path = directory.path().join("client-password");
            fs::write(&password_path, b"password").unwrap();
            let config_path = directory.path().join("client.json");
            fs::write(
                &config_path,
                serde_json::to_vec(&serde_json::json!({
                    "address": address.to_string(), "tls_ca": cert_path,
                    "tls_server_name": "localhost", "username": "eve",
                    "password_file": password_path, "timeout_seconds": 5
                }))
                .unwrap(),
            )
            .unwrap();
            let destination = directory.path().join("download.zar");
            let run_client = || {
                std::process::Command::new(&client_binary)
                    .arg("--config")
                    .arg(&config_path)
                    .args([
                        "download",
                        "--namespace",
                        "public",
                        "--archive",
                        "public.zar",
                        "--to",
                        "00000001",
                        "--destination",
                    ])
                    .arg(&destination)
                    .output()
                    .unwrap()
            };
            let output = run_client();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            let output = run_client();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            let commits = operations::info_archive_with_passwords(
                destination.to_str().unwrap(),
                false,
                &operations::PasswordSet::default(),
            )
            .unwrap();
            assert_eq!(commits.len(), 2);
            let files = operations::extract_archive_to_memory(
                destination.to_str().unwrap(),
                None,
                None,
                None,
                0,
            )
            .unwrap();
            assert_eq!(files["first.txt"], b"first");
        }
        worker.join().unwrap();
    }

    #[test]
    fn usernames_are_portable() {
        for invalid in [".", "..", "alice.", "CON", "con.txt", "a/b", "u@host"] {
            assert!(!portable_username(invalid));
        }
        assert!(portable_username("alice-1"));
    }

    #[test]
    fn request_limit_is_global_and_resets() {
        let directory = tempfile::tempdir().unwrap();
        let cert = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
        let cert_path = directory.path().join("cert.pem");
        let key_path = directory.path().join("key.pem");
        fs::write(&cert_path, cert.cert.pem()).unwrap();
        fs::write(&key_path, cert.signing_key.serialize_pem()).unwrap();
        let config = Config {
            name: "test".into(),
            bind: "127.0.0.1:0".into(),
            tls_cert: cert_path,
            tls_key: key_path,
            data: Some(directory.path().to_owned()),
            user_data: None,
            users: vec![User {
                username: "alice".into(),
                password_hash: auth::hash_password(b"password").unwrap(),
                permissions: Permissions::default(),
            }],
            requests_per_minute: 1,
            max_connections: 0,
            timeout_seconds: 5,
            login_attempts: 5,
            login_interval_seconds: 60,
            max_transfer_bytes: DEFAULT_MAX_TRANSFER_BYTES,
        };
        let (_, state) = build_state(config).unwrap();
        assert!(allow_request(&state));
        assert!(!allow_request(&state));
        state.requests.lock().unwrap().0 -= Duration::from_secs(60);
        assert!(allow_request(&state));
    }
}
