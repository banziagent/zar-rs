use serde_json::{Map, Value, json};
use std::ffi::{CStr, CString, c_char, c_void};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use zarlib::operations::{
    self, AddInputOptions, CollisionPolicy, CreateFilterOptions, CreateInputOptions,
    EncodingOptions, ExistingPolicy, ExtractionOptions, FilterSet, Progress,
};
use zarlib::{ArchivePath, ContentAead, EncryptionScope, MetadataType};
use zeroize::Zeroizing;

mod stream;

pub use stream::parse_stream_entries_json;

#[cfg(feature = "mimalloc")]
#[global_allocator]
static GLOBAL_ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

struct WarningCollector<'a> {
    warnings: Mutex<Vec<String>>,
    progress: Option<&'a dyn Progress>,
}

impl<'a> WarningCollector<'a> {
    fn new(progress: Option<&'a dyn Progress>) -> Self {
        Self {
            warnings: Mutex::new(Vec::new()),
            progress,
        }
    }

    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.warnings.lock().expect("warning lock poisoned"))
    }
}

impl Progress for WarningCollector<'_> {
    fn message(&self, message: &str) {
        if let Some(progress) = self.progress {
            progress.message(message);
        }
    }

    fn advance(&self, amount: u64) {
        if let Some(progress) = self.progress {
            progress.advance(amount);
        }
    }

    fn is_cancelled(&self) -> bool {
        self.progress.is_some_and(Progress::is_cancelled)
    }

    fn set_total(&self, total: u64) {
        if let Some(progress) = self.progress {
            progress.set_total(total);
        }
    }

    fn start_phase(&self, message: &str, total: u64) {
        if let Some(progress) = self.progress {
            progress.start_phase(message, total);
        }
    }

    fn reset_phase(&self, message: &str, total: u64) {
        if let Some(progress) = self.progress {
            progress.reset_phase(message, total);
        }
    }

    fn add_summary(&self, summary: &operations::InputSummary) {
        if let Some(progress) = self.progress {
            progress.add_summary(summary);
        }
    }

    fn extract_summary(&self, summary: &operations::InputSummary) {
        if let Some(progress) = self.progress {
            progress.extract_summary(summary);
        }
    }

    fn warning(&self, message: &str) {
        self.warnings
            .lock()
            .expect("warning lock poisoned")
            .push(message.to_owned());
        if let Some(progress) = self.progress {
            progress.warning(message);
        }
    }
}

fn required_string<'a>(request: &'a Value, key: &str) -> Result<&'a str, String> {
    request
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("'{key}' must be a string"))
}

fn optional_string<'a>(request: &'a Value, key: &str) -> Result<Option<&'a str>, String> {
    match request.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => Ok(Some(value)),
        _ => Err(format!("'{key}' must be a string or null")),
    }
}

fn bool_option(request: &Value, key: &str, default: bool) -> Result<bool, String> {
    request.get(key).map_or(Ok(default), |value| {
        value
            .as_bool()
            .ok_or_else(|| format!("'{key}' must be a boolean"))
    })
}

fn integer_option<T>(request: &Value, key: &str, default: T) -> Result<T, String>
where
    T: TryFrom<u64> + Copy,
{
    match request.get(key) {
        None => Ok(default),
        Some(value) => value
            .as_u64()
            .and_then(|number| T::try_from(number).ok())
            .ok_or_else(|| format!("'{key}' must be a non-negative integer in range")),
    }
}

fn paths(request: &Value) -> Result<Vec<PathBuf>, String> {
    request
        .get("paths")
        .and_then(Value::as_array)
        .ok_or_else(|| "'paths' must be an array of strings".to_owned())?
        .iter()
        .map(|path| {
            path.as_str()
                .map(PathBuf::from)
                .ok_or_else(|| "'paths' must contain only strings".to_owned())
        })
        .collect()
}

fn string_list(request: &Value, key: &str) -> Result<Vec<String>, String> {
    match request.get(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(values)) => values
            .iter()
            .map(|value| {
                value
                    .as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| format!("'{key}' must contain only strings"))
            })
            .collect(),
        _ => Err(format!("'{key}' must be an array of strings")),
    }
}

fn filters(request: &Value) -> Result<FilterSet, String> {
    let include_files = string_list(request, "include_files")?;
    let exclude_files = string_list(request, "exclude_files")?;
    let include_folders = string_list(request, "include_folders")?;
    let exclude_folders = string_list(request, "exclude_folders")?;
    FilterSet::from_patterns(
        &include_files,
        &exclude_files,
        &include_folders,
        &exclude_folders,
        &[] as &[PathBuf],
    )
    .map_err(|error| error.to_string())
}

fn encoding_options(request: &Value) -> Result<EncodingOptions, String> {
    let block_size = integer_option(request, "block_size", 8 * 1024 * 1024_usize)?;
    if block_size != 0 && !(64 * 1024..=32 * 1024 * 1024).contains(&block_size) {
        return Err("'block_size' must be 0 (automatic) or between 64 KiB and 32 MiB".to_owned());
    }
    let compression_level = request
        .get("compression_level")
        .map_or(Ok(3_i32), |value| {
            value
                .as_i64()
                .and_then(|level| i32::try_from(level).ok())
                .ok_or_else(|| "'compression_level' must be an integer".to_owned())
        })?;
    if !(-7..=22).contains(&compression_level) {
        return Err("'compression_level' must be between -7 and 22".to_owned());
    }
    Ok(EncodingOptions {
        block_size,
        compression_level,
    })
}

fn password_value(value: &Value, key: &str) -> Result<Zeroizing<Vec<u8>>, String> {
    let mut bytes = Zeroizing::new(Vec::new());
    match value {
        Value::String(value) => bytes.extend_from_slice(value.as_bytes()),
        Value::Array(values) => {
            for value in values {
                bytes.push(
                    value
                        .as_u64()
                        .and_then(|value| u8::try_from(value).ok())
                        .ok_or_else(|| format!("'{key}' must contain only bytes (0-255)"))?,
                );
            }
        }
        _ => return Err(format!("'{key}' must be a string or an array of bytes")),
    }
    Ok(bytes)
}

fn optional_password(request: &Value, key: &str) -> Result<Option<Zeroizing<Vec<u8>>>, String> {
    match request.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => password_value(value, key).map(Some),
    }
}

fn password(request: &Value) -> Result<Option<Zeroizing<Vec<u8>>>, String> {
    optional_password(request, "password")
}

fn passwords(request: &Value) -> Result<operations::PasswordSet, String> {
    let mut default = password(request)?;
    let mut entries_by_commit = Vec::new();
    if let Some(entries) = request.get("passwords") {
        let entries = entries
            .as_object()
            .ok_or("'passwords' must be an object keyed by commit ID")?;
        for (commit_id, value) in entries {
            let value = password_value(value, "passwords value")?;
            if commit_id == "default" {
                if default.is_some() {
                    return Err("specify the default password only once".to_owned());
                }
                default = Some(value);
            } else {
                let id =
                    operations::parse_commit_id(commit_id).map_err(|error| error.to_string())?;
                entries_by_commit.push((id, value));
            }
        }
    }
    let mut result = operations::PasswordSet::new(default.as_ref().map(|value| value.to_vec()));
    for (id, value) in entries_by_commit {
        result.insert_for_commit(id, value.to_vec());
    }
    Ok(result)
}

fn input_archive_passwords(request: &Value) -> Result<operations::InputArchivePasswords, String> {
    let mut result = operations::InputArchivePasswords::default();
    if let Some(entries) = request.get("input_passwords") {
        let entries = entries
            .as_object()
            .ok_or("'input_passwords' must be an object keyed by input path")?;
        for (input_path, value) in entries {
            let value = password_value(value, "input_passwords value")?;
            result.insert(PathBuf::from(input_path), value.as_slice());
        }
    }
    Ok(result)
}

fn content_aead(request: &Value) -> Result<ContentAead, String> {
    parse_content_aead(
        request
            .get("aead")
            .and_then(Value::as_str)
            .unwrap_or("aes-256-gcm"),
    )
}

fn parse_content_aead(value: &str) -> Result<ContentAead, String> {
    match value {
        "aes-256-gcm" => Ok(ContentAead::Aes256Gcm),
        "chacha20-poly1305" => Ok(ContentAead::ChaCha20Poly1305),
        _ => Err("'aead' must be 'aes-256-gcm' or 'chacha20-poly1305'".to_owned()),
    }
}

fn encryption_scope(request: &Value) -> Result<EncryptionScope, String> {
    parse_encryption_scope(
        request
            .get("encryption_scope")
            .and_then(Value::as_str)
            .unwrap_or("header-and-data"),
    )
}

fn parse_encryption_scope(value: &str) -> Result<EncryptionScope, String> {
    match value {
        "data" => Ok(EncryptionScope::Data),
        "header" => Ok(EncryptionScope::Header),
        "header-and-data" => Ok(EncryptionScope::HeaderAndData),
        _ => Err("'encryption_scope' must be 'data', 'header', or 'header-and-data'".to_owned()),
    }
}

fn create(request: &Value, progress: Option<&dyn Progress>) -> Result<Value, String> {
    if request.get("save_dates").is_some() {
        return Err("'save_dates' was renamed to 'save_modification_time'".to_owned());
    }
    let archive = required_string(request, "archive")?;
    let input_paths = paths(request)?;
    let options = encoding_options(request)?;
    let filters = filters(request)?;
    let aead = content_aead(request)?;
    let scope = encryption_scope(request)?;
    let input_passwords = input_archive_passwords(request)?;
    let report = operations::create_archive_with_commit_details_and_input_passwords(
        archive,
        &input_paths,
        bool_option(request, "strict", false)?,
        options,
        password(request)?
            .as_deref()
            .map(|password| (password.as_slice(), aead, scope)),
        progress,
        CreateFilterOptions {
            input: CreateInputOptions {
                save_metadata: bool_option(request, "save_metadata", false)?,
                save_modification_time: bool_option(request, "save_modification_time", false)?,
                save_creation_time: bool_option(request, "save_creation_time", false)?,
                save_access_time: bool_option(request, "save_access_time", false)?,
                save_user: bool_option(request, "save_user", false)?,
                include_special_files: bool_option(request, "include_special_files", false)?,
                overwrite_existing: bool_option(request, "overwrite", false)?,
                verbose: bool_option(request, "verbose", false)?,
            },
            filters: &filters,
        },
        operations::CommitDetails {
            name: optional_string(request, "commit_name")?,
            description: optional_string(request, "commit_description")?,
        },
        &input_passwords,
    )
    .map_err(|error| error.to_string())?;
    Ok(json!({
        "block_size": report.block_size,
        "warnings": report.warnings,
        "aead": match aead {
            ContentAead::Aes256Gcm => "aes-256-gcm",
            ContentAead::ChaCha20Poly1305 => "chacha20-poly1305",
        },
    }))
}

fn add(request: &Value, overlay: bool, progress: Option<&dyn Progress>) -> Result<Value, String> {
    if request.get("save_dates").is_some() {
        return Err("'save_dates' was renamed to 'save_modification_time'".to_owned());
    }
    let archive = required_string(request, if overlay { "overlay" } else { "archive" })?;
    let input_paths = paths(request)?;
    let options = encoding_options(request)?;
    let filters = filters(request)?;
    let warnings = WarningCollector::new(progress);
    let password = password(request)?;
    let aead = content_aead(request)?;
    let scope = encryption_scope(request)?;
    let passwords = passwords(request)?;
    let input_passwords = input_archive_passwords(request)?;
    let input_options = AddInputOptions {
        save_metadata: bool_option(request, "save_metadata", false)?,
        save_modification_time: bool_option(request, "save_modification_time", false)?,
        save_creation_time: bool_option(request, "save_creation_time", false)?,
        save_access_time: bool_option(request, "save_access_time", false)?,
        save_user: bool_option(request, "save_user", false)?,
        include_special_files: bool_option(request, "include_special_files", false)?,
        strict: bool_option(request, "strict", false)?,
        verbose: bool_option(request, "verbose", false)?,
    };
    let details = operations::CommitDetails {
        name: optional_string(request, "commit_name")?,
        description: optional_string(request, "commit_description")?,
    };
    let encryption = password
        .as_deref()
        .map(|password| (password.as_slice(), aead, scope));
    if overlay {
        let base = required_string(request, "base")?;
        let folder = optional_string(request, "folder")?
            .map(ArchivePath::new)
            .transpose()
            .map_err(|error| error.to_string())?;
        operations::add_overlay_with_commit_details_and_input_passwords(
            base,
            archive,
            &input_paths,
            folder.as_ref(),
            options,
            Some(&warnings),
            input_options,
            &filters,
            encryption,
            &passwords,
            details,
            &input_passwords,
        )
    } else {
        operations::add_archive_with_commit_details_and_input_passwords(
            archive,
            &input_paths,
            options,
            Some(&warnings),
            input_options,
            &filters,
            encryption,
            &passwords,
            details,
            &input_passwords,
        )
    }
    .map_err(|error| error.to_string())?;
    Ok(json!({ "warnings": warnings.take() }))
}

#[cfg(feature = "archive-export")]
fn export_archive(request: &Value, progress: Option<&dyn Progress>) -> Result<Value, String> {
    let archive = required_string(request, "archive")?;
    let output = PathBuf::from(required_string(request, "output")?);
    let to = optional_string(request, "to")?;
    let compression_level = integer_option(request, "compression_level", 6_u8)?;
    if compression_level > 9 {
        return Err("'compression_level' must be between 0 and 9".to_owned());
    }
    let compression_method = optional_string(request, "compression_method")?
        .map(parse_export_compression_method)
        .transpose()?;
    let seven_zip_filter = optional_string(request, "seven_zip_filter")?
        .map(parse_seven_zip_filter)
        .transpose()?;
    let password = match request.get("output_password") {
        None | Some(Value::Null) => None,
        Some(Value::String(value)) => Some(Zeroizing::new(value.clone())),
        _ => return Err("'output_password' must be a string or null".to_owned()),
    };
    let passwords = passwords(request)?;
    operations::export_archive_with_progress(
        archive,
        &output,
        operations::ExportOptions {
            to,
            compression_level,
            compression_method,
            seven_zip_filter,
            password: password.as_deref().map(String::as_str),
            overwrite: bool_option(request, "overwrite", false)?,
            collision_policy: operations::CollisionPolicy::Error,
            existing_policy: operations::ExistingPolicy::Error,
        },
        &passwords,
        progress,
    )
    .map_err(|error| error.to_string())?;
    Ok(Value::Null)
}

#[cfg(feature = "archive-export")]
fn parse_export_compression_method(
    value: &str,
) -> Result<operations::ExportCompressionMethod, String> {
    use operations::ExportCompressionMethod as Method;
    match value {
        "deflate" => Ok(Method::Deflate),
        "deflate64" => Ok(Method::Deflate64),
        "bzip2" => Ok(Method::Bzip2),
        "zstandard" => Ok(Method::Zstandard),
        "xz" => Ok(Method::Xz),
        "ppmd" => Ok(Method::Ppmd),
        "lzma" => Ok(Method::Lzma),
        "lzma2" => Ok(Method::Lzma2),
        "rar" => Ok(Method::Rar),
        "brotli" => Ok(Method::Brotli),
        "lz4" => Ok(Method::Lz4),
        "copy" => Ok(Method::Copy),
        "gzip" => Ok(Method::Gzip),
        _ => Err("'compression_method' is not a supported export method".to_owned()),
    }
}

#[cfg(feature = "archive-export")]
fn parse_seven_zip_filter(value: &str) -> Result<operations::SevenZipFilter, String> {
    use operations::SevenZipFilter as Filter;
    match value {
        "bcj-x86" => Ok(Filter::BcjX86),
        "bcj-ppc" => Ok(Filter::BcjPpc),
        "bcj-ia64" => Ok(Filter::BcjIa64),
        "bcj-arm" => Ok(Filter::BcjArm),
        "bcj-arm64" => Ok(Filter::BcjArm64),
        "bcj-arm-thumb" => Ok(Filter::BcjArmThumb),
        "bcj-sparc" => Ok(Filter::BcjSparc),
        "bcj-risc-v" => Ok(Filter::BcjRiscV),
        "bcj2" => Ok(Filter::Bcj2),
        "delta" => Ok(Filter::Delta),
        _ => Err("'seven_zip_filter' is not a supported 7z filter".to_owned()),
    }
}

fn update_commit_details(request: &Value) -> Result<Value, String> {
    let update = commit_details_update(request)?;
    operations::update_commit_details(
        required_string(request, "archive")?,
        required_string(request, "commit")?,
        update,
        &passwords(request)?,
    )
    .map_err(|error| error.to_string())?;
    Ok(Value::Null)
}

fn commit_details_update(request: &Value) -> Result<operations::CommitDetailsUpdate<'_>, String> {
    let field = |key| match request.get(key) {
        None => Ok(operations::CommitField::Unchanged),
        Some(Value::Null) => Ok(operations::CommitField::Remove),
        Some(Value::String(value)) => Ok(operations::CommitField::Set(value)),
        _ => Err(format!("'{key}' must be a string or null")),
    };
    Ok(operations::CommitDetailsUpdate {
        name: field("name")?,
        description: field("description")?,
    })
}

fn remove(request: &Value, progress: Option<&dyn Progress>) -> Result<Value, String> {
    optional_string(request, "aead")?;
    optional_string(request, "encryption_scope")?;
    let aead = content_aead(request)?;
    let scope = encryption_scope(request)?;
    let password = password(request)?;
    let passwords = passwords(request)?;
    operations::remove_archive_with_progress_and_encryption(
        required_string(request, "archive")?,
        &paths(request)?,
        progress,
        password
            .as_deref()
            .map(|value| (value.as_slice(), aead, scope)),
        &passwords,
    )
    .map_err(|error| error.to_string())?;
    Ok(Value::Null)
}

fn rename_archive_entries(request: &Value) -> Result<Value, String> {
    let archive = required_string(request, "archive")?;
    let base = optional_string(request, "base")?;
    let renames = archive_renames(request)?;
    optional_string(request, "aead")?;
    optional_string(request, "encryption_scope")?;
    let aead = content_aead(request)?;
    let scope = encryption_scope(request)?;
    let password = password(request)?;
    let encryption = password
        .as_deref()
        .map(|password| (password.as_slice(), aead, scope));
    let passwords = passwords(request)?;
    match base {
        Some(base) => operations::rename_overlay_entries_with_encryption(
            base, archive, &renames, encryption, &passwords,
        ),
        None => operations::rename_archive_entries_with_encryption(
            archive, &renames, encryption, &passwords,
        ),
    }
    .map_err(|error| error.to_string())?;
    Ok(Value::Null)
}

fn archive_renames(request: &Value) -> Result<Vec<(ArchivePath, ArchivePath)>, String> {
    let renames = request
        .get("renames")
        .and_then(Value::as_array)
        .ok_or("'renames' must be an array of objects")?
        .iter()
        .map(|pair| {
            let from = ArchivePath::new(required_string(pair, "from")?)
                .map_err(|error| format!("invalid 'from' path: {error}"))?;
            let to = ArchivePath::new(required_string(pair, "to")?)
                .map_err(|error| format!("invalid 'to' path: {error}"))?;
            Ok((from, to))
        })
        .collect::<Result<Vec<_>, String>>()?;
    if renames.is_empty() {
        return Err("'renames' must not be empty".to_owned());
    }
    Ok(renames)
}

fn create_overlay_archive(request: &Value) -> Result<Value, String> {
    operations::create_overlay_archive(
        Path::new(required_string(request, "base")?),
        Path::new(required_string(request, "overlay")?),
    )
    .map_err(|error| error.to_string())?;
    Ok(Value::Null)
}

