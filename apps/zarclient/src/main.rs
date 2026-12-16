mod directory;
#[path = "../../protocol.rs"]
mod protocol;

use cap_fs_ext::{DirExt, FollowSymlinks, OpenOptionsFollowExt};
use cap_std::{
    ambient_authority,
    fs::{Dir, OpenOptions},
};
use clap::{Parser, Subcommand, ValueEnum};
use serde::Deserialize;
use std::collections::HashSet;
use std::error::Error;
use std::fs;
use std::io::{IsTerminal, Read, Seek, SeekFrom, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use zarlib::{auth, operations, tls};
use zeroize::Zeroizing;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const DEFAULT_MAX_TRANSFER_BYTES: u64 = 32 * 1024 * 1024;
const MAX_CONFIGURED_TRANSFER_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_TOTAL_HEADER_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Parser)]
#[command(about = "Access ZAR archives over authenticated TLS")]
struct Args {
    #[arg(long, default_value = "zarclient.json")]
    config: PathBuf,
    #[arg(long)]
    address: Option<String>,
    #[arg(long)]
    tls_ca: Option<PathBuf>,
    #[arg(long)]
    tls_server_name: Option<String>,
    #[arg(long)]
    username: Option<String>,
    #[arg(long)]
    password_file: Option<PathBuf>,
    #[arg(long)]
    timeout_seconds: Option<u64>,
    #[arg(long)]
    retry_count: Option<usize>,
    #[arg(long)]
    retry_delay_ms: Option<u64>,
    #[command(subcommand)]
    command: Command,
}

#[allow(unknown_lints, clippy::large_unopt_stack_frames)]
mod commands {
    use super::*;

    #[derive(Subcommand)]
    pub(super) enum Command {
        Info,
        ListArchives {
            #[arg(long, value_enum)]
            namespace: Namespace,
        },
        ListCommits {
            #[arg(long, value_enum)]
            namespace: Namespace,
            #[arg(long)]
            archive: Option<String>,
        },
        ListEntries {
            #[command(flatten)]
            selection: Selection,
            #[arg(long = "pattern")]
            patterns: Vec<String>,
        },
        ReadMetadata {
            #[command(flatten)]
            selection: Selection,
        },
        Download {
            #[command(flatten)]
            selection: Selection,
            #[arg(long = "pattern")]
            patterns: Vec<String>,
            #[arg(long, alias = "metadata", conflicts_with = "directory")]
            include_metadata: bool,
            #[arg(long)]
            destination: PathBuf,
            #[arg(long)]
            directory: bool,
            #[arg(long, requires = "directory")]
            overwrite: bool,
            #[arg(long, conflicts_with = "directory")]
            append: bool,
            #[arg(long = "new-commit-name", conflicts_with = "directory")]
            commit_name: Option<String>,
            #[arg(long = "new-commit-description", conflicts_with = "directory")]
            commit_description: Option<String>,
            #[arg(long, conflicts_with = "directory")]
            new_commit_password_file: Option<PathBuf>,
            #[arg(
                long,
                requires = "new_commit_password_file",
                conflicts_with = "directory"
            )]
            local_archive_password_file: Option<PathBuf>,
            #[arg(
                long = "local-password-for",
                value_name = "COMMIT_ID=FILE",
                requires = "new_commit_password_file",
                conflicts_with = "directory"
            )]
            local_password_for: Vec<String>,
        },
        #[command(name = "upload", alias = "upload-archive")]
        UploadArchive {
            #[arg(long, value_enum)]
            namespace: Namespace,
            #[arg(long)]
            archive: Option<String>,
            #[arg(long)]
            source: PathBuf,
            #[arg(long)]
            operation_id: String,
            #[arg(long)]
            include_metadata: bool,
            #[arg(long)]
            append: bool,
            #[arg(long = "pattern")]
            patterns: Vec<String>,
            #[arg(long)]
            commit_name: Option<String>,
            #[arg(long)]
            commit_description: Option<String>,
            #[arg(long)]
            new_commit_password_file: Option<PathBuf>,
            #[arg(long, requires_all = ["append", "new_commit_password_file"])]
            archive_password_file: Option<PathBuf>,
            #[arg(long = "password-for", value_name = "COMMIT_ID=FILE", requires_all = ["append", "new_commit_password_file"])]
            password_for: Vec<String>,
        },
        DeleteArchive {
            #[arg(long, value_enum)]
            namespace: Namespace,
            #[arg(long)]
            archive: Option<String>,
            #[arg(long)]
            operation_id: String,
            #[arg(long, required = true)]
            yes: bool,
        },
        RenameArchive {
            #[arg(long, value_enum)]
            namespace: Namespace,
            #[arg(long)]
            archive: Option<String>,
            #[arg(long)]
            destination: String,
            #[arg(long)]
            operation_id: String,
            #[arg(long, required = true)]
            yes: bool,
        },
        DeleteEntries {
            #[arg(long, value_enum)]
            namespace: Namespace,
            #[arg(long)]
            archive: Option<String>,
            #[arg(long)]
            operation_id: String,
            #[arg(long = "path", required = true)]
            paths: Vec<String>,
            #[arg(long, requires = "new_commit_password_file")]
            archive_password_file: Option<PathBuf>,
            #[arg(
                long = "password-for",
                value_name = "COMMIT_ID=FILE",
                requires = "new_commit_password_file"
            )]
            password_for: Vec<String>,
            #[arg(long)]
            new_commit_password_file: Option<PathBuf>,
            #[arg(long, required = true)]
            yes: bool,
        },
        RenameEntry {
            #[arg(long, value_enum)]
            namespace: Namespace,
            #[arg(long)]
            archive: Option<String>,
            #[arg(long)]
            operation_id: String,
            #[arg(long)]
            from: String,
            #[arg(long)]
            to: String,
            #[arg(long, requires = "new_commit_password_file")]
            archive_password_file: Option<PathBuf>,
            #[arg(
                long = "password-for",
                value_name = "COMMIT_ID=FILE",
                requires = "new_commit_password_file"
            )]
            password_for: Vec<String>,
            #[arg(long)]
            new_commit_password_file: Option<PathBuf>,
            #[arg(long, required = true)]
            yes: bool,
        },
        UpdateMetadata {
            #[arg(long, value_enum)]
            namespace: Namespace,
            #[arg(long)]
            archive: Option<String>,
            #[arg(long)]
            operation_id: String,
            #[arg(long = "set", value_name = "KEY=VALUE")]
            set: Vec<String>,
            #[arg(long = "set-string", value_name = "KEY=VALUE")]
            set_string: Vec<String>,
            #[arg(long = "remove", value_name = "KEY")]
            remove: Vec<String>,
            #[arg(long, requires = "new_commit_password_file")]
            archive_password_file: Option<PathBuf>,
            #[arg(
                long = "password-for",
                value_name = "COMMIT_ID=FILE",
                requires = "new_commit_password_file"
            )]
            password_for: Vec<String>,
            #[arg(long)]
            new_commit_password_file: Option<PathBuf>,
            #[arg(long, required = true)]
            yes: bool,
        },
        UpdateCommitDetails {
            #[arg(long, value_enum)]
            namespace: Namespace,
            #[arg(long)]
            archive: Option<String>,
            #[arg(long)]
            operation_id: String,
            #[arg(long)]
            commit_id: String,
            #[arg(long, conflicts_with = "clear_name")]
            name: Option<String>,
            #[arg(long, conflicts_with = "clear_description")]
            description: Option<String>,
            #[arg(long)]
            clear_name: bool,
            #[arg(long)]
            clear_description: bool,
            #[arg(long)]
            archive_password_file: Option<PathBuf>,
            #[arg(long = "password-for", value_name = "COMMIT_ID=FILE")]
            password_for: Vec<String>,
            #[arg(long, required = true)]
            yes: bool,
        },
        RemoveCommits {
            #[arg(long, value_enum)]
            namespace: Namespace,
            #[arg(long)]
            archive: Option<String>,
            #[arg(long)]
            operation_id: String,
            #[arg(long = "commit-id", required = true)]
            commit_ids: Vec<String>,
            #[arg(long)]
            archive_password_file: Option<PathBuf>,
            #[arg(long = "password-for", value_name = "COMMIT_ID=FILE")]
            password_for: Vec<String>,
            #[arg(long, required = true)]
            yes: bool,
        },
        JoinCommits {
            #[arg(long, value_enum)]
            namespace: Namespace,
            #[arg(long)]
            archive: Option<String>,
            #[arg(long)]
            operation_id: String,
            #[arg(long)]
            from: String,
            #[arg(long)]
            to: String,
            #[arg(long, requires = "new_commit_password_file")]
            archive_password_file: Option<PathBuf>,
            #[arg(
                long = "password-for",
                value_name = "COMMIT_ID=FILE",
                requires = "new_commit_password_file"
            )]
            password_for: Vec<String>,
            #[arg(long)]
            new_commit_password_file: Option<PathBuf>,
            #[arg(long, required = true)]
            yes: bool,
        },
        ChangeEncryption {
            #[arg(long, value_enum)]
            namespace: Namespace,
            #[arg(long)]
            archive: Option<String>,
            #[arg(long)]
            operation_id: String,
            #[arg(long)]
            from: String,
            #[arg(long)]
            to: String,
            #[arg(long, value_enum)]
            mode: EncryptionMode,
            #[arg(long)]
            archive_password_file: Option<PathBuf>,
            #[arg(long = "password-for", value_name = "COMMIT_ID=FILE")]
            password_for: Vec<String>,
            #[arg(long, required_if_eq_any = [("mode", "encrypt"), ("mode", "reencrypt")])]
            new_commit_password_file: Option<PathBuf>,
            #[arg(long, required = true)]
            yes: bool,
        },
        OperationStatus {
            #[arg(long)]
            operation_id: String,
        },
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum EncryptionMode {
    Encrypt,
    Reencrypt,
    Decrypt,
}

use commands::Command;

#[derive(clap::Args)]
struct Selection {
    #[arg(long, value_enum)]
    namespace: Namespace,
    #[arg(long)]
    archive: Option<String>,
    #[arg(long, conflicts_with_all = ["commit_names", "last_name"])]
    from: Option<String>,
    #[arg(long, conflicts_with_all = ["commit_names", "last_name"])]
    to: Option<String>,
    #[arg(long, conflicts_with = "commit_names")]
    last_name: Option<String>,
    #[arg(long = "commit-name")]
    commit_names: Vec<String>,
    #[arg(long)]
    archive_password_file: Option<PathBuf>,
    #[arg(long = "password-for", value_name = "COMMIT_ID=FILE")]
    password_for: Vec<String>,
}

#[derive(Clone, ValueEnum)]
enum Namespace {
    Public,
    User,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    address: String,
    tls_ca: PathBuf,
    tls_server_name: String,
    username: String,
    password_file: Option<PathBuf>,
    #[serde(default = "default_timeout")]
    timeout_seconds: u64,
    #[serde(default = "default_retry_count")]
    retry_count: usize,
    #[serde(default = "default_retry_delay_ms")]
    retry_delay_ms: u64,
    #[serde(default = "default_max_transfer_bytes")]
    max_transfer_bytes: u64,
}

fn default_timeout() -> u64 {
    30
}

fn default_retry_count() -> usize {
    3
}
fn default_retry_delay_ms() -> u64 {
    100
}
fn default_max_transfer_bytes() -> u64 {
    DEFAULT_MAX_TRANSFER_BYTES
}

fn read_login_password(path: Option<&Path>) -> Result<Zeroizing<Vec<u8>>> {
    if let Some(path) = path {
        return auth::read_password(path).map_err(|error| error.to_string().into());
    }
    if !std::io::stdin().is_terminal() {
        return Err("interactive password entry requires a terminal".into());
    }
    let password = Zeroizing::new(rpassword::prompt_password("Login password: ")?);
    if password.is_empty() || password.len() > auth::MAX_PASSWORD {
        return Err("password must contain 1 to 256 bytes".into());
    }
    Ok(Zeroizing::new(password.as_bytes().to_vec()))
}

fn exchange(
    connection: &mut (impl Read + Write),
    request: &protocol::Request,
) -> Result<serde_json::Value> {
    protocol::write_message(connection, request)?;
    read_response(connection, request.id)
}

fn read_response(connection: &mut impl Read, request_id: u64) -> Result<serde_json::Value> {
    let reply: protocol::Response = protocol::read_message(connection)?;
    if reply.version != protocol::VERSION || reply.id != request_id {
        return Err("invalid server response".into());
    }
    match (reply.result, reply.error) {
        (Some(result), None) => Ok(result),
        (None, Some(error)) => Err(format!("{}: {}", error.code, error.message).into()),
        _ => Err("invalid server response".into()),
    }
}

struct ArchivePasswords {
    default: Option<Zeroizing<Vec<u8>>>,
    commits: Vec<(String, Zeroizing<Vec<u8>>)>,
}

fn exchange_with_passwords(
    connection: &mut (impl Read + Write),
    request: &protocol::Request,
    passwords: &ArchivePasswords,
) -> Result<serde_json::Value> {
    send_request_passwords(connection, request, passwords)?;
    read_response(connection, request.id)
}

fn send_request_passwords(
    connection: &mut (impl Read + Write),
    request: &protocol::Request,
    passwords: &ArchivePasswords,
) -> Result<()> {
    protocol::write_message(connection, request)?;
    if read_response(connection, request.id)? != serde_json::json!({"send_passwords": true}) {
        return Err("invalid password exchange response".into());
    }
    if let Some(password) = &passwords.default {
        protocol::write_secret(connection, password)?;
    }
    for (_, password) in &passwords.commits {
        protocol::write_secret(connection, password)?;
    }
    Ok(())
}