fn combine_archives(request: &Value, progress: Option<&dyn Progress>) -> Result<Value, String> {
    operations::combine_archives_with_progress(
        Path::new(required_string(request, "base")?),
        Path::new(required_string(request, "overlay")?),
        Path::new(required_string(request, "destination")?),
        progress,
    )
    .map_err(|error| error.to_string())?;
    Ok(Value::Null)
}

fn remove_overlay_entries(
    request: &Value,
    progress: Option<&dyn Progress>,
) -> Result<Value, String> {
    let entries = request
        .get("paths")
        .and_then(Value::as_array)
        .ok_or("'paths' must be an array of strings")?
        .iter()
        .map(|value| {
            let path = value
                .as_str()
                .ok_or("'paths' must contain only strings".to_owned())?;
            ArchivePath::new(path).map_err(|error| error.to_string())
        })
        .collect::<Result<Vec<_>, _>>()?;
    let password = password(request)?;
    let aead = content_aead(request)?;
    let scope = encryption_scope(request)?;
    let passwords = passwords(request)?;
    operations::remove_overlay_entries_with_progress_and_encryption(
        required_string(request, "base")?,
        required_string(request, "overlay")?,
        &entries,
        progress,
        password
            .as_deref()
            .map(|password| (password.as_slice(), aead, scope)),
        &passwords,
    )
    .map_err(|error| error.to_string())?;
    Ok(Value::Null)
}

fn save_overlay_archive(request: &Value) -> Result<Value, String> {
    let base = Path::new(required_string(request, "base")?);
    let overlay = Path::new(required_string(request, "overlay")?);
    let destination = Path::new(required_string(request, "destination")?);
    let options = encoding_options(request)?;
    optional_string(request, "aead")?;
    optional_string(request, "encryption_scope")?;
    optional_string(request, "aead")?;
    optional_string(request, "encryption_scope")?;
    let aead = content_aead(request)?;
    let scope = encryption_scope(request)?;
    let password = password(request)?;
    let encryption = password
        .as_deref()
        .map(|password| (password.as_slice(), aead, scope));
    let passwords = passwords(request)?;
    let id = operations::save_overlay_archive(
        base,
        overlay,
        destination,
        options,
        &passwords,
        encryption,
    )
    .map_err(|error| error.to_string())?;
    Ok(json!({ "commit_id": format!("{:08x}", u32::from_le_bytes(id)) }))
}

fn custom_metadata_value(value: &Value) -> Result<MetadataType, String> {
    match value {
        Value::String(value) => Ok(MetadataType::String(value.clone())),
        Value::Number(number) => {
            if let Some(value) = number.as_i64() {
                Ok(MetadataType::I64(value))
            } else if number.is_u64() {
                Err("metadata integer values must fit in a signed 64-bit integer".to_owned())
            } else if let Some(value) = number.as_f64().filter(|value| value.is_finite()) {
                Ok(MetadataType::F64(value))
            } else {
                Err("metadata numeric values must be finite".to_owned())
            }
        }
        _ => Err("metadata values must be strings, integers, or finite numbers".to_owned()),
    }
}

fn read_custom_metadata(request: &Value, overlay: bool) -> Result<Value, String> {
    let metadata = if overlay {
        operations::read_custom_metadata_with_overlay(
            required_string(request, "base")?,
            required_string(request, "overlay")?,
        )
    } else {
        operations::read_custom_metadata(required_string(request, "archive")?)
    }
    .map_err(|error| error.to_string())?;
    Ok(metadata_json(metadata))
}

fn metadata_json(metadata: std::collections::BTreeMap<String, MetadataType>) -> Value {
    let values = metadata
        .into_iter()
        .map(|(key, value)| {
            let value = match value {
                MetadataType::String(value) => json!(value),
                MetadataType::I64(value) => json!(value),
                MetadataType::F64(value) => json!(value),
            };
            (key, value)
        })
        .collect::<Map<_, _>>();
    Value::Object(values)
}

fn update_custom_metadata(request: &Value, overlay: bool) -> Result<Value, String> {
    let set = metadata_set(request)?;
    let remove = string_list(request, "remove")?;
    if overlay {
        operations::update_overlay_custom_metadata(
            required_string(request, "base")?,
            required_string(request, "overlay")?,
            &set,
            &remove,
        )
    } else {
        operations::update_custom_metadata(required_string(request, "archive")?, &set, &remove)
    }
    .map_err(|error| error.to_string())?;
    Ok(Value::Null)
}

fn metadata_set(request: &Value) -> Result<Vec<(String, MetadataType)>, String> {
    let set = match request.get("set") {
        None => Vec::new(),
        Some(Value::Object(values)) => values
            .iter()
            .map(|(key, value)| Ok((key.clone(), custom_metadata_value(value)?)))
            .collect::<Result<Vec<_>, String>>()?,
        Some(_) => return Err("'set' must be an object of metadata values".to_owned()),
    };
    Ok(set)
}

fn join(request: &Value, progress: Option<&dyn Progress>) -> Result<Value, String> {
    let warnings = WarningCollector::new(progress);
    optional_string(request, "aead")?;
    optional_string(request, "encryption_scope")?;
    let algorithm = content_aead(request)?;
    let scope = encryption_scope(request)?;
    let new_password = optional_password(request, "new_password")?;
    let passwords = passwords(request)?;
    operations::join_archive_with_encryption(
        required_string(request, "archive")?,
        required_string(request, "from_id")?,
        required_string(request, "to_id")?,
        encoding_options(request)?,
        Some(&warnings),
        &passwords,
        new_password
            .as_deref()
            .map(|value| (value.as_slice(), algorithm, scope)),
    )
    .map_err(|error| error.to_string())?;
    Ok(json!({ "warnings": warnings.take() }))
}

fn required_integer<T: TryFrom<u64>>(request: &Value, key: &str) -> Result<T, String> {
    request
        .get(key)
        .and_then(Value::as_u64)
        .and_then(|value| T::try_from(value).ok())
        .ok_or_else(|| format!("'{key}' must be a non-negative integer in range"))
}

fn bounded_limits(
    request: &Value,
) -> Result<
    (
        operations::ArchiveListingLimits,
        operations::PasswordWorkLimits,
        u64,
    ),
    String,
> {
    let bounds = request
        .get("limits")
        .filter(|value| value.is_object())
        .ok_or("'limits' must be an object")?;
    let max_archive_bytes = required_integer::<u64>(bounds, "max_archive_bytes")?;
    let limits = operations::ArchiveListingLimits {
        validation: zarlib::CommitValidationLimits {
            max_frame_payload_size: required_integer(bounds, "max_frame_payload_size")?,
            max_uncompressed_block_size: required_integer(bounds, "max_uncompressed_block_size")?,
            max_blocks: required_integer(bounds, "max_blocks")?,
            max_logical_header_size: required_integer(bounds, "max_logical_header_size")?,
        },
        max_commits: required_integer(bounds, "max_commits")?,
        max_total_header_size: required_integer(bounds, "max_total_header_size")?,
    };
    let password_work = operations::PasswordWorkLimits {
        max_memory_kib: required_integer(bounds, "max_memory_kib")?,
        max_iterations: required_integer(bounds, "max_iterations")?,
        max_parallelism: required_integer(bounds, "max_parallelism")?,
        max_total_kib_iterations: required_integer(bounds, "max_total_kib_iterations")?,
    };
    Ok((limits, password_work, max_archive_bytes))
}

fn bounded_bytes(request: &Value, max_archive_bytes: u64) -> Result<Vec<u8>, String> {
    bounded_input(request, "archive_bytes", max_archive_bytes)
}

fn bounded_input(request: &Value, key: &str, max_archive_bytes: u64) -> Result<Vec<u8>, String> {
    let input = request
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| format!("'{key}' must be an array of bytes"))?;
    if input.len() as u64 > max_archive_bytes {
        return Err("archive size limit exceeded".to_owned());
    }
    input
        .iter()
        .map(|value| {
            value
                .as_u64()
                .and_then(|value| u8::try_from(value).ok())
                .ok_or_else(|| format!("'{key}' must contain only integers from 0 to 255"))
        })
        .collect::<Result<Vec<_>, _>>()
}

fn bounded_reader_operation(
    request: &Value,
    operation: &str,
    reader: &mut (impl std::io::Read + std::io::Seek),
) -> Result<Value, String> {
    if !matches!(
        operation,
        "list" | "metadata" | "extract" | "commit_ids" | "resolve_name" | "materialize"
    ) {
        return Err(format!("unsupported bounded reader operation: {operation}"));
    }
    let (limits, password_work, max_archive_bytes) = bounded_limits(request)?;
    let size = reader
        .seek(std::io::SeekFrom::End(0))
        .map_err(|error| error.to_string())?;
    if size > max_archive_bytes {
        return Err("archive size limit exceeded".to_owned());
    }
    reader
        .seek(std::io::SeekFrom::Start(0))
        .map_err(|error| error.to_string())?;
    if operation != "commit_ids" {
        operations::validate_archive_password_work(
            reader,
            limits.validation,
            limits.max_commits,
            password_work,
        )
        .map_err(|error| error.to_string())?;
    }
    reader
        .seek(std::io::SeekFrom::Start(0))
        .map_err(|error| error.to_string())?;
    if operation == "commit_ids" {
        return operations::list_commit_ids_from_reader_with_limits(
            reader,
            limits.validation,
            limits.max_commits,
        )
        .map(|ids| {
            json!(
                ids.iter()
                    .map(|id| format!("{:08x}", u32::from_le_bytes(*id)))
                    .collect::<Vec<_>>()
            )
        })
        .map_err(|error| error.to_string());
    }
    let passwords = passwords(request)?;
    let names = string_list(request, "commit_names")?;
    let selection = operations::CommitSelection {
        from: optional_string(request, "from")?,
        to: optional_string(request, "to")?,
        names: &names,
    };
    match operation {
        "list" => operations::list_archive_reader_with_selection_and_limits(
            reader, selection, &passwords, limits,
        )
        .map(|toc| toc_json(&toc, None))
        .map_err(|error| error.to_string()),
        "metadata" => operations::read_selected_custom_metadata_from_reader_with_limits(
            reader, selection, &passwords, limits,
        )
        .map(metadata_json)
        .map_err(|error| error.to_string()),
        "extract" => {
            let files = operations::extract_archive_reader_to_memory_with_limits(
                reader,
                selection,
                &passwords,
                &filters(request)?,
                limits,
                required_integer(request, "max_total_size")?,
            )
            .map_err(|error| error.to_string())?;
            Ok(Value::Object(
                files
                    .into_iter()
                    .map(|(path, bytes)| (path, json!(bytes)))
                    .collect(),
            ))
        }
        "resolve_name" => operations::resolve_commit_name_from_reader_with_limits(
            reader,
            required_string(request, "name")?,
            &passwords,
            limits,
        )
        .map(|id| json!(format!("{:08x}", u32::from_le_bytes(id))))
        .map_err(|error| error.to_string()),
        "materialize" => {
            let target = bounded_input(request, "target_bytes", max_archive_bytes)?;
            operations::apply_selected_view_to_archive_from_reader_with_limits(
                reader,
                selection,
                &passwords,
                &filters(request)?,
                &target,
                operations::MaterializedArchiveOptions {
                    include_metadata: bool_option(request, "include_metadata", true)?,
                    include_special_entries: bool_option(request, "include_special_entries", true)?,
                },
                limits,
                max_archive_bytes,
            )
            .map(|bytes| json!(bytes))
            .map_err(|error| error.to_string())
        }
        _ => unreachable!("reader operation validated"),
    }
}

/// Execute a bounded archive operation on a seekable reader.
/// The source must not change during the call, and its position is not preserved.
pub fn execute_reader_json(
    operation: &str,
    options_json: &str,
    reader: &mut (impl std::io::Read + std::io::Seek),
) -> Result<String, String> {
    execute_reader_json_with_progress(operation, options_json, reader, None)
}

/// Execute a bounded reader operation with cooperative I/O progress and cancellation.
pub fn execute_reader_json_with_progress(
    operation: &str,
    options_json: &str,
    reader: &mut (impl std::io::Read + std::io::Seek),
    progress: Option<&dyn Progress>,
) -> Result<String, String> {
    let request: Value = serde_json::from_str(options_json)
        .map_err(|error| format!("invalid options JSON: {error}"))?;
    if !request.is_object() {
        return Err("options JSON must be an object".into());
    }
    if progress.is_some_and(Progress::is_interactive) {
        return Err("overwrite callbacks are not supported for bounded readers".to_owned());
    }
    let mut reader = operations::ProgressReader::new(reader, progress);
    reader
        .check_cancelled()
        .map_err(|error| error.to_string())?;
    let response = bounded_reader_operation(&request, operation, &mut reader)?;
    reader
        .check_cancelled()
        .map_err(|error| error.to_string())?;
    serde_json::to_string(&response).map_err(|error| error.to_string())
}

fn join_archive_bytes(request: &Value, progress: Option<&dyn Progress>) -> Result<Value, String> {
    reject_bounded_overwrite(progress)?;
    let (limits, password_work, max_archive_bytes) = bounded_limits(request)?;
    let bytes = bounded_bytes(request, max_archive_bytes)?;
    optional_string(request, "aead")?;
    optional_string(request, "encryption_scope")?;
    let algorithm = content_aead(request)?;
    let scope = encryption_scope(request)?;
    let new_password = optional_password(request, "new_password")?;
    let passwords = passwords(request)?;
    let output = operations::join_archive_from_bytes_with_passwords_limits_and_progress(
        &bytes,
        required_string(request, "from_id")?,
        required_string(request, "to_id")?,
        &passwords,
        new_password
            .as_deref()
            .map(|value| (value.as_slice(), algorithm, scope)),
        limits,
        max_archive_bytes,
        password_work,
        progress,
    )
    .map_err(|error| error.to_string())?;
    Ok(json!(output))
}

fn reject_bounded_overwrite(progress: Option<&dyn Progress>) -> Result<(), String> {
    if progress.is_some_and(Progress::is_interactive) {
        return Err("overwrite callbacks are not supported for bounded byte operations".to_owned());
    }
    Ok(())
}

fn bounded_archive_bytes_operation(
    request: &Value,
    operation: &str,
    progress: Option<&dyn Progress>,
) -> Result<Value, String> {
    reject_bounded_overwrite(progress)?;
    let (_, _, max_archive_bytes) = bounded_limits(request)?;
    let mut cursor = std::io::Cursor::new(bounded_bytes(request, max_archive_bytes)?);
    let mut reader = operations::ProgressReader::new(&mut cursor, progress);
    reader
        .check_cancelled()
        .map_err(|error| error.to_string())?;
    let result = bounded_reader_operation(request, operation, &mut reader)?;
    reader
        .check_cancelled()
        .map_err(|error| error.to_string())?;
    Ok(result)
}

fn mutate_archive_bytes(
    request: &Value,
    operation: &str,
    progress: Option<&dyn Progress>,
) -> Result<Value, String> {
    reject_bounded_overwrite(progress)?;
    let (limits, password_work, max_archive_bytes) = bounded_limits(request)?;
    let bytes = bounded_bytes(request, max_archive_bytes)?;
    let passwords = passwords(request)?;
    optional_string(request, "aead")?;
    optional_string(request, "encryption_scope")?;
    let aead = content_aead(request)?;
    let scope = encryption_scope(request)?;
    let new_password = optional_password(request, "new_password")?;
    let encryption = new_password
        .as_deref()
        .map(|password| (password.as_slice(), aead, scope));
    let output = match operation {
        "remove_archive_bytes" => {
            let paths = string_list(request, "paths")?
                .into_iter()
                .map(|path| ArchivePath::new(path).map_err(|error| error.to_string()))
                .collect::<Result<Vec<_>, _>>()?;
            operations::remove_archive_entries_from_bytes_with_passwords_limits_and_progress(
                &bytes,
                &paths,
                &passwords,
                encryption,
                limits,
                max_archive_bytes,
                password_work,
                progress,
            )
        }
        "rename_archive_bytes" => {
            let renames = archive_renames(request)?;
            operations::rename_archive_entries_from_bytes_with_passwords_limits_and_progress(
                &bytes,
                &renames,
                &passwords,
                encryption,
                limits,
                max_archive_bytes,
                password_work,
                progress,
            )
        }
        "update_custom_metadata_bytes" => {
            let set = metadata_set(request)?;
            let remove = string_list(request, "remove")?;
            operations::update_custom_metadata_from_bytes_with_passwords_limits_and_progress(
                &bytes,
                &set,
                &remove,
                &passwords,
                encryption,
                limits,
                max_archive_bytes,
                password_work,
                progress,
            )
        }
        _ => unreachable!("bounded mutation dispatch is exhaustive"),
    }
    .map_err(|error| error.to_string())?;
    Ok(json!(output))
}

fn rewrite_archive_bytes(
    request: &Value,
    operation: &str,
    progress: Option<&dyn Progress>,
) -> Result<Value, String> {
    reject_bounded_overwrite(progress)?;
    let (limits, password_work, max_archive_bytes) = bounded_limits(request)?;
    let bytes = bounded_bytes(request, max_archive_bytes)?;
    let passwords = passwords(request)?;
    let output = match operation {
        "remove_archive_commits_bytes" => {
            operations::remove_archive_commits_from_bytes_with_passwords_limits_and_progress(
                &bytes,
                &string_list(request, "commits")?,
                &passwords,
                limits,
                max_archive_bytes,
                password_work,
                progress,
            )
        }
        "update_commit_details_bytes" => {
            operations::update_commit_details_from_bytes_with_passwords_limits_and_progress(
                &bytes,
                required_string(request, "commit")?,
                commit_details_update(request)?,
                &passwords,
                limits,
                max_archive_bytes,
                password_work,
                progress,
            )
        }
        _ => unreachable!("bounded rewrite dispatch is exhaustive"),
    }
    .map_err(|error| error.to_string())?;
    Ok(json!(output))
}

fn change_archive_encryption_bytes(
    request: &Value,
    progress: Option<&dyn Progress>,
) -> Result<Value, String> {
    reject_bounded_overwrite(progress)?;
    let (limits, password_work, max_archive_bytes) = bounded_limits(request)?;
    let bytes = bounded_bytes(request, max_archive_bytes)?;
    let passwords = passwords(request)?;
    let mode = required_string(request, "mode")?;
    let new_password = optional_password(request, "new_password")?;
    let change = match mode {
        "encrypt" | "reencrypt" => {
            let password = new_password
                .as_deref()
                .ok_or("'new_password' is required for encryption")?;
            optional_string(request, "aead")?;
            optional_string(request, "encryption_scope")?;
            let algorithm = content_aead(request)?;
            let scope = encryption_scope(request)?;
            if mode == "encrypt" {
                operations::CommitEncryptionChange::Encrypt {
                    password: password.as_slice(),
                    algorithm,
                    scope,
                }
            } else {
                operations::CommitEncryptionChange::Reencrypt {
                    password: password.as_slice(),
                    algorithm,
                    scope,
                }
            }
        }
        "decrypt" if new_password.is_none() => operations::CommitEncryptionChange::Decrypt,
        "decrypt" => return Err("'new_password' is not allowed for decryption".to_owned()),
        _ => return Err("'mode' must be encrypt, reencrypt, or decrypt".to_owned()),
    };
    let output = operations::change_commit_encryption_from_bytes_with_limits_and_progress(
        &bytes,
        required_string(request, "from_id")?,
        required_string(request, "to_id")?,
        &passwords,
        change,
        limits,
        max_archive_bytes,
        password_work,
        progress,
    )
    .map_err(|error| error.to_string())?;
    Ok(json!(output))
}