fn exchange_with_new_commit_password(
    connection: &mut (impl Read + Write),
    request: &protocol::Request,
    passwords: &ArchivePasswords,
    new_password_file: &Path,
) -> Result<serde_json::Value> {
    let new_password = read_archive_password(new_password_file)?;
    send_request_passwords(connection, request, passwords)?;
    protocol::write_secret(connection, &new_password)?;
    read_response(connection, request.id)
}

fn read_archive_password(path: &Path) -> Result<Zeroizing<Vec<u8>>> {
    let mut password = Zeroizing::new(Vec::with_capacity(protocol::MAX_PASSWORD_BYTES + 1));
    fs::File::open(path)?
        .take((protocol::MAX_PASSWORD_BYTES + 1) as u64)
        .read_to_end(&mut password)?;
    if password.is_empty() || password.len() > protocol::MAX_PASSWORD_BYTES {
        return Err("archive password file must contain 1 to 4096 bytes".into());
    }
    Ok(password)
}

fn load_archive_passwords(default: Option<&Path>, commits: &[String]) -> Result<ArchivePasswords> {
    if commits.len() > protocol::MAX_PASSWORD_COMMITS {
        return Err("too many commit passwords".into());
    }
    let mut seen = std::collections::HashSet::new();
    let mut passwords = Vec::new();
    for spec in commits {
        let (id, path) = spec.split_once('=').ok_or("expected COMMIT_ID=FILE")?;
        let parsed = operations::parse_commit_id(id).map_err(|error| error.to_string())?;
        if path.is_empty() || !seen.insert(parsed) {
            return Err("invalid or duplicate commit password".into());
        }
        passwords.push((id.to_owned(), read_archive_password(Path::new(path))?));
    }
    Ok(ArchivePasswords {
        default: default.map(read_archive_password).transpose()?,
        commits: passwords,
    })
}