fn append_archive_bytes(request: &Value, progress: Option<&dyn Progress>) -> Result<Value, String> {
    reject_bounded_overwrite(progress)?;
    let (limits, password_work, max_archive_bytes) = bounded_limits(request)?;
    let base = bounded_input(request, "base_bytes", max_archive_bytes)?;
    let overlay = bounded_input(request, "overlay_bytes", max_archive_bytes)?;
    let new_password = optional_password(request, "new_password")?;
    let output = if let Some(new_password) = new_password {
        optional_string(request, "aead")?;
        operations::append_encrypted_archive_from_bytes_with_limits_and_progress(
            &base,
            &overlay,
            &passwords(request)?,
            new_password.as_slice(),
            content_aead(request)?,
            limits,
            max_archive_bytes,
            password_work,
            progress,
        )
    } else {
        if password(request)?.is_some() || request.get("passwords").is_some() {
            return Err(
                "'new_password' is required when history passwords are supplied".to_owned(),
            );
        }
        operations::append_archive_from_bytes_with_limits_and_progress(
            &base,
            &overlay,
            limits,
            max_archive_bytes,
            progress,
        )
    }
    .map_err(|error| error.to_string())?;
    Ok(json!(output))
}

fn undo(request: &Value) -> Result<Value, String> {
    let commits = request
        .get("commits")
        .and_then(Value::as_u64)
        .and_then(|value| usize::try_from(value).ok())
        .ok_or("'commits' must be a positive integer in range")?;
    operations::remove_commits(required_string(request, "archive")?, commits)
        .map_err(|error| error.to_string())?;
    Ok(Value::Null)
}

fn remove_archive_commits(request: &Value) -> Result<Value, String> {
    let result = operations::remove_archive_commits_with_passwords(
        required_string(request, "archive")?,
        &string_list(request, "commits")?,
        optional_string(request, "output")?,
        &passwords(request)?,
    )
    .map_err(|error| error.to_string())?;
    Ok(json!({ "replay_validated": result.replay_validated }))
}

fn encrypt_commits(request: &Value, reencrypt: bool) -> Result<Value, String> {
    let archive = required_string(request, "archive")?;
    let from_id = required_string(request, "from_id")?;
    let to_id = required_string(request, "to_id")?;
    let output = optional_string(request, "output")?;
    let new_password = optional_password(request, "new_password")?
        .ok_or("'new_password' is required for encryption")?;
    let algorithm = content_aead(request)?;
    let scope = encryption_scope(request)?;
    let passwords = passwords(request)?;
    let range = operations::CommitRangeOptions {
        from_id,
        to_id,
        output,
        passwords: &passwords,
        strict: bool_option(request, "strict", false)?,
    };
    let operation = if reencrypt {
        operations::change_encryption_for_commits
    } else {
        operations::encrypt_archive_commits
    };
    operation(archive, range, &new_password, algorithm, scope)
        .map_err(|error| error.to_string())?;
    Ok(Value::Null)
}

fn decrypt_commits(request: &Value) -> Result<Value, String> {
    let archive = required_string(request, "archive")?;
    let passwords = passwords(request)?;
    operations::decrypt_archive_commits(
        archive,
        operations::CommitRangeOptions {
            from_id: required_string(request, "from_id")?,
            to_id: required_string(request, "to_id")?,
            output: optional_string(request, "output")?,
            passwords: &passwords,
            strict: bool_option(request, "strict", false)?,
        },
    )
    .map_err(|error| error.to_string())?;
    Ok(Value::Null)
}

fn check(request: &Value, progress: Option<&dyn Progress>) -> Result<Value, String> {
    let passwords = passwords(request)?;
    let report = operations::check_archive_with_recovery_and_passwords_progress(
        required_string(request, "archive")?,
        bool_option(request, "recover", false)?,
        &passwords,
        progress,
    )
    .map_err(|error| error.to_string())?;
    Ok(json!({
        "commits": report.commits,
        "checked_blocks": report.checked_blocks,
        "encrypted_blocks": report.encrypted_blocks,
        "recoveries": report.recoveries,
        "logical_state_readable": report.logical_state_readable,
        "recovery_messages": report.recovery_messages,
    }))
}

fn info(request: &Value) -> Result<Value, String> {
    let passwords = passwords(request)?;
    let include_blocks = bool_option(request, "include_blocks", false)?;
    let verbose = bool_option(request, "verbose", false)? || include_blocks;
    let archive = required_string(request, "archive")?;
    let commits = if include_blocks {
        operations::info_archive_with_blocks_and_passwords(archive, verbose, &passwords)
    } else {
        operations::info_archive_with_passwords(archive, verbose, &passwords).map(|commits| {
            commits
                .into_iter()
                .map(|commit| operations::CommitInfoWithBlocks {
                    commit,
                    blocks: Vec::new(),
                })
                .collect()
        })
    }
    .map_err(|error| error.to_string())?;
    let result = commits
        .into_iter()
        .map(|info| {
            let commit = info.commit;
            let header_readable = commit.header_changes.is_some();
            let details = commit.details.map(|details| {
                let groups = details
                    .groups
                    .into_iter()
                    .map(|(name, group)| {
                        (
                            name.to_owned(),
                            json!({
                                "files": group.files,
                                "compressed_size": group.compressed_size,
                                "uncompressed_size": group.uncompressed_size,
                                "has_encrypted_blocks": group.has_encrypted_blocks,
                            }),
                        )
                    })
                    .collect::<Map<_, _>>();
                json!({
                    "groups": groups,
                    "deduplicated_files": details.deduplicated_files,
                    "deduplicated_uncompressed_size": details.deduplicated_uncompressed_size,
                    "symlinks": details.symlinks,
                    "named_pipes": details.named_pipes,
                    "unix_sockets": details.unix_sockets,
                    "devices": details.devices,
                    "header_changes": header_changes_json(&details.header_changes),
                    "entry_metadata": {
                        "owner": details.entry_metadata.owner,
                        "group": details.entry_metadata.group,
                        "permissions": details.entry_metadata.permissions,
                        "modification_times": details.entry_metadata.modification_times,
                        "creation_times": details.entry_metadata.creation_times,
                        "access_times": details.entry_metadata.access_times,
                    },
                })
            });
            let header_compression = commit.header_compression.map(|header| {
                json!({
                    "compressed_size": header.compressed_size,
                    "uncompressed_size": header.uncompressed_size,
                    "ratio_percent": header.ratio_percent,
                })
            });
            let id = format!("{:08x}", u32::from_le_bytes(commit.id));
            let mut item = json!({
                "id": id,
                "size": commit.size,
                "header_size": commit.header_size,
                "data_size": commit.data_size,
                "name": commit.name,
                "description": commit.description,
                "created_unix_millis": commit.created_unix_millis,
                "user": commit.user,
                "header_changes": commit.header_changes.as_ref().map(header_changes_json),
                "cross_commit_reference_count": commit.cross_commit_references.as_ref().map(Vec::len),
                "cross_commit_references": commit.cross_commit_references.as_ref().map(|refs| refs.iter().map(|reference| json!({
                    "referencing_commit": format!("{:08x}", u32::from_le_bytes(reference.referencing_commit)),
                    "source_commit": format!("{:08x}", u32::from_le_bytes(reference.source_commit)),
                    "path": reference.path.as_str(),
                })).collect::<Vec<_>>()),
                "uncompressed_size": commit.uncompressed_size,
                "ratio_percent": commit.ratio_percent,
                "header_encrypted": commit.header_encrypted,
                "data_encrypted": commit.data_encrypted,
                "encryption_algorithm": commit.encryption_algorithm.map(|algorithm| match algorithm {
                    ContentAead::Aes256Gcm => "aes-256-gcm",
                    ContentAead::ChaCha20Poly1305 => "chacha20-poly1305",
                }),
                "header_compression": header_compression,
                "details": details,
            });
            if include_blocks {
                item["blocks"] = json!(info.blocks.into_iter().map(|block| json!({
                    "index": block.index,
                    "compressed_size": block.compressed_size,
                    "ratio_percent": block.ratio_percent,
                    "file_count": header_readable.then_some(block.file_count),
                    "file_groups": header_readable.then_some(block.file_groups),
                })).collect::<Vec<_>>());
            }
            item
        })
        .collect::<Vec<_>>();
    Ok(json!(result))
}

fn header_changes_json(changes: &operations::HeaderChangeStats) -> Value {
    json!({
        "files_added_or_updated": changes.files_added_or_updated,
        "directories_added_or_updated": changes.directories_added_or_updated,
        "symlinks_added_or_updated": changes.symlinks_added_or_updated,
        "named_pipes_added_or_updated": changes.named_pipes_added_or_updated,
        "unix_sockets_added_or_updated": changes.unix_sockets_added_or_updated,
        "devices_added_or_updated": changes.devices_added_or_updated,
        "files_removed": changes.files_removed,
        "directories_removed": changes.directories_removed,
    })
}

fn references(request: &Value) -> Result<Value, String> {
    let passwords = passwords(request)?;
    let references = operations::cross_commit_references_with_passwords(
        required_string(request, "archive")?,
        &passwords,
    )
    .map_err(|error| error.to_string())?;
    Ok(json!(references.into_iter().map(|reference| json!({
        "referencing_commit": format!("{:08x}", u32::from_le_bytes(reference.referencing_commit)),
        "source_commit": format!("{:08x}", u32::from_le_bytes(reference.source_commit)),
        "path": reference.path.as_str(),
    })).collect::<Vec<_>>()))
}

fn list(request: &Value) -> Result<Value, String> {
    let passwords = passwords(request)?;
    let names = string_list(request, "commit_names")?;
    let from = optional_string(request, "from")?;
    let to = optional_string(request, "to")?;
    let has_selection = from.is_some() || !names.is_empty();
    let selection = operations::CommitSelection {
        from,
        to,
        names: &names,
    };
    let archive = required_string(request, "archive")?;
    if bool_option(request, "details", false)? {
        let toc = operations::list_archive_with_selection(archive, selection, &passwords)
            .map_err(|error| error.to_string())?;
        let (_, details) =
            operations::list_archive_with_details_and_selection(archive, selection, &passwords)
                .map_err(|error| error.to_string())?;
        Ok(toc_json(&toc, Some(&details)))
    } else {
        let toc = if has_selection {
            operations::list_archive_with_selection(archive, selection, &passwords)
        } else {
            operations::list_archive_with_passwords(archive, to, &passwords)
        }
        .map_err(|error| error.to_string())?;
        Ok(toc_json(&toc, None))
    }
}

fn list_overlay(request: &Value) -> Result<Value, String> {
    let passwords = passwords(request)?;
    let include_details = bool_option(request, "details", false)?;
    let (toc, details) = operations::list_archive_with_overlay_through_and_passwords(
        required_string(request, "base")?,
        required_string(request, "overlay")?,
        optional_string(request, "to")?,
        &passwords,
    )
    .map_err(|error| error.to_string())?;
    Ok(toc_json(&toc, include_details.then_some(&details)))
}

fn toc_json(
    toc: &zarlib::Toc,
    details: Option<&std::collections::BTreeMap<ArchivePath, operations::ArchiveEntryDetails>>,
) -> Value {
    let entries = toc
        .iter()
        .map(|(path, entry)| {
            let mut item = match entry {
                zarlib::TocEntry::File(file) => json!({
                    "path": path.as_str(),
                    "type": "file",
                    "size": file.size,
                    "block_indices": file.block_indices,
                    "checksum": file.checksum,
                }),
                zarlib::TocEntry::Directory => json!({
                    "path": path.as_str(),
                    "type": "directory",
                }),
                zarlib::TocEntry::Symlink { target } => json!({
                    "path": path.as_str(),
                    "type": "symlink",
                    "target": target,
                }),
                zarlib::TocEntry::WindowsReparsePoint {
                    tag,
                    data,
                    is_directory,
                } => json!({
                    "path": path.as_str(),
                    "type": "windows_reparse_point",
                    "tag": tag,
                    "data": data,
                    "is_directory": is_directory,
                }),
                zarlib::TocEntry::NamedPipe => json!({
                    "path": path.as_str(),
                    "type": "named_pipe",
                }),
                zarlib::TocEntry::UnixSocket => json!({
                    "path": path.as_str(),
                    "type": "unix_socket",
                }),
                zarlib::TocEntry::Device { kind, major, minor } => json!({
                    "path": path.as_str(),
                    "type": "device",
                    "device_kind": match kind {
                        zarlib::DeviceKind::Character => "character",
                        zarlib::DeviceKind::Block => "block",
                    },
                    "major": major,
                    "minor": minor,
                }),
            };
            if let Some(details) = details {
                item["details"] = details.get(path).map_or(Value::Null, |detail| {
                    json!({
                        "compressed_size": detail.compressed_size,
                        "compression_ratio": detail.compression_ratio,
                        "owner": detail.owner,
                        "owner_name": detail.owner_name,
                        "group": detail.group,
                        "group_name": detail.group_name,
                        "permissions": detail.permissions,
                        "metadata_platform": detail.metadata_platform,
                        "modified_unix_millis": detail.modified_unix_millis,
                        "created_unix_millis": detail.created_unix_millis,
                        "accessed_unix_millis": detail.accessed_unix_millis,
                    })
                });
                if let zarlib::TocEntry::File(file) = entry {
                    item["offset_in_block"] = json!(file.offset_in_block);
                    item["source_commit"] = json!(
                        file.source_commit
                            .map(|id| format!("{:08x}", u32::from_le_bytes(id)))
                    );
                }
            }
            if let Some(group) = toc.hard_link_group(path) {
                item["hard_link_group"] = json!(group);
            }
            item
        })
        .collect::<Vec<_>>();
    json!(entries)
}

fn diff(request: &Value) -> Result<Value, String> {
    let passwords = passwords(request)?;
    let diff = operations::diff_archive_with_passwords(
        required_string(request, "archive")?,
        required_string(request, "start")?,
        required_string(request, "end")?,
        &passwords,
    )
    .map_err(|error| error.to_string())?;
    let category = |entries: std::collections::BTreeMap<_, operations::DiffEntry>| {
        entries
            .into_iter()
            .map(|(path, entry): (zarlib::ArchivePath, _)| {
                (
                    path.as_str().to_owned(),
                    json!({
                        "old_size": entry.old_size,
                        "new_size": entry.new_size,
                    }),
                )
            })
            .collect::<Map<_, _>>()
    };
    Ok(json!({
        "added": category(diff.added),
        "removed": category(diff.removed),
        "changed": category(diff.changed),
    }))
}

fn grep(request: &Value, progress: Option<&dyn Progress>) -> Result<Value, String> {
    let passwords = passwords(request)?;
    let results = operations::grep_archive_with_progress(
        required_string(request, "archive")?,
        required_string(request, "file_filter")?,
        required_string(request, "pattern")?,
        operations::GrepOptions {
            before: integer_option(request, "before", 0_usize)?,
            after: integer_option(request, "after", 0_usize)?,
            to: optional_string(request, "to")?,
            passwords: Some(&passwords),
        },
        progress,
    )
    .map_err(|error| error.to_string())?;
    Ok(json!(
        results
            .into_iter()
            .map(|file| json!({
                "path": file.path.as_str(),
                "lines": file.lines.into_iter().map(|line| json!({
                    "line_number": line.line_number,
                    "bytes": line.bytes,
                    "is_match": line.is_match,
                })).collect::<Vec<_>>(),
            }))
            .collect::<Vec<_>>()
    ))
}

fn collision_policy(request: &Value) -> Result<CollisionPolicy, String> {
    match request
        .get("collision")
        .and_then(Value::as_str)
        .unwrap_or("rename")
    {
        "error" => Ok(CollisionPolicy::Error),
        "latest" => Ok(CollisionPolicy::Latest),
        "first" => Ok(CollisionPolicy::First),
        "rename" => Ok(CollisionPolicy::Rename),
        "ask" => Ok(CollisionPolicy::Ask),
        _ => Err("'collision' must be error, latest, first, rename, or ask".to_owned()),
    }
}

fn existing_policy(request: &Value) -> Result<ExistingPolicy, String> {
    match request
        .get("existing")
        .and_then(Value::as_str)
        .unwrap_or("error")
    {
        "overwrite" => Ok(ExistingPolicy::Overwrite),
        "skip" => Ok(ExistingPolicy::Skip),
        "error" => Ok(ExistingPolicy::Error),
        "ask" => Ok(ExistingPolicy::Ask),
        _ => Err("'existing' must be overwrite, skip, error, or ask".to_owned()),
    }
}

fn extract(request: &Value, progress: Option<&dyn Progress>) -> Result<Value, String> {
    let archive = required_string(request, "archive")?;
    let destination = PathBuf::from(required_string(request, "destination")?);
    let filters = filters(request)?;
    let passwords = passwords(request)?;
    let dry_run = bool_option(request, "dry_run", false)?;
    let names = string_list(request, "commit_names")?;
    let selection = operations::CommitSelection {
        from: optional_string(request, "from")?,
        to: optional_string(request, "to")?,
        names: &names,
    };
    let options = ExtractionOptions {
        dry_run,
        to: selection.to,
        collision_policy: collision_policy(request)?,
        existing_policy: existing_policy(request)?,
        restore_metadata: bool_option(request, "restore_metadata", false)?,
        restore_symlinks: bool_option(request, "restore_symlinks", false)?,
        allow_external_link_targets: bool_option(request, "allow_external_link_targets", false)?,
        restore_devices: bool_option(request, "restore_devices", false)?,
        strip_top_level: bool_option(request, "strip_top_level", false)?,
    };
    let validation = operations::ExtractionFrameValidation {
        skip_unselected: bool_option(request, "skip_unselected_frame_validation", false)?,
        validate_on_read: bool_option(request, "validate_on_read", true)?,
    };
    let plan = if selection.from.is_some() || !names.is_empty() {
        operations::extract_archive_with_selection(
            archive,
            &destination,
            options,
            selection,
            &passwords,
            progress,
            &filters,
            validation,
        )
    } else {
        operations::extract_archive_with_validation_options(
            archive,
            &destination,
            options,
            &passwords,
            progress,
            &filters,
            validation,
        )
    }
    .map_err(|error| error.to_string())?;
    let files = plan
        .files
        .into_iter()
        .map(|(path, entry, kind)| {
            let mut item = Map::new();
            item.insert("path".to_owned(), json!(path.to_string_lossy()));
            item.insert("size".to_owned(), json!(entry.size));
            item.insert("block_indices".to_owned(), json!(entry.block_indices));
            match kind {
                operations::ExtractedKind::File => {
                    item.insert("type".to_owned(), json!("file"));
                }
                operations::ExtractedKind::Symlink(target) => {
                    item.insert("type".to_owned(), json!("symlink"));
                    item.insert("target".to_owned(), json!(target));
                }
                operations::ExtractedKind::WindowsReparsePoint {
                    tag,
                    data,
                    is_directory,
                    allow_external_targets,
                } => {
                    item.insert("type".to_owned(), json!("windows_reparse_point"));
                    item.insert("tag".to_owned(), json!(tag));
                    item.insert("data".to_owned(), json!(data));
                    item.insert("is_directory".to_owned(), json!(is_directory));
                    item.insert(
                        "allow_external_targets".to_owned(),
                        json!(allow_external_targets),
                    );
                }
                operations::ExtractedKind::NamedPipe => {
                    item.insert("type".to_owned(), json!("named_pipe"));
                }
                operations::ExtractedKind::UnixSocket => {
                    item.insert("type".to_owned(), json!("unix_socket"));
                }
                operations::ExtractedKind::Device { kind, major, minor } => {
                    item.insert("type".to_owned(), json!("device"));
                    item.insert(
                        "device_kind".to_owned(),
                        json!(match kind {
                            zarlib::DeviceKind::Character => "character",
                            zarlib::DeviceKind::Block => "block",
                        }),
                    );
                    item.insert("major".to_owned(), json!(major));
                    item.insert("minor".to_owned(), json!(minor));
                }
            }
            Value::Object(item)
        })
        .collect::<Vec<_>>();
    Ok(json!({
        "directories": plan.directories.iter().map(|path| path.to_string_lossy().to_string()).collect::<Vec<_>>(),
        "files": files,
        "dry_run": dry_run,
    }))
}

fn extract_to_memory(request: &Value) -> Result<Value, String> {
    let filters = filters(request)?;
    let passwords = passwords(request)?;
    let names = string_list(request, "commit_names")?;
    let files =
        operations::extract_archive_to_memory_with_selection(
            required_string(request, "archive")?,
            operations::CommitSelection {
                from: optional_string(request, "from")?,
                to: optional_string(request, "to")?,
                names: &names,
            },
            &passwords,
            match request.get("size_limit") {
                None | Some(Value::Null) => None,
                Some(value) => Some(value.as_u64().ok_or_else(|| {
                    "'size_limit' must be a non-negative integer or null".to_owned()
                })?),
            },
            integer_option(request, "offset", 0_u64)?,
            &filters,
        )
        .map_err(|error| error.to_string())?;
    let contents = files
        .into_iter()
        .map(|(path, bytes)| (path, json!(bytes)))
        .collect::<Map<_, _>>();
    Ok(json!(contents))
}

fn execute(
    operation: &str,
    request: &Value,
    progress: Option<&dyn Progress>,
) -> Result<Value, String> {
    if progress.is_some()
        && !matches!(
            operation,
            "create_archive"
                | "add_archive"
                | "add_overlay"
                | "remove_archive"
                | "remove_overlay_entries"
                | "combine_archives"
                | "join_archive"
                | "check_archive"
                | "grep_archive"
                | "extract_archive"
                | "export_archive"
                | "join_archive_bytes"
                | "extract_archive_bytes"
                | "list_archive_bytes"
                | "read_custom_metadata_bytes"
                | "list_commit_ids_bytes"
                | "resolve_commit_name_bytes"
                | "apply_selected_view_bytes"
                | "remove_archive_bytes"
                | "rename_archive_bytes"
                | "update_custom_metadata_bytes"
                | "remove_archive_commits_bytes"
                | "update_commit_details_bytes"
                | "change_archive_encryption_bytes"
                | "append_archive_bytes"
        )
    {
        return Err(format!(
            "progress callbacks are not supported for {operation}"
        ));
    }
    match operation {
        "create_archive" => create(request, progress),
        "add_archive" => add(request, false, progress),
        "add_overlay" => add(request, true, progress),
        "remove_archive" => remove(request, progress),
        "rename_archive_entries" => rename_archive_entries(request),
        "create_overlay_archive" => create_overlay_archive(request),
        "save_overlay_archive" => save_overlay_archive(request),
        "combine_archives" => combine_archives(request, progress),
        "remove_overlay_entries" => remove_overlay_entries(request, progress),
        "list_archive_with_overlay" => list_overlay(request),
        "read_custom_metadata" => read_custom_metadata(request, false),
        "read_custom_metadata_with_overlay" => read_custom_metadata(request, true),
        "update_custom_metadata" => update_custom_metadata(request, false),
        "update_overlay_custom_metadata" => update_custom_metadata(request, true),
        "update_commit_details" => update_commit_details(request),
        "join_archive" => join(request, progress),
        "join_archive_bytes" => join_archive_bytes(request, progress),
        "undo_archive" => undo(request),
        "remove_archive_commits" => remove_archive_commits(request),
        "encrypt_archive_commits" => encrypt_commits(request, false),
        "change_encryption_for_commits" => encrypt_commits(request, true),
        "decrypt_archive_commits" => decrypt_commits(request),
        "check_archive" => check(request, progress),
        "info_archive" => info(request),
        "cross_commit_references" => references(request),
        "list_archive" => list(request),
        "diff_archive" => diff(request),
        "grep_archive" => grep(request, progress),
        "extract_archive" => extract(request, progress),
        #[cfg(feature = "archive-export")]
        "export_archive" => export_archive(request, progress),
        #[cfg(not(feature = "archive-export"))]
        "export_archive" => Err("export_archive requires the archive-export feature".to_owned()),
        "extract_archive_to_memory" => extract_to_memory(request),
        "extract_archive_bytes" => bounded_archive_bytes_operation(request, "extract", progress),
        "list_archive_bytes" => bounded_archive_bytes_operation(request, "list", progress),
        "read_custom_metadata_bytes" => {
            bounded_archive_bytes_operation(request, "metadata", progress)
        }
        "list_commit_ids_bytes" => bounded_archive_bytes_operation(request, "commit_ids", progress),
        "resolve_commit_name_bytes" => {
            bounded_archive_bytes_operation(request, "resolve_name", progress)
        }
        "apply_selected_view_bytes" => {
            bounded_archive_bytes_operation(request, "materialize", progress)
        }
        "remove_archive_bytes" | "rename_archive_bytes" | "update_custom_metadata_bytes" => {
            mutate_archive_bytes(request, operation, progress)
        }
        "remove_archive_commits_bytes" | "update_commit_details_bytes" => {
            rewrite_archive_bytes(request, operation, progress)
        }
        "change_archive_encryption_bytes" => change_archive_encryption_bytes(request, progress),
        "append_archive_bytes" => append_archive_bytes(request, progress),
        _ => Err(format!("unknown operation: {operation}")),
    }
}

/// Execute a pyzarlib-compatible operation using JSON request and response data.
///
/// The request must be a JSON object. Operation errors and malformed requests
/// are returned as descriptive strings.
pub fn execute_json(operation: &str, request_json: &str) -> Result<String, String> {
    execute_json_with_progress(operation, request_json, None)
}

/// Execute a JSON operation with an optional progress and interaction callback.
pub fn execute_json_with_progress(
    operation: &str,
    request_json: &str,
    progress: Option<&dyn Progress>,
) -> Result<String, String> {
    let request: Value = serde_json::from_str(request_json)
        .map_err(|error| format!("invalid request JSON: {error}"))?;
    if !request.is_object() {
        return Err("request JSON must be an object".to_owned());
    }
    let response = execute(operation, &request, progress)?;
    serde_json::to_string(&response).map_err(|error| error.to_string())
}

fn write_string(output: *mut *mut c_char, value: String) -> Result<(), ()> {
    let value = CString::new(value).map_err(|_| ())?;
    unsafe {
        *output = value.into_raw();
    }
    Ok(())
}

#[repr(C)]
pub struct CProgressCallbacks {
    context: *mut c_void,
    event: Option<unsafe extern "C" fn(*mut c_void, u32, *const c_char, u64) -> i32>,
    is_cancelled: Option<unsafe extern "C" fn(*mut c_void) -> i32>,
    confirm_overwrite: Option<unsafe extern "C" fn(*mut c_void, *const c_char) -> i32>,
}

struct CallbackProgress<'a> {
    callbacks: &'a CProgressCallbacks,
    failed: AtomicBool,
}

// The C ABI requires callers to keep callbacks and their context thread-safe.
unsafe impl Send for CallbackProgress<'_> {}
unsafe impl Sync for CallbackProgress<'_> {}

impl CallbackProgress<'_> {
    fn event(&self, kind: u32, message: &str, value: u64) {
        if self.failed.load(Ordering::Acquire) {
            return;
        }
        let Some(callback) = self.callbacks.event else {
            return;
        };
        let Ok(message) = CString::new(message) else {
            self.failed.store(true, Ordering::Release);
            return;
        };
        if unsafe { callback(self.callbacks.context, kind, message.as_ptr(), value) } != 0 {
            self.failed.store(true, Ordering::Release);
        }
    }

    fn summary(&self, kind: u32, summary: &operations::InputSummary) {
        self.event(
            kind,
            &json!({
                "files": summary.files,
                "empty_files": summary.empty_files,
                "tiny_files": summary.tiny_files,
                "small_files": summary.small_files,
                "big_files": summary.big_files,
                "directories": summary.directories,
                "symlinks": summary.symlinks,
                "named_pipes": summary.named_pipes,
                "devices": summary.devices,
                "other_special": summary.other_special,
                "total_bytes": summary.total_bytes,
            })
            .to_string(),
            0,
        );
    }
}

impl Progress for CallbackProgress<'_> {
    fn message(&self, message: &str) {
        self.event(0, message, 0);
    }

    fn advance(&self, amount: u64) {
        self.event(1, "", amount);
    }

    fn set_total(&self, total: u64) {
        self.event(2, "", total);
    }

    fn start_phase(&self, message: &str, total: u64) {
        self.event(3, message, total);
    }

    fn reset_phase(&self, message: &str, total: u64) {
        self.event(4, message, total);
    }

    fn add_summary(&self, summary: &operations::InputSummary) {
        self.summary(5, summary);
    }

    fn extract_summary(&self, summary: &operations::InputSummary) {
        self.summary(6, summary);
    }

    fn warning(&self, message: &str) {
        self.event(7, message, 0);
    }

    fn is_cancelled(&self) -> bool {
        if self.failed.load(Ordering::Acquire) {
            return true;
        }
        match self.callbacks.is_cancelled {
            None => false,
            Some(callback) => match unsafe { callback(self.callbacks.context) } {
                0 => false,
                1 => true,
                _ => {
                    self.failed.store(true, Ordering::Release);
                    true
                }
            },
        }
    }

    fn is_interactive(&self) -> bool {
        self.callbacks.confirm_overwrite.is_some()
    }

    fn confirm_overwrite(
        &self,
        prompt: &str,
    ) -> Result<operations::OverwriteDecision, Box<dyn std::error::Error>> {
        let callback = self
            .callbacks
            .confirm_overwrite
            .ok_or("interactive confirmation is unavailable")?;
        let prompt = CString::new(prompt)?;
        match unsafe { callback(self.callbacks.context, prompt.as_ptr()) } {
            0 => Ok(operations::OverwriteDecision::Yes),
            1 => Ok(operations::OverwriteDecision::No),
            2 => Ok(operations::OverwriteDecision::Always),
            3 => Ok(operations::OverwriteDecision::Never),
            _ => {
                self.failed.store(true, Ordering::Release);
                Err("overwrite callback failed".into())
            }
        }
    }
}

/// Execute a JSON operation with synchronous C callbacks.
///
/// # Safety
/// Pointers follow [`czarlib_execute_json`]. `callbacks` and its context must
/// remain valid and thread-safe for the duration of the call; callbacks must
/// not unwind across the C ABI.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn czarlib_execute_json_with_callbacks(
    operation: *const c_char,
    request_json: *const c_char,
    callbacks: *const CProgressCallbacks,
    response_json: *mut *mut c_char,
    error_message: *mut *mut c_char,
) -> i32 {
    if operation.is_null()
        || request_json.is_null()
        || callbacks.is_null()
        || response_json.is_null()
        || error_message.is_null()
        || response_json == error_message
    {
        return 2;
    }
    unsafe {
        *response_json = std::ptr::null_mut();
        *error_message = std::ptr::null_mut();
    }
    let result = catch_unwind(AssertUnwindSafe(|| {
        let operation = unsafe { CStr::from_ptr(operation) }
            .to_str()
            .map_err(|_| "operation name is not valid UTF-8".to_owned())?;
        let request_json = unsafe { CStr::from_ptr(request_json) }
            .to_str()
            .map_err(|_| "request JSON is not valid UTF-8".to_owned())?;
        let progress = CallbackProgress {
            callbacks: unsafe { &*callbacks },
            failed: AtomicBool::new(false),
        };
        let result = execute_json_with_progress(operation, request_json, Some(&progress));
        if progress.failed.load(Ordering::Acquire) {
            return Err("progress callback failed".to_owned());
        }
        result
    }));
    match result {
        Ok(Ok(response)) => {
            if write_string(response_json, response).is_ok() {
                0
            } else {
                2
            }
        }
        Ok(Err(error)) => {
            if write_string(error_message, error).is_ok() {
                1
            } else {
                2
            }
        }
        Err(_) => {
            let _ = write_string(error_message, "internal Rust panic".to_owned());
            3
        }
    }
}

/// Execute a pyzarlib-compatible operation using JSON request and response data.
///
/// The function returns 0 on success and writes an allocated JSON response to
/// `response_json`. On failure it returns 1 and writes an allocated message to
/// `error_message`. Release returned strings with [`czarlib_string_free`].
///
/// # Safety
/// `operation`, `request_json`, `response_json`, and `error_message` must point
/// to valid C strings / writable pointer slots. The output pointers must not
/// alias each other.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn czarlib_execute_json(
    operation: *const c_char,
    request_json: *const c_char,
    response_json: *mut *mut c_char,
    error_message: *mut *mut c_char,
) -> i32 {
    if operation.is_null()
        || request_json.is_null()
        || response_json.is_null()
        || error_message.is_null()
        || response_json == error_message
    {
        return 2;
    }
    unsafe {
        *response_json = std::ptr::null_mut();
        *error_message = std::ptr::null_mut();
    }
    let result = catch_unwind(AssertUnwindSafe(|| {
        let operation = unsafe { CStr::from_ptr(operation) }
            .to_str()
            .map_err(|_| "operation name is not valid UTF-8".to_owned())?;
        let request_json = unsafe { CStr::from_ptr(request_json) }
            .to_str()
            .map_err(|_| "request JSON is not valid UTF-8".to_owned())?;
        execute_json(operation, request_json)
    }));
    match result {
        Ok(Ok(response)) => {
            if write_string(response_json, response).is_ok() {
                0
            } else {
                2
            }
        }
        Ok(Err(error)) => {
            if write_string(error_message, error).is_ok() {
                1
            } else {
                2
            }
        }
        Err(_) => {
            let _ = write_string(error_message, "internal Rust panic".to_owned());
            3
        }
    }
}

#[repr(C)]
pub struct CBytes {
    data: *const u8,
    length: usize,
}

#[repr(C)]
pub struct CCommitPassword {
    commit: *const c_char,
    password: CBytes,
}

#[repr(C)]
pub struct CArchiveRename {
    from: *const c_char,
    to: *const c_char,
}

unsafe fn bytes_ref_from_c(value: &CBytes) -> Result<&[u8], String> {
    if value.data.is_null() || value.length > isize::MAX as usize {
        return Err("invalid password buffer".into());
    }
    Ok(unsafe { std::slice::from_raw_parts(value.data, value.length) })
}

unsafe fn bytes_from_c(value: &CBytes) -> Result<Vec<u8>, String> {
    Ok(unsafe { bytes_ref_from_c(value) }?.to_vec())
}

unsafe fn text_from_c<'a>(value: *const c_char, name: &str) -> Result<&'a str, String> {
    if value.is_null() {
        return Err(format!("{name} must not be null"));
    }
    unsafe { CStr::from_ptr(value) }
        .to_str()
        .map_err(|_| format!("{name} is not valid UTF-8"))
}

unsafe fn password_set_from_c(
    default_password: *const CBytes,
    passwords: *const CCommitPassword,
    password_count: usize,
) -> Result<operations::PasswordSet, String> {
    let default = if default_password.is_null() {
        None
    } else {
        Some(unsafe { bytes_from_c(&*default_password) }?)
    };
    let mut set = operations::PasswordSet::new(default);
    let entries = if password_count == 0 {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(passwords, password_count) }
    };
    let mut seen = std::collections::HashSet::new();
    for entry in entries {
        let commit = unsafe { text_from_c(entry.commit, "password commit ID") }?;
        let id = operations::parse_commit_id(commit).map_err(|e| e.to_string())?;
        if !seen.insert(id) {
            return Err(format!("duplicate password for commit {commit}"));
        }
        set.insert_for_commit(id, unsafe { bytes_from_c(&entry.password) }?);
    }
    Ok(set)
}

/// Remove selected archive commits using binary passwords.
///
/// # Safety
/// Pointers must be valid and aligned for the documented reads and writes,
/// including C strings and array contents. Output slots must not alias each
/// other or any input and must remain valid until the call returns.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn czarlib_remove_archive_commits(
    archive: *const c_char,
    commits: *const *const c_char,
    commit_count: usize,
    output: *const c_char,
    default_password: *const CBytes,
    passwords: *const CCommitPassword,
    password_count: usize,
    replay_validated: *mut i32,
    error_message: *mut *mut c_char,
) -> i32 {
    if replay_validated.is_null()
        || !replay_validated.is_aligned()
        || error_message.is_null()
        || !error_message.is_aligned()
    {
        return 2;
    }
    unsafe {
        *replay_validated = 0;
        *error_message = std::ptr::null_mut();
    }
    if archive.is_null()
        || commit_count > isize::MAX as usize / std::mem::size_of::<*const c_char>()
        || (commit_count != 0 && (commits.is_null() || !commits.is_aligned()))
        || password_count > isize::MAX as usize / std::mem::size_of::<CCommitPassword>()
        || (password_count != 0 && (passwords.is_null() || !passwords.is_aligned()))
        || (!default_password.is_null() && !default_password.is_aligned())
    {
        return 2;
    }
    let result = catch_unwind(AssertUnwindSafe(|| -> Result<bool, String> {
        let archive = unsafe { text_from_c(archive, "archive") }?;
        let output = if output.is_null() {
            None
        } else {
            Some(unsafe { text_from_c(output, "output") }?)
        };
        let commits = if commit_count == 0 {
            &[]
        } else {
            unsafe { std::slice::from_raw_parts(commits, commit_count) }
        };
        let commits = commits
            .iter()
            .map(|&commit| unsafe { text_from_c(commit, "commit ID") }.map(str::to_owned))
            .collect::<Result<Vec<_>, _>>()?;
        let set = unsafe { password_set_from_c(default_password, passwords, password_count) }?;
        operations::remove_archive_commits_with_passwords(archive, &commits, output, &set)
            .map(|result| result.replay_validated)
            .map_err(|error| error.to_string())
    }));
    match result {
        Ok(Ok(validated)) => {
            unsafe { *replay_validated = i32::from(validated) };
            0
        }
        Ok(Err(message)) => {
            if write_string(error_message, message.replace('\0', "\\0")).is_ok() {
                1
            } else {
                2
            }
        }
        Err(_) => {
            let _ = write_string(error_message, "internal Rust panic".to_owned());
            3
        }
    }
}

/// Rename archive entries using optional binary passwords and overlay base.
///
/// # Safety
/// Pointers must be valid and aligned for the documented reads and writes.
/// The error output must not alias any input and must remain valid until return.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn czarlib_rename_archive_entries(
    archive: *const c_char,
    renames: *const CArchiveRename,
    rename_count: usize,
    base: *const c_char,
    default_password: *const CBytes,
    passwords: *const CCommitPassword,
    password_count: usize,
    aead: *const c_char,
    scope: *const c_char,
    error_message: *mut *mut c_char,
) -> i32 {
    if error_message.is_null() || !error_message.is_aligned() {
        return 2;
    }
    unsafe { *error_message = std::ptr::null_mut() };
    if archive.is_null()
        || rename_count > isize::MAX as usize / std::mem::size_of::<CArchiveRename>()
        || (rename_count != 0 && (renames.is_null() || !renames.is_aligned()))
        || password_count > isize::MAX as usize / std::mem::size_of::<CCommitPassword>()
        || (password_count != 0 && (passwords.is_null() || !passwords.is_aligned()))
        || (!default_password.is_null() && !default_password.is_aligned())
    {
        return 2;
    }
    let result = catch_unwind(AssertUnwindSafe(|| -> Result<(), String> {
        let archive = unsafe { text_from_c(archive, "archive") }?;
        let base = if base.is_null() {
            None
        } else {
            Some(unsafe { text_from_c(base, "base") }?)
        };
        let entries = if rename_count == 0 {
            &[]
        } else {
            unsafe { std::slice::from_raw_parts(renames, rename_count) }
        };
        let renames = entries
            .iter()
            .map(|entry| {
                let from = unsafe { text_from_c(entry.from, "from") }?;
                let to = unsafe { text_from_c(entry.to, "to") }?;
                Ok((
                    ArchivePath::new(from).map_err(|e| format!("invalid 'from' path: {e}"))?,
                    ArchivePath::new(to).map_err(|e| format!("invalid 'to' path: {e}"))?,
                ))
            })
            .collect::<Result<Vec<_>, String>>()?;
        if renames.is_empty() {
            return Err("'renames' must not be empty".into());
        }
        let aead = parse_content_aead(if aead.is_null() {
            "aes-256-gcm"
        } else {
            unsafe { text_from_c(aead, "aead") }?
        })?;
        let scope = parse_encryption_scope(if scope.is_null() {
            "header-and-data"
        } else {
            unsafe { text_from_c(scope, "encryption scope") }?
        })?;
        let encryption = if default_password.is_null() {
            None
        } else {
            Some((
                unsafe { bytes_ref_from_c(&*default_password) }?,
                aead,
                scope,
            ))
        };
        let passwords =
            unsafe { password_set_from_c(default_password, passwords, password_count) }?;
        match base {
            Some(base) => operations::rename_overlay_entries_with_encryption(
                base, archive, &renames, encryption, &passwords,
            ),
            None => operations::rename_archive_entries_with_encryption(
                archive, &renames, encryption, &passwords,
            ),
        }
        .map_err(|error| error.to_string())
    }));
    match result {
        Ok(Ok(())) => 0,
        Ok(Err(message)) => {
            if write_string(error_message, message.replace('\0', "\\0")).is_ok() {
                1
            } else {
                2
            }
        }
        Err(_) => {
            let _ = write_string(error_message, "internal Rust panic".to_owned());
            3
        }
    }
}