fn run() -> Result<()> {
    let args = Args::parse();
    if matches!(
        &args.command,
        Command::ChangeEncryption {
            mode: EncryptionMode::Decrypt,
            new_commit_password_file: Some(_),
            ..
        }
    ) {
        return Err("decryption does not accept a new password".into());
    }
    let mut config: Config = serde_json::from_slice(&fs::read(args.config)?)?;
    if let Some(address) = args.address {
        config.address = address;
    }
    if let Some(ca) = args.tls_ca {
        config.tls_ca = ca;
    }
    if let Some(name) = args.tls_server_name {
        config.tls_server_name = name;
    }
    if let Some(username) = args.username {
        config.username = username;
    }
    if let Some(password_file) = args.password_file {
        config.password_file = Some(password_file);
    }
    if let Some(timeout) = args.timeout_seconds {
        config.timeout_seconds = timeout;
    }
    if let Some(count) = args.retry_count {
        config.retry_count = count;
    }
    if let Some(delay) = args.retry_delay_ms {
        config.retry_delay_ms = delay;
    }
    if config.timeout_seconds == 0
        || config.retry_count > 8
        || config.retry_delay_ms > 60_000
        || config.max_transfer_bytes == 0
        || config.max_transfer_bytes > MAX_CONFIGURED_TRANSFER_BYTES
    {
        return Err("invalid timeout, retry, or transfer-limit settings".into());
    }
    let timeout = Duration::from_secs(config.timeout_seconds);
    let address = config
        .address
        .to_socket_addrs()?
        .next()
        .ok_or("server address did not resolve")?;
    let socket = TcpStream::connect_timeout(&address, timeout)?;
    socket.set_read_timeout(Some(timeout))?;
    socket.set_write_timeout(Some(timeout))?;
    let tls_config = tls::client_config(&config.tls_ca)?;
    let mut connection = tls::client(socket, tls_config.clone(), &config.tls_server_name)?;
    let password = read_login_password(config.password_file.as_deref())?;
    auth::authenticate_client(&mut connection, &config.username, &password)
        .map_err(|error| error.to_string())?;
    let capability = match &args.command {
        Command::Info => "info",
        Command::ListArchives { .. } => "list-archives",
        Command::ListCommits { .. } => "list-commits",
        Command::ListEntries { .. } => "list-entries",
        Command::ReadMetadata { .. } => "read-metadata",
        Command::Download { .. } => "download",
        Command::UploadArchive { .. } => "upload-archive",
        Command::DeleteArchive { .. } => "delete-archive",
        Command::RenameArchive { .. } => "rename-archive",
        Command::DeleteEntries { .. } => "delete-entries",
        Command::RenameEntry { .. } => "rename-entry",
        Command::UpdateMetadata { .. } => "update-metadata",
        Command::UpdateCommitDetails { .. } => "update-commit-details",
        Command::RemoveCommits { .. } => "remove-commits",
        Command::JoinCommits { .. } => "join-commits",
        Command::ChangeEncryption { .. } => "change-encryption-v1",
        Command::OperationStatus { .. } => "operation-status",
    };
    let uses_archive_passwords = match &args.command {
        Command::ListEntries { selection, .. }
        | Command::ReadMetadata { selection }
        | Command::Download { selection, .. } => {
            selection.archive_password_file.is_some() || !selection.password_for.is_empty()
        }
        Command::UpdateCommitDetails {
            archive_password_file,
            password_for,
            ..
        }
        | Command::RemoveCommits {
            archive_password_file,
            password_for,
            ..
        } => archive_password_file.is_some() || !password_for.is_empty(),
        Command::DeleteEntries {
            new_commit_password_file,
            ..
        }
        | Command::RenameEntry {
            new_commit_password_file,
            ..
        }
        | Command::UpdateMetadata {
            new_commit_password_file,
            ..
        }
        | Command::JoinCommits {
            new_commit_password_file,
            ..
        } => new_commit_password_file.is_some(),
        Command::UploadArchive {
            append: true,
            new_commit_password_file,
            ..
        } => new_commit_password_file.is_some(),
        Command::ChangeEncryption { .. } => true,
        _ => false,
    };
    let encrypted_mutation_capability = match &args.command {
        Command::UpdateCommitDetails { .. } => Some("encrypted-commit-details-v1"),
        Command::RemoveCommits { .. } => Some("encrypted-remove-commits-v1"),
        Command::DeleteEntries { .. } | Command::RenameEntry { .. } => Some("encrypted-entries-v1"),
        Command::UpdateMetadata { .. } => Some("encrypted-metadata-v1"),
        Command::JoinCommits { .. } => Some("encrypted-join-commits-v1"),
        Command::UploadArchive { append: true, .. } => Some("encrypted-append-upload-v1"),
        _ => None,
    };
    let mut capabilities = vec![capability];
    let append_upload = matches!(&args.command, Command::UploadArchive { append: true, .. });
    let upload_commit_details = matches!(
        &args.command,
        Command::UploadArchive {
            commit_name: Some(_),
            ..
        } | Command::UploadArchive {
            commit_description: Some(_),
            ..
        }
    );
    let encrypted_upload = matches!(
        &args.command,
        Command::UploadArchive {
            new_commit_password_file: Some(_),
            ..
        }
    );
    let encrypted_metadata_upload = matches!(
        &args.command,
        Command::UploadArchive {
            include_metadata: true,
            new_commit_password_file: Some(_),
            ..
        }
    );
    if append_upload {
        capabilities.push("append-upload-v1");
    }
    if upload_commit_details {
        capabilities.push("upload-commit-details-v1");
    }
    if encrypted_upload {
        capabilities.push("encrypted-upload-v1");
    }
    if encrypted_metadata_upload {
        capabilities.push("encrypted-metadata-upload-v1");
    }
    if matches!(&args.command, Command::Download { .. }) {
        capabilities.push("block-stream-v1");
        capabilities.push("raw-download-v1");
        capabilities.push("directory-download-v1");
        if matches!(
            &args.command,
            Command::Download {
                include_metadata: true,
                ..
            }
        ) {
            capabilities.push("download-metadata-v1");
        }
        if config.retry_count > 0 {
            capabilities.push("download-resume-v1");
        }
    }
    if matches!(&args.command, Command::UploadArchive { .. }) {
        capabilities.push("block-stream-v1");
        if config.retry_count > 0 {
            capabilities.push("upload-resume-v1");
        }
    }
    if uses_archive_passwords {
        capabilities.push("archive-passwords-v1");
        if let Some(capability) = encrypted_mutation_capability {
            capabilities.push(capability);
        }
    }
    let hello = protocol::Request {
        version: protocol::VERSION,
        id: 1,
        operation: "hello".into(),
        parameters: serde_json::json!({"capabilities": capabilities}),
    };
    let negotiated = exchange(&mut connection, &hello)?;
    if !negotiated
        .get("capabilities")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|capabilities| {
            (!uses_archive_passwords
                || capabilities
                    .iter()
                    .any(|value| value.as_str() == Some("archive-passwords-v1")))
                && (!uses_archive_passwords
                    || encrypted_mutation_capability.is_none_or(|required| {
                        capabilities
                            .iter()
                            .any(|value| value.as_str() == Some(required))
                    }))
                && (!append_upload
                    || capabilities
                        .iter()
                        .any(|value| value.as_str() == Some("append-upload-v1")))
                && (!upload_commit_details
                    || capabilities
                        .iter()
                        .any(|value| value.as_str() == Some("upload-commit-details-v1")))
                && (!encrypted_upload
                    || capabilities
                        .iter()
                        .any(|value| value.as_str() == Some("encrypted-upload-v1")))
                && (!encrypted_metadata_upload
                    || capabilities
                        .iter()
                        .any(|value| value.as_str() == Some("encrypted-metadata-upload-v1")))
                && capabilities
                    .iter()
                    .any(|value| value.as_str() == Some(capability))
                && (capability != "download"
                    || capabilities
                        .iter()
                        .any(|value| value.as_str() == Some("block-stream-v1")))
                && (!matches!(
                    &args.command,
                    Command::Download {
                        include_metadata: true,
                        ..
                    }
                ) || capabilities
                    .iter()
                    .any(|value| value.as_str() == Some("download-metadata-v1")))
                && (!matches!(
                    &args.command,
                    Command::Download {
                        directory: true,
                        ..
                    }
                ) || capabilities
                    .iter()
                    .any(|value| value.as_str() == Some("directory-download-v1")))
                && (capability != "download"
                    || config.retry_count == 0
                    || capabilities
                        .iter()
                        .any(|value| value.as_str() == Some("download-resume-v1")))
                && (capability != "upload-archive"
                    || capabilities
                        .iter()
                        .any(|value| value.as_str() == Some("block-stream-v1")))
                && (capability != "upload-archive"
                    || config.retry_count == 0
                    || capabilities
                        .iter()
                        .any(|value| value.as_str() == Some("upload-resume-v1")))
        })
    {
        return Err("server did not negotiate the required capability".into());
    }
    match args.command {
        Command::UploadArchive {
            namespace,
            archive,
            source,
            operation_id,
            include_metadata,
            append,
            patterns,
            commit_name,
            commit_description,
            new_commit_password_file,
            archive_password_file,
            password_for,
        } => {
            let reconnect = |transfer_id: &str| -> std::io::Result<tls::Connection> {
                let socket = TcpStream::connect_timeout(&address, timeout)?;
                socket.set_read_timeout(Some(timeout))?;
                socket.set_write_timeout(Some(timeout))?;
                let mut connection =
                    tls::client(socket, tls_config.clone(), &config.tls_server_name)
                        .map_err(reconnect_error)?;
                auth::authenticate_client(&mut connection, &config.username, &password).map_err(
                    |error| match error.downcast::<std::io::Error>() {
                        Ok(error) => *error,
                        Err(_) => std::io::Error::new(
                            std::io::ErrorKind::PermissionDenied,
                            "authentication failed",
                        ),
                    },
                )?;
                let hello = protocol::Request {
                    version: protocol::VERSION,
                    id: 1,
                    operation: "hello".into(),
                    parameters: serde_json::json!({"capabilities": ["upload-resume-v1"]}),
                };
                let negotiated = exchange(&mut connection, &hello).map_err(reconnect_error)?;
                if !negotiated
                    .get("capabilities")
                    .and_then(serde_json::Value::as_array)
                    .is_some_and(|values| {
                        values
                            .iter()
                            .any(|value| value.as_str() == Some("upload-resume-v1"))
                    })
                {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "upload resume not negotiated",
                    ));
                }
                let attach = protocol::Request {
                    version: protocol::VERSION,
                    id: 3,
                    operation: "upload-attach".into(),
                    parameters: serde_json::json!({"transfer_id": transfer_id}),
                };
                if exchange(&mut connection, &attach).map_err(reconnect_error)?
                    != serde_json::json!({"attached": true})
                {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "invalid transfer attachment",
                    ));
                }
                Ok(connection)
            };
            upload_archive(
                connection,
                UploadArchiveOptions {
                    namespace,
                    archive,
                    source,
                    operation_id,
                    include_metadata,
                    append,
                    patterns,
                    commit_name,
                    commit_description,
                    new_commit_password_file,
                    archive_password_file,
                    password_for,
                },
                config.max_transfer_bytes,
                operations::StreamRecoveryOptions {
                    max_reconnects: config.retry_count,
                    reconnect_delay: Duration::from_millis(config.retry_delay_ms),
                },
                reconnect,
            )?;
        }
        Command::Info => {
            let request = protocol::Request {
                version: protocol::VERSION,
                id: 2,
                operation: "info".into(),
                parameters: serde_json::Value::Null,
            };
            println!(
                "{}",
                serde_json::to_string_pretty(&exchange(&mut connection, &request)?)?
            );
        }
        Command::DeleteArchive {
            namespace,
            archive,
            operation_id,
            yes: _,
        } => {
            let namespace = match namespace {
                Namespace::Public => "public",
                Namespace::User => "user",
            };
            let request = protocol::Request {
                version: protocol::VERSION,
                id: 2,
                operation: "delete-archive".into(),
                parameters: serde_json::json!({"namespace": namespace, "archive": archive, "operation_id": operation_id}),
            };
            println!(
                "{}",
                serde_json::to_string_pretty(&exchange(&mut connection, &request)?)?
            );
        }
        Command::RenameArchive {
            namespace,
            archive,
            destination,
            operation_id,
            yes: _,
        } => {
            let namespace = match namespace {
                Namespace::Public => "public",
                Namespace::User => "user",
            };
            let request = protocol::Request {
                version: protocol::VERSION,
                id: 2,
                operation: "rename-archive".into(),
                parameters: serde_json::json!({"namespace": namespace, "archive": archive, "destination": destination, "operation_id": operation_id}),
            };
            println!(
                "{}",
                serde_json::to_string_pretty(&exchange(&mut connection, &request)?)?
            );
        }
        Command::DeleteEntries {
            namespace,
            archive,
            operation_id,
            paths,
            archive_password_file,
            password_for,
            new_commit_password_file,
            yes: _,
        } => {
            let namespace = match namespace {
                Namespace::Public => "public",
                Namespace::User => "user",
            };
            let passwords =
                load_archive_passwords(archive_password_file.as_deref(), &password_for)?;
            let manifest =
                (passwords.default.is_some() || !passwords.commits.is_empty()).then(|| {
                    protocol::PasswordManifest {
                        default: passwords.default.is_some(),
                        commits: passwords.commits.iter().map(|(id, _)| id.clone()).collect(),
                    }
                });
            let mut parameters = serde_json::json!({"namespace": namespace, "archive": archive, "operation_id": operation_id, "paths": paths});
            if new_commit_password_file.is_some() {
                parameters["passwords"] = serde_json::to_value(manifest)?;
            }
            let request = protocol::Request {
                version: protocol::VERSION,
                id: 2,
                operation: if new_commit_password_file.is_some() {
                    "delete-entries-encrypted"
                } else {
                    "delete-entries"
                }
                .into(),
                parameters,
            };
            let result = if let Some(path) = new_commit_password_file {
                exchange_with_new_commit_password(&mut connection, &request, &passwords, &path)?
            } else {
                exchange(&mut connection, &request)?
            };
            println!("{}", serde_json::to_string_pretty(&result)?);
        }
        Command::RenameEntry {
            namespace,
            archive,
            operation_id,
            from,
            to,
            archive_password_file,
            password_for,
            new_commit_password_file,
            yes: _,
        } => {
            let namespace = match namespace {
                Namespace::Public => "public",
                Namespace::User => "user",
            };
            let passwords =
                load_archive_passwords(archive_password_file.as_deref(), &password_for)?;
            let manifest =
                (passwords.default.is_some() || !passwords.commits.is_empty()).then(|| {
                    protocol::PasswordManifest {
                        default: passwords.default.is_some(),
                        commits: passwords.commits.iter().map(|(id, _)| id.clone()).collect(),
                    }
                });
            let mut parameters = serde_json::json!({"namespace": namespace, "archive": archive, "operation_id": operation_id, "from": from, "to": to});
            if new_commit_password_file.is_some() {
                parameters["passwords"] = serde_json::to_value(manifest)?;
            }
            let request = protocol::Request {
                version: protocol::VERSION,
                id: 2,
                operation: if new_commit_password_file.is_some() {
                    "rename-entry-encrypted"
                } else {
                    "rename-entry"
                }
                .into(),
                parameters,
            };
            let result = if let Some(path) = new_commit_password_file {
                exchange_with_new_commit_password(&mut connection, &request, &passwords, &path)?
            } else {
                exchange(&mut connection, &request)?
            };
            println!("{}", serde_json::to_string_pretty(&result)?);
        }
        Command::UpdateMetadata {
            namespace,
            archive,
            operation_id,
            set,
            set_string,
            remove,
            archive_password_file,
            password_for,
            new_commit_password_file,
            yes: _,
        } => {
            let namespace = match namespace {
                Namespace::Public => "public",
                Namespace::User => "user",
            };
            let mut assignments = Vec::new();
            for (input, force_string) in set
                .iter()
                .map(|value| (value, false))
                .chain(set_string.iter().map(|value| (value, true)))
            {
                let (key, value) = input
                    .split_once('=')
                    .ok_or("metadata assignments must use KEY=VALUE")?;
                let value = if force_string {
                    zarlib::MetadataType::String(value.to_owned())
                } else {
                    operations::parse_metadata_value(value)
                };
                let value = match value {
                    zarlib::MetadataType::String(value) => serde_json::json!(value),
                    zarlib::MetadataType::I64(value) => serde_json::json!(value),
                    zarlib::MetadataType::F64(value) => serde_json::json!(value),
                };
                assignments.push(serde_json::json!({"key": key, "value": value}));
            }
            if assignments.is_empty() && remove.is_empty() {
                return Err("at least one metadata change is required".into());
            }
            let passwords =
                load_archive_passwords(archive_password_file.as_deref(), &password_for)?;
            let manifest =
                (passwords.default.is_some() || !passwords.commits.is_empty()).then(|| {
                    protocol::PasswordManifest {
                        default: passwords.default.is_some(),
                        commits: passwords.commits.iter().map(|(id, _)| id.clone()).collect(),
                    }
                });
            let mut parameters = serde_json::json!({"namespace": namespace, "archive": archive, "operation_id": operation_id, "set": assignments, "remove": remove});
            if new_commit_password_file.is_some() {
                parameters["passwords"] = serde_json::to_value(manifest)?;
            }
            let request = protocol::Request {
                version: protocol::VERSION,
                id: 2,
                operation: if new_commit_password_file.is_some() {
                    "update-metadata-encrypted"
                } else {
                    "update-metadata"
                }
                .into(),
                parameters,
            };
            let result = if let Some(path) = new_commit_password_file {
                exchange_with_new_commit_password(&mut connection, &request, &passwords, &path)?
            } else {
                exchange(&mut connection, &request)?
            };
            println!("{}", serde_json::to_string_pretty(&result)?);
        }
        Command::UpdateCommitDetails {
            namespace,
            archive,
            operation_id,
            commit_id,
            name,
            description,
            clear_name,
            clear_description,
            archive_password_file,
            password_for,
            yes: _,
        } => {
            if name.is_none() && description.is_none() && !clear_name && !clear_description {
                return Err("at least one commit detail change is required".into());
            }
            let namespace = match namespace {
                Namespace::Public => "public",
                Namespace::User => "user",
            };
            let mut request = protocol::Request {
                version: protocol::VERSION,
                id: 2,
                operation: "update-commit-details".into(),
                parameters: serde_json::json!({"namespace": namespace, "archive": archive, "operation_id": operation_id, "commit_id": commit_id, "name": name, "description": description, "clear_name": clear_name, "clear_description": clear_description}),
            };
            let result = if uses_archive_passwords {
                let passwords =
                    load_archive_passwords(archive_password_file.as_deref(), &password_for)?;
                request.parameters["passwords"] =
                    serde_json::to_value(protocol::PasswordManifest {
                        default: passwords.default.is_some(),
                        commits: passwords.commits.iter().map(|(id, _)| id.clone()).collect(),
                    })?;
                exchange_with_passwords(&mut connection, &request, &passwords)?
            } else {
                exchange(&mut connection, &request)?
            };
            println!("{}", serde_json::to_string_pretty(&result)?);
        }
        Command::RemoveCommits {
            namespace,
            archive,
            operation_id,
            commit_ids,
            archive_password_file,
            password_for,
            yes: _,
        } => {
            let namespace = match namespace {
                Namespace::Public => "public",
                Namespace::User => "user",
            };
            let mut request = protocol::Request {
                version: protocol::VERSION,
                id: 2,
                operation: "remove-commits".into(),
                parameters: serde_json::json!({"namespace": namespace, "archive": archive, "operation_id": operation_id, "commit_ids": commit_ids}),
            };
            let result = if uses_archive_passwords {
                let passwords =
                    load_archive_passwords(archive_password_file.as_deref(), &password_for)?;
                request.parameters["passwords"] =
                    serde_json::to_value(protocol::PasswordManifest {
                        default: passwords.default.is_some(),
                        commits: passwords.commits.iter().map(|(id, _)| id.clone()).collect(),
                    })?;
                exchange_with_passwords(&mut connection, &request, &passwords)?
            } else {
                exchange(&mut connection, &request)?
            };
            println!("{}", serde_json::to_string_pretty(&result)?);
        }
        Command::JoinCommits {
            namespace,
            archive,
            operation_id,
            from,
            to,
            archive_password_file,
            password_for,
            new_commit_password_file,
            yes: _,
        } => {
            let namespace = match namespace {
                Namespace::Public => "public",
                Namespace::User => "user",
            };
            let passwords =
                load_archive_passwords(archive_password_file.as_deref(), &password_for)?;
            let manifest =
                (passwords.default.is_some() || !passwords.commits.is_empty()).then(|| {
                    protocol::PasswordManifest {
                        default: passwords.default.is_some(),
                        commits: passwords.commits.iter().map(|(id, _)| id.clone()).collect(),
                    }
                });
            let mut parameters = serde_json::json!({"namespace": namespace, "archive": archive, "operation_id": operation_id, "from": from, "to": to});
            if new_commit_password_file.is_some() {
                parameters["passwords"] = serde_json::to_value(manifest)?;
            }
            let request = protocol::Request {
                version: protocol::VERSION,
                id: 2,
                operation: if new_commit_password_file.is_some() {
                    "join-commits-encrypted"
                } else {
                    "join-commits"
                }
                .into(),
                parameters,
            };
            let result = if let Some(path) = new_commit_password_file {
                exchange_with_new_commit_password(&mut connection, &request, &passwords, &path)?
            } else {
                exchange(&mut connection, &request)?
            };
            println!("{}", serde_json::to_string_pretty(&result)?);
        }
        Command::ChangeEncryption {
            namespace,
            archive,
            operation_id,
            from,
            to,
            mode,
            archive_password_file,
            password_for,
            new_commit_password_file,
            yes: _,
        } => {
            let namespace = match namespace {
                Namespace::Public => "public",
                Namespace::User => "user",
            };
            let passwords =
                load_archive_passwords(archive_password_file.as_deref(), &password_for)?;
            let manifest =
                (passwords.default.is_some() || !passwords.commits.is_empty()).then(|| {
                    protocol::PasswordManifest {
                        default: passwords.default.is_some(),
                        commits: passwords.commits.iter().map(|(id, _)| id.clone()).collect(),
                    }
                });
            let mode = match mode {
                EncryptionMode::Encrypt => "encrypt",
                EncryptionMode::Reencrypt => "reencrypt",
                EncryptionMode::Decrypt => "decrypt",
            };
            let request = protocol::Request {
                version: protocol::VERSION,
                id: 2,
                operation: "change-encryption".into(),
                parameters: serde_json::json!({"namespace": namespace, "archive": archive, "operation_id": operation_id, "from": from, "to": to, "mode": mode, "passwords": manifest}),
            };
            let result = if let Some(path) = new_commit_password_file {
                exchange_with_new_commit_password(&mut connection, &request, &passwords, &path)?
            } else {
                exchange_with_passwords(&mut connection, &request, &passwords)?
            };
            println!("{}", serde_json::to_string_pretty(&result)?);
        }
        Command::OperationStatus { operation_id } => {
            let request = protocol::Request {
                version: protocol::VERSION,
                id: 2,
                operation: "operation-status".into(),
                parameters: serde_json::json!({"operation_id": operation_id}),
            };
            println!(
                "{}",
                serde_json::to_string_pretty(&exchange(&mut connection, &request)?)?
            );
        }
        Command::ListArchives { namespace } => {
            let namespace = match namespace {
                Namespace::Public => "public",
                Namespace::User => "user",
            };
            let request = protocol::Request {
                version: protocol::VERSION,
                id: 2,
                operation: "list-archives".into(),
                parameters: serde_json::json!({"namespace": namespace}),
            };
            println!(
                "{}",
                serde_json::to_string_pretty(&exchange(&mut connection, &request)?)?
            );
        }
        Command::ListEntries {
            selection,
            patterns,
        } => {
            run_selection(
                &mut connection,
                capability,
                selection,
                patterns,
                uses_archive_passwords,
            )?;
        }
        Command::ReadMetadata { selection } => {
            run_selection(
                &mut connection,
                capability,
                selection,
                Vec::new(),
                uses_archive_passwords,
            )?;
        }
        Command::Download {
            selection,
            patterns,
            include_metadata,
            destination,
            directory,
            overwrite,
            append,
            commit_name,
            commit_description,
            new_commit_password_file,
            local_archive_password_file,
            local_password_for,
        } => {
            let reconnect = |transfer_id: &str| -> std::io::Result<tls::Connection> {
                let socket = TcpStream::connect_timeout(&address, timeout)?;
                socket.set_read_timeout(Some(timeout))?;
                socket.set_write_timeout(Some(timeout))?;
                let mut connection =
                    tls::client(socket, tls_config.clone(), &config.tls_server_name)
                        .map_err(reconnect_error)?;
                auth::authenticate_client(&mut connection, &config.username, &password).map_err(
                    |error| match error.downcast::<std::io::Error>() {
                        Ok(error) => *error,
                        Err(_) => std::io::Error::new(
                            std::io::ErrorKind::PermissionDenied,
                            "authentication failed",
                        ),
                    },
                )?;
                let hello = protocol::Request {
                    version: protocol::VERSION,
                    id: 1,
                    operation: "hello".into(),
                    parameters: serde_json::json!({"capabilities": ["download-resume-v1"]}),
                };
                let negotiated = exchange(&mut connection, &hello).map_err(reconnect_error)?;
                if !negotiated
                    .get("capabilities")
                    .and_then(serde_json::Value::as_array)
                    .is_some_and(|values| {
                        values
                            .iter()
                            .any(|value| value.as_str() == Some("download-resume-v1"))
                    })
                {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "download resume not negotiated",
                    ));
                }
                let attach = protocol::Request {
                    version: protocol::VERSION,
                    id: 3,
                    operation: "download-attach".into(),
                    parameters: serde_json::json!({"transfer_id": transfer_id}),
                };
                if exchange(&mut connection, &attach).map_err(reconnect_error)?
                    != serde_json::json!({"attached": true})
                {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "invalid transfer attachment",
                    ));
                }
                Ok(connection)
            };
            download(
                connection,
                selection,
                patterns,
                if directory {
                    DownloadDestination::Directory(&destination, overwrite)
                } else {
                    DownloadDestination::Archive(ArchiveDestination {
                        path: &destination,
                        name: commit_name.as_deref(),
                        description: commit_description.as_deref(),
                        password_file: new_commit_password_file.as_deref(),
                        local_password_file: local_archive_password_file.as_deref(),
                        local_password_for: &local_password_for,
                        include_metadata,
                        append,
                        preserve_entries: negotiated
                            .get("capabilities")
                            .and_then(serde_json::Value::as_array)
                            .is_some_and(|values| {
                                values
                                    .iter()
                                    .any(|value| value.as_str() == Some("directory-download-v1"))
                            }),
                    })
                },
                uses_archive_passwords,
                negotiated
                    .get("capabilities")
                    .and_then(serde_json::Value::as_array)
                    .is_some_and(|values| {
                        values
                            .iter()
                            .any(|value| value.as_str() == Some("raw-download-v1"))
                    }),
                config.max_transfer_bytes,
                operations::StreamRecoveryOptions {
                    max_reconnects: config.retry_count,
                    reconnect_delay: Duration::from_millis(config.retry_delay_ms),
                },
                reconnect,
            )?;
        }
        Command::ListCommits { namespace, archive } => {
            let namespace = match namespace {
                Namespace::Public => "public",
                Namespace::User => "user",
            };
            let request = protocol::Request {
                version: protocol::VERSION,
                id: 2,
                operation: "list-commits".into(),
                parameters: serde_json::json!({"namespace": namespace, "archive": archive}),
            };
            println!(
                "{}",
                serde_json::to_string_pretty(&exchange(&mut connection, &request)?)?
            );
        }
    }
    Ok(())
}