/// Release a string returned by [`czarlib_execute_json`].
///
/// # Safety
/// `value` must be null or a string previously returned by
/// [`czarlib_execute_json`] and not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn czarlib_string_free(value: *mut c_char) {
    if !value.is_null() {
        unsafe {
            drop(CString::from_raw(value));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{execute_json, execute_json_with_progress};
    use serde_json::{Value, json};
    use std::io::{Seek, SeekFrom, Write};
    use zarlib::operations::Progress;

    #[test]
    fn binary_passwords_work_in_json_operations() {
        let directory = tempfile::tempdir().unwrap();
        let first = directory.path().join("first");
        let second = directory.path().join("second");
        let archive = directory.path().join("archive.zar");
        let selected = directory.path().join("selected.zar");
        std::fs::write(&first, b"first").unwrap();
        std::fs::write(&second, b"second").unwrap();
        let run = |operation: &str, request: Value| {
            execute_json(operation, &request.to_string()).unwrap()
        };
        let old = json!([255, 0, 128, 1]);
        let next = json!([254, 0, 129, 2]);
        let output = json!([253, 0, 130, 3]);
        run(
            "create_archive",
            json!({"archive": archive, "paths": [first], "password": old}),
        );
        run(
            "add_archive",
            json!({"archive": archive, "paths": [second], "password": next,
            "passwords": {"00000001": old}}),
        );
        let history = json!({"00000001": old, "00000002": next});
        run(
            "remove_archive_commits",
            json!({"archive": archive, "commits": ["00000002"],
            "output": selected, "passwords": {"00000001": old}}),
        );
        let result: Value = serde_json::from_str(&run(
            "extract_archive_to_memory",
            json!({"archive": selected, "password": old}),
        ))
        .unwrap();
        assert_eq!(result["first"], json!(b"first".to_vec()));
        let limits = json!({
            "max_archive_bytes": 10000000, "max_commits": 20,
            "max_total_header_size": 1000000, "max_frame_payload_size": 1000000,
            "max_uncompressed_block_size": 1000000, "max_blocks": 100,
            "max_logical_header_size": 1000000, "max_memory_kib": 1000000,
            "max_iterations": 100, "max_parallelism": 100,
            "max_total_kib_iterations": 10000000
        });
        let changed: Value = serde_json::from_str(&run(
            "change_archive_encryption_bytes",
            json!({"archive_bytes": std::fs::read(&archive).unwrap(), "limits": limits,
                "mode": "reencrypt", "from_id": "00000001", "to_id": "00000002",
                "passwords": history, "new_password": output}),
        ))
        .unwrap();
        let listing: Value = serde_json::from_str(&run(
            "list_archive_bytes",
            json!({"archive_bytes": changed, "limits": limits, "password": output}),
        ))
        .unwrap();
        assert_eq!(listing.as_array().unwrap().len(), 2);
        run(
            "rename_archive_entries",
            json!({"archive": archive, "renames": [{"from": "first", "to": "moved"}],
            "password": output, "passwords": history}),
        );
        run(
            "join_archive",
            json!({"archive": archive, "from_id": "00000001", "to_id": "00000003",
            "passwords": {"00000001": old, "00000002": next, "00000003": output},
            "new_password": next}),
        );
        let info: Value =
            serde_json::from_str(&run("info_archive", json!({"archive": archive}))).unwrap();
        let joined_id = info[0]["id"].as_str().unwrap();
        run(
            "change_encryption_for_commits",
            json!({"archive": archive, "from_id": joined_id,
            "to_id": joined_id, "password": next, "new_password": output}),
        );
        let result: Value = serde_json::from_str(&run(
            "extract_archive_to_memory",
            json!({"archive": archive, "password": output}),
        ))
        .unwrap();
        assert_eq!(result["moved"], json!(b"first".to_vec()));
        assert_eq!(result["second"], json!(b"second".to_vec()));

        for invalid in [
            json!([-1]),
            json!([256]),
            json!([1.5]),
            json!([null]),
            json!({}),
        ] {
            assert!(
                execute_json(
                    "list_archive",
                    &json!({"archive": archive, "password": invalid}).to_string()
                )
                .is_err()
            );
            assert!(
                execute_json(
                    "list_archive",
                    &json!({"archive": archive, "passwords": {"00000001": invalid}}).to_string()
                )
                .is_err()
            );
        }
        assert!(
            execute_json(
                "list_archive",
                &json!({"archive": archive, "password": [], "passwords": {"default": []}})
                    .to_string()
            )
            .is_err()
        );
    }

    #[test]
    fn bounded_byte_read_and_join_callbacks() {
        use std::sync::atomic::{AtomicU64, Ordering};

        struct TestProgress {
            bytes: AtomicU64,
            cancel_after_read: bool,
            interactive: bool,
        }
        impl Progress for TestProgress {
            fn message(&self, _: &str) {}
            fn advance(&self, amount: u64) {
                self.bytes.fetch_add(amount, Ordering::Relaxed);
            }
            fn is_cancelled(&self) -> bool {
                self.cancel_after_read && self.bytes.load(Ordering::Relaxed) > 0
            }
            fn is_interactive(&self) -> bool {
                self.interactive
            }
        }
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("file");
        let archive = directory.path().join("archive.zar");
        std::fs::write(&file, b"hello").unwrap();
        execute_json(
            "create_archive",
            &json!({"archive": archive, "paths": [file], "commit_name": "release"}).to_string(),
        )
        .unwrap();
        let request = json!({
            "archive_bytes": std::fs::read(&archive).unwrap(),
            "target_bytes": std::fs::read(&archive).unwrap(),
            "from_id": "00000001", "to_id": "00000001",
            "name": "release", "max_total_size": 5,
            "limits": {
                "max_archive_bytes": 1000000, "max_commits": 20,
                "max_total_header_size": 1000000, "max_frame_payload_size": 1000000,
                "max_uncompressed_block_size": 1000000, "max_blocks": 100,
                "max_logical_header_size": 1000000, "max_memory_kib": 0,
                "max_iterations": 0, "max_parallelism": 0, "max_total_kib_iterations": 0
            }
        })
        .to_string();
        for operation in [
            "list_archive_bytes",
            "read_custom_metadata_bytes",
            "extract_archive_bytes",
            "list_commit_ids_bytes",
            "resolve_commit_name_bytes",
            "apply_selected_view_bytes",
            "join_archive_bytes",
        ] {
            let progress = TestProgress {
                bytes: AtomicU64::new(0),
                cancel_after_read: false,
                interactive: false,
            };
            let controlled =
                execute_json_with_progress(operation, &request, Some(&progress)).unwrap();
            assert!(progress.bytes.load(Ordering::Relaxed) > 0, "{operation}");
            if operation != "join_archive_bytes" {
                assert_eq!(
                    controlled,
                    execute_json(operation, &request).unwrap(),
                    "{operation}"
                );
            }
            let cancelled = TestProgress {
                bytes: AtomicU64::new(0),
                cancel_after_read: true,
                interactive: false,
            };
            assert!(
                execute_json_with_progress(operation, &request, Some(&cancelled))
                    .unwrap_err()
                    .contains("cancel"),
                "{operation}"
            );
            assert!(cancelled.bytes.load(Ordering::Relaxed) > 0, "{operation}");
            let interactive = TestProgress {
                bytes: AtomicU64::new(0),
                cancel_after_read: false,
                interactive: true,
            };
            assert!(
                execute_json_with_progress(operation, &request, Some(&interactive))
                    .unwrap_err()
                    .contains("overwrite"),
                "{operation}"
            );
            assert_eq!(interactive.bytes.load(Ordering::Relaxed), 0);
        }

        let overlay = std::fs::read(&archive).unwrap();
        let second = directory.path().join("second");
        std::fs::write(&second, b"second").unwrap();
        execute_json(
            "add_archive",
            &json!({"archive": archive, "paths": [second]}).to_string(),
        )
        .unwrap();
        let mut mutation: Value = serde_json::from_str(&request).unwrap();
        mutation["archive_bytes"] = json!(std::fs::read(&archive).unwrap());
        mutation["base_bytes"] = mutation["archive_bytes"].clone();
        mutation["overlay_bytes"] = json!(overlay);
        mutation["paths"] = json!(["file"]);
        mutation["renames"] = json!([{"from": "file", "to": "moved"}]);
        mutation["set"] = json!({"project": "test"});
        mutation["commits"] = json!(["00000002"]);
        mutation["commit"] = json!("00000002");
        mutation["name"] = json!("updated");
        mutation["to_id"] = json!("00000002");
        mutation["mode"] = json!("decrypt");
        let request = mutation.to_string();
        for operation in [
            "remove_archive_bytes",
            "rename_archive_bytes",
            "update_custom_metadata_bytes",
            "remove_archive_commits_bytes",
            "update_commit_details_bytes",
            "change_archive_encryption_bytes",
            "append_archive_bytes",
        ] {
            let progress = TestProgress {
                bytes: AtomicU64::new(0),
                cancel_after_read: false,
                interactive: false,
            };
            let output: Value = serde_json::from_str(
                &execute_json_with_progress(operation, &request, Some(&progress)).unwrap(),
            )
            .unwrap();
            assert!(progress.bytes.load(Ordering::Relaxed) > 0, "{operation}");
            let inspection = json!({"archive_bytes": output, "limits": mutation["limits"]});
            let baseline: Value =
                serde_json::from_str(&execute_json(operation, &request).unwrap()).unwrap();
            let baseline_inspection =
                json!({"archive_bytes": baseline, "limits": mutation["limits"]});
            for inspect in [
                "list_archive_bytes",
                "read_custom_metadata_bytes",
                "list_commit_ids_bytes",
            ] {
                assert_eq!(
                    execute_json(inspect, &inspection.to_string()).unwrap(),
                    execute_json(inspect, &baseline_inspection.to_string()).unwrap(),
                    "{operation}: {inspect}"
                );
            }
            if operation == "update_commit_details_bytes" {
                let named = json!({"archive_bytes": output, "limits": mutation["limits"], "name": "updated"});
                assert_eq!(
                    execute_json("resolve_commit_name_bytes", &named.to_string()).unwrap(),
                    "\"00000002\""
                );
            }

            let cancelled = TestProgress {
                bytes: AtomicU64::new(0),
                cancel_after_read: true,
                interactive: false,
            };
            assert!(
                execute_json_with_progress(operation, &request, Some(&cancelled))
                    .unwrap_err()
                    .contains("cancel"),
                "{operation}"
            );
            assert!(cancelled.bytes.load(Ordering::Relaxed) > 0, "{operation}");
            let interactive = TestProgress {
                bytes: AtomicU64::new(0),
                cancel_after_read: false,
                interactive: true,
            };
            assert!(
                execute_json_with_progress(operation, &request, Some(&interactive))
                    .unwrap_err()
                    .contains("overwrite"),
                "{operation}"
            );
            assert_eq!(interactive.bytes.load(Ordering::Relaxed), 0);
        }
    }

    #[test]
    fn bounded_commit_lookup_and_materialized_view() {
        let directory = tempfile::tempdir().unwrap();
        let first = directory.path().join("first");
        let second = directory.path().join("second");
        let archive = directory.path().join("source.zar");
        let target = directory.path().join("target.zar");
        std::fs::write(&first, b"first").unwrap();
        std::fs::write(&second, b"second").unwrap();
        for (operation, dest, path) in [
            ("create_archive", &archive, &first),
            ("add_archive", &archive, &second),
            ("create_archive", &target, &first),
        ] {
            execute_json(
                operation,
                &json!({"archive": dest, "paths": [path]}).to_string(),
            )
            .unwrap();
        }
        let limits = json!({
            "max_archive_bytes": 1000000, "max_commits": 20,
            "max_total_header_size": 1000000, "max_frame_payload_size": 1000000,
            "max_uncompressed_block_size": 1000000, "max_blocks": 100,
            "max_logical_header_size": 1000000, "max_memory_kib": 0,
            "max_iterations": 0, "max_parallelism": 0, "max_total_kib_iterations": 0
        });
        let mut request = json!({
            "archive_bytes": std::fs::read(&archive).unwrap(), "limits": limits,
            "commit": "00000002", "name": "release",
        });
        let ids: Value = serde_json::from_str(
            &execute_json("list_commit_ids_bytes", &request.to_string()).unwrap(),
        )
        .unwrap();
        assert_eq!(ids, json!(["00000001", "00000002"]));
        request["archive_bytes"] = serde_json::from_str(
            &execute_json("update_commit_details_bytes", &request.to_string()).unwrap(),
        )
        .unwrap();
        assert_eq!(
            execute_json("resolve_commit_name_bytes", &request.to_string()).unwrap(),
            "\"00000002\""
        );
        request["name"] = json!("missing");
        assert!(
            execute_json("resolve_commit_name_bytes", &request.to_string())
                .unwrap_err()
                .contains("not found")
        );
        request["set"] = json!({"project": "test"});
        request["archive_bytes"] = serde_json::from_str(
            &execute_json("update_custom_metadata_bytes", &request.to_string()).unwrap(),
        )
        .unwrap();
        request["target_bytes"] = json!(std::fs::read(&target).unwrap());
        request["include_files"] = json!(["first"]);
        let output: Value = serde_json::from_str(
            &execute_json("apply_selected_view_bytes", &request.to_string()).unwrap(),
        )
        .unwrap();
        let materialized = json!({
            "archive_bytes": output, "limits": limits, "max_total_size": 5
        });
        let metadata: Value = serde_json::from_str(
            &execute_json("read_custom_metadata_bytes", &materialized.to_string()).unwrap(),
        )
        .unwrap();
        assert_eq!(metadata["project"], "test");
        let extracted: Value = serde_json::from_str(
            &execute_json("extract_archive_bytes", &materialized.to_string()).unwrap(),
        )
        .unwrap();
        assert_eq!(extracted["first"], json!(b"first".to_vec()));
        request.as_object_mut().unwrap().remove("include_files");
        assert!(
            execute_json("apply_selected_view_bytes", &request.to_string())
                .unwrap_err()
                .contains("selected files")
        );
    }

    #[test]
    fn bounded_join_bytes_preserves_encryption_and_enforces_limits() {
        let directory = tempfile::tempdir().unwrap();
        let first = directory.path().join("first");
        let second = directory.path().join("second");
        let third = directory.path().join("third");
        let archive = directory.path().join("archive.zar");
        let joined = directory.path().join("joined.zar");
        let overlay = directory.path().join("overlay.zar");
        std::fs::write(&first, b"first").unwrap();
        std::fs::write(&second, b"second").unwrap();
        std::fs::write(&third, b"third").unwrap();
        for (operation, paths) in [("create_archive", &first), ("add_archive", &second)] {
            execute_json(
                operation,
                &json!({"archive": archive, "paths": [paths], "password": "old"}).to_string(),
            )
            .unwrap();
        }
        let original = std::fs::read(&archive).unwrap();
        execute_json(
            "create_archive",
            &json!({"archive": overlay, "paths": [third]}).to_string(),
        )
        .unwrap();
        let mut request = json!({
            "archive_bytes": original, "from_id": "00000001", "to_id": "00000002",
            "password": "old", "new_password": "new",
            "limits": {
                "max_archive_bytes": 10000000_u64, "max_commits": 20,
                "max_total_header_size": 1000000, "max_frame_payload_size": 1000000,
                "max_uncompressed_block_size": 1000000, "max_blocks": 100,
                "max_logical_header_size": 1000000, "max_memory_kib": 1000000,
                "max_iterations": 20, "max_parallelism": 20,
                "max_total_kib_iterations": 10000000_u64
            }
        });
        let listing: Value = serde_json::from_str(
            &execute_json("list_archive_bytes", &request.to_string()).unwrap(),
        )
        .unwrap();
        assert_eq!(listing.as_array().unwrap().len(), 2);
        let mut selected_request = request.clone();
        selected_request["to"] = json!("00000001");
        let selected: Value = serde_json::from_str(
            &execute_json("list_archive_bytes", &selected_request.to_string()).unwrap(),
        )
        .unwrap();
        assert_eq!(selected.as_array().unwrap().len(), 1);
        let metadata: Value = serde_json::from_str(
            &execute_json("read_custom_metadata_bytes", &request.to_string()).unwrap(),
        )
        .unwrap();
        assert!(metadata.as_object().unwrap().is_empty());
        let append_request = json!({
            "base_bytes": original, "overlay_bytes": std::fs::read(overlay).unwrap(),
            "limits": request["limits"], "password": "old", "new_password": "new"
        });
        let appended: Value = serde_json::from_str(
            &execute_json("append_archive_bytes", &append_request.to_string()).unwrap(),
        )
        .unwrap();
        let appended_listing: Value = serde_json::from_str(
            &execute_json(
                "list_archive_bytes",
                &json!({
                    "archive_bytes": appended, "limits": request["limits"],
                    "password": "old", "passwords": {"00000003": "new"}
                })
                .to_string(),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(appended_listing.as_array().unwrap().len(), 3);

        let mut edit = request.clone();
        edit["paths"] = json!(["first"]);
        let removed: Value =
            serde_json::from_str(&execute_json("remove_archive_bytes", &edit.to_string()).unwrap())
                .unwrap();
        let mut inspect = json!({
            "archive_bytes": removed, "limits": request["limits"],
            "password": "old", "passwords": {"00000003": "new"}
        });
        let listing: Value = serde_json::from_str(
            &execute_json("list_archive_bytes", &inspect.to_string()).unwrap(),
        )
        .unwrap();
        assert_eq!(listing.as_array().unwrap().len(), 1);
        assert_eq!(listing[0]["path"], "second");
        edit["new_password"] = Value::Null;
        assert!(execute_json("remove_archive_bytes", &edit.to_string()).is_err());
        edit["new_password"] = json!("new");
        edit["limits"]["max_archive_bytes"] = json!(original.len());
        assert!(execute_json("remove_archive_bytes", &edit.to_string()).is_err());

        edit = request.clone();
        edit["renames"] = json!([{"from": "first", "to": "moved"}]);
        let renamed: Value =
            serde_json::from_str(&execute_json("rename_archive_bytes", &edit.to_string()).unwrap())
                .unwrap();
        inspect["archive_bytes"] = renamed;
        let listing: Value = serde_json::from_str(
            &execute_json("list_archive_bytes", &inspect.to_string()).unwrap(),
        )
        .unwrap();
        assert!(
            listing
                .as_array()
                .unwrap()
                .iter()
                .any(|entry| entry["path"] == "moved")
        );

        edit = request.clone();
        edit["set"] = json!({"project": "test"});
        let updated: Value = serde_json::from_str(
            &execute_json("update_custom_metadata_bytes", &edit.to_string()).unwrap(),
        )
        .unwrap();
        inspect["archive_bytes"] = updated;
        let metadata: Value = serde_json::from_str(
            &execute_json("read_custom_metadata_bytes", &inspect.to_string()).unwrap(),
        )
        .unwrap();
        assert_eq!(metadata["project"], "test");

        edit = request.clone();
        edit["commits"] = json!(["00000002"]);
        let trimmed: Value = serde_json::from_str(
            &execute_json("remove_archive_commits_bytes", &edit.to_string()).unwrap(),
        )
        .unwrap();
        inspect = json!({"archive_bytes": trimmed, "limits": request["limits"], "password": "old"});
        let listing: Value = serde_json::from_str(
            &execute_json("list_archive_bytes", &inspect.to_string()).unwrap(),
        )
        .unwrap();
        assert_eq!(listing.as_array().unwrap().len(), 1);
        assert_eq!(listing[0]["path"], "first");
        edit = request.clone();
        edit["commit"] = json!("00000002");
        edit["name"] = json!("release");
        let renamed_commit: Value = serde_json::from_str(
            &execute_json("update_commit_details_bytes", &edit.to_string()).unwrap(),
        )
        .unwrap();
        inspect["archive_bytes"] = renamed_commit;
        inspect["commit_names"] = json!(["release"]);
        let listing: Value = serde_json::from_str(
            &execute_json("list_archive_bytes", &inspect.to_string()).unwrap(),
        )
        .unwrap();
        assert_eq!(listing.as_array().unwrap().len(), 1);
        assert_eq!(listing[0]["path"], "second");
        edit = request.clone();
        edit["mode"] = json!("reencrypt");
        let reencrypted: Value = serde_json::from_str(
            &execute_json("change_archive_encryption_bytes", &edit.to_string()).unwrap(),
        )
        .unwrap();
        inspect = json!({
            "archive_bytes": reencrypted, "limits": request["limits"], "password": "new"
        });
        let listing: Value = serde_json::from_str(
            &execute_json("list_archive_bytes", &inspect.to_string()).unwrap(),
        )
        .unwrap();
        assert_eq!(listing.as_array().unwrap().len(), 2);
        edit["mode"] = json!("decrypt");
        edit.as_object_mut().unwrap().remove("new_password");
        let decrypted: Value = serde_json::from_str(
            &execute_json("change_archive_encryption_bytes", &edit.to_string()).unwrap(),
        )
        .unwrap();
        inspect = json!({"archive_bytes": decrypted, "limits": request["limits"]});
        let listing: Value = serde_json::from_str(
            &execute_json("list_archive_bytes", &inspect.to_string()).unwrap(),
        )
        .unwrap();
        assert_eq!(listing.as_array().unwrap().len(), 2);
        edit["new_password"] = json!("unexpected");
        assert!(execute_json("change_archive_encryption_bytes", &edit.to_string()).is_err());
        let output: Vec<u8> = serde_json::from_str(
            &execute_json("join_archive_bytes", &request.to_string()).unwrap(),
        )
        .unwrap();
        std::fs::write(&joined, output).unwrap();
        let extracted: Value = serde_json::from_str(
            &execute_json(
                "extract_archive_to_memory",
                &json!({"archive": joined, "password": "new"}).to_string(),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(extracted["first"], json!(b"first".to_vec()));
        assert_eq!(extracted["second"], json!(b"second".to_vec()));
        request["max_total_size"] = json!(11);
        let extracted: Value = serde_json::from_str(
            &execute_json("extract_archive_bytes", &request.to_string()).unwrap(),
        )
        .unwrap();
        assert_eq!(extracted["first"], json!(b"first".to_vec()));
        assert_eq!(extracted["second"], json!(b"second".to_vec()));
        request["max_total_size"] = json!(10);
        assert!(execute_json("extract_archive_bytes", &request.to_string()).is_err());
        request["include_files"] = json!(["first"]);
        request["max_total_size"] = json!(5);
        let selected: Value = serde_json::from_str(
            &execute_json("extract_archive_bytes", &request.to_string()).unwrap(),
        )
        .unwrap();
        assert_eq!(selected.as_object().unwrap().len(), 1);
        assert_eq!(selected["first"], json!(b"first".to_vec()));
        request["limits"]["max_archive_bytes"] = json!(1);
        assert!(execute_json("join_archive_bytes", &request.to_string()).is_err());
        request["limits"]["max_archive_bytes"] = json!(10000000);
        request["limits"]["max_memory_kib"] = json!(0);
        assert!(execute_json("join_archive_bytes", &request.to_string()).is_err());
        assert!(execute_json("extract_archive_bytes", &request.to_string()).is_err());
        request["limits"]["max_memory_kib"] = json!(1000000);
        request["archive_bytes"][0] = json!(256);
        assert!(execute_json("join_archive_bytes", &request.to_string()).is_err());
        request["limits"]
            .as_object_mut()
            .unwrap()
            .remove("max_blocks");
        assert!(execute_json("join_archive_bytes", &request.to_string()).is_err());
        assert_eq!(std::fs::read(archive).unwrap(), original);
    }

    #[test]
    fn extraction_frame_validation_options() {
        let directory = tempfile::tempdir().unwrap();
        let selected = directory.path().join("selected.bin");
        let other = directory.path().join("other.bin");
        let archive = directory.path().join("archive.zar");
        std::fs::write(&selected, vec![b'a'; 128]).unwrap();
        std::fs::write(&other, vec![b'b'; 128]).unwrap();
        let archive_name = archive.to_str().unwrap();
        zarlib::operations::create_archive_with_encoding(
            archive_name,
            &[selected, other],
            false,
            zarlib::operations::EncodingOptions {
                block_size: 64,
                compression_level: 1,
            },
        )
        .unwrap();
        let toc = zarlib::operations::load_toc_through(archive_name, None, None).unwrap();
        let zarlib::TocEntry::File(other_entry) = toc
            .get(&zarlib::ArchivePath::new("other.bin").unwrap())
            .unwrap()
        else {
            panic!("expected file");
        };
        let mut file = std::fs::File::open(&archive).unwrap();
        let header_offset = zarlib::operations::read_first_header_offset(&mut file).unwrap();
        let limits = zarlib::CommitValidationLimits::default();
        let (_, data_start, _) =
            zarlib::operations::read_commit_at_offset(&mut file, header_offset, limits).unwrap();
        file.seek(SeekFrom::Start(header_offset)).unwrap();
        let (header, _) = zarlib::operations::read_header_with_passwords(
            &mut file,
            limits,
            &zarlib::operations::PasswordSet::default(),
        )
        .unwrap();
        let offset = header
            .logical_header
            .unwrap()
            .block_index
            .unwrap()
            .iter()
            .find(|entry| entry.index == other_entry.block_indices[0])
            .unwrap()
            .offset;
        drop(file);
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .open(&archive)
            .unwrap();
        file.seek(SeekFrom::Start(data_start + offset + 6)).unwrap();
        file.write_all(&[1, 0]).unwrap();
        drop(file);

        for selected_commits in [false, true] {
            let destination = tempfile::tempdir().unwrap();
            let mut request = json!({
                "archive": archive,
                "destination": destination.path(),
                "include_files": ["selected.bin"],
            });
            if selected_commits {
                request["from"] = json!("00000001");
            }
            assert!(execute_json("extract_archive", &request.to_string()).is_err());
            request["skip_unselected_frame_validation"] = json!(true);
            request["validate_on_read"] = json!(false);
            execute_json("extract_archive", &request.to_string()).unwrap();
            assert_eq!(
                std::fs::read(destination.path().join("selected.bin")).unwrap(),
                vec![b'a'; 128]
            );
            request["skip_unselected_frame_validation"] = json!("yes");
            assert!(execute_json("extract_archive", &request.to_string()).is_err());
        }
    }

    #[test]
    fn detailed_inspection_json_matches_core() {
        let directory = tempfile::tempdir().unwrap();
        let first = directory.path().join("first");
        let duplicate = directory.path().join("duplicate");
        let archive = directory.path().join("archive.zar");
        let overlay = directory.path().join("overlay.zar");
        std::fs::write(&first, b"matching content").unwrap();
        std::fs::write(&duplicate, b"matching content").unwrap();
        let run = |operation: &str, request: Value| {
            execute_json(operation, &request.to_string()).unwrap()
        };
        run(
            "create_archive",
            json!({"archive": archive, "paths": [first], "save_modification_time": true}),
        );
        run(
            "add_archive",
            json!({"archive": archive, "paths": [duplicate]}),
        );
        let archive_str = archive.to_str().unwrap();
        let (toc, details) = zarlib::operations::list_archive_with_details_and_passwords(
            archive_str,
            None,
            &zarlib::operations::PasswordSet::default(),
        )
        .unwrap();
        let listed: Value = serde_json::from_str(&run(
            "list_archive",
            json!({"archive": archive, "details": true}),
        ))
        .unwrap();
        let original = listed
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["path"] == "first")
            .unwrap();
        let original_path = zarlib::ArchivePath::new("first").unwrap();
        let core = &details[&original_path];
        assert_eq!(
            original["details"]["modified_unix_millis"],
            json!(core.modified_unix_millis)
        );
        assert_eq!(
            original["details"]["compressed_size"],
            json!(core.compressed_size)
        );
        assert_eq!(
            original["details"]["compression_ratio"],
            json!(core.compression_ratio)
        );
        assert!(original["details"]["modified_unix_millis"].is_number());
        assert_eq!(toc.iter().count(), listed.as_array().unwrap().len());
        let copied = listed
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["path"] == "duplicate")
            .unwrap();
        assert_eq!(copied["source_commit"], "00000001");
        assert!(copied["details"]["compressed_size"].is_null());
        let selected: Value = serde_json::from_str(&run(
            "list_archive",
            json!({"archive": archive, "from": "00000002", "to": "00000002", "details": true}),
        ))
        .unwrap();
        assert_eq!(selected.as_array().unwrap().len(), 1);
        assert_eq!(selected[0]["path"], "duplicate");
        let plain: Value =
            serde_json::from_str(&run("list_archive", json!({"archive": archive}))).unwrap();
        assert!(plain[0].get("details").is_none());
        let info: Value = serde_json::from_str(&run(
            "info_archive",
            json!({"archive": archive, "include_blocks": true}),
        ))
        .unwrap();
        let core_info = zarlib::operations::info_archive_with_blocks(archive_str, true).unwrap();
        assert_eq!(
            info[0]["created_unix_millis"],
            json!(core_info[0].commit.created_unix_millis)
        );
        assert_eq!(info[0]["user"], json!(core_info[0].commit.user));
        assert_eq!(info[0]["header_changes"]["files_added_or_updated"], 1);
        assert_eq!(
            info[0]["details"]["entry_metadata"]["modification_times"],
            1
        );
        assert_eq!(
            info[0]["blocks"].as_array().unwrap().len(),
            core_info[0].blocks.len()
        );
        let block = &core_info[0].blocks[0];
        assert_eq!(
            info[0]["blocks"][0]["compressed_size"],
            block.compressed_size
        );
        assert_eq!(info[0]["blocks"][0]["file_count"], block.file_count);
        assert_eq!(
            info[0]["blocks"][0]["ratio_percent"],
            json!(block.ratio_percent)
        );
        assert_eq!(
            info[1]["cross_commit_references"][0]["source_commit"],
            "00000001"
        );
        run(
            "create_overlay_archive",
            json!({"base": archive, "overlay": overlay}),
        );
        let over: Value = serde_json::from_str(&run(
            "list_archive_with_overlay",
            json!({"base": archive, "overlay": overlay, "details": true}),
        ))
        .unwrap();
        assert_eq!(over, listed);
    }

    #[test]
    fn detailed_inspection_locked_header_json() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("secret");
        let archive = directory.path().join("archive.zar");
        std::fs::write(&file, b"secret").unwrap();
        execute_json(
            "create_archive",
            &json!({"archive": archive, "paths": [file], "password": "pw"}).to_string(),
        )
        .unwrap();
        let locked: Value = serde_json::from_str(
            &execute_json(
                "info_archive",
                &json!({"archive": archive, "include_blocks": true}).to_string(),
            )
            .unwrap(),
        )
        .unwrap();
        assert!(locked[0]["created_unix_millis"].is_null());
        assert!(locked[0]["header_changes"].is_null());
        assert!(locked[0]["cross_commit_references"].is_null());
        assert!(locked[0]["blocks"][0]["file_count"].is_null());
        assert!(locked[0]["blocks"][0]["file_groups"].is_null());
        assert!(
            execute_json(
                "list_archive",
                &json!({"archive": archive, "details": true}).to_string()
            )
            .is_err()
        );
        let unlocked: Value = serde_json::from_str(
            &execute_json(
                "list_archive",
                &json!({"archive": archive, "details": true, "password": "pw"}).to_string(),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(unlocked[0]["path"], "secret");
        assert!(unlocked[0]["details"]["compressed_size"].is_number());
    }

    #[test]
    fn encrypted_remove_and_join_json() {
        let directory = tempfile::tempdir().unwrap();
        let first = directory.path().join("first");
        let second = directory.path().join("second");
        let archive = directory.path().join("archive.zar");
        let history_only = directory.path().join("history-only.zar");
        std::fs::write(&first, b"first").unwrap();
        std::fs::write(&second, b"second").unwrap();
        let run = |operation: &str, request: Value| {
            execute_json(operation, &request.to_string()).unwrap()
        };
        run(
            "create_archive",
            json!({"archive": archive, "paths": [first], "password": "old"}),
        );
        run(
            "add_archive",
            json!({"archive": archive, "paths": [second], "password": "old"}),
        );
        let before = std::fs::read(&archive).unwrap();
        assert!(
            execute_json(
                "remove_archive",
                &json!({"archive": archive, "paths": ["first"], "password": "wrong"}).to_string()
            )
            .is_err()
        );
        assert_eq!(std::fs::read(&archive).unwrap(), before);
        assert!(execute_json(
            "join_archive",
            &json!({"archive": archive, "from_id": "00000001", "to_id": "00000002", "new_password": "joined", "passwords": {"00000001": "old"}}).to_string()
        ).is_err());
        assert_eq!(std::fs::read(&archive).unwrap(), before);
        std::fs::copy(&archive, &history_only).unwrap();
        run(
            "remove_archive",
            json!({"archive": history_only, "paths": ["first"], "passwords": {"00000001": "old", "00000002": "old"}}),
        );
        let info: Value =
            serde_json::from_str(&run("info_archive", json!({"archive": history_only}))).unwrap();
        assert_eq!(info[2]["header_encrypted"], false);
        run(
            "join_archive",
            json!({"archive": history_only, "from_id": "00000001", "to_id": "00000003", "password": "old"}),
        );
        let plaintext: Value = serde_json::from_str(&run(
            "extract_archive_to_memory",
            json!({"archive": history_only}),
        ))
        .unwrap();
        assert_eq!(plaintext["second"], json!([115, 101, 99, 111, 110, 100]));
        run(
            "remove_archive",
            json!({"archive": archive, "paths": ["first"], "password": "new", "passwords": {"00000001": "old", "00000002": "old"}, "aead": "chacha20-poly1305"}),
        );
        let listed: Value = serde_json::from_str(&run("list_archive", json!({"archive": archive, "passwords": {"00000001": "old", "00000002": "old", "00000003": "new"}}))).unwrap();
        assert_eq!(listed[0]["path"], "second");
        assert_eq!(listed.as_array().unwrap().len(), 1);
        run(
            "join_archive",
            json!({"archive": archive, "from_id": "00000001", "to_id": "00000003", "passwords": {"00000001": "old", "00000002": "old", "00000003": "new"}, "new_password": "joined", "encryption_scope": "header-and-data"}),
        );
        let extracted: Value = serde_json::from_str(&run(
            "extract_archive_to_memory",
            json!({"archive": archive, "password": "joined"}),
        ))
        .unwrap();
        assert_eq!(extracted["second"], json!([115, 101, 99, 111, 110, 100]));
        assert!(
            execute_json(
                "list_archive",
                &json!({"archive": archive, "password": "old"}).to_string()
            )
            .is_err()
        );
    }

    #[test]
    fn change_encryption_json_only_changes_encrypted_commits() {
        let directory = tempfile::tempdir().unwrap();
        let first = directory.path().join("first");
        let second = directory.path().join("second");
        let archive = directory.path().join("archive.zar");
        let output = directory.path().join("output.zar");
        std::fs::write(&first, b"first").unwrap();
        std::fs::write(&second, b"second").unwrap();
        let run = |operation: &str, request: Value| {
            execute_json(operation, &request.to_string()).unwrap()
        };
        run(
            "create_archive",
            json!({"archive": archive, "paths": [first]}),
        );
        run(
            "add_archive",
            json!({"archive": archive, "paths": [second], "password": "old"}),
        );
        let original = std::fs::read(&archive).unwrap();
        assert!(execute_json("change_encryption_for_commits", &json!({"archive": archive, "from_id": "00000001", "to_id": "00000002", "new_password": "new", "strict": true}).to_string()).is_err());
        assert_eq!(std::fs::read(&archive).unwrap(), original);
        let skipped = directory.path().join("skipped.zar");
        run(
            "change_encryption_for_commits",
            json!({"archive": archive, "from_id": "00000001", "to_id": "00000002", "new_password": "new", "output": skipped}),
        );
        let data: Value = serde_json::from_str(&run(
            "extract_archive_to_memory",
            json!({"archive": skipped, "password": "old"}),
        ))
        .unwrap();
        assert_eq!(data["second"], json!([115, 101, 99, 111, 110, 100]));
        run(
            "change_encryption_for_commits",
            json!({"archive": archive, "from_id": "00000001", "to_id": "00000002", "new_password": "new", "password": "old", "output": output, "strict": true}),
        );
        assert_eq!(std::fs::read(&archive).unwrap(), original);
        let info: Value = serde_json::from_str(&run(
            "info_archive",
            json!({"archive": output, "password": "new"}),
        ))
        .unwrap();
        assert_eq!(info[0]["header_encrypted"], false);
        assert_eq!(info[1]["header_encrypted"], true);
        let data: Value = serde_json::from_str(&run(
            "extract_archive_to_memory",
            json!({"archive": output, "password": "new"}),
        ))
        .unwrap();
        assert_eq!(data["first"], json!([102, 105, 114, 115, 116]));
        assert_eq!(data["second"], json!([115, 101, 99, 111, 110, 100]));
        assert!(
            execute_json(
                "list_archive",
                &json!({"archive": output, "password": "old"}).to_string()
            )
            .is_err()
        );
    }

    #[test]
    fn overlay_operations_preserve_base_and_combine_history() {
        let directory = tempfile::tempdir().unwrap();
        let original = directory.path().join("original");
        let added = directory.path().join("added");
        let base = directory.path().join("base.zar");
        let overlay = directory.path().join("overlay.zar");
        let combined = directory.path().join("combined.zar");
        std::fs::write(&original, b"base").unwrap();
        std::fs::write(&added, b"overlay").unwrap();
        let run = |operation: &str, request: Value| {
            execute_json(operation, &request.to_string()).unwrap()
        };
        run(
            "create_archive",
            json!({"archive": base, "paths": [original]}),
        );
        run(
            "update_custom_metadata",
            json!({"archive": base, "set": {"project": "base", "old": 1}}),
        );
        let base_bytes = std::fs::read(&base).unwrap();
        run(
            "create_overlay_archive",
            json!({"base": base, "overlay": overlay}),
        );
        run(
            "add_overlay",
            json!({"base": base, "overlay": overlay, "paths": [added], "folder": "sub", "commit_name": "addition"}),
        );
        let listed: Value = serde_json::from_str(&run(
            "list_archive_with_overlay",
            json!({"base": base, "overlay": overlay}),
        ))
        .unwrap();
        assert!(
            listed
                .as_array()
                .unwrap()
                .iter()
                .any(|entry| entry["path"] == "sub/added")
        );
        run(
            "remove_overlay_entries",
            json!({"base": base, "overlay": overlay, "paths": ["original"]}),
        );
        run(
            "update_overlay_custom_metadata",
            json!({"base": base, "overlay": overlay, "set": {"project": "overlay"}, "remove": ["old"]}),
        );
        let metadata: Value = serde_json::from_str(&run(
            "read_custom_metadata_with_overlay",
            json!({"base": base, "overlay": overlay}),
        ))
        .unwrap();
        assert_eq!(metadata, json!({"project": "overlay"}));
        let listed: Value = serde_json::from_str(&run(
            "list_archive_with_overlay",
            json!({"base": base, "overlay": overlay}),
        ))
        .unwrap();
        assert!(
            !listed
                .as_array()
                .unwrap()
                .iter()
                .any(|entry| entry["path"] == "original")
        );
        let prior: Value = serde_json::from_str(&run(
            "list_archive_with_overlay",
            json!({"base": base, "overlay": overlay, "to": "00000001"}),
        ))
        .unwrap();
        assert!(
            prior
                .as_array()
                .unwrap()
                .iter()
                .any(|entry| entry["path"] == "original")
        );
        assert!(
            execute_json(
                "remove_overlay_entries",
                &json!({"base": base, "overlay": overlay, "paths": ["../invalid"]}).to_string()
            )
            .is_err()
        );
        run(
            "combine_archives",
            json!({"base": base, "overlay": overlay, "destination": combined}),
        );
        let combined_list: Value =
            serde_json::from_str(&run("list_archive", json!({"archive": combined}))).unwrap();
        assert_eq!(listed, combined_list);
        assert_eq!(std::fs::read(&base).unwrap(), base_bytes);
        assert!(
            execute_json(
                "combine_archives",
                &json!({"base": base, "overlay": overlay, "destination": combined}).to_string()
            )
            .is_err()
        );
    }

    #[test]
    fn encrypted_overlay_add_remove_and_list_use_history_passwords() {
        let directory = tempfile::tempdir().unwrap();
        let first = directory.path().join("first");
        let second = directory.path().join("second");
        let base = directory.path().join("base.zar");
        let overlay = directory.path().join("overlay.zar");
        std::fs::write(&first, b"one").unwrap();
        std::fs::write(&second, b"two").unwrap();
        let run = |operation: &str, request: Value| {
            execute_json(operation, &request.to_string()).unwrap()
        };
        run(
            "create_archive",
            json!({"archive": base, "paths": [first], "password": "base-secret"}),
        );
        run(
            "create_overlay_archive",
            json!({"base": base, "overlay": overlay}),
        );
        run(
            "add_overlay",
            json!({"base": base, "overlay": overlay, "paths": [second],
            "password": "overlay-secret", "passwords": {"00000001": "base-secret"}}),
        );
        run(
            "remove_overlay_entries",
            json!({"base": base, "overlay": overlay, "paths": ["first"],
            "password": "overlay-secret", "passwords": {"00000001": "base-secret"}}),
        );
        let request = json!({"base": base, "overlay": overlay, "passwords": {
            "00000001": "base-secret", "00000002": "overlay-secret", "00000003": "overlay-secret"
        }});
        let listed: Value =
            serde_json::from_str(&run("list_archive_with_overlay", request.clone())).unwrap();
        assert_eq!(listed.as_array().unwrap().len(), 1);
        assert_eq!(listed[0]["path"], "second");
        let mut wrong = request;
        wrong["passwords"]["00000001"] = json!("wrong");
        assert!(execute_json("list_archive_with_overlay", &wrong.to_string()).is_err());
    }

    #[test]
    fn overlay_lifecycle_json_compacts_renames_and_preserves_base() {
        let directory = tempfile::tempdir().unwrap();
        let input = directory.path().join("input");
        let base = directory.path().join("base.zar");
        let overlay = directory.path().join("overlay.zar");
        let output = directory.path().join("output.zar");
        std::fs::write(&input, b"data").unwrap();
        execute_json(
            "create_archive",
            &json!({"archive": base, "paths": [input]}).to_string(),
        )
        .unwrap();
        let original = std::fs::read(&base).unwrap();
        let create = json!({"base": base, "overlay": overlay}).to_string();
        assert_eq!(
            execute_json("create_overlay_archive", &create).unwrap(),
            "null"
        );
        let overlay_before = std::fs::read(&overlay).unwrap();
        assert!(execute_json("create_overlay_archive", &create).is_err());
        assert_eq!(std::fs::read(&overlay).unwrap(), overlay_before);
        for (from, to) in [("input", "moved"), ("moved", "final")] {
            execute_json(
                "rename_archive_entries",
                &json!({"archive": overlay, "base": base, "renames": [{"from": from, "to": to}]})
                    .to_string(),
            )
            .unwrap();
        }
        std::fs::write(&output, b"previous output").unwrap();
        let save = json!({"base": base, "overlay": overlay, "destination": output});
        let saved: Value =
            serde_json::from_str(&execute_json("save_overlay_archive", &save.to_string()).unwrap())
                .unwrap();
        let info: Value = serde_json::from_str(
            &execute_json("info_archive", &json!({"archive": output}).to_string()).unwrap(),
        )
        .unwrap();
        assert_eq!(info.as_array().unwrap().len(), 2);
        assert_eq!(saved["commit_id"], info[1]["id"]);
        let files: Value = serde_json::from_str(
            &execute_json(
                "extract_archive_to_memory",
                &json!({"archive": output}).to_string(),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(files, json!({"final": [100, 97, 116, 97]}));
        assert_eq!(std::fs::read(&base).unwrap(), original);
    }

    #[test]
    fn overlay_save_json_requires_encrypted_output_and_valid_options() {
        let directory = tempfile::tempdir().unwrap();
        let input = directory.path().join("input");
        let base = directory.path().join("base.zar");
        let overlay = directory.path().join("overlay.zar");
        let output = directory.path().join("output.zar");
        std::fs::write(&input, b"data").unwrap();
        execute_json(
            "create_archive",
            &json!({"archive": base, "paths": [input]}).to_string(),
        )
        .unwrap();
        execute_json(
            "create_overlay_archive",
            &json!({"base": base, "overlay": overlay}).to_string(),
        )
        .unwrap();
        execute_json(
            "rename_archive_entries",
            &json!({"archive": overlay, "base": base,
            "renames": [{"from": "input", "to": "moved"}], "password": "secret",
            "encryption_scope": "header"})
            .to_string(),
        )
        .unwrap();
        std::fs::write(&output, b"preserved").unwrap();
        for extra in [
            json!({"passwords": {"00000002": "secret"}}),
            json!({"password": "secret", "encryption_scope": "data"}),
            json!({"password": "secret", "encryption_scope": "header-and-data"}),
        ] {
            let mut request = json!({"base": base, "overlay": overlay, "destination": output});
            request
                .as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            assert!(execute_json("save_overlay_archive", &request.to_string()).is_err());
            assert_eq!(std::fs::read(&output).unwrap(), b"preserved");
        }
        for field in ["aead", "encryption_scope"] {
            let mut request = json!({"base": base, "overlay": overlay, "destination": output});
            request[field] = json!(true);
            assert!(
                execute_json("save_overlay_archive", &request.to_string())
                    .unwrap_err()
                    .contains(field)
            );
            assert_eq!(std::fs::read(&output).unwrap(), b"preserved");
        }
        execute_json(
            "save_overlay_archive",
            &json!({"base": base, "overlay": overlay,
            "destination": output, "password": "output-secret", "passwords": {"00000002": "secret"},
            "aead": "chacha20-poly1305",
            "encryption_scope": "header"})
            .to_string(),
        )
        .unwrap();
        let files: Value = serde_json::from_str(
            &execute_json(
                "extract_archive_to_memory",
                &json!({"archive": output, "password": "output-secret"}).to_string(),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(files, json!({"moved": [100, 97, 116, 97]}));
    }

    #[test]
    fn typed_rename_entries_supports_binary_passwords_and_validates_inputs() {
        use super::{
            CArchiveRename, CBytes, CCommitPassword, czarlib_rename_archive_entries,
            czarlib_string_free,
        };
        use std::ffi::CString;
        let directory = tempfile::tempdir().unwrap();
        let input = directory.path().join("input");
        let archive = directory.path().join("archive.zar");
        std::fs::write(&input, b"data").unwrap();
        execute_json(
            "create_archive",
            &json!({"archive": archive, "paths": [input]}).to_string(),
        )
        .unwrap();
        let archive_c = CString::new(archive.to_str().unwrap()).unwrap();
        let from = CString::new("input").unwrap();
        let to = CString::new("moved").unwrap();
        let renames = [CArchiveRename {
            from: from.as_ptr(),
            to: to.as_ptr(),
        }];
        let secret = [0, 0xff, 42];
        let password = CBytes {
            data: secret.as_ptr(),
            length: secret.len(),
        };
        let mut error = std::ptr::null_mut();
        let call = |pairs: *const CArchiveRename,
                    count: usize,
                    password: *const CBytes,
                    passwords: *const CCommitPassword,
                    password_count: usize,
                    error: &mut *mut std::ffi::c_char| unsafe {
            czarlib_rename_archive_entries(
                archive_c.as_ptr(),
                pairs,
                count,
                std::ptr::null(),
                password,
                passwords,
                password_count,
                std::ptr::null(),
                std::ptr::null(),
                error,
            )
        };
        assert_eq!(
            call(
                std::ptr::null(),
                1,
                std::ptr::null(),
                std::ptr::null(),
                0,
                &mut error
            ),
            2
        );
        assert!(error.is_null());
        assert_eq!(
            call(
                std::ptr::null(),
                0,
                std::ptr::null(),
                std::ptr::null(),
                0,
                &mut error
            ),
            1
        );
        assert!(!error.is_null());
        unsafe { czarlib_string_free(error) };
        let id = CString::new("00000001").unwrap();
        let passwords = [
            CCommitPassword {
                commit: id.as_ptr(),
                password: CBytes {
                    data: secret.as_ptr(),
                    length: secret.len(),
                },
            },
            CCommitPassword {
                commit: id.as_ptr(),
                password: CBytes {
                    data: secret.as_ptr(),
                    length: secret.len(),
                },
            },
        ];
        let before = std::fs::read(&archive).unwrap();
        assert_eq!(
            call(
                renames.as_ptr(),
                1,
                &password,
                passwords.as_ptr(),
                2,
                &mut error
            ),
            1
        );
        unsafe { czarlib_string_free(error) };
        assert_eq!(std::fs::read(&archive).unwrap(), before);
        assert_eq!(
            call(
                renames.as_ptr(),
                1,
                &password,
                std::ptr::null(),
                0,
                &mut error
            ),
            0
        );
        assert!(error.is_null());
        let result = zarlib::operations::extract_archive_to_memory(
            archive.to_str().unwrap(),
            None,
            Some(&secret),
            None,
            0,
        )
        .unwrap();
        assert_eq!(result.get("moved").unwrap(), b"data");
        assert!(!result.contains_key("input"));
    }

    #[test]
    fn typed_rename_entries_supports_overlay() {
        use super::{CArchiveRename, czarlib_rename_archive_entries};
        use std::ffi::CString;
        let directory = tempfile::tempdir().unwrap();
        let input = directory.path().join("input");
        let base = directory.path().join("base.zar");
        let overlay = directory.path().join("overlay.zar");
        let saved = directory.path().join("saved.zar");
        std::fs::write(&input, b"data").unwrap();
        execute_json(
            "create_archive",
            &json!({"archive": base, "paths": [input]}).to_string(),
        )
        .unwrap();
        zarlib::operations::create_overlay_archive(&base, &overlay).unwrap();
        let base_c = CString::new(base.to_str().unwrap()).unwrap();
        let overlay_c = CString::new(overlay.to_str().unwrap()).unwrap();
        let from = CString::new("input").unwrap();
        let to = CString::new("moved").unwrap();
        let rename = CArchiveRename {
            from: from.as_ptr(),
            to: to.as_ptr(),
        };
        let mut error = std::ptr::null_mut();
        assert_eq!(
            unsafe {
                czarlib_rename_archive_entries(
                    overlay_c.as_ptr(),
                    &rename,
                    1,
                    base_c.as_ptr(),
                    std::ptr::null(),
                    std::ptr::null(),
                    0,
                    std::ptr::null(),
                    std::ptr::null(),
                    &mut error,
                )
            },
            0
        );
        assert!(error.is_null());
        zarlib::operations::save_overlay_archive(
            &base,
            &overlay,
            &saved,
            zarlib::operations::EncodingOptions::default(),
            &zarlib::operations::PasswordSet::default(),
            None,
        )
        .unwrap();
        let extracted: Value = serde_json::from_str(
            &execute_json(
                "extract_archive_to_memory",
                &json!({"archive": saved}).to_string(),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(extracted, json!({"moved": [100, 97, 116, 97]}));
    }

    #[test]
    fn rename_entries_json_validates_and_preserves_history() {
        let directory = tempfile::tempdir().unwrap();
        let first = directory.path().join("first");
        let second = directory.path().join("second");
        let archive = directory.path().join("archive.zar");
        std::fs::write(&first, b"one").unwrap();
        std::fs::write(&second, b"two").unwrap();
        execute_json(
            "create_archive",
            &json!({"archive": archive, "paths": [first, second]}).to_string(),
        )
        .unwrap();
        let before = std::fs::read(&archive).unwrap();
        for renames in [
            json!([]),
            json!([{"from": "../first", "to": "new"}]),
            json!([{"from": "first", "to": "/new"}]),
            json!([{"from": "first", "to": 1}]),
            json!([{"from": "first", "to": "second"}]),
            json!([{"from": "missing", "to": "new"}]),
        ] {
            assert!(
                execute_json(
                    "rename_archive_entries",
                    &json!({"archive": archive, "renames": renames}).to_string()
                )
                .is_err()
            );
            assert_eq!(std::fs::read(&archive).unwrap(), before);
        }
        assert!(
            execute_json(
                "rename_archive_entries",
                &json!({"archive": archive, "renames": [{"from": "first", "to": "new"}], "aead": true}).to_string()
            )
            .is_err()
        );
        execute_json(
            "rename_archive_entries",
            &json!({"archive": archive, "renames": [
                {"from": "first", "to": "new-first"},
                {"from": "second", "to": "new-second"}
            ]})
            .to_string(),
        )
        .unwrap();
        let read = |request: Value| -> Value {
            serde_json::from_str(
                &execute_json("extract_archive_to_memory", &request.to_string()).unwrap(),
            )
            .unwrap()
        };
        assert_eq!(
            read(json!({"archive": archive})),
            json!({"new-first": [111, 110, 101], "new-second": [116, 119, 111]})
        );
        assert_eq!(
            read(json!({"archive": archive, "to": "00000001"})),
            json!({"first": [111, 110, 101], "second": [116, 119, 111]})
        );
    }

    #[test]
    fn rename_entries_json_encrypted_history_and_new_commit() {
        let directory = tempfile::tempdir().unwrap();
        let input = directory.path().join("input");
        let archive = directory.path().join("archive.zar");
        std::fs::write(&input, b"data").unwrap();
        execute_json(
            "create_archive",
            &json!({"archive": archive, "paths": [input], "password": "old"}).to_string(),
        )
        .unwrap();
        let before = std::fs::read(&archive).unwrap();
        let rename = json!({
            "archive": archive, "renames": [{"from": "input", "to": "moved"}],
            "password": "new", "passwords": {"00000001": "old"},
            "aead": "chacha20-poly1305", "encryption_scope": "header-and-data"
        });
        assert!(
            execute_json(
                "rename_archive_entries",
                &json!({"archive": archive, "renames": [{"from": "input", "to": "moved"}], "password": "wrong"}).to_string()
            )
            .is_err()
        );
        assert_eq!(std::fs::read(&archive).unwrap(), before);
        execute_json("rename_archive_entries", &rename.to_string()).unwrap();
        let extracted: Value = serde_json::from_str(
            &execute_json(
                "extract_archive_to_memory",
                &json!({"archive": archive, "password": "new", "passwords": {"00000001": "old"}})
                    .to_string(),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(extracted, json!({"moved": [100, 97, 116, 97]}));
    }

    #[test]
    fn rename_entries_json_overlay_uses_base_state() {
        let directory = tempfile::tempdir().unwrap();
        let input = directory.path().join("input");
        let base = directory.path().join("base.zar");
        let overlay = directory.path().join("overlay.zar");
        let saved = directory.path().join("saved.zar");
        std::fs::write(&input, b"data").unwrap();
        execute_json(
            "create_archive",
            &json!({"archive": base, "paths": [input]}).to_string(),
        )
        .unwrap();
        zarlib::operations::create_overlay_archive(&base, &overlay).unwrap();
        execute_json(
            "rename_archive_entries",
            &json!({"archive": overlay, "base": base, "renames": [{"from": "input", "to": "moved"}]}).to_string(),
        )
        .unwrap();
        zarlib::operations::save_overlay_archive(
            &base,
            &overlay,
            &saved,
            zarlib::operations::EncodingOptions::default(),
            &zarlib::operations::PasswordSet::default(),
            None,
        )
        .unwrap();
        let extracted: Value = serde_json::from_str(
            &execute_json(
                "extract_archive_to_memory",
                &json!({"archive": saved}).to_string(),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(extracted, json!({"moved": [100, 97, 116, 97]}));
    }

    #[test]
    fn typed_commit_removal_accepts_binary_passwords_and_checks_duplicates() {
        use super::{CBytes, CCommitPassword, czarlib_remove_archive_commits, czarlib_string_free};
        use std::ffi::CString;
        use zarlib::operations::{CommitRangeOptions, PasswordSet, encrypt_archive_commits};
        let directory = tempfile::tempdir().unwrap();
        let first = directory.path().join("first");
        let second = directory.path().join("second");
        let archive = directory.path().join("source.zar");
        let output = directory.path().join("output.zar");
        std::fs::write(&first, b"first").unwrap();
        std::fs::write(&second, b"second").unwrap();
        execute_json(
            "create_archive",
            &json!({"archive": archive, "paths": [first]}).to_string(),
        )
        .unwrap();
        execute_json(
            "add_archive",
            &json!({"archive": archive, "paths": [second]}).to_string(),
        )
        .unwrap();
        let secret = [0, 0xff, 42];
        encrypt_archive_commits(
            archive.to_str().unwrap(),
            CommitRangeOptions {
                from_id: "00000002",
                to_id: "00000002",
                output: None,
                passwords: &PasswordSet::default(),
                strict: true,
            },
            &secret,
            zarlib::ContentAead::Aes256Gcm,
            zarlib::EncryptionScope::HeaderAndData,
        )
        .unwrap();
        let archive = CString::new(archive.to_str().unwrap()).unwrap();
        let output = CString::new(output.to_str().unwrap()).unwrap();
        let first_id = CString::new("00000001").unwrap();
        let second_id = CString::new("00000002").unwrap();
        let selected = [first_id.as_ptr()];
        let mut validated = -1;
        let mut error = std::ptr::null_mut();
        let call = |entries: &[CCommitPassword],
                    validated: &mut i32,
                    error: &mut *mut std::ffi::c_char| unsafe {
            czarlib_remove_archive_commits(
                archive.as_ptr(),
                selected.as_ptr(),
                selected.len(),
                output.as_ptr(),
                std::ptr::null(),
                entries.as_ptr(),
                entries.len(),
                validated,
                error,
            )
        };
        assert_eq!(call(&[], &mut validated, &mut error), 1);
        assert_eq!(validated, 0);
        assert!(!error.is_null());
        unsafe { czarlib_string_free(error) };
        let entries = [CCommitPassword {
            commit: second_id.as_ptr(),
            password: CBytes {
                data: secret.as_ptr(),
                length: secret.len(),
            },
        }];
        assert_eq!(call(&entries, &mut validated, &mut error), 0);
        assert_eq!(validated, 1);
        assert!(error.is_null());
        let duplicate = [
            CCommitPassword {
                commit: second_id.as_ptr(),
                password: CBytes {
                    data: secret.as_ptr(),
                    length: secret.len(),
                },
            },
            CCommitPassword {
                commit: second_id.as_ptr(),
                password: CBytes {
                    data: secret.as_ptr(),
                    length: secret.len(),
                },
            },
        ];
        assert_eq!(call(&duplicate, &mut validated, &mut error), 1);
        assert_eq!(validated, 0);
        assert!(!error.is_null());
        unsafe { czarlib_string_free(error) };
    }

    #[test]
    fn commit_details_json_create_update_and_remove() {
        let directory = tempfile::tempdir().unwrap();
        let input = directory.path().join("input");
        let archive = directory.path().join("archive.zar");
        std::fs::write(&input, b"data").unwrap();
        let create = serde_json::json!({"archive": archive, "paths": [input], "commit_name": "first", "commit_description": "initial"});
        execute_json("create_archive", &create.to_string()).unwrap();
        let update = serde_json::json!({"archive": archive, "commit": "00000001", "name": "new", "description": null});
        execute_json("update_commit_details", &update.to_string()).unwrap();
        let info = serde_json::json!({"archive": archive});
        let result: serde_json::Value =
            serde_json::from_str(&execute_json("info_archive", &info.to_string()).unwrap())
                .unwrap();
        assert_eq!(result[0]["name"], "new");
        assert!(result[0]["description"].is_null());
        assert!(
            execute_json(
                "update_commit_details",
                &serde_json::json!({"archive": archive, "commit": "00000001", "name": 1})
                    .to_string()
            )
            .is_err()
        );
    }

    #[test]
    fn diff_json_returns_directional_size_maps() {
        let directory = tempfile::tempdir().unwrap();
        let input = directory.path().join("input.txt");
        let archive = directory.path().join("archive.zar");
        std::fs::write(&input, b"old").unwrap();
        let request = serde_json::json!({"archive": archive, "paths": [input]});
        execute_json("create_archive", &request.to_string()).unwrap();
        std::fs::write(&input, b"newer").unwrap();
        execute_json("add_archive", &request.to_string()).unwrap();
        let request = serde_json::json!({
            "archive": archive, "start": "00000001", "end": "00000002"
        });
        let result: serde_json::Value =
            serde_json::from_str(&execute_json("diff_archive", &request.to_string()).unwrap())
                .unwrap();
        assert_eq!(
            result,
            serde_json::json!({
                "added": {}, "removed": {},
                "changed": {"input.txt": {"old_size": 3, "new_size": 5}}
            })
        );
        assert!(
            execute_json(
                "diff_archive",
                r#"{"archive":"missing","start":"bad","end":"bad"}"#
            )
            .is_err()
        );
    }

    #[test]
    fn commit_selection_json_lists_and_extracts_referenced_content() {
        let directory = tempfile::tempdir().unwrap();
        let first = directory.path().join("first");
        let second = directory.path().join("second");
        let archive = directory.path().join("archive.zar");
        std::fs::write(&first, b"same").unwrap();
        std::fs::write(&second, b"same").unwrap();
        execute_json(
            "create_archive",
            &json!({
                "archive": archive, "paths": [first], "commit_name": "first"
            })
            .to_string(),
        )
        .unwrap();
        execute_json(
            "add_archive",
            &json!({
                "archive": archive, "paths": [second], "commit_name": "backup_1"
            })
            .to_string(),
        )
        .unwrap();
        for request in [
            json!({"archive": archive, "from": "00000002", "to": "00000002"}),
            json!({"archive": archive, "commit_names": ["backup_*"]}),
        ] {
            let list: Value =
                serde_json::from_str(&execute_json("list_archive", &request.to_string()).unwrap())
                    .unwrap();
            assert_eq!(list.as_array().unwrap().len(), 1);
            assert_eq!(list[0]["path"], "second");
            let memory: Value = serde_json::from_str(
                &execute_json("extract_archive_to_memory", &request.to_string()).unwrap(),
            )
            .unwrap();
            assert_eq!(memory, json!({"second": [115, 97, 109, 101]}));
            let destination = directory.path().join(if request.get("from").is_some() {
                "range"
            } else {
                "names"
            });
            let mut disk_request = request;
            disk_request["destination"] = json!(destination);
            execute_json("extract_archive", &disk_request.to_string()).unwrap();
            assert_eq!(std::fs::read(destination.join("second")).unwrap(), b"same");
            assert!(!destination.join("first").exists());
        }
        assert!(
            execute_json(
                "list_archive",
                &json!({
                    "archive": archive, "commit_names": [4]
                })
                .to_string()
            )
            .is_err()
        );
    }

    #[test]
    fn grep_json_preserves_bytes_context_and_reports_invalid_arguments() {
        let directory = tempfile::tempdir().unwrap();
        let input = directory.path().join("input.txt");
        let archive = directory.path().join("archive.zar");
        std::fs::write(&input, b"before\n\xffmatch\nafter\n").unwrap();
        execute_json(
            "create_archive",
            &serde_json::json!({
                "archive": archive, "paths": [input]
            })
            .to_string(),
        )
        .unwrap();
        let request = serde_json::json!({
            "archive": archive, "file_filter": "*.txt", "pattern": "match",
            "before": 1, "after": 1
        });
        let result: serde_json::Value =
            serde_json::from_str(&execute_json("grep_archive", &request.to_string()).unwrap())
                .unwrap();
        assert_eq!(
            result,
            serde_json::json!([{
                "path": "input.txt",
                "lines": [
                    {"line_number": 1, "bytes": [98,101,102,111,114,101], "is_match": false},
                    {"line_number": 2, "bytes": [255,109,97,116,99,104], "is_match": true},
                    {"line_number": 3, "bytes": [97,102,116,101,114], "is_match": false}
                ]
            }])
        );
        let mut fancy = request.clone();
        fancy["pattern"] = serde_json::json!("(?<=mat)ch");
        let result: serde_json::Value =
            serde_json::from_str(&execute_json("grep_archive", &fancy.to_string()).unwrap())
                .unwrap();
        assert_eq!(result[0]["lines"][1]["is_match"], true);
        let mut bad = request;
        bad["before"] = serde_json::json!(-1);
        assert!(
            execute_json("grep_archive", &bad.to_string())
                .unwrap_err()
                .contains("before")
        );
        bad["before"] = serde_json::json!(0);
        bad["pattern"] = serde_json::json!("(");
        assert!(execute_json("grep_archive", &bad.to_string()).is_err());
    }

    #[test]
    fn grep_json_accepts_commit_passwords() {
        let directory = tempfile::tempdir().unwrap();
        let input = directory.path().join("input.txt");
        let archive = directory.path().join("encrypted.zar");
        std::fs::write(&input, b"secret").unwrap();
        execute_json(
            "create_archive",
            &serde_json::json!({
                "archive": archive, "paths": [input], "password": "secret"
            })
            .to_string(),
        )
        .unwrap();
        let mut request = serde_json::json!({
            "archive": archive, "file_filter": "*", "pattern": "secret"
        });
        assert!(execute_json("grep_archive", &request.to_string()).is_err());
        request["passwords"] = serde_json::json!({"00000001": "secret"});
        let result: serde_json::Value =
            serde_json::from_str(&execute_json("grep_archive", &request.to_string()).unwrap())
                .unwrap();
        assert_eq!(result[0]["lines"][0]["bytes"], serde_json::json!(b"secret"));
        request["passwords"] = serde_json::json!({"00000001": "wrong"});
        assert!(execute_json("grep_archive", &request.to_string()).is_err());
    }

    #[test]
    fn reports_cross_commit_references_and_info_counts() {
        let directory = tempfile::tempdir().unwrap();
        let first = directory.path().join("first.txt");
        let second = directory.path().join("second.txt");
        let archive = directory.path().join("archive.zar");
        std::fs::write(&first, b"the same content").unwrap();
        std::fs::write(&second, b"the same content").unwrap();
        for (operation, path) in [("create_archive", first), ("add_archive", second)] {
            execute_json(
                operation,
                &serde_json::json!({"archive": archive, "paths": [path]}).to_string(),
            )
            .unwrap();
        }
        let request = serde_json::json!({"archive": archive}).to_string();
        let references: serde_json::Value =
            serde_json::from_str(&execute_json("cross_commit_references", &request).unwrap())
                .unwrap();
        assert_eq!(references.as_array().unwrap().len(), 1);
        assert_eq!(references[0]["path"], "second.txt");
        let info: serde_json::Value =
            serde_json::from_str(&execute_json("info_archive", &request).unwrap()).unwrap();
        assert_eq!(info[1]["cross_commit_reference_count"], 1);
    }

    #[test]
    fn timestamp_options_and_renamed_key_are_checked() {
        let directory = tempfile::tempdir().unwrap();
        let first = directory.path().join("first.txt");
        let second = directory.path().join("second.txt");
        let archive = directory.path().join("timestamps.zar");
        std::fs::write(&first, b"first").unwrap();
        std::fs::write(&second, b"second").unwrap();
        for operation in ["create_archive", "add_archive"] {
            let request = serde_json::json!({
                "archive": archive,
                "paths": [first],
                "save_dates": false,
            });
            assert!(
                execute_json(operation, &request.to_string())
                    .unwrap_err()
                    .contains("save_modification_time")
            );
        }
        let created = std::fs::metadata(&first).unwrap().created().is_ok()
            && std::fs::metadata(&second).unwrap().created().is_ok();
        let accessed = std::fs::metadata(&first).unwrap().accessed().is_ok()
            && std::fs::metadata(&second).unwrap().accessed().is_ok();
        for (operation, path) in [("create_archive", first), ("add_archive", second)] {
            let request = serde_json::json!({
                "archive": archive,
                "paths": [path],
                "save_modification_time": true,
                "save_creation_time": created,
                "save_access_time": accessed,
            });
            execute_json(operation, &request.to_string()).unwrap();
        }
        let info = execute_json(
            "info_archive",
            &serde_json::json!({"archive": archive, "verbose": true}).to_string(),
        )
        .unwrap();
        let info: serde_json::Value = serde_json::from_str(&info).unwrap();
        for commit in info.as_array().unwrap() {
            assert_eq!(commit["details"]["entry_metadata"]["modification_times"], 1);
            assert_eq!(
                commit["details"]["entry_metadata"]["creation_times"],
                u64::from(created)
            );
            assert_eq!(
                commit["details"]["entry_metadata"]["access_times"],
                u64::from(accessed)
            );
        }
    }

    #[test]
    fn create_archive_json_imports_zip_paths() {
        let directory = tempfile::tempdir().unwrap();
        let zip_path = directory.path().join("source.zip");
        let archive_path = directory.path().join("converted.zar");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&zip_path).unwrap());
        zip.start_file(
            "inside/file.txt",
            zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated),
        )
        .unwrap();
        zip.write_all(b"from JSON").unwrap();
        zip.finish().unwrap();

        let response = execute_json(
            "create_archive",
            &serde_json::json!({
                "archive": archive_path,
                "paths": [zip_path],
            })
            .to_string(),
        )
        .unwrap();
        assert!(response.contains("\"block_size\""));

        let contents = execute_json(
            "extract_archive_to_memory",
            &serde_json::json!({ "archive": archive_path }).to_string(),
        )
        .unwrap();
        let contents: serde_json::Value = serde_json::from_str(&contents).unwrap();
        assert_eq!(contents["inside/file.txt"], serde_json::json!(b"from JSON"));
    }

    #[cfg(feature = "archive-export")]
    #[test]
    fn export_compression_method_parser_accepts_rar() {
        assert_eq!(
            crate::parse_export_compression_method("rar").unwrap(),
            zarlib::operations::ExportCompressionMethod::Rar
        );
    }

    #[test]
    fn export_json_and_encrypted_zip_import_round_trip() {
        let directory = tempfile::tempdir().unwrap();
        let input = directory.path().join("input.txt");
        let archive = directory.path().join("source.zar");
        let exported = directory.path().join("exported.zip");
        let imported = directory.path().join("imported.zar");
        std::fs::write(&input, b"export and import parity").unwrap();

        execute_json(
            "create_archive",
            &json!({"archive": archive, "paths": [input]}).to_string(),
        )
        .unwrap();
        execute_json(
            "export_archive",
            &json!({"archive": archive, "output": exported, "output_password": "zip-pass"})
                .to_string(),
        )
        .unwrap();

        let import_request = json!({
            "archive": imported,
            "paths": [exported],
            "input_passwords": {(exported.to_string_lossy().to_string()): "zip-pass"},
        });
        execute_json("create_archive", &import_request.to_string()).unwrap();
        let result: Value = serde_json::from_str(
            &execute_json(
                "extract_archive_to_memory",
                &json!({"archive": imported}).to_string(),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(result["input.txt"], json!(b"export and import parity"));
    }

    #[test]
    fn undo_archive_json_removes_tail_and_preserves_first_commit() {
        let directory = tempfile::tempdir().unwrap();
        let first = directory.path().join("first.txt");
        let second = directory.path().join("second.txt");
        let archive = directory.path().join("undo.zar");
        std::fs::write(&first, b"first").unwrap();
        std::fs::write(&second, b"second").unwrap();

        execute_json(
            "create_archive",
            &serde_json::json!({"archive": archive, "paths": [first]}).to_string(),
        )
        .unwrap();
        execute_json(
            "add_archive",
            &serde_json::json!({"archive": archive, "paths": [second]}).to_string(),
        )
        .unwrap();
        execute_json(
            "undo_archive",
            &serde_json::json!({"archive": archive, "commits": 1}).to_string(),
        )
        .unwrap();

        let report = execute_json(
            "check_archive",
            &serde_json::json!({"archive": archive}).to_string(),
        )
        .unwrap();
        assert!(report.contains("\"commits\":1"));
        let error = execute_json(
            "undo_archive",
            &serde_json::json!({"archive": archive, "commits": 1}).to_string(),
        )
        .unwrap_err();
        assert!(error.contains("first commit must be retained"));
    }

    #[test]
    fn remove_archive_commits_json_preserves_source_and_reports_replay() {
        let directory = tempfile::tempdir().unwrap();
        let first = directory.path().join("first.txt");
        let second = directory.path().join("second.txt");
        let archive = directory.path().join("source.zar");
        let output = directory.path().join("output.zar");
        std::fs::write(&first, b"first").unwrap();
        std::fs::write(&second, b"second").unwrap();
        execute_json(
            "create_archive",
            &serde_json::json!({"archive": archive, "paths": [first]}).to_string(),
        )
        .unwrap();
        execute_json(
            "add_archive",
            &serde_json::json!({"archive": archive, "paths": [second]}).to_string(),
        )
        .unwrap();
        let request = serde_json::json!({
            "archive": archive, "commits": ["00000002"], "output": output
        });
        let result: serde_json::Value = serde_json::from_str(
            &execute_json("remove_archive_commits", &request.to_string()).unwrap(),
        )
        .unwrap();
        assert_eq!(result["replay_validated"], true);
        for (path, expected) in [(&archive, 2), (&output, 1)] {
            let report: serde_json::Value = serde_json::from_str(
                &execute_json(
                    "check_archive",
                    &serde_json::json!({"archive": path}).to_string(),
                )
                .unwrap(),
            )
            .unwrap();
            assert_eq!(report["commits"], expected);
        }
        assert!(
            execute_json(
                "remove_archive_commits",
                &serde_json::json!({"archive": archive, "commits": ["bad"]}).to_string()
            )
            .is_err()
        );
    }

    #[test]
    fn transforms_commit_with_a_different_password_outside_the_range() {
        let directory = tempfile::tempdir().unwrap();
        let input = directory.path().join("input.txt");
        let archive = directory.path().join("source.zar");
        let output = directory.path().join("transformed.zar");
        std::fs::write(&input, b"alpha contents").unwrap();
        execute_json(
            "create_archive",
            &serde_json::json!({
                "archive": archive, "paths": [input], "password": "secret",
                "aead": "chacha20-poly1305", "block_size": 65536,
            })
            .to_string(),
        )
        .unwrap();
        execute_json(
            "add_archive",
            &serde_json::json!({
                "archive": archive, "paths": [input], "password": "second-secret",
                "passwords": {"00000001": "secret"}, "encryption_scope": "data",
                "aead": "aes-256-gcm", "block_size": 65536,
            })
            .to_string(),
        )
        .unwrap();
        execute_json(
            "encrypt_archive_commits",
            &serde_json::json!({
                "archive": archive, "from_id": "00000001", "to_id": "00000001",
                "output": output, "new_password": "transformed-secret",
                "passwords": {"00000001": "secret", "00000002": "second-secret"},
                "aead": "chacha20-poly1305",
                "encryption_scope": "header-and-data", "strict": true,
            })
            .to_string(),
        )
        .unwrap();
        execute_json(
            "check_archive",
            &serde_json::json!({
                "archive": output,
                "passwords": {"00000001": "transformed-secret", "00000002": "second-secret"},
            })
            .to_string(),
        )
        .unwrap();
        execute_json(
            "decrypt_archive_commits",
            &serde_json::json!({
                "archive": output, "from_id": "00000001", "to_id": "00000001",
                "passwords": {"00000001": "transformed-secret", "00000002": "second-secret"},
                "strict": true,
            })
            .to_string(),
        )
        .unwrap();
        execute_json(
            "check_archive",
            &serde_json::json!({"archive": output, "password": "second-secret"}).to_string(),
        )
        .unwrap();
    }

    #[test]
    fn encrypt_and_decrypt_archive_commits_json_round_trip() {
        let directory = tempfile::tempdir().unwrap();
        let first = directory.path().join("first.txt");
        let second = directory.path().join("second.txt");
        let archive = directory.path().join("source.zar");
        let output = directory.path().join("encrypted.zar");
        std::fs::write(&first, b"first").unwrap();
        std::fs::write(&second, b"second").unwrap();

        execute_json(
            "create_archive",
            &serde_json::json!({"archive": archive, "paths": [first]}).to_string(),
        )
        .unwrap();
        execute_json(
            "add_archive",
            &serde_json::json!({"archive": archive, "paths": [second]}).to_string(),
        )
        .unwrap();
        execute_json(
            "encrypt_archive_commits",
            &serde_json::json!({
                "archive": archive,
                "from_id": "00000002",
                "to_id": "00000002",
                "output": output,
                "new_password": "current password",
                "aead": "chacha20-poly1305",
                "encryption_scope": "header-and-data",
                "strict": true,
            })
            .to_string(),
        )
        .unwrap();
        let info: serde_json::Value = serde_json::from_str(
            &execute_json(
                "info_archive",
                &serde_json::json!({"archive": output}).to_string(),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(info[1]["header_encrypted"], true);
        assert_eq!(info[1]["data_encrypted"], true);

        execute_json(
            "decrypt_archive_commits",
            &serde_json::json!({
                "archive": output,
                "from_id": "00000002",
                "to_id": "00000002",
                "password": "current password",
                "strict": true,
            })
            .to_string(),
        )
        .unwrap();
        let info: serde_json::Value = serde_json::from_str(
            &execute_json(
                "info_archive",
                &serde_json::json!({"archive": output}).to_string(),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(info[1]["header_encrypted"], false);
        assert_eq!(info[1]["data_encrypted"], false);
    }
}