struct LimitedWriter<'a> {
    output: &'a mut std::fs::File,
    remaining: u64,
}

struct UploadArchiveOptions {
    namespace: Namespace,
    archive: Option<String>,
    source: PathBuf,
    operation_id: String,
    include_metadata: bool,
    append: bool,
    patterns: Vec<String>,
    commit_name: Option<String>,
    commit_description: Option<String>,
    new_commit_password_file: Option<PathBuf>,
    archive_password_file: Option<PathBuf>,
    password_for: Vec<String>,
}

fn capture_link_metadata(
    path: &zarlib::ArchivePath,
    metadata: &cap_std::fs::Metadata,
) -> zarlib::EntryMetadata {
    let timestamp = |value: std::io::Result<cap_std::time::SystemTime>| {
        let value = value.ok()?.into_std();
        let millis = match value.duration_since(std::time::UNIX_EPOCH) {
            Ok(duration) => i128::try_from(duration.as_millis()).ok()?,
            Err(error) => -i128::try_from(error.duration().as_millis()).ok()?,
        };
        i64::try_from(millis).ok()
    };
    let mut entry = operations::common::entry_date_metadata(
        path,
        timestamp(metadata.modified()),
        timestamp(metadata.created()),
        timestamp(metadata.accessed()),
    );
    #[cfg(unix)]
    {
        use cap_std::fs::MetadataExt;
        entry.owner = Some(metadata.uid());
        entry.group = Some(metadata.gid());
        entry.permissions = Some(metadata.mode() & 0o7777);
    }
    #[cfg(windows)]
    {
        entry.permissions = Some(u32::from(metadata.permissions().readonly()));
    }
    entry
}

#[cfg(windows)]
fn open_verified_snapshot_entry(
    directory: &Dir,
    entry: &cap_std::fs::DirEntry,
    options: &OpenOptions,
) -> std::io::Result<std::fs::File> {
    let file = entry.open_with(options)?.into_std();
    let parent = directory.try_clone()?.into_std_file();
    let parent_path = winx::file::get_file_path(&parent)?;
    let file_path = winx::file::get_file_path(&file)?;
    if file_path.parent() != Some(parent_path.as_path()) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "upload entry escaped its open parent directory",
        ));
    }
    Ok(file)
}

fn snapshot_directory(
    source: &Path,
    patterns: &[String],
    include_metadata: bool,
    max_transfer_bytes: u64,
) -> Result<Vec<u8>> {
    const MAX_ENTRIES: usize = 500_000;
    type SnapshotFile = (String, Vec<u8>, Option<zarlib::EntryMetadata>);
    type SnapshotDirectory = (String, Option<zarlib::EntryMetadata>);
    type SnapshotSpecial = (String, zarlib::TocChange, Option<zarlib::EntryMetadata>);
    if patterns.len() > 64 || !fs::symlink_metadata(source)?.is_dir() {
        return Err("invalid upload folder or patterns".into());
    }
    let root = if let Some(name) = source.file_name() {
        let parent = source
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        Dir::open_ambient_dir(parent, ambient_authority())?.open_dir_nofollow(name)?
    } else {
        Dir::open_ambient_dir(source, ambient_authority())?
    };
    let filters =
        operations::FilterSet::from_patterns(patterns, &[], patterns, &[], &[] as &[&str])?;
    let snapshot = || -> Result<(Vec<SnapshotFile>, Vec<SnapshotDirectory>, Vec<SnapshotSpecial>)> {
        let mut pending = vec![(root.try_clone()?, String::new())];
        let mut files = Vec::new();
        let mut directories = Vec::new();
        let mut special = Vec::new();
        let mut count = 0usize;
        let mut total = 0u64;
        while let Some((directory, prefix)) = pending.pop() {
            for entry in directory.entries()? {
                count += 1;
                if count > MAX_ENTRIES {
                    return Err("upload entry limit exceeded".into());
                }
                let entry = entry?;
                let name = entry
                    .file_name()
                    .into_string()
                    .map_err(|_| "non-UTF-8 upload path")?;
                let path = if prefix.is_empty() {
                    name.clone()
                } else {
                    format!("{prefix}/{name}")
                };
                zarlib::ArchivePath::new(&path)?;
                let kind = entry.file_type()?;
                if kind.is_dir() {
                    let child = directory.open_dir_nofollow(&name).map_err(|error| {
                        std::io::Error::new(
                            error.kind(),
                            format!("cannot open upload directory {path}: {error}"),
                        )
                    })?;
                    let metadata = if include_metadata {
                        Some(operations::common::capture_entry_metadata(
                            &zarlib::ArchivePath::new(&path)?,
                            &child.try_clone()?.into_std_file().metadata()?,
                            true,
                        )?)
                    } else {
                        None
                    };
                    directories.push((path.clone(), metadata));
                    pending.push((child, path));
                } else if kind.is_file() && filters.includes(&path, false) {
                    let mut options = OpenOptions::new();
                    options.read(true).follow(FollowSymlinks::No);
                    #[cfg(unix)]
                    {
                        use cap_std::fs::OpenOptionsExt;
                        options.custom_flags(libc::O_NONBLOCK);
                    }
                    #[cfg(windows)]
                    {
                        use cap_std::fs::OpenOptionsExt;
                        options.share_mode(1);
                    }
                    let opened = directory
                        .open_with(&name, &options)
                        .map(|file| file.into_std());
                    #[cfg(windows)]
                    let opened = match opened {
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                            open_verified_snapshot_entry(&directory, &entry, &options)
                        }
                        result => result,
                    };
                    let mut file = opened.map_err(|error| {
                        std::io::Error::new(
                            error.kind(),
                            format!("cannot open upload file {path}: {error}"),
                        )
                    })?;
                    file.try_lock_shared()?;
                    let before = file.metadata()?;
                    if !before.is_file()
                        || before.len() > max_transfer_bytes.saturating_sub(total)
                    {
                        return Err("upload size limit exceeded".into());
                    }
                    let mut bytes = Vec::new();
                    (&mut file)
                        .take(max_transfer_bytes - total + 1)
                        .read_to_end(&mut bytes)?;
                    let after = file.metadata()?;
                    let changed = before.len() != after.len()
                        || before.modified()? != after.modified()?
                        || bytes.len() as u64 != after.len();
                    #[cfg(unix)]
                    let changed = {
                        use std::os::unix::fs::MetadataExt;
                        changed
                            || before.ctime() != after.ctime()
                            || before.ctime_nsec() != after.ctime_nsec()
                    };
                    if changed {
                        return Err("upload source changed during snapshot".into());
                    }
                    total = total
                        .checked_add(bytes.len() as u64)
                        .ok_or("upload size overflow")?;
                    if total > max_transfer_bytes {
                        return Err("upload size limit exceeded".into());
                    }
                    let metadata = if include_metadata {
                        Some(operations::common::capture_entry_metadata(
                            &zarlib::ArchivePath::new(&path)?,
                            &after,
                            true,
                        )?)
                    } else {
                        None
                    };
                    files.push((path, bytes, metadata));
                } else if !kind.is_file() && filters.includes(&path, false) {
                    let before = directory.symlink_metadata(&name)?;
                    let archive_path = zarlib::ArchivePath::new(&path)?;
                    let change = if kind.is_symlink() && before.is_symlink() {
                        let target = directory.read_link_contents(&name)?.into_os_string().into_string().map_err(|_| "non-UTF-8 upload link target")?;
                        #[cfg(windows)]
                        let target = target.replace('\\', "/");
                        if target.len() > 4096 { return Err("upload link target is too long".into()); }
                        zarlib::TocChange::PutSymlink { path: archive_path.clone(), target }
                    } else {
                        #[cfg(unix)]
                        {
                            use cap_std::fs::{FileTypeExt, MetadataExt};
                            if kind.is_fifo() && before.file_type().is_fifo() {
                                zarlib::TocChange::PutNamedPipe { path: archive_path.clone() }
                            } else if kind.is_socket() && before.file_type().is_socket() {
                                zarlib::TocChange::PutUnixSocket { path: archive_path.clone() }
                            } else if (kind.is_char_device() && before.file_type().is_char_device()) || (kind.is_block_device() && before.file_type().is_block_device()) {
                                #[allow(clippy::useless_conversion)]
                                let device = before.rdev().try_into()?;
                                zarlib::TocChange::PutDevice { path: archive_path.clone(), kind: if kind.is_char_device() { zarlib::DeviceKind::Character } else { zarlib::DeviceKind::Block }, major: libc::major(device) as u32, minor: libc::minor(device) as u32 }
                            } else { return Err("upload contains unsupported entries".into()); }
                        }
                        #[cfg(not(unix))]
                        { return Err("upload contains unsupported entries".into()); }
                    };
                    let after = directory.symlink_metadata(&name)?;
                    let changed = before.file_type() != after.file_type() || before.len() != after.len() || before.modified()? != after.modified()?;
                    #[cfg(unix)]
                    let changed = { use cap_std::fs::MetadataExt; changed || before.dev() != after.dev() || before.ino() != after.ino() || before.ctime() != after.ctime() || before.ctime_nsec() != after.ctime_nsec() };
                    if changed { return Err("upload source changed during snapshot".into()); }
                    special.push((path, change, include_metadata.then(|| capture_link_metadata(&archive_path, &after))));
                }
            }
        }
        files.sort_unstable_by(|left, right| left.0.cmp(&right.0));
        directories.sort_unstable_by(|left, right| left.0.cmp(&right.0));
        special.sort_unstable_by(|left, right| left.0.cmp(&right.0));
        Ok((files, directories, special))
    };
    let (files, directories, special) = snapshot()?;
    let second = snapshot()?;
    let same_metadata = |left: &Option<zarlib::EntryMetadata>,
                         right: &Option<zarlib::EntryMetadata>| {
        let mut left = left.clone();
        let mut right = right.clone();
        if let Some(entry) = &mut left {
            entry.accessed_unix_millis = None;
        }
        if let Some(entry) = &mut right {
            entry.accessed_unix_millis = None;
        }
        left == right
    };
    let same_files = files.len() == second.0.len()
        && files.iter().zip(&second.0).all(
            |((path, data, metadata), (other_path, other_data, other_metadata))| {
                path == other_path && data == other_data && same_metadata(metadata, other_metadata)
            },
        );
    let same_directories = directories.len() == second.1.len()
        && directories.iter().zip(&second.1).all(
            |((path, metadata), (other_path, other_metadata))| {
                path == other_path && same_metadata(metadata, other_metadata)
            },
        );
    let same_special = special.len() == second.2.len()
        && special.iter().zip(&second.2).all(
            |((path, change, metadata), (other_path, other_change, other_metadata))| {
                path == other_path
                    && change == other_change
                    && same_metadata(metadata, other_metadata)
            },
        );
    if !same_files || !same_directories || !same_special {
        return Err("upload source changed during snapshot".into());
    }
    drop(second);
    let mut entry_metadata: Vec<_> = files
        .iter()
        .filter_map(|(_, _, metadata)| metadata.clone())
        .collect();
    let mut required_directories = HashSet::new();
    for path in files
        .iter()
        .map(|(path, _, _)| path)
        .chain(special.iter().map(|(path, _, _)| path))
    {
        for (index, _) in path.match_indices('/') {
            required_directories.insert(&path[..index]);
        }
    }
    let mut selected_entries = Vec::new();
    for (path, metadata) in directories {
        if filters.includes(&path, true) || required_directories.contains(path.as_str()) {
            selected_entries.push(zarlib::TocChange::PutDirectory {
                path: zarlib::ArchivePath::new(&path)?,
            });
            entry_metadata.extend(metadata);
        }
    }
    for (_, change, metadata) in special {
        selected_entries.push(change);
        entry_metadata.extend(metadata);
    }
    let mut files: Vec<_> = files
        .into_iter()
        .map(|(path, bytes, _)| (path, std::io::Cursor::new(bytes)))
        .collect();
    let mut inputs: Vec<_> = files
        .iter_mut()
        .map(|(path, reader)| operations::StreamInput { path, reader })
        .collect();
    let mut archive = std::io::Cursor::new(Vec::new());
    operations::create_archive_from_readers_with_entries(
        &mut archive,
        &mut inputs,
        &selected_entries,
        &entry_metadata,
        operations::EncodingOptions::default(),
        None,
    )?;
    if archive.get_ref().len() as u64 > max_transfer_bytes {
        return Err("upload size limit exceeded".into());
    }
    Ok(archive.into_inner())
}

fn upload_archive<T: Read + Write>(
    mut connection: T,
    options: UploadArchiveOptions,
    max_transfer_bytes: u64,
    recovery: operations::StreamRecoveryOptions,
    mut reconnect: impl FnMut(&str) -> std::io::Result<T>,
) -> Result<()> {
    let new_password = options
        .new_commit_password_file
        .as_deref()
        .map(read_archive_password)
        .transpose()?;
    let passwords = load_archive_passwords(
        options.archive_password_file.as_deref(),
        &options.password_for,
    )?;
    let path_metadata = fs::symlink_metadata(&options.source)?;
    let bytes = if path_metadata.is_dir() {
        snapshot_directory(
            &options.source,
            &options.patterns,
            options.include_metadata,
            max_transfer_bytes,
        )?
    } else {
        if !options.patterns.is_empty()
            || !path_metadata.is_file()
            || path_metadata.len() > max_transfer_bytes
        {
            return Err("invalid upload source or size".into());
        }
        let parent = options
            .source
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let filename = options.source.file_name().ok_or("invalid upload source")?;
        let directory = Dir::open_ambient_dir(parent, ambient_authority())?;
        let mut open = OpenOptions::new();
        open.read(true).follow(FollowSymlinks::No);
        #[cfg(unix)]
        {
            use cap_std::fs::OpenOptionsExt;
            open.custom_flags(libc::O_NONBLOCK);
        }
        #[cfg(windows)]
        {
            use cap_std::fs::OpenOptionsExt;
            open.share_mode(1);
        }
        let mut file = directory.open_with(filename, &open)?.into_std();
        file.try_lock_shared()?;
        let before = file.metadata()?;
        let mut bytes = Vec::new();
        (&mut file)
            .take(max_transfer_bytes + 1)
            .read_to_end(&mut bytes)?;
        let after = file.metadata()?;
        let path_after = fs::symlink_metadata(&options.source)?;
        let changed = !before.is_file()
            || !path_after.is_file()
            || before.len() != after.len()
            || after.len() != path_after.len()
            || before.modified()? != after.modified()?
            || after.modified()? != path_after.modified()?
            || bytes.len() as u64 != after.len();
        #[cfg(unix)]
        let changed = {
            use std::os::unix::fs::MetadataExt;
            changed
                || before.dev() != path_after.dev()
                || before.ino() != path_after.ino()
                || before.ctime() != after.ctime()
                || before.ctime_nsec() != after.ctime_nsec()
        };
        if changed || bytes.len() as u64 > max_transfer_bytes {
            return Err("upload source changed or exceeded the size limit".into());
        }
        bytes
    };
    let namespace = match options.namespace {
        Namespace::Public => "public",
        Namespace::User => "user",
    };
    let mut parameters = serde_json::json!({"namespace": namespace, "archive": options.archive, "operation_id": options.operation_id, "include_metadata": options.include_metadata});
    if options.append {
        parameters["append"] = serde_json::Value::Bool(true);
    }
    if let Some(name) = options.commit_name {
        parameters["commit_name"] = name.into();
    }
    if let Some(description) = options.commit_description {
        parameters["commit_description"] = description.into();
    }
    if new_password.is_some() {
        parameters["encrypt"] = true.into();
    }
    if options.append && new_password.is_some() {
        let manifest = (passwords.default.is_some() || !passwords.commits.is_empty()).then(|| {
            protocol::PasswordManifest {
                default: passwords.default.is_some(),
                commits: passwords.commits.iter().map(|(id, _)| id.clone()).collect(),
            }
        });
        parameters["passwords"] = serde_json::to_value(manifest)?;
    }
    let request = protocol::Request {
        version: protocol::VERSION,
        id: 2,
        operation: "upload-archive".into(),
        parameters,
    };
    let ready = if options.append && new_password.is_some() {
        send_request_passwords(&mut connection, &request, &passwords)?;
        protocol::write_secret(
            &mut connection,
            new_password.as_ref().ok_or("missing new password")?,
        )?;
        read_response(&mut connection, request.id)?
    } else {
        protocol::write_message(&mut connection, &request)?;
        let mut ready = read_response(&mut connection, request.id)?;
        if let Some(password) = &new_password {
            if ready != serde_json::json!({"send_new_password": true}) {
                return Err("invalid new password request".into());
            }
            protocol::write_secret(&mut connection, password)?;
            ready = read_response(&mut connection, request.id)?;
        }
        ready
    };
    let transfer_id = ready
        .get("transfer_id")
        .and_then(serde_json::Value::as_str)
        .filter(|id| id.len() == 32 && id.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .ok_or("invalid upload transfer ID")?;
    if ready.get("stream").and_then(serde_json::Value::as_str) != Some("ZARREC01") {
        return Err("invalid upload response".into());
    }
    let first = SharedConnection(Arc::new(Mutex::new(connection)));
    let mut stream = Some(first.clone());
    let mut last = first;
    operations::send_recoverable_stream(&mut std::io::Cursor::new(bytes), recovery, || {
        let connection = match stream.take() {
            Some(connection) => connection,
            None => SharedConnection(Arc::new(Mutex::new(reconnect(transfer_id)?))),
        };
        last = connection.clone();
        Ok(connection)
    })
    .map_err(|error| {
        format!("upload interrupted: {error}; query operation status before retrying")
    })?;
    let result = read_response(&mut last, request.id).map_err(|error| {
        format!("upload completion uncertain: {error}; query operation status before retrying")
    })?;
    if result
        .get("operation_id")
        .and_then(serde_json::Value::as_str)
        != Some(options.operation_id.as_str())
        || result.get("status").and_then(serde_json::Value::as_str) != Some("committed")
    {
        return Err("invalid upload completion; query operation status before retrying".into());
    }
    println!("{}", serde_json::to_string_pretty(&result)?);
    Ok(())
}

fn reconnect_error(error: Box<dyn Error>) -> std::io::Error {
    match error.downcast::<std::io::Error>() {
        Ok(error) => *error,
        Err(_) => std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "transfer reconnect rejected",
        ),
    }
}

struct SharedConnection<T>(Arc<Mutex<T>>);

impl<T> Clone for SharedConnection<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<T: Read> Read for SharedConnection<T> {
    fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
        self.0
            .lock()
            .map_err(|_| std::io::Error::other("connection unavailable"))?
            .read(bytes)
    }
}

impl<T: Write> Write for SharedConnection<T> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0
            .lock()
            .map_err(|_| std::io::Error::other("connection unavailable"))?
            .write(bytes)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.0
            .lock()
            .map_err(|_| std::io::Error::other("connection unavailable"))?
            .flush()
    }
}

impl Write for LimitedWriter<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if bytes.len() as u64 > self.remaining {
            return Err(std::io::Error::other("download size limit exceeded"));
        }
        let written = self.output.write(bytes)?;
        self.remaining -= written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.output.flush()
    }
}

struct ArchiveDestination<'a> {
    path: &'a Path,
    name: Option<&'a str>,
    description: Option<&'a str>,
    password_file: Option<&'a Path>,
    local_password_file: Option<&'a Path>,
    local_password_for: &'a [String],
    include_metadata: bool,
    append: bool,
    preserve_entries: bool,
}

enum DownloadDestination<'a> {
    Archive(ArchiveDestination<'a>),
    Directory(&'a Path, bool),
}

fn snapshot_local_archive(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let parent = path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let filename = path.file_name().ok_or("invalid local archive path")?;
    let directory = Dir::open_ambient_dir(parent, ambient_authority())?;
    let mut options = OpenOptions::new();
    options.read(true).follow(FollowSymlinks::No);
    #[cfg(unix)]
    {
        use cap_std::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use cap_std::fs::OpenOptionsExt;
        options.share_mode(1);
    }
    let mut file = directory.open_with(filename, &options)?.into_std();
    let before = file.metadata()?;
    if !before.is_file() || before.len() > limit {
        return Err("invalid local archive or size".into());
    }
    let mut bytes = Vec::new();
    (&mut file).take(limit + 1).read_to_end(&mut bytes)?;
    let after = file.metadata()?;
    if before.len() != after.len()
        || before.modified()? != after.modified()?
        || bytes.len() as u64 != after.len()
        || bytes.len() as u64 > limit
    {
        return Err("local archive changed during snapshot".into());
    }
    Ok(bytes)
}

#[allow(clippy::too_many_arguments)]
fn download<T: Read + Write>(
    mut connection: T,
    selection: Selection,
    patterns: Vec<String>,
    destination: DownloadDestination<'_>,
    uses_archive_passwords: bool,
    raw_capability: bool,
    max_transfer_bytes: u64,
    recovery: operations::StreamRecoveryOptions,
    mut reconnect: impl FnMut(&str) -> std::io::Result<T>,
) -> Result<()> {
    let Selection {
        namespace,
        archive,
        from,
        to,
        last_name,
        commit_names,
        archive_password_file,
        password_for,
    } = selection;
    let passwords = load_archive_passwords(archive_password_file.as_deref(), &password_for)?;
    let manifest = uses_archive_passwords.then(|| protocol::PasswordManifest {
        default: passwords.default.is_some(),
        commits: passwords.commits.iter().map(|(id, _)| id.clone()).collect(),
    });
    let namespace = match namespace {
        Namespace::Public => "public",
        Namespace::User => "user",
    };
    let destination_path = match &destination {
        DownloadDestination::Archive(archive) => archive.path,
        DownloadDestination::Directory(path, _) => path,
    };
    let original = match &destination {
        DownloadDestination::Archive(archive) => match fs::symlink_metadata(archive.path) {
            Ok(_) => Some(snapshot_local_archive(archive.path, max_transfer_bytes)?),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound && !archive.append => None,
            Err(error) => return Err(error.into()),
        },
        DownloadDestination::Directory(_, _) => None,
    };
    let parent = destination_path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut temporary = match &destination {
        DownloadDestination::Archive(_) => tempfile::NamedTempFile::new_in(parent)?,
        DownloadDestination::Directory(_, _) => tempfile::NamedTempFile::new()?,
    };
    let mut parameters = serde_json::json!({"namespace": namespace, "archive": archive, "from": from, "to": to, "last_name": last_name, "commit_names": commit_names, "patterns": patterns, "passwords": manifest});
    let raw_requested = raw_capability
        && patterns.is_empty()
        && match &destination {
            DownloadDestination::Directory(_, _) => true,
            DownloadDestination::Archive(archive) => {
                original.is_none()
                    && archive.name.is_none()
                    && archive.description.is_none()
                    && archive.password_file.is_none()
                    && archive.local_password_file.is_none()
                    && archive.local_password_for.is_empty()
            }
        };
    if raw_requested {
        parameters["raw_archive"] = true.into();
    }
    if matches!(&destination, DownloadDestination::Archive(archive) if archive.include_metadata) {
        parameters["include_metadata"] = true.into();
    }
    if matches!(
        &destination,
        DownloadDestination::Directory(_, _)
            | DownloadDestination::Archive(ArchiveDestination {
                preserve_entries: true,
                ..
            })
    ) {
        parameters["directory"] = true.into();
    }
    let request = protocol::Request {
        version: protocol::VERSION,
        id: 2,
        operation: "download".into(),
        parameters,
    };
    if uses_archive_passwords {
        send_request_passwords(&mut connection, &request, &passwords)?;
    } else {
        protocol::write_message(&mut connection, &request)?;
    }
    let response = read_response(&mut connection, request.id)?;
    let raw = match response.get("raw_archive") {
        None => false,
        Some(serde_json::Value::Bool(true)) if raw_requested => true,
        _ => return Err("invalid raw download response".into()),
    };
    if raw {
        let skipped = response
            .get("skipped_files")
            .and_then(serde_json::Value::as_u64)
            .ok_or("invalid skipped-file count")?;
        if skipped > 0 {
            eprintln!(
                "warning: skipped {skipped} file references to encrypted commits without passwords"
            );
        }
    }
    let mut source_passwords = operations::PasswordSet::default();
    if raw {
        source_passwords = operations::PasswordSet::new(passwords.default.as_deref().cloned());
        for (id, password) in &passwords.commits {
            source_passwords.insert_for_commit(operations::parse_commit_id(id)?, password.to_vec());
        }
    }
    let transfer_id = response
        .get("transfer_id")
        .and_then(serde_json::Value::as_str)
        .filter(|id| id.len() == 32 && id.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .ok_or("invalid download transfer ID")?;
    if response.get("stream").and_then(serde_json::Value::as_str) != Some("ZARREC01") {
        return Err("invalid download response".into());
    }
    let first = SharedConnection(Arc::new(Mutex::new(connection)));
    let mut stream = Some(first.clone());
    let mut last = first;
    operations::receive_recoverable_stream(
        &mut LimitedWriter {
            output: temporary.as_file_mut(),
            remaining: max_transfer_bytes,
        },
        recovery,
        || {
            let connection = match stream.take() {
                Some(connection) => connection,
                None => SharedConnection(Arc::new(Mutex::new(reconnect(transfer_id)?))),
            };
            last = connection.clone();
            Ok(connection)
        },
    )?;
    if read_response(&mut last, request.id)? != serde_json::json!({"complete": true}) {
        return Err("invalid download completion".into());
    }
    temporary.as_file_mut().seek(SeekFrom::Start(0))?;
    let files = operations::extract_archive_reader_to_memory_with_limits(
        temporary.as_file_mut(),
        operations::CommitSelection::default(),
        &source_passwords,
        &operations::FilterSet::default(),
        operations::ArchiveListingLimits {
            validation: zarlib::CommitValidationLimits::default(),
            max_commits: if raw { 512 } else { 1 },
            max_total_header_size: MAX_TOTAL_HEADER_BYTES,
        },
        max_transfer_bytes,
    )?;
    match destination {
        DownloadDestination::Archive(ArchiveDestination {
            path,
            name,
            description,
            password_file,
            local_password_file,
            local_password_for,
            include_metadata: _,
            append: _,
            preserve_entries: _,
        }) => {
            let password = password_file.map(read_archive_password).transpose()?;
            if original.is_none()
                && (local_password_file.is_some() || !local_password_for.is_empty())
            {
                return Err("local archive passwords require an existing destination".into());
            }
            if let Some(password) = password.as_ref().filter(|_| original.is_none()) {
                temporary.as_file_mut().seek(SeekFrom::Start(0))?;
                let mut downloaded = Vec::new();
                temporary.as_file_mut().read_to_end(&mut downloaded)?;
                let encrypted = operations::encrypt_single_commit_from_bytes_with_limits(
                    &downloaded,
                    password,
                    zarlib::ContentAead::Aes256Gcm,
                    zarlib::EncryptionScope::HeaderAndData,
                    operations::ArchiveListingLimits {
                        validation: zarlib::CommitValidationLimits::default(),
                        max_commits: 1,
                        max_total_header_size: MAX_TOTAL_HEADER_BYTES,
                    },
                    max_transfer_bytes,
                )?;
                temporary.as_file_mut().set_len(0)?;
                temporary.as_file_mut().seek(SeekFrom::Start(0))?;
                temporary.as_file_mut().write_all(&encrypted)?;
            }
            if name.is_some() || description.is_some() {
                temporary.as_file_mut().seek(SeekFrom::Start(0))?;
                let mut bytes = Vec::new();
                temporary.as_file_mut().read_to_end(&mut bytes)?;
                let limits = operations::ArchiveListingLimits {
                    validation: zarlib::CommitValidationLimits::default(),
                    max_commits: 1,
                    max_total_header_size: MAX_TOTAL_HEADER_BYTES,
                };
                let ids = operations::list_commit_ids_from_reader_with_limits(
                    &mut std::io::Cursor::new(&bytes),
                    limits.validation,
                    1,
                )?;
                let id = ids.first().ok_or("downloaded archive has no commit")?;
                let update = operations::CommitDetailsUpdate {
                    name: name.map_or(
                        operations::CommitField::Unchanged,
                        operations::CommitField::Set,
                    ),
                    description: description.map_or(
                        operations::CommitField::Unchanged,
                        operations::CommitField::Set,
                    ),
                };
                let bytes = operations::update_commit_details_from_bytes_with_passwords_and_limits(
                    &bytes,
                    &format!("{:08x}", u32::from_le_bytes(*id)),
                    update,
                    &operations::PasswordSet::new(if original.is_none() {
                        password.as_deref().cloned()
                    } else {
                        None
                    }),
                    limits,
                    max_transfer_bytes,
                    operations::PasswordWorkLimits {
                        max_memory_kib: 131_072,
                        max_iterations: 4,
                        max_parallelism: 4,
                        max_total_kib_iterations: 65_536 * 3 * 8,
                    },
                )?;
                temporary.as_file_mut().set_len(0)?;
                temporary.as_file_mut().seek(SeekFrom::Start(0))?;
                temporary.as_file_mut().write_all(&bytes)?;
            }
            if let Some(original) = original {
                temporary.as_file_mut().seek(SeekFrom::Start(0))?;
                let mut overlay = Vec::new();
                temporary.as_file_mut().read_to_end(&mut overlay)?;
                let limits = operations::ArchiveListingLimits {
                    validation: zarlib::CommitValidationLimits::default(),
                    max_commits: 512,
                    max_total_header_size: MAX_TOTAL_HEADER_BYTES,
                };
                let local_passwords =
                    load_archive_passwords(local_password_file, local_password_for)?;
                let mut output_passwords =
                    operations::PasswordSet::new(local_passwords.default.as_deref().cloned());
                for (id, password) in local_passwords.commits {
                    output_passwords
                        .insert_for_commit(operations::parse_commit_id(&id)?, password.to_vec());
                }
                let appended = if let Some(password) = &password {
                    operations::append_encrypted_archive_from_bytes_with_limits(
                        &original,
                        &overlay,
                        &output_passwords,
                        password,
                        zarlib::ContentAead::Aes256Gcm,
                        limits,
                        max_transfer_bytes,
                        operations::PasswordWorkLimits {
                            max_memory_kib: 131_072,
                            max_iterations: 4,
                            max_parallelism: 4,
                            max_total_kib_iterations: 65_536 * 3 * 8,
                        },
                    )?
                } else {
                    operations::append_archive_from_bytes_with_limits(
                        &original,
                        &overlay,
                        limits,
                        max_transfer_bytes,
                    )?
                };
                if let Some(password) = &password {
                    let ids = operations::list_commit_ids_from_reader_with_limits(
                        &mut std::io::Cursor::new(&appended),
                        limits.validation,
                        limits.max_commits,
                    )?;
                    output_passwords.insert_for_commit(
                        *ids.last().ok_or("appended archive has no commit")?,
                        password.to_vec(),
                    );
                }
                operations::extract_archive_reader_to_memory_with_limits(
                    &mut std::io::Cursor::new(&appended),
                    operations::CommitSelection::default(),
                    &output_passwords,
                    &operations::FilterSet::default(),
                    limits,
                    max_transfer_bytes,
                )?;
                temporary.as_file_mut().set_len(0)?;
                temporary.as_file_mut().seek(SeekFrom::Start(0))?;
                temporary.as_file_mut().write_all(&appended)?;
                temporary.as_file().sync_all()?;
                if snapshot_local_archive(path, max_transfer_bytes)? != original {
                    return Err("local archive changed before publication".into());
                }
                temporary.persist(path).map_err(|error| error.error)?;
            } else {
                temporary.as_file().sync_all()?;
                temporary
                    .persist_noclobber(path)
                    .map_err(|error| error.error)?;
            }
        }
        DownloadDestination::Directory(path, overwrite) => {
            temporary.as_file_mut().seek(SeekFrom::Start(0))?;
            let toc = operations::list_archive_reader_with_selection_and_limits(
                temporary.as_file_mut(),
                operations::CommitSelection::default(),
                &source_passwords,
                operations::ArchiveListingLimits {
                    validation: zarlib::CommitValidationLimits::default(),
                    max_commits: if raw { 512 } else { 1 },
                    max_total_header_size: MAX_TOTAL_HEADER_BYTES,
                },
            )?;
            directory::publish_view(path, files, &toc, overwrite)?;
        }
    }
    Ok(())
}

fn run_selection(
    connection: &mut (impl Read + Write),
    operation: &str,
    selection: Selection,
    patterns: Vec<String>,
    uses_archive_passwords: bool,
) -> Result<()> {
    let Selection {
        namespace,
        archive,
        from,
        to,
        last_name,
        commit_names,
        archive_password_file,
        password_for,
    } = selection;
    let passwords = load_archive_passwords(archive_password_file.as_deref(), &password_for)?;
    let manifest = uses_archive_passwords.then(|| protocol::PasswordManifest {
        default: passwords.default.is_some(),
        commits: passwords.commits.iter().map(|(id, _)| id.clone()).collect(),
    });
    let namespace = match namespace {
        Namespace::Public => "public",
        Namespace::User => "user",
    };
    let request = protocol::Request {
        version: protocol::VERSION,
        id: 2,
        operation: operation.into(),
        parameters: serde_json::json!({"namespace": namespace, "archive": archive, "from": from, "to": to, "last_name": last_name, "commit_names": commit_names, "patterns": patterns, "passwords": manifest}),
    };
    let result = if uses_archive_passwords {
        exchange_with_passwords(connection, &request, &passwords)?
    } else {
        exchange(connection, &request)?
    };
    println!("{}", serde_json::to_string_pretty(&result)?);
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("zarclient: {error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_options_are_consistent() {
        use clap::CommandFactory;
        Args::command().debug_assert();
    }

    #[test]
    fn deletion_commands_require_confirmation() {
        let args = [
            "zarclient",
            "delete-entries",
            "--namespace",
            "user",
            "--operation-id",
            "0123456789abcdef0123456789abcdef",
            "--path",
            "file.txt",
        ];
        assert!(Args::try_parse_from(args).is_err());
        assert!(Args::try_parse_from(args.into_iter().chain(["--yes"])).is_ok());
        let archive_args = [
            "zarclient",
            "delete-archive",
            "--namespace",
            "user",
            "--operation-id",
            "0123456789abcdef0123456789abcdef",
        ];
        assert!(Args::try_parse_from(archive_args).is_err());
        assert!(Args::try_parse_from(archive_args.into_iter().chain(["--yes"])).is_ok());
        let rename_archive_args = [
            "zarclient",
            "rename-archive",
            "--namespace",
            "user",
            "--operation-id",
            "0123456789abcdef0123456789abcdef",
            "--destination",
            "new.zar",
        ];
        assert!(Args::try_parse_from(rename_archive_args).is_err());
        assert!(Args::try_parse_from(rename_archive_args.into_iter().chain(["--yes"])).is_ok());
        let rename_args = [
            "zarclient",
            "rename-entry",
            "--namespace",
            "user",
            "--operation-id",
            "0123456789abcdef0123456789abcdef",
            "--from",
            "old",
            "--to",
            "new",
        ];
        assert!(Args::try_parse_from(rename_args).is_err());
        assert!(Args::try_parse_from(rename_args.into_iter().chain(["--yes"])).is_ok());
        let metadata_args = [
            "zarclient",
            "update-metadata",
            "--namespace",
            "user",
            "--operation-id",
            "0123456789abcdef0123456789abcdef",
            "--set",
            "revision=1",
        ];
        assert!(Args::try_parse_from(metadata_args).is_err());
        assert!(Args::try_parse_from(metadata_args.into_iter().chain(["--yes"])).is_ok());
        let details_args = [
            "zarclient",
            "update-commit-details",
            "--namespace",
            "user",
            "--operation-id",
            "0123456789abcdef0123456789abcdef",
            "--commit-id",
            "00000001",
            "--name",
            "first",
        ];
        assert!(Args::try_parse_from(details_args).is_err());
        assert!(Args::try_parse_from(details_args.into_iter().chain(["--yes"])).is_ok());
        assert!(
            Args::try_parse_from(details_args.into_iter().chain(["--clear-name", "--yes"]))
                .is_err()
        );
        let commit_args = [
            "zarclient",
            "remove-commits",
            "--namespace",
            "user",
            "--operation-id",
            "0123456789abcdef0123456789abcdef",
            "--commit-id",
            "00000002",
        ];
        assert!(Args::try_parse_from(commit_args).is_err());
        assert!(Args::try_parse_from(commit_args.into_iter().chain(["--yes"])).is_ok());
        let join_args = [
            "zarclient",
            "join-commits",
            "--namespace",
            "user",
            "--operation-id",
            "0123456789abcdef0123456789abcdef",
            "--from",
            "00000001",
            "--to",
            "00000002",
        ];
        assert!(Args::try_parse_from(join_args).is_err());
        assert!(Args::try_parse_from(join_args.into_iter().chain(["--yes"])).is_ok());
    }

    #[test]
    fn folder_snapshot_filters_files_and_preserves_empty_directories() {
        let temp = tempfile::tempdir().unwrap();
        fs::create_dir_all(temp.path().join("nested/deep")).unwrap();
        fs::create_dir(temp.path().join("nested-other")).unwrap();
        fs::write(temp.path().join("nested/deep/keep.txt"), b"kept").unwrap();
        fs::write(temp.path().join("nested-other/skip.bin"), b"skipped").unwrap();
        fs::write(temp.path().join("skip.bin"), b"skipped").unwrap();
        let archive = snapshot_directory(
            temp.path(),
            &["*.txt".into()],
            false,
            DEFAULT_MAX_TRANSFER_BYTES,
        )
        .unwrap();
        let files = operations::extract_archive_reader_to_memory_with_limits(
            &mut std::io::Cursor::new(&archive),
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
        assert_eq!(files.len(), 1);
        assert_eq!(files["nested/deep/keep.txt"], b"kept");
        let filtered_toc = operations::list_archive_reader_with_selection_and_limits(
            &mut std::io::Cursor::new(&archive),
            operations::CommitSelection::default(),
            &operations::PasswordSet::default(),
            operations::ArchiveListingLimits {
                validation: zarlib::CommitValidationLimits::default(),
                max_commits: 1,
                max_total_header_size: 4 * 1024 * 1024,
            },
        )
        .unwrap();
        for path in ["nested", "nested/deep"] {
            assert_eq!(
                filtered_toc.get(&zarlib::ArchivePath::new(path).unwrap()),
                Some(&zarlib::TocEntry::Directory)
            );
        }
        assert!(
            filtered_toc
                .get(&zarlib::ArchivePath::new("nested-other").unwrap())
                .is_none()
        );
        fs::create_dir(temp.path().join("empty")).unwrap();
        let archive =
            snapshot_directory(temp.path(), &[], false, DEFAULT_MAX_TRANSFER_BYTES).unwrap();
        let toc = operations::list_archive_reader_with_selection_and_limits(
            &mut std::io::Cursor::new(archive),
            operations::CommitSelection::default(),
            &operations::PasswordSet::default(),
            operations::ArchiveListingLimits {
                validation: zarlib::CommitValidationLimits::default(),
                max_commits: 1,
                max_total_header_size: 4 * 1024 * 1024,
            },
        )
        .unwrap();
        assert_eq!(
            toc.get(&zarlib::ArchivePath::new("empty").unwrap()),
            Some(&zarlib::TocEntry::Directory)
        );
    }

    #[cfg(windows)]
    #[test]
    fn folder_snapshot_reads_reserved_windows_filename() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("aux.h");
        let verbatim = format!(r"\\?\{}", source.display());
        fs::write(verbatim, b"header content").unwrap();
        let archive = snapshot_directory(
            temp.path(),
            &["*.h".into()],
            false,
            DEFAULT_MAX_TRANSFER_BYTES,
        )
        .unwrap();
        let files = operations::extract_archive_reader_to_memory_with_limits(
            &mut std::io::Cursor::new(archive),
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
        assert_eq!(files["aux.h"], b"header content");
    }

    #[cfg(windows)]
    #[test]
    fn folder_snapshot_rejects_entry_from_different_directory() {
        let temp = tempfile::tempdir().unwrap();
        let selected = temp.path().join("selected");
        let outside = temp.path().join("outside");
        fs::create_dir(&selected).unwrap();
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("file.h"), b"outside").unwrap();
        let selected = Dir::open_ambient_dir(selected, ambient_authority()).unwrap();
        let outside = Dir::open_ambient_dir(outside, ambient_authority()).unwrap();
        let entry = outside.entries().unwrap().next().unwrap().unwrap();
        let mut options = OpenOptions::new();
        options.read(true).follow(FollowSymlinks::No);
        let error = open_verified_snapshot_entry(&selected, &entry, &options).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires the kernel fixture and a zarc binary"]
    fn folder_snapshot_handles_extracted_kernel_fixture() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("linux-6.18.67-built-source");
        let archive =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/linux-6.18.67-built.zar");
        let zarc = std::env::var_os("ZARC_TEST_BIN").expect("set ZARC_TEST_BIN");
        let output = std::process::Command::new(zarc)
            .args([
                "extract",
                "--no-config",
                "--no-progress",
                "--collision",
                "rename",
            ])
            .arg(archive)
            .arg("--output")
            .arg(&source)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        snapshot_directory(
            &source,
            &["*.c".into(), "*.h".into(), "**/*.c".into(), "**/*.h".into()],
            false,
            2 * 1024 * 1024 * 1024,
        )
        .unwrap();
    }

    #[test]
    fn folder_snapshot_uses_configured_transfer_limit() {
        let temp = tempfile::tempdir().unwrap();
        fs::write(temp.path().join("file.txt"), b"payload").unwrap();

        let error = snapshot_directory(temp.path(), &[], false, 6).unwrap_err();

        assert!(error.to_string().contains("upload size limit exceeded"));
    }

    #[test]
    fn folder_snapshot_preserves_requested_metadata_and_empty_directories() {
        use std::io::{Seek, SeekFrom};
        let temp = tempfile::tempdir().unwrap();
        fs::create_dir(temp.path().join("empty")).unwrap();
        fs::write(temp.path().join("file.txt"), b"content").unwrap();
        let archive =
            snapshot_directory(temp.path(), &[], true, DEFAULT_MAX_TRANSFER_BYTES).unwrap();
        let offset = u64::from_le_bytes(archive[4..12].try_into().unwrap());
        let mut reader = std::io::Cursor::new(archive);
        reader.seek(SeekFrom::Start(offset)).unwrap();
        let frame = zarlib::HeaderFrame::read_from(&mut reader, 4 * 1024 * 1024).unwrap();
        let header =
            zarlib::LogicalHeader::decode(&frame.uncompressed(4 * 1024 * 1024).unwrap()).unwrap();
        assert!(header.changes.iter().any(|change| matches!(change, zarlib::TocChange::PutDirectory { path } if path.as_str() == "empty")));
        assert!(
            header
                .entry_metadata
                .iter()
                .any(|entry| entry.path.as_str() == "empty" && entry.permissions.is_some())
        );
        assert!(
            header
                .entry_metadata
                .iter()
                .any(|entry| entry.path.as_str() == "file.txt"
                    && entry.modified_unix_millis.is_some())
        );
    }

    #[test]
    fn folder_snapshot_rejects_exclusively_locked_files() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("file.txt");
        fs::write(&path, b"content").unwrap();
        let file = std::fs::File::open(path).unwrap();
        file.try_lock().unwrap();
        assert!(snapshot_directory(temp.path(), &[], false, DEFAULT_MAX_TRANSFER_BYTES).is_err());
    }

    #[test]
    #[cfg(any(unix, windows))]
    fn folder_snapshot_preserves_links_without_following_them() {
        let temp = tempfile::tempdir().unwrap();
        fs::write(temp.path().join("file.txt"), b"content").unwrap();
        #[cfg(unix)]
        let result = std::os::unix::fs::symlink("file.txt", temp.path().join("link"));
        #[cfg(windows)]
        let result = std::os::windows::fs::symlink_file("file.txt", temp.path().join("link"));
        if let Err(error) = result {
            #[cfg(windows)]
            if error.kind() == std::io::ErrorKind::PermissionDenied
                || error.raw_os_error() == Some(1314)
            {
                eprintln!("symlink creation unavailable: {error}");
                return;
            }
            panic!("cannot create test symlink: {error}");
        }
        for include_metadata in [false, true] {
            let archive = snapshot_directory(
                temp.path(),
                &[],
                include_metadata,
                DEFAULT_MAX_TRANSFER_BYTES,
            )
            .unwrap();
            let offset = u64::from_le_bytes(archive[4..12].try_into().unwrap());
            let mut reader = std::io::Cursor::new(archive);
            reader.set_position(offset);
            let frame = zarlib::HeaderFrame::read_from(&mut reader, 4 * 1024 * 1024).unwrap();
            let header =
                zarlib::LogicalHeader::decode(&frame.uncompressed(4 * 1024 * 1024).unwrap())
                    .unwrap();
            assert!(header.changes.iter().any(|change| matches!(change, zarlib::TocChange::PutSymlink { path, target } if path.as_str() == "link" && target == "file.txt")));
            assert_eq!(
                header
                    .entry_metadata
                    .iter()
                    .any(|entry| entry.path.as_str() == "link"),
                include_metadata
            );
        }
        let archive = snapshot_directory(
            temp.path(),
            &["*.txt".into()],
            false,
            DEFAULT_MAX_TRANSFER_BYTES,
        )
        .unwrap();
        let toc = operations::list_archive_reader_with_selection(
            &mut std::io::Cursor::new(archive),
            operations::CommitSelection::default(),
            &operations::PasswordSet::default(),
        )
        .unwrap();
        assert!(
            toc.get(&zarlib::ArchivePath::new("link").unwrap())
                .is_none()
        );
    }

    #[cfg(unix)]
    #[test]
    fn folder_snapshot_preserves_special_entries_without_opening_them() {
        use std::os::unix::net::UnixListener;

        let temp = tempfile::tempdir().unwrap();
        let _socket = UnixListener::bind(temp.path().join("socket")).unwrap();
        assert!(
            std::process::Command::new("mkfifo")
                .arg(temp.path().join("pipe"))
                .status()
                .unwrap()
                .success()
        );
        let archive =
            snapshot_directory(temp.path(), &[], true, DEFAULT_MAX_TRANSFER_BYTES).unwrap();
        let offset = u64::from_le_bytes(archive[4..12].try_into().unwrap());
        let mut reader = std::io::Cursor::new(archive);
        reader.set_position(offset);
        let frame = zarlib::HeaderFrame::read_from(&mut reader, 4 * 1024 * 1024).unwrap();
        let header =
            zarlib::LogicalHeader::decode(&frame.uncompressed(4 * 1024 * 1024).unwrap()).unwrap();
        assert!(header.changes.iter().any(|change| matches!(change, zarlib::TocChange::PutNamedPipe { path } if path.as_str() == "pipe")));
        assert!(header.changes.iter().any(|change| matches!(change, zarlib::TocChange::PutUnixSocket { path } if path.as_str() == "socket")));
        assert!(
            header
                .entry_metadata
                .iter()
                .any(|entry| entry.path.as_str() == "pipe")
        );
    }

    #[cfg(unix)]
    #[test]
    fn folder_snapshot_rejects_symlink_root_with_trailing_separator() {
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir().unwrap();
        fs::create_dir(temp.path().join("source")).unwrap();
        symlink("source", temp.path().join("link")).unwrap();
        let source = format!("{}/", temp.path().join("link").display());
        assert!(
            snapshot_directory(Path::new(&source), &[], false, DEFAULT_MAX_TRANSFER_BYTES).is_err()
        );
    }

    #[test]
    fn download_reconnects_and_completes_after_a_dropped_connection() {
        use std::net::TcpListener;
        struct FaultyConnection {
            socket: Option<TcpStream>,
            fail_stream_read: bool,
        }
        impl Read for FaultyConnection {
            fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
                if self.fail_stream_read && bytes.len() == 8 {
                    self.fail_stream_read = false;
                    self.socket.take();
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::ConnectionReset,
                        "simulated disconnect",
                    ));
                }
                self.socket.as_mut().unwrap().read(bytes)
            }
        }
        impl Write for FaultyConnection {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.socket.as_mut().unwrap().write(bytes)
            }
            fn flush(&mut self) -> std::io::Result<()> {
                self.socket.as_mut().unwrap().flush()
            }
        }
        let directory = tempfile::tempdir().unwrap();
        let mut contents = std::io::Cursor::new(b"resumed".to_vec());
        let mut inputs = [operations::StreamInput {
            path: "file.txt",
            reader: &mut contents,
        }];
        let mut archive = std::io::Cursor::new(Vec::new());
        operations::create_archive_from_readers(
            &mut archive,
            &mut inputs,
            operations::EncodingOptions::default(),
            None,
        )
        .unwrap();
        let expected = archive.into_inner();
        let bytes = expected.clone();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut connection, _) = listener.accept().unwrap();
            let request: protocol::Request = protocol::read_message(&mut connection).unwrap();
            protocol::write_message(&mut connection, &protocol::Response {
                version: protocol::VERSION, id: request.id,
                result: Some(serde_json::json!({"stream": "ZARREC01", "transfer_id": "0123456789abcdef0123456789abcdef"})), error: None,
            }).unwrap();
            let first = SharedConnection(Arc::new(Mutex::new(connection)));
            let mut initial = Some(first.clone());
            let mut last = first;
            operations::send_recoverable_stream(
                &mut std::io::Cursor::new(bytes),
                operations::StreamRecoveryOptions {
                    max_reconnects: 2,
                    reconnect_delay: Duration::ZERO,
                },
                || {
                    let connection = match initial.take() {
                        Some(connection) => connection,
                        None => SharedConnection(Arc::new(Mutex::new(listener.accept()?.0))),
                    };
                    last = connection.clone();
                    Ok(connection)
                },
            )
            .unwrap();
            protocol::write_message(
                &mut last,
                &protocol::Response {
                    version: protocol::VERSION,
                    id: request.id,
                    result: Some(serde_json::json!({"complete": true})),
                    error: None,
                },
            )
            .unwrap();
        });
        let initial = FaultyConnection {
            socket: Some(TcpStream::connect(address).unwrap()),
            fail_stream_read: true,
        };
        let selection = Selection {
            namespace: Namespace::Public,
            archive: Some("public.zar".into()),
            from: None,
            to: None,
            last_name: None,
            commit_names: Vec::new(),
            archive_password_file: None,
            password_for: Vec::new(),
        };
        let destination = directory.path().join("resumed.zar");
        let mut reconnects = 0;
        download(
            initial,
            selection,
            Vec::new(),
            DownloadDestination::Archive(ArchiveDestination {
                path: &destination,
                name: None,
                description: None,
                password_file: None,
                local_password_file: None,
                local_password_for: &[],
                include_metadata: false,
                append: false,
                preserve_entries: false,
            }),
            false,
            false,
            DEFAULT_MAX_TRANSFER_BYTES,
            operations::StreamRecoveryOptions {
                max_reconnects: 2,
                reconnect_delay: Duration::ZERO,
            },
            |id| {
                assert_eq!(id, "0123456789abcdef0123456789abcdef");
                reconnects += 1;
                Ok(FaultyConnection {
                    socket: Some(TcpStream::connect(address)?),
                    fail_stream_read: false,
                })
            },
        )
        .unwrap();
        server.join().unwrap();
        assert_eq!(reconnects, 1);
        assert_eq!(fs::read(destination).unwrap(), expected);
    }

    #[test]
    fn download_stages_validated_content_and_preserves_destinations_on_failure() {
        use std::net::TcpListener;
        let directory = tempfile::tempdir().unwrap();
        let mut contents = std::io::Cursor::new(b"payload".to_vec());
        let mut inputs = [operations::StreamInput {
            path: "file.txt",
            reader: &mut contents,
        }];
        let mut archive = std::io::Cursor::new(Vec::new());
        operations::create_archive_from_readers(
            &mut archive,
            &mut inputs,
            operations::EncodingOptions::default(),
            None,
        )
        .unwrap();
        let archive = archive.into_inner();
        let history_path = directory.path().join("history.zar");
        let history_file = directory.path().join("second.txt");
        fs::write(&history_path, &archive).unwrap();
        fs::write(&history_file, b"second").unwrap();
        operations::add_archive(history_path.to_str().unwrap(), &[history_file]).unwrap();
        let history = fs::read(history_path).unwrap();
        for scenario in [
            "success",
            "raw",
            "raw-invalid",
            "conflict",
            "invalid",
            "existing",
            "directory",
            "directory-conflict",
            "details",
            "encrypted",
            "append",
            "append-invalid",
            "auto-append",
        ] {
            let destination = directory.path().join(format!("{scenario}.zar"));
            if scenario.starts_with("directory") {
                fs::create_dir(&destination).unwrap();
            }
            if scenario == "directory-conflict" {
                fs::write(destination.join("file.txt"), b"existing").unwrap();
            }
            if scenario == "existing" {
                fs::write(&destination, b"existing").unwrap();
            }
            if scenario == "append" || scenario == "auto-append" {
                fs::write(&destination, &archive).unwrap();
            }
            if scenario == "append-invalid" {
                fs::write(&destination, b"existing").unwrap();
            }
            let password_file = directory.path().join("local-password");
            fs::write(&password_file, b"local password").unwrap();
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            let bytes = if scenario == "invalid" || scenario == "raw-invalid" {
                b"invalid archive".to_vec()
            } else if scenario == "raw" {
                history.clone()
            } else {
                archive.clone()
            };
            let server = std::thread::spawn(move || {
                let (mut connection, _) = listener.accept().unwrap();
                connection
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                connection
                    .set_write_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let request: protocol::Request = protocol::read_message(&mut connection).unwrap();
                assert_eq!(request.operation, "download");
                let raw = scenario.starts_with("raw");
                assert_eq!(
                    request
                        .parameters
                        .get("raw_archive")
                        .and_then(serde_json::Value::as_bool),
                    raw.then_some(true)
                );
                let mut response = serde_json::json!({"stream": "ZARREC01", "transfer_id": "0123456789abcdef0123456789abcdef"});
                if raw {
                    response["raw_archive"] = true.into();
                    response["skipped_files"] = 0.into();
                }
                protocol::write_message(
                    &mut connection,
                    &protocol::Response {
                        version: protocol::VERSION,
                        id: request.id,
                        result: Some(response),
                        error: None,
                    },
                )
                .unwrap();
                let mut stream = Some(&mut connection);
                operations::send_recoverable_stream(
                    &mut std::io::Cursor::new(bytes),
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
                let (result, error) = if scenario == "conflict" {
                    (
                        None,
                        Some(protocol::ProtocolError {
                            code: "conflict".into(),
                            message: "archive changed".into(),
                        }),
                    )
                } else {
                    (Some(serde_json::json!({"complete": true})), None)
                };
                protocol::write_message(
                    &mut connection,
                    &protocol::Response {
                        version: protocol::VERSION,
                        id: request.id,
                        result,
                        error,
                    },
                )
                .unwrap();
            });
            let connection = TcpStream::connect(address).unwrap();
            connection
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            connection
                .set_write_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let selection = Selection {
                namespace: Namespace::Public,
                archive: Some("public.zar".into()),
                from: None,
                to: None,
                last_name: None,
                commit_names: Vec::new(),
                archive_password_file: None,
                password_for: Vec::new(),
            };
            let result = download(
                connection,
                selection,
                Vec::new(),
                if scenario.starts_with("directory") {
                    DownloadDestination::Directory(&destination, false)
                } else {
                    DownloadDestination::Archive(ArchiveDestination {
                        path: &destination,
                        name: matches!(scenario, "details" | "encrypted" | "append")
                            .then_some("downloaded"),
                        description: (scenario == "details").then_some("local copy"),
                        password_file: (scenario == "encrypted").then_some(password_file.as_path()),
                        local_password_file: None,
                        local_password_for: &[],
                        include_metadata: false,
                        append: scenario.starts_with("append"),
                        preserve_entries: false,
                    })
                },
                false,
                scenario.starts_with("raw"),
                DEFAULT_MAX_TRANSFER_BYTES,
                operations::StreamRecoveryOptions {
                    max_reconnects: 0,
                    reconnect_delay: Duration::ZERO,
                },
                |_| Err(std::io::Error::other("unexpected reconnect")),
            );
            server.join().unwrap();
            if scenario == "success" {
                result.unwrap();
                assert_eq!(fs::read(&destination).unwrap(), archive);
            } else if scenario == "raw" {
                result.unwrap();
                assert_eq!(fs::read(&destination).unwrap(), history);
            } else if scenario == "directory" {
                result.unwrap();
                assert_eq!(fs::read(destination.join("file.txt")).unwrap(), b"payload");
            } else if scenario == "details" {
                result.unwrap();
                let info = operations::info_archive_with_passwords(
                    destination.to_str().unwrap(),
                    false,
                    &operations::PasswordSet::default(),
                )
                .unwrap();
                assert_eq!(info[0].name.as_deref(), Some("downloaded"));
                assert_eq!(info[0].description.as_deref(), Some("local copy"));
            } else if scenario == "append" || scenario == "auto-append" {
                result.unwrap();
                let info = operations::info_archive_with_passwords(
                    destination.to_str().unwrap(),
                    false,
                    &operations::PasswordSet::default(),
                )
                .unwrap();
                assert_eq!(info.len(), 2);
                assert_eq!(
                    info[1].name.as_deref(),
                    (scenario == "append").then_some("downloaded")
                );
            } else if scenario == "append-invalid" {
                assert!(result.is_err());
                assert_eq!(fs::read(&destination).unwrap(), b"existing");
            } else if scenario == "encrypted" {
                result.unwrap();
                let mut reader = std::io::Cursor::new(fs::read(&destination).unwrap());
                let limits = operations::ArchiveListingLimits {
                    validation: zarlib::CommitValidationLimits::default(),
                    max_commits: 1,
                    max_total_header_size: 16 * 1024 * 1024,
                };
                assert!(
                    operations::extract_archive_reader_to_memory_with_limits(
                        &mut reader,
                        operations::CommitSelection::default(),
                        &operations::PasswordSet::default(),
                        &operations::FilterSet::default(),
                        limits,
                        1024
                    )
                    .is_err()
                );
                reader.set_position(0);
                let files = operations::extract_archive_reader_to_memory_with_limits(
                    &mut reader,
                    operations::CommitSelection::default(),
                    &operations::PasswordSet::new(Some(b"local password".to_vec())),
                    &operations::FilterSet::default(),
                    limits,
                    1024,
                )
                .unwrap();
                assert_eq!(files["file.txt"], b"payload");
                let info = operations::info_archive_with_passwords(
                    destination.to_str().unwrap(),
                    false,
                    &operations::PasswordSet::new(Some(b"local password".to_vec())),
                )
                .unwrap();
                assert_eq!(info[0].name.as_deref(), Some("downloaded"));
            } else if scenario == "directory-conflict" {
                assert!(result.is_err());
                assert_eq!(fs::read(destination.join("file.txt")).unwrap(), b"existing");
            } else {
                assert!(result.is_err());
                if scenario == "existing" {
                    assert_eq!(fs::read(&destination).unwrap(), b"existing");
                } else {
                    assert!(!destination.exists());
                }
            }
        }
    }

    struct MockConnection {
        input: std::io::Cursor<Vec<u8>>,
        output: Zeroizing<Vec<u8>>,
    }

    impl Read for MockConnection {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            self.input.read(buffer)
        }
    }

    impl Write for MockConnection {
        fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
            self.output.extend_from_slice(buffer);
            Ok(buffer.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn archive_passwords_are_sent_only_after_acceptance() {
        let request = protocol::Request {
            version: protocol::VERSION,
            id: 2,
            operation: "list-entries".into(),
            parameters: serde_json::json!({"passwords": {"default": true, "commits": ["00000002"]}}),
        };
        let passwords = ArchivePasswords {
            default: Some(Zeroizing::new(b"default secret".to_vec())),
            commits: vec![("00000002".into(), Zeroizing::new(b"commit secret".to_vec()))],
        };
        let denied = protocol::Response {
            version: protocol::VERSION,
            id: 2,
            result: None,
            error: Some(protocol::ProtocolError {
                code: "unauthorized".into(),
                message: "permission denied".into(),
            }),
        };
        let mut responses = Vec::new();
        protocol::write_message(&mut responses, &denied).unwrap();
        let mut wire = MockConnection {
            input: std::io::Cursor::new(responses),
            output: Zeroizing::new(Vec::new()),
        };
        assert!(exchange_with_passwords(&mut wire, &request, &passwords).is_err());
        let mut output = wire.output.as_slice();
        let _: protocol::Request = protocol::read_message(&mut output).unwrap();
        assert!(output.is_empty());

        let ready = protocol::Response {
            version: protocol::VERSION,
            id: 2,
            result: Some(serde_json::json!({"send_passwords": true})),
            error: None,
        };
        let done = protocol::Response {
            version: protocol::VERSION,
            id: 2,
            result: Some(serde_json::json!({"entries": []})),
            error: None,
        };
        let mut responses = Vec::new();
        protocol::write_message(&mut responses, &ready).unwrap();
        protocol::write_message(&mut responses, &done).unwrap();
        let mut wire = MockConnection {
            input: std::io::Cursor::new(responses),
            output: Zeroizing::new(Vec::new()),
        };
        assert_eq!(
            exchange_with_passwords(&mut wire, &request, &passwords).unwrap(),
            serde_json::json!({"entries": []})
        );
        let mut output = wire.output.as_slice();
        let _: protocol::Request = protocol::read_message(&mut output).unwrap();
        assert_eq!(
            &*protocol::read_secret(&mut output).unwrap(),
            b"default secret"
        );
        assert_eq!(
            &*protocol::read_secret(&mut output).unwrap(),
            b"commit secret"
        );
        assert!(output.is_empty());
    }

    #[test]
    fn archive_password_files_preserve_bytes_and_reject_duplicates() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("password");
        fs::write(&path, b"secret\0\xff\n").unwrap();
        let spec = format!("00000001={}", path.display());
        let passwords = load_archive_passwords(Some(&path), std::slice::from_ref(&spec)).unwrap();
        assert_eq!(&**passwords.default.as_ref().unwrap(), b"secret\0\xff\n");
        assert_eq!(&*passwords.commits[0].1, b"secret\0\xff\n");
        assert!(load_archive_passwords(None, &[spec.clone(), spec]).is_err());
        fs::write(&path, vec![b'x'; protocol::MAX_PASSWORD_BYTES + 1]).unwrap();
        assert!(read_archive_password(&path).is_err());
    }

    #[test]
    fn login_password_file_preserves_bytes_and_is_optional_in_config() {
        let config: Config = serde_json::from_value(serde_json::json!({
            "address": "localhost:1234", "tls_ca": "ca.pem",
            "tls_server_name": "localhost", "username": "alice"
        }))
        .unwrap();
        assert!(config.password_file.is_none());
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("password");
        fs::write(&path, b"secret\r\n").unwrap();
        assert_eq!(&*read_login_password(Some(&path)).unwrap(), b"secret\r\n");
        fs::write(&path, []).unwrap();
        assert!(read_login_password(Some(&path)).is_err());
        fs::write(&path, [b'x'; 257]).unwrap();
        assert!(read_login_password(Some(&path)).is_err());
    }

    #[test]
    fn last_name_is_exclusive_with_other_selections() {
        assert!(
            Args::try_parse_from([
                "zarclient",
                "list-entries",
                "--namespace",
                "public",
                "--last-name",
                "first"
            ])
            .is_ok()
        );
        for option in ["--from", "--to", "--commit-name"] {
            assert!(
                Args::try_parse_from([
                    "zarclient",
                    "list-entries",
                    "--namespace",
                    "public",
                    "--last-name",
                    "first",
                    option,
                    "second"
                ])
                .is_err()
            );
        }
        assert!(
            Args::try_parse_from([
                "zarclient",
                "read-metadata",
                "--namespace",
                "user",
                "--to",
                "00000001",
                "--archive-password-file",
                "password",
                "--password-for",
                "00000001=secret"
            ])
            .is_ok()
        );
        assert!(
            Args::try_parse_from([
                "zarclient",
                "read-metadata",
                "--namespace",
                "public",
                "--pattern",
                "*"
            ])
            .is_err()
        );
    }
}
