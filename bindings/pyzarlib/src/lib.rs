use pyo3::exceptions::{PyRuntimeError, PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyBytes, PyDict, PyFloat, PyList, PyModule};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Mutex;
use zarlib::operations::{
    self, AddInputOptions, CheckReport, CollisionPolicy, CommitInfo, CreateFilterOptions,
    CreateInputOptions, EncodingOptions, ExistingPolicy, ExtractedKind, ExtractionOptions,
    FilterSet, Progress,
};
use zarlib::{ArchivePath, ContentAead, DeviceKind, EncryptionScope, MetadataType, Toc, TocEntry};
use zeroize::Zeroizing;

mod stream;

#[cfg(all(
    feature = "mimalloc",
    not(all(target_os = "linux", target_arch = "aarch64"))
))]
#[global_allocator]
static GLOBAL_ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

struct PythonProgress {
    event: Option<Py<PyAny>>,
    cancelled: Option<Py<PyAny>>,
    confirm: Option<Py<PyAny>>,
    error: Mutex<Option<PyErr>>,
}

impl PythonProgress {
    fn new(
        py: Python<'_>,
        event: Option<Py<PyAny>>,
        cancelled: Option<Py<PyAny>>,
        confirm: Option<Py<PyAny>>,
    ) -> PyResult<Option<Self>> {
        for callback in [&event, &cancelled, &confirm].into_iter().flatten() {
            if !callback.bind(py).is_callable() {
                return Err(PyTypeError::new_err("control callbacks must be callable"));
            }
        }
        if event.is_none() && cancelled.is_none() && confirm.is_none() {
            Ok(None)
        } else {
            Ok(Some(Self {
                event,
                cancelled,
                confirm,
                error: Mutex::new(None),
            }))
        }
    }

    fn call<T>(
        &self,
        callback: &Py<PyAny>,
        f: impl FnOnce(Python<'_>, &Bound<'_, PyAny>) -> PyResult<T>,
    ) -> Option<T> {
        if self
            .error
            .lock()
            .expect("callback error lock poisoned")
            .is_some()
        {
            return None;
        }
        Python::attach(|py| match f(py, callback.bind(py)) {
            Ok(value) => Some(value),
            Err(error) => {
                let mut first = self.error.lock().expect("callback error lock poisoned");
                if first.is_none() {
                    *first = Some(error);
                }
                None
            }
        })
    }

    fn emit(&self, kind: &str, message: &str, value: u64) {
        if let Some(callback) = &self.event {
            self.call(callback, |_, callback| {
                callback.call1((kind, message, value))?;
                Ok(())
            });
        }
    }

    fn summary(&self, kind: &str, summary: &operations::InputSummary) {
        self.emit(
            kind,
            &format!(
                concat!(
                    "{{\"files\":{},\"empty_files\":{},\"tiny_files\":{},",
                    "\"small_files\":{},\"big_files\":{},\"directories\":{},",
                    "\"symlinks\":{},\"named_pipes\":{},\"devices\":{},",
                    "\"other_special\":{},\"total_bytes\":{}}}"
                ),
                summary.files,
                summary.empty_files,
                summary.tiny_files,
                summary.small_files,
                summary.big_files,
                summary.directories,
                summary.symlinks,
                summary.named_pipes,
                summary.devices,
                summary.other_special,
                summary.total_bytes,
            ),
            0,
        );
    }
}

impl Progress for PythonProgress {
    fn message(&self, message: &str) {
        self.emit("message", message, 0);
    }
    fn advance(&self, amount: u64) {
        self.emit("advance", "", amount);
    }
    fn set_total(&self, total: u64) {
        self.emit("total", "", total);
    }
    fn start_phase(&self, message: &str, total: u64) {
        self.emit("start_phase", message, total);
    }
    fn reset_phase(&self, message: &str, total: u64) {
        self.emit("reset_phase", message, total);
    }
    fn add_summary(&self, summary: &operations::InputSummary) {
        self.summary("input_summary", summary);
    }
    fn extract_summary(&self, summary: &operations::InputSummary) {
        self.summary("extraction_summary", summary);
    }
    fn warning(&self, message: &str) {
        self.emit("warning", message, 0);
    }
    fn is_cancelled(&self) -> bool {
        if self
            .error
            .lock()
            .expect("callback error lock poisoned")
            .is_some()
        {
            return true;
        }
        self.cancelled.as_ref().is_some_and(|callback| {
            self.call(callback, |_, callback| {
                let result = callback.call0()?;
                if !result.is_instance_of::<PyBool>() {
                    return Err(PyTypeError::new_err("is_cancelled must return a bool"));
                }
                result.extract::<bool>()
            })
            .unwrap_or(true)
        })
    }
    fn is_interactive(&self) -> bool {
        self.confirm.is_some()
    }
    fn confirm_overwrite(
        &self,
        prompt: &str,
    ) -> Result<operations::OverwriteDecision, Box<dyn std::error::Error>> {
        let callback = self
            .confirm
            .as_ref()
            .ok_or("interactive confirmation is unavailable")?;
        self.call(callback, |_, callback| {
            let result = callback.call1((prompt,))?.extract::<String>()?;
            match result.as_str() {
                "yes" => Ok(operations::OverwriteDecision::Yes),
                "no" => Ok(operations::OverwriteDecision::No),
                "always" => Ok(operations::OverwriteDecision::Always),
                "never" => Ok(operations::OverwriteDecision::Never),
                _ => Err(PyValueError::new_err(
                    "overwrite callback must return yes, no, always, or never",
                )),
            }
        })
        .ok_or_else(|| "Python overwrite callback failed".into())
    }
}

fn finish_control<T>(control: &Option<PythonProgress>, result: Result<T, String>) -> PyResult<T> {
    if let Some(control) = control
        && let Some(error) = control
            .error
            .lock()
            .expect("callback error lock poisoned")
            .take()
    {
        return Err(error);
    }
    result.map_err(runtime_error)
}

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

fn runtime_error(error: impl std::fmt::Display) -> PyErr {
    PyRuntimeError::new_err(error.to_string())
}

fn value_error(error: impl std::fmt::Display) -> PyErr {
    PyValueError::new_err(error.to_string())
}

fn archive_string(path: PathBuf) -> PyResult<String> {
    path.into_os_string()
        .into_string()
        .map_err(|_| value_error("archive path is not valid UTF-8"))
}

fn encoding_options(block_size: usize, compression_level: i32) -> PyResult<EncodingOptions> {
    if block_size != 0 && !(64 * 1024..=32 * 1024 * 1024).contains(&block_size) {
        return Err(value_error(
            "block_size must be 0 (automatic) or between 64 KiB and 32 MiB",
        ));
    }
    if !(-7..=22).contains(&compression_level) {
        return Err(value_error("compression_level must be between -7 and 22"));
    }
    Ok(EncodingOptions {
        block_size,
        compression_level,
    })
}

fn filters(
    include_files: Option<Vec<String>>,
    exclude_files: Option<Vec<String>>,
    include_folders: Option<Vec<String>>,
    exclude_folders: Option<Vec<String>>,
) -> PyResult<FilterSet> {
    FilterSet::from_patterns(
        &include_files.unwrap_or_default(),
        &exclude_files.unwrap_or_default(),
        &include_folders.unwrap_or_default(),
        &exclude_folders.unwrap_or_default(),
        &[] as &[PathBuf],
    )
    .map_err(value_error)
}

fn collision_policy(policy: &str) -> PyResult<CollisionPolicy> {
    match policy {
        "error" => Ok(CollisionPolicy::Error),
        "latest" => Ok(CollisionPolicy::Latest),
        "first" => Ok(CollisionPolicy::First),
        "rename" => Ok(CollisionPolicy::Rename),
        "ask" => Ok(CollisionPolicy::Ask),
        _ => Err(value_error(
            "collision must be one of: error, latest, first, rename, ask",
        )),
    }
}

fn existing_policy(policy: &str) -> PyResult<ExistingPolicy> {
    match policy {
        "overwrite" => Ok(ExistingPolicy::Overwrite),
        "skip" => Ok(ExistingPolicy::Skip),
        "error" => Ok(ExistingPolicy::Error),
        "ask" => Ok(ExistingPolicy::Ask),
        _ => Err(value_error(
            "existing must be one of: overwrite, skip, error, ask",
        )),
    }
}

fn content_aead(algorithm: &str) -> PyResult<ContentAead> {
    match algorithm {
        "aes-256-gcm" => Ok(ContentAead::Aes256Gcm),
        "chacha20-poly1305" => Ok(ContentAead::ChaCha20Poly1305),
        _ => Err(value_error(
            "aead must be 'aes-256-gcm' or 'chacha20-poly1305'",
        )),
    }
}

fn parse_encryption_scope(scope: &str) -> PyResult<EncryptionScope> {
    match scope {
        "data" => Ok(EncryptionScope::Data),
        "header" => Ok(EncryptionScope::Header),
        "header-and-data" => Ok(EncryptionScope::HeaderAndData),
        _ => Err(value_error(
            "encryption_scope must be 'data', 'header', or 'header-and-data'",
        )),
    }
}

fn password_set(
    default: Option<Vec<u8>>,
    passwords: Option<HashMap<String, Vec<u8>>>,
) -> PyResult<operations::PasswordSet> {
    let mut result = operations::PasswordSet::new(default);
    for (id, password) in passwords.unwrap_or_default() {
        let id =
            operations::parse_commit_id(&id).map_err(|error| value_error(error.to_string()))?;
        result.insert_for_commit(id, password);
    }
    Ok(result)
}

fn input_archive_passwords(
    passwords: Option<HashMap<String, Vec<u8>>>,
) -> operations::InputArchivePasswords {
    let mut result = operations::InputArchivePasswords::default();
    for (path, password) in passwords.unwrap_or_default() {
        let password = Zeroizing::new(password);
        result.insert(PathBuf::from(path), password.as_slice());
    }
    result
}

fn commit_id(id: &[u8; 4]) -> String {
    format!("{:08x}", u32::from_le_bytes(*id))
}

#[pyfunction]
#[pyo3(signature = (
    archive,
    paths,
    *,
    strict = false,
    overwrite = false,
    save_metadata = false,
    save_modification_time = false,
    save_creation_time = false,
    save_access_time = false,
    save_user = false,
    include_special_files = false,
    verbose = false,
    block_size = 8388608,
    compression_level = 3,
    password = None,
    include_files = None,
    exclude_files = None,
    include_folders = None,
    exclude_folders = None,
    aead = "aes-256-gcm",
    encryption_scope = "header-and-data",
    commit_name = None,
    commit_description = None,
    input_passwords = None,
    on_progress = None,
    is_cancelled = None
))]
#[allow(clippy::too_many_arguments)]
fn create_archive<'py>(
    py: Python<'py>,
    archive: PathBuf,
    paths: Vec<PathBuf>,
    strict: bool,
    overwrite: bool,
    save_metadata: bool,
    save_modification_time: bool,
    save_creation_time: bool,
    save_access_time: bool,
    save_user: bool,
    include_special_files: bool,
    verbose: bool,
    block_size: usize,
    compression_level: i32,
    password: Option<Vec<u8>>,
    include_files: Option<Vec<String>>,
    exclude_files: Option<Vec<String>>,
    include_folders: Option<Vec<String>>,
    exclude_folders: Option<Vec<String>>,
    aead: &str,
    encryption_scope: &str,
    commit_name: Option<String>,
    commit_description: Option<String>,
    input_passwords: Option<HashMap<String, Vec<u8>>>,
    on_progress: Option<Py<PyAny>>,
    is_cancelled: Option<Py<PyAny>>,
) -> PyResult<Bound<'py, PyDict>> {
    let archive = archive_string(archive)?;
    let options = encoding_options(block_size, compression_level)?;
    let filters = filters(
        include_files,
        exclude_files,
        include_folders,
        exclude_folders,
    )?;
    let aead = content_aead(aead)?;
    let encryption_scope = parse_encryption_scope(encryption_scope)?;
    let input_passwords = input_archive_passwords(input_passwords);
    let control = PythonProgress::new(py, on_progress, is_cancelled, None)?;
    let report = finish_control(
        &control,
        py.detach(|| {
            operations::create_archive_with_commit_details_and_input_passwords(
                &archive,
                &paths,
                strict,
                options,
                password
                    .as_deref()
                    .map(|password| (password, aead, encryption_scope)),
                control.as_ref().map(|value| value as &dyn Progress),
                CreateFilterOptions {
                    input: CreateInputOptions {
                        save_metadata,
                        save_modification_time,
                        save_creation_time,
                        save_access_time,
                        save_user,
                        include_special_files,
                        overwrite_existing: overwrite,
                        verbose,
                    },
                    filters: &filters,
                },
                operations::CommitDetails {
                    name: commit_name.as_deref(),
                    description: commit_description.as_deref(),
                },
                &input_passwords,
            )
            .map_err(|error| error.to_string())
        }),
    )?;
    let result = PyDict::new(py);
    result.set_item("block_size", report.block_size)?;
    result.set_item("warnings", report.warnings)?;
    result.set_item(
        "aead",
        match aead {
            ContentAead::Aes256Gcm => "aes-256-gcm",
            ContentAead::ChaCha20Poly1305 => "chacha20-poly1305",
        },
    )?;
    Ok(result)
}

#[pyfunction]
#[pyo3(signature = (
    archive,
    paths,
    *,
    strict = false,
    save_metadata = false,
    save_modification_time = false,
    save_creation_time = false,
    save_access_time = false,
    save_user = false,
    include_special_files = false,
    verbose = false,
    block_size = 8388608,
    compression_level = 3,
    include_files = None,
    exclude_files = None,
    include_folders = None,
    exclude_folders = None,
    password = None,
    aead = "aes-256-gcm",
    encryption_scope = "header-and-data",
    passwords = None,
    input_passwords = None,
    commit_name = None,
    commit_description = None,
    base = None,
    folder = None,
    on_progress = None,
    is_cancelled = None
))]
#[allow(clippy::too_many_arguments)]
fn add_archive<'py>(
    py: Python<'py>,
    archive: PathBuf,
    paths: Vec<PathBuf>,
    strict: bool,
    save_metadata: bool,
    save_modification_time: bool,
    save_creation_time: bool,
    save_access_time: bool,
    save_user: bool,
    include_special_files: bool,
    verbose: bool,
    block_size: usize,
    compression_level: i32,
    include_files: Option<Vec<String>>,
    exclude_files: Option<Vec<String>>,
    include_folders: Option<Vec<String>>,
    exclude_folders: Option<Vec<String>>,
    password: Option<Vec<u8>>,
    aead: &str,
    encryption_scope: &str,
    passwords: Option<HashMap<String, Vec<u8>>>,
    input_passwords: Option<HashMap<String, Vec<u8>>>,
    commit_name: Option<String>,
    commit_description: Option<String>,
    base: Option<PathBuf>,
    folder: Option<String>,
    on_progress: Option<Py<PyAny>>,
    is_cancelled: Option<Py<PyAny>>,
) -> PyResult<Bound<'py, PyDict>> {
    let archive = archive_string(archive)?;
    let base = base.map(archive_string).transpose()?;
    let folder = folder
        .map(ArchivePath::new)
        .transpose()
        .map_err(value_error)?;
    if base.is_none() && folder.is_some() {
        return Err(value_error("folder requires an overlay base"));
    }
    let options = encoding_options(block_size, compression_level)?;
    let filters = filters(
        include_files,
        exclude_files,
        include_folders,
        exclude_folders,
    )?;
    let aead = content_aead(aead)?;
    let scope = parse_encryption_scope(encryption_scope)?;
    let passwords = password_set(password.clone(), passwords)?;
    let input_passwords = input_archive_passwords(input_passwords);
    let encryption = password.as_deref().map(|password| (password, aead, scope));
    let control = PythonProgress::new(py, on_progress, is_cancelled, None)?;
    let warnings = WarningCollector::new(control.as_ref().map(|value| value as &dyn Progress));
    finish_control(
        &control,
        py.detach(|| {
            let input_options = AddInputOptions {
                save_metadata,
                save_modification_time,
                save_creation_time,
                save_access_time,
                save_user,
                include_special_files,
                strict,
                verbose,
            };
            let details = operations::CommitDetails {
                name: commit_name.as_deref(),
                description: commit_description.as_deref(),
            };
            if let Some(base) = &base {
                operations::add_overlay_with_commit_details_and_input_passwords(
                    base,
                    &archive,
                    &paths,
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
                    &archive,
                    &paths,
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
            .map_err(|error| error.to_string())
        }),
    )?;
    let result = PyDict::new(py);
    result.set_item("warnings", warnings.take())?;
    Ok(result)
}

#[pyfunction]
#[pyo3(signature = (
    archive, output, *, to = None, compression_level = 6, compression_method = None,
    seven_zip_filter = None, output_password = None, passwords = None, overwrite = false,
    on_progress = None, is_cancelled = None
))]
#[allow(clippy::too_many_arguments)]
fn export_archive(
    py: Python<'_>,
    archive: PathBuf,
    output: PathBuf,
    to: Option<String>,
    compression_level: u8,
    compression_method: Option<&str>,
    seven_zip_filter: Option<&str>,
    output_password: Option<String>,
    passwords: Option<HashMap<String, Vec<u8>>>,
    overwrite: bool,
    on_progress: Option<Py<PyAny>>,
    is_cancelled: Option<Py<PyAny>>,
) -> PyResult<()> {
    if compression_level > 9 {
        return Err(value_error("compression_level must be between 0 and 9"));
    }
    let compression_method = compression_method
        .map(parse_export_compression_method)
        .transpose()?;
    let seven_zip_filter = seven_zip_filter.map(parse_seven_zip_filter).transpose()?;
    let archive = archive_string(archive)?;
    let passwords = password_set(None, passwords)?;
    let output_password = output_password.map(Zeroizing::new);
    let control = PythonProgress::new(py, on_progress, is_cancelled, None)?;
    finish_control(
        &control,
        py.detach(|| {
            operations::export_archive_with_progress(
                &archive,
                &output,
                operations::ExportOptions {
                    to: to.as_deref(),
                    compression_level,
                    compression_method,
                    seven_zip_filter,
                    password: output_password.as_deref().map(String::as_str),
                    overwrite,
                    collision_policy: operations::CollisionPolicy::Error,
                    existing_policy: operations::ExistingPolicy::Error,
                },
                &passwords,
                control.as_ref().map(|value| value as &dyn Progress),
            )
            .map_err(|error| error.to_string())
        }),
    )
}

fn parse_export_compression_method(value: &str) -> PyResult<operations::ExportCompressionMethod> {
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
        _ => Err(value_error("unsupported export compression_method")),
    }
}

fn parse_seven_zip_filter(value: &str) -> PyResult<operations::SevenZipFilter> {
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
        _ => Err(value_error("unsupported 7z filter")),
    }
}

#[pyfunction]
#[pyo3(signature = (archive, commit, *, name = None, description = None, remove_name = false, remove_description = false, password = None, passwords = None))]
#[allow(clippy::too_many_arguments)]
fn update_commit_details(
    py: Python<'_>,
    archive: PathBuf,
    commit: String,
    name: Option<String>,
    description: Option<String>,
    remove_name: bool,
    remove_description: bool,
    password: Option<Vec<u8>>,
    passwords: Option<HashMap<String, Vec<u8>>>,
) -> PyResult<()> {
    let update = commit_details_update(&name, &description, remove_name, remove_description)?;
    let archive = archive_string(archive)?;
    let passwords = password_set(password, passwords)?;
    py.detach(|| {
        operations::update_commit_details(&archive, &commit, update, &passwords)
            .map_err(|error| error.to_string())
    })
    .map_err(runtime_error)
}

fn commit_details_update<'a>(
    name: &'a Option<String>,
    description: &'a Option<String>,
    remove_name: bool,
    remove_description: bool,
) -> PyResult<operations::CommitDetailsUpdate<'a>> {
    if (remove_name && name.is_some()) || (remove_description && description.is_some()) {
        return Err(value_error("cannot set and remove the same field"));
    }
    let name = if remove_name {
        operations::CommitField::Remove
    } else {
        name.as_deref().map_or(
            operations::CommitField::Unchanged,
            operations::CommitField::Set,
        )
    };
    let description = if remove_description {
        operations::CommitField::Remove
    } else {
        description.as_deref().map_or(
            operations::CommitField::Unchanged,
            operations::CommitField::Set,
        )
    };
    Ok(operations::CommitDetailsUpdate { name, description })
}

#[pyfunction]
#[pyo3(signature = (archive, paths, *, password = None, passwords = None, aead = "aes-256-gcm", encryption_scope = "header-and-data", on_progress = None, is_cancelled = None))]
#[allow(clippy::too_many_arguments)]
fn remove_archive(
    py: Python<'_>,
    archive: PathBuf,
    paths: Vec<PathBuf>,
    password: Option<Vec<u8>>,
    passwords: Option<HashMap<String, Vec<u8>>>,
    aead: &str,
    encryption_scope: &str,
    on_progress: Option<Py<PyAny>>,
    is_cancelled: Option<Py<PyAny>>,
) -> PyResult<()> {
    let archive = archive_string(archive)?;
    let aead = content_aead(aead)?;
    let scope = parse_encryption_scope(encryption_scope)?;
    let password = password.map(Zeroizing::new);
    let passwords = password_set(password.as_ref().map(|value| value.to_vec()), passwords)?;
    let control = PythonProgress::new(py, on_progress, is_cancelled, None)?;
    finish_control(
        &control,
        py.detach(|| {
            operations::remove_archive_with_progress_and_encryption(
                &archive,
                &paths,
                control.as_ref().map(|value| value as &dyn Progress),
                password
                    .as_ref()
                    .map(|value| (value.as_slice(), aead, scope)),
                &passwords,
            )
            .map_err(|error| error.to_string())
        }),
    )
}

#[pyfunction]
#[pyo3(signature = (archive, renames, *, base = None, password = None, passwords = None, aead = "aes-256-gcm", encryption_scope = "header-and-data"))]
#[allow(clippy::too_many_arguments)]
fn rename_archive_entries(
    py: Python<'_>,
    archive: PathBuf,
    renames: Vec<(String, String)>,
    base: Option<PathBuf>,
    password: Option<Vec<u8>>,
    passwords: Option<HashMap<String, Vec<u8>>>,
    aead: &str,
    encryption_scope: &str,
) -> PyResult<()> {
    let archive = archive_string(archive)?;
    let base = base.map(archive_string).transpose()?;
    let renames = archive_renames(renames)?;
    let aead = content_aead(aead)?;
    let scope = parse_encryption_scope(encryption_scope)?;
    let password = password.map(Zeroizing::new);
    let passwords = password_set(password.as_ref().map(|value| value.to_vec()), passwords)?;
    let encryption = password
        .as_ref()
        .map(|value| (value.as_slice(), aead, scope));
    py.detach(|| {
        match base.as_deref() {
            Some(base) => operations::rename_overlay_entries_with_encryption(
                base, &archive, &renames, encryption, &passwords,
            ),
            None => operations::rename_archive_entries_with_encryption(
                &archive, &renames, encryption, &passwords,
            ),
        }
        .map_err(|error| error.to_string())
    })
    .map_err(runtime_error)
}

fn archive_renames(renames: Vec<(String, String)>) -> PyResult<Vec<(ArchivePath, ArchivePath)>> {
    if renames.is_empty() {
        return Err(value_error("renames must not be empty"));
    }
    renames
        .into_iter()
        .map(|(from, to)| {
            Ok((
                ArchivePath::new(from).map_err(value_error)?,
                ArchivePath::new(to).map_err(value_error)?,
            ))
        })
        .collect()
}

#[pyfunction]
fn create_overlay_archive(py: Python<'_>, base: PathBuf, overlay: PathBuf) -> PyResult<()> {
    py.detach(|| {
        operations::create_overlay_archive(&base, &overlay).map_err(|error| error.to_string())
    })
    .map_err(runtime_error)
}

#[pyfunction]
#[pyo3(signature = (base, overlay, destination, *, on_progress = None, is_cancelled = None))]
fn combine_archives(
    py: Python<'_>,
    base: PathBuf,
    overlay: PathBuf,
    destination: PathBuf,
    on_progress: Option<Py<PyAny>>,
    is_cancelled: Option<Py<PyAny>>,
) -> PyResult<()> {
    let control = PythonProgress::new(py, on_progress, is_cancelled, None)?;
    finish_control(
        &control,
        py.detach(|| {
            operations::combine_archives_with_progress(
                &base,
                &overlay,
                &destination,
                control.as_ref().map(|value| value as &dyn Progress),
            )
            .map_err(|error| error.to_string())
        }),
    )
}

#[pyfunction]
#[pyo3(signature = (base, overlay, paths, *, password = None, passwords = None, aead = "aes-256-gcm", encryption_scope = "header-and-data", on_progress = None, is_cancelled = None))]
#[allow(clippy::too_many_arguments)]
fn remove_overlay_entries(
    py: Python<'_>,
    base: PathBuf,
    overlay: PathBuf,
    paths: Vec<String>,
    password: Option<Vec<u8>>,
    passwords: Option<HashMap<String, Vec<u8>>>,
    aead: &str,
    encryption_scope: &str,
    on_progress: Option<Py<PyAny>>,
    is_cancelled: Option<Py<PyAny>>,
) -> PyResult<()> {
    let base = archive_string(base)?;
    let overlay = archive_string(overlay)?;
    let paths = paths
        .into_iter()
        .map(ArchivePath::new)
        .collect::<Result<Vec<_>, _>>()
        .map_err(value_error)?;
    let aead = content_aead(aead)?;
    let scope = parse_encryption_scope(encryption_scope)?;
    let passwords = password_set(password.clone(), passwords)?;
    let control = PythonProgress::new(py, on_progress, is_cancelled, None)?;
    finish_control(
        &control,
        py.detach(|| {
            operations::remove_overlay_entries_with_progress_and_encryption(
                &base,
                &overlay,
                &paths,
                control.as_ref().map(|value| value as &dyn Progress),
                password.as_deref().map(|value| (value, aead, scope)),
                &passwords,
            )
            .map_err(|error| error.to_string())
        }),
    )
}

#[pyfunction]
#[pyo3(signature = (base, overlay, destination, *, block_size = 8388608, compression_level = 3, password = None, passwords = None, aead = "aes-256-gcm", encryption_scope = "header-and-data"))]
#[allow(clippy::too_many_arguments)]
fn save_overlay_archive(
    py: Python<'_>,
    base: PathBuf,
    overlay: PathBuf,
    destination: PathBuf,
    block_size: usize,
    compression_level: i32,
    password: Option<Vec<u8>>,
    passwords: Option<HashMap<String, Vec<u8>>>,
    aead: &str,
    encryption_scope: &str,
) -> PyResult<String> {
    let options = encoding_options(block_size, compression_level)?;
    let aead = content_aead(aead)?;
    let scope = parse_encryption_scope(encryption_scope)?;
    let password = password.map(Zeroizing::new);
    let passwords = password_set(password.as_ref().map(|value| value.to_vec()), passwords)?;
    let encryption = password
        .as_ref()
        .map(|value| (value.as_slice(), aead, scope));
    py.detach(|| {
        operations::save_overlay_archive(
            &base,
            &overlay,
            &destination,
            options,
            &passwords,
            encryption,
        )
        .map(|id| commit_id(&id))
        .map_err(|error| error.to_string())
    })
    .map_err(runtime_error)
}

#[pyfunction]
fn undo_archive(py: Python<'_>, archive: PathBuf, commits: usize) -> PyResult<()> {
    let archive = archive_string(archive)?;
    py.detach(|| operations::remove_commits(&archive, commits).map_err(|error| error.to_string()))
        .map_err(runtime_error)
}

#[pyfunction]
#[pyo3(signature = (archive, commits, *, output = None, password = None, passwords = None))]
fn remove_archive_commits(
    py: Python<'_>,
    archive: PathBuf,
    commits: Vec<String>,
    output: Option<PathBuf>,
    password: Option<Vec<u8>>,
    passwords: Option<HashMap<String, Vec<u8>>>,
) -> PyResult<bool> {
    let archive = archive_string(archive)?;
    let output = output.map(archive_string).transpose()?;
    let passwords = password_set(password, passwords)?;
    py.detach(|| {
        operations::remove_archive_commits_with_passwords(
            &archive,
            &commits,
            output.as_deref(),
            &passwords,
        )
        .map(|result| result.replay_validated)
        .map_err(|error| error.to_string())
    })
    .map_err(runtime_error)
}

#[pyfunction]
#[pyo3(signature = (
    archive,
    from_id,
    to_id,
    *,
    block_size = 8388608,
    compression_level = 3,
    password = None,
    passwords = None,
    new_password = None,
    aead = "aes-256-gcm",
    encryption_scope = "header-and-data",
    on_progress = None,
    is_cancelled = None
))]
#[allow(clippy::too_many_arguments)]
fn join_archive<'py>(
    py: Python<'py>,
    archive: PathBuf,
    from_id: String,
    to_id: String,
    block_size: usize,
    compression_level: i32,
    password: Option<Vec<u8>>,
    passwords: Option<HashMap<String, Vec<u8>>>,
    new_password: Option<Vec<u8>>,
    aead: &str,
    encryption_scope: &str,
    on_progress: Option<Py<PyAny>>,
    is_cancelled: Option<Py<PyAny>>,
) -> PyResult<Bound<'py, PyDict>> {
    let archive = archive_string(archive)?;
    let options = encoding_options(block_size, compression_level)?;
    let passwords = password_set(password, passwords)?;
    let new_password = new_password.map(Zeroizing::new);
    let aead = content_aead(aead)?;
    let scope = parse_encryption_scope(encryption_scope)?;
    let control = PythonProgress::new(py, on_progress, is_cancelled, None)?;
    let warnings = WarningCollector::new(control.as_ref().map(|value| value as &dyn Progress));
    finish_control(
        &control,
        py.detach(|| {
            operations::join_archive_with_encryption(
                &archive,
                &from_id,
                &to_id,
                options,
                Some(&warnings),
                &passwords,
                new_password
                    .as_ref()
                    .map(|value| (value.as_slice(), aead, scope)),
            )
            .map_err(|error| error.to_string())
        }),
    )?;
    let result = PyDict::new(py);
    result.set_item("warnings", warnings.take())?;
    Ok(result)
}

fn required_limit<T: TryFrom<u64>>(limits: &HashMap<String, u64>, key: &str) -> PyResult<T> {
    limits
        .get(key)
        .and_then(|value| T::try_from(*value).ok())
        .ok_or_else(|| value_error(format!("missing or out-of-range limit: {key}")))
}

fn bounded_limits(
    limits: &HashMap<String, u64>,
) -> PyResult<(
    operations::ArchiveListingLimits,
    operations::PasswordWorkLimits,
    u64,
)> {
    let max_archive_bytes = required_limit(limits, "max_archive_bytes")?;
    let listing = operations::ArchiveListingLimits {
        validation: zarlib::CommitValidationLimits {
            max_frame_payload_size: required_limit(limits, "max_frame_payload_size")?,
            max_uncompressed_block_size: required_limit(limits, "max_uncompressed_block_size")?,
            max_blocks: required_limit(limits, "max_blocks")?,
            max_logical_header_size: required_limit(limits, "max_logical_header_size")?,
        },
        max_commits: required_limit(limits, "max_commits")?,
        max_total_header_size: required_limit(limits, "max_total_header_size")?,
    };
    let password_work = operations::PasswordWorkLimits {
        max_memory_kib: required_limit(limits, "max_memory_kib")?,
        max_iterations: required_limit(limits, "max_iterations")?,
        max_parallelism: required_limit(limits, "max_parallelism")?,
        max_total_kib_iterations: required_limit(limits, "max_total_kib_iterations")?,
    };
    Ok((listing, password_work, max_archive_bytes))
}

fn with_bounded_bytes_reader<T>(
    bytes: Vec<u8>,
    listing: operations::ArchiveListingLimits,
    password_work: Option<operations::PasswordWorkLimits>,
    max_archive_bytes: u64,
    progress: Option<&dyn Progress>,
    operation: impl FnOnce(
        &mut operations::ProgressReader<'_, std::io::Cursor<Vec<u8>>>,
    ) -> Result<T, String>,
) -> Result<T, String> {
    let mut cursor = std::io::Cursor::new(bytes);
    let mut reader = operations::ProgressReader::new(&mut cursor, progress);
    reader
        .check_cancelled()
        .map_err(|error| error.to_string())?;
    validate_bounded_reader(&mut reader, listing, password_work, max_archive_bytes)?;
    let result = operation(&mut reader)?;
    reader
        .check_cancelled()
        .map_err(|error| error.to_string())?;
    Ok(result)
}

fn validate_bounded_reader(
    reader: &mut (impl std::io::Read + std::io::Seek),
    listing: operations::ArchiveListingLimits,
    password_work: Option<operations::PasswordWorkLimits>,
    max_archive_bytes: u64,
) -> Result<(), String> {
    let size = reader
        .seek(std::io::SeekFrom::End(0))
        .map_err(|error| error.to_string())?;
    if size > max_archive_bytes {
        return Err("archive size limit exceeded".to_owned());
    }
    reader
        .seek(std::io::SeekFrom::Start(0))
        .map_err(|error| error.to_string())?;
    if let Some(password_work) = password_work {
        operations::validate_archive_password_work(
            reader,
            listing.validation,
            listing.max_commits,
            password_work,
        )
        .map_err(|error| error.to_string())?;
    }
    reader
        .seek(std::io::SeekFrom::Start(0))
        .map_err(|error| error.to_string())?;
    Ok(())
}

enum BoundedMutation {
    Remove(Vec<ArchivePath>),
    Rename(Vec<(ArchivePath, ArchivePath)>),
    Metadata(Vec<(String, MetadataType)>, Vec<String>),
}

#[allow(clippy::too_many_arguments)]
fn mutate_archive_bytes<'py>(
    py: Python<'py>,
    bytes: Vec<u8>,
    limits: HashMap<String, u64>,
    passwords: operations::PasswordSet,
    new_password: Option<Vec<u8>>,
    aead: &str,
    encryption_scope: &str,
    mutation: BoundedMutation,
    on_progress: Option<Py<PyAny>>,
    is_cancelled: Option<Py<PyAny>>,
) -> PyResult<Bound<'py, PyBytes>> {
    let (listing, password_work, max_archive_bytes) = bounded_limits(&limits)?;
    let new_password = new_password.map(Zeroizing::new);
    let aead = content_aead(aead)?;
    let scope = parse_encryption_scope(encryption_scope)?;
    let control = PythonProgress::new(py, on_progress, is_cancelled, None)?;
    let progress = control.as_ref().map(|value| value as &dyn Progress);
    let result = finish_control(&control, py.detach(move || {
            let encryption = new_password
                .as_ref()
                .map(|value| (value.as_slice(), aead, scope));
            match mutation {
                BoundedMutation::Remove(paths) => {
                    operations::remove_archive_entries_from_bytes_with_passwords_limits_and_progress(
                        &bytes,
                        &paths,
                        &passwords,
                        encryption,
                        listing,
                        max_archive_bytes,
                        password_work,
                        progress,
                    )
                }
                BoundedMutation::Rename(renames) => {
                    operations::rename_archive_entries_from_bytes_with_passwords_limits_and_progress(
                        &bytes,
                        &renames,
                        &passwords,
                        encryption,
                        listing,
                        max_archive_bytes,
                        password_work,
                        progress,
                    )
                }
                BoundedMutation::Metadata(set, remove) => {
                    operations::update_custom_metadata_from_bytes_with_passwords_limits_and_progress(
                        &bytes,
                        &set,
                        &remove,
                        &passwords,
                        encryption,
                        listing,
                        max_archive_bytes,
                        password_work,
                        progress,
                    )
                }
            }
            .map_err(|error| error.to_string())
        }))?;
    Ok(PyBytes::new(py, &result))
}

#[pyfunction]
#[pyo3(signature = (
    archive_bytes, paths, *, limits, password = None, passwords = None,
    new_password = None, aead = "aes-256-gcm", encryption_scope = "header-and-data",
    on_progress = None, is_cancelled = None
))]
#[allow(clippy::too_many_arguments)]
fn remove_archive_bytes<'py>(
    py: Python<'py>,
    archive_bytes: Vec<u8>,
    paths: Vec<String>,
    limits: HashMap<String, u64>,
    password: Option<Vec<u8>>,
    passwords: Option<HashMap<String, Vec<u8>>>,
    new_password: Option<Vec<u8>>,
    aead: &str,
    encryption_scope: &str,
    on_progress: Option<Py<PyAny>>,
    is_cancelled: Option<Py<PyAny>>,
) -> PyResult<Bound<'py, PyBytes>> {
    let paths = paths
        .into_iter()
        .map(|path| ArchivePath::new(path).map_err(value_error))
        .collect::<PyResult<Vec<_>>>()?;
    mutate_archive_bytes(
        py,
        archive_bytes,
        limits,
        password_set(password, passwords)?,
        new_password,
        aead,
        encryption_scope,
        BoundedMutation::Remove(paths),
        on_progress,
        is_cancelled,
    )
}

#[pyfunction]
#[pyo3(signature = (
    archive_bytes, renames, *, limits, password = None, passwords = None,
    new_password = None, aead = "aes-256-gcm", encryption_scope = "header-and-data",
    on_progress = None, is_cancelled = None
))]
#[allow(clippy::too_many_arguments)]
fn rename_archive_bytes<'py>(
    py: Python<'py>,
    archive_bytes: Vec<u8>,
    renames: Vec<(String, String)>,
    limits: HashMap<String, u64>,
    password: Option<Vec<u8>>,
    passwords: Option<HashMap<String, Vec<u8>>>,
    new_password: Option<Vec<u8>>,
    aead: &str,
    encryption_scope: &str,
    on_progress: Option<Py<PyAny>>,
    is_cancelled: Option<Py<PyAny>>,
) -> PyResult<Bound<'py, PyBytes>> {
    mutate_archive_bytes(
        py,
        archive_bytes,
        limits,
        password_set(password, passwords)?,
        new_password,
        aead,
        encryption_scope,
        BoundedMutation::Rename(archive_renames(renames)?),
        on_progress,
        is_cancelled,
    )
}

#[pyfunction]
#[pyo3(signature = (
    archive_bytes, *, limits, set = None, remove = None, password = None, passwords = None,
    new_password = None, aead = "aes-256-gcm", encryption_scope = "header-and-data",
    on_progress = None, is_cancelled = None
))]
#[allow(clippy::too_many_arguments)]
fn update_custom_metadata_bytes<'py>(
    py: Python<'py>,
    archive_bytes: Vec<u8>,
    limits: HashMap<String, u64>,
    set: Option<Bound<'py, PyDict>>,
    remove: Option<Vec<String>>,
    password: Option<Vec<u8>>,
    passwords: Option<HashMap<String, Vec<u8>>>,
    new_password: Option<Vec<u8>>,
    aead: &str,
    encryption_scope: &str,
    on_progress: Option<Py<PyAny>>,
    is_cancelled: Option<Py<PyAny>>,
) -> PyResult<Bound<'py, PyBytes>> {
    let mut values = Vec::new();
    if let Some(set) = set {
        for (key, value) in set.iter() {
            values.push((key.extract::<String>()?, custom_metadata_value(&value)?));
        }
    }
    mutate_archive_bytes(
        py,
        archive_bytes,
        limits,
        password_set(password, passwords)?,
        new_password,
        aead,
        encryption_scope,
        BoundedMutation::Metadata(values, remove.unwrap_or_default()),
        on_progress,
        is_cancelled,
    )
}

#[pyfunction]
#[pyo3(signature = (archive_bytes, commits, *, limits, password = None, passwords = None, on_progress = None, is_cancelled = None))]
#[allow(clippy::too_many_arguments)]
fn remove_archive_commits_bytes<'py>(
    py: Python<'py>,
    archive_bytes: Vec<u8>,
    commits: Vec<String>,
    limits: HashMap<String, u64>,
    password: Option<Vec<u8>>,
    passwords: Option<HashMap<String, Vec<u8>>>,
    on_progress: Option<Py<PyAny>>,
    is_cancelled: Option<Py<PyAny>>,
) -> PyResult<Bound<'py, PyBytes>> {
    let (listing, password_work, max_archive_bytes) = bounded_limits(&limits)?;
    let passwords = password_set(password, passwords)?;
    let control = PythonProgress::new(py, on_progress, is_cancelled, None)?;
    let progress = control.as_ref().map(|value| value as &dyn Progress);
    let result = finish_control(
        &control,
        py.detach(move || {
            operations::remove_archive_commits_from_bytes_with_passwords_limits_and_progress(
                &archive_bytes,
                &commits,
                &passwords,
                listing,
                max_archive_bytes,
                password_work,
                progress,
            )
            .map_err(|error| error.to_string())
        }),
    )?;
    Ok(PyBytes::new(py, &result))
}

#[pyfunction]
#[pyo3(signature = (
    archive_bytes, commit, *, limits, name = None, description = None,
    remove_name = false, remove_description = false, password = None, passwords = None,
    on_progress = None, is_cancelled = None
))]
#[allow(clippy::too_many_arguments)]
fn update_commit_details_bytes<'py>(
    py: Python<'py>,
    archive_bytes: Vec<u8>,
    commit: String,
    limits: HashMap<String, u64>,
    name: Option<String>,
    description: Option<String>,
    remove_name: bool,
    remove_description: bool,
    password: Option<Vec<u8>>,
    passwords: Option<HashMap<String, Vec<u8>>>,
    on_progress: Option<Py<PyAny>>,
    is_cancelled: Option<Py<PyAny>>,
) -> PyResult<Bound<'py, PyBytes>> {
    let update = commit_details_update(&name, &description, remove_name, remove_description)?;
    let (listing, password_work, max_archive_bytes) = bounded_limits(&limits)?;
    let passwords = password_set(password, passwords)?;
    let control = PythonProgress::new(py, on_progress, is_cancelled, None)?;
    let progress = control.as_ref().map(|value| value as &dyn Progress);
    let result = finish_control(
        &control,
        py.detach(|| {
            operations::update_commit_details_from_bytes_with_passwords_limits_and_progress(
                &archive_bytes,
                &commit,
                update,
                &passwords,
                listing,
                max_archive_bytes,
                password_work,
                progress,
            )
            .map_err(|error| error.to_string())
        }),
    )?;
    Ok(PyBytes::new(py, &result))
}

#[pyfunction]
#[pyo3(signature = (
    archive_bytes, from_id, to_id, mode, *, limits, password = None, passwords = None,
    new_password = None, aead = "aes-256-gcm", encryption_scope = "header-and-data",
    on_progress = None, is_cancelled = None
))]
#[allow(clippy::too_many_arguments)]
fn change_archive_encryption_bytes<'py>(
    py: Python<'py>,
    archive_bytes: Vec<u8>,
    from_id: String,
    to_id: String,
    mode: &str,
    limits: HashMap<String, u64>,
    password: Option<Vec<u8>>,
    passwords: Option<HashMap<String, Vec<u8>>>,
    new_password: Option<Vec<u8>>,
    aead: &str,
    encryption_scope: &str,
    on_progress: Option<Py<PyAny>>,
    is_cancelled: Option<Py<PyAny>>,
) -> PyResult<Bound<'py, PyBytes>> {
    let mode = match mode {
        "encrypt" => 0,
        "reencrypt" => 1,
        "decrypt" => 2,
        _ => return Err(value_error("mode must be encrypt, reencrypt, or decrypt")),
    };
    if mode != 2 && new_password.is_none() {
        return Err(value_error("new_password is required for encryption"));
    }
    if mode == 2 && new_password.is_some() {
        return Err(value_error("new_password is not allowed for decryption"));
    }
    let (listing, password_work, max_archive_bytes) = bounded_limits(&limits)?;
    let passwords = password_set(password, passwords)?;
    let new_password = new_password.map(Zeroizing::new);
    let aead = content_aead(aead)?;
    let scope = parse_encryption_scope(encryption_scope)?;
    let control = PythonProgress::new(py, on_progress, is_cancelled, None)?;
    let progress = control.as_ref().map(|value| value as &dyn Progress);
    let result = finish_control(
        &control,
        py.detach(|| {
            let change = match (mode, new_password.as_deref()) {
                (0, Some(password)) => operations::CommitEncryptionChange::Encrypt {
                    password,
                    algorithm: aead,
                    scope,
                },
                (1, Some(password)) => operations::CommitEncryptionChange::Reencrypt {
                    password,
                    algorithm: aead,
                    scope,
                },
                (2, None) => operations::CommitEncryptionChange::Decrypt,
                _ => unreachable!("encryption mode and password were validated"),
            };
            operations::change_commit_encryption_from_bytes_with_limits_and_progress(
                &archive_bytes,
                &from_id,
                &to_id,
                &passwords,
                change,
                listing,
                max_archive_bytes,
                password_work,
                progress,
            )
            .map_err(|error| error.to_string())
        }),
    )?;
    Ok(PyBytes::new(py, &result))
}

#[pyfunction]
#[pyo3(signature = (
    base_bytes, overlay_bytes, *, limits, password = None, passwords = None,
    new_password = None, aead = "aes-256-gcm", on_progress = None, is_cancelled = None
))]
#[allow(clippy::too_many_arguments)]
fn append_archive_bytes<'py>(
    py: Python<'py>,
    base_bytes: Vec<u8>,
    overlay_bytes: Vec<u8>,
    limits: HashMap<String, u64>,
    password: Option<Vec<u8>>,
    passwords: Option<HashMap<String, Vec<u8>>>,
    new_password: Option<Vec<u8>>,
    aead: &str,
    on_progress: Option<Py<PyAny>>,
    is_cancelled: Option<Py<PyAny>>,
) -> PyResult<Bound<'py, PyBytes>> {
    if new_password.is_none() && (password.is_some() || passwords.is_some()) {
        return Err(value_error(
            "new_password is required when history passwords are supplied",
        ));
    }
    let (listing, password_work, max_archive_bytes) = bounded_limits(&limits)?;
    let passwords = password_set(password, passwords)?;
    let new_password = new_password.map(Zeroizing::new);
    let algorithm = content_aead(aead)?;
    let control = PythonProgress::new(py, on_progress, is_cancelled, None)?;
    let progress = control.as_ref().map(|value| value as &dyn Progress);
    let output = finish_control(
        &control,
        py.detach(|| {
            match new_password.as_deref() {
                Some(new_password) => {
                    operations::append_encrypted_archive_from_bytes_with_limits_and_progress(
                        &base_bytes,
                        &overlay_bytes,
                        &passwords,
                        new_password,
                        algorithm,
                        listing,
                        max_archive_bytes,
                        password_work,
                        progress,
                    )
                }
                None => operations::append_archive_from_bytes_with_limits_and_progress(
                    &base_bytes,
                    &overlay_bytes,
                    listing,
                    max_archive_bytes,
                    progress,
                ),
            }
            .map_err(|error| error.to_string())
        }),
    )?;
    Ok(PyBytes::new(py, &output))
}

#[pyfunction]
#[pyo3(signature = (
    archive_bytes, from_id, to_id, *, limits, password = None, passwords = None,
    new_password = None, aead = "aes-256-gcm", encryption_scope = "header-and-data",
    on_progress = None, is_cancelled = None
))]
#[allow(clippy::too_many_arguments)]
fn join_archive_bytes<'py>(
    py: Python<'py>,
    archive_bytes: Vec<u8>,
    from_id: String,
    to_id: String,
    limits: HashMap<String, u64>,
    password: Option<Vec<u8>>,
    passwords: Option<HashMap<String, Vec<u8>>>,
    new_password: Option<Vec<u8>>,
    aead: &str,
    encryption_scope: &str,
    on_progress: Option<Py<PyAny>>,
    is_cancelled: Option<Py<PyAny>>,
) -> PyResult<Bound<'py, PyBytes>> {
    let (listing, password_work, max_archive_bytes) = bounded_limits(&limits)?;
    let passwords = password_set(password, passwords)?;
    let new_password = new_password.map(Zeroizing::new);
    let algorithm = content_aead(aead)?;
    let scope = parse_encryption_scope(encryption_scope)?;
    let control = PythonProgress::new(py, on_progress, is_cancelled, None)?;
    let progress = control.as_ref().map(|value| value as &dyn Progress);
    let output = finish_control(
        &control,
        py.detach(move || {
            operations::join_archive_from_bytes_with_passwords_limits_and_progress(
                &archive_bytes,
                &from_id,
                &to_id,
                &passwords,
                new_password
                    .as_ref()
                    .map(|value| (value.as_slice(), algorithm, scope)),
                listing,
                max_archive_bytes,
                password_work,
                progress,
            )
            .map_err(|error| error.to_string())
        }),
    )?;
    Ok(PyBytes::new(py, &output))
}

#[pyfunction]
#[pyo3(signature = (
    archive_bytes, *, limits, max_total_size, from_commit = None, to = None,
    commit_names = None, password = None, passwords = None, include_files = None,
    exclude_files = None, include_folders = None, exclude_folders = None,
    on_progress = None, is_cancelled = None
))]
#[allow(clippy::too_many_arguments)]
fn extract_archive_bytes<'py>(
    py: Python<'py>,
    archive_bytes: Vec<u8>,
    limits: HashMap<String, u64>,
    max_total_size: u64,
    from_commit: Option<String>,
    to: Option<String>,
    commit_names: Option<Vec<String>>,
    password: Option<Vec<u8>>,
    passwords: Option<HashMap<String, Vec<u8>>>,
    include_files: Option<Vec<String>>,
    exclude_files: Option<Vec<String>>,
    include_folders: Option<Vec<String>>,
    exclude_folders: Option<Vec<String>>,
    on_progress: Option<Py<PyAny>>,
    is_cancelled: Option<Py<PyAny>>,
) -> PyResult<Bound<'py, PyDict>> {
    let (listing, password_work, max_archive_bytes) = bounded_limits(&limits)?;
    let passwords = password_set(password, passwords)?;
    let filters = filters(
        include_files,
        exclude_files,
        include_folders,
        exclude_folders,
    )?;
    let names = commit_names.unwrap_or_default();
    let control = PythonProgress::new(py, on_progress, is_cancelled, None)?;
    let progress = control.as_ref().map(|value| value as &dyn Progress);
    let files = finish_control(
        &control,
        py.detach(move || {
            with_bounded_bytes_reader(
                archive_bytes,
                listing,
                Some(password_work),
                max_archive_bytes,
                progress,
                |reader| {
                    operations::extract_archive_reader_to_memory_with_limits(
                        reader,
                        operations::CommitSelection {
                            from: from_commit.as_deref(),
                            to: to.as_deref(),
                            names: &names,
                        },
                        &passwords,
                        &filters,
                        listing,
                        max_total_size,
                    )
                    .map_err(|error| error.to_string())
                },
            )
        }),
    )?;
    let result = PyDict::new(py);
    for (path, contents) in files {
        result.set_item(path, PyBytes::new(py, &contents))?;
    }
    Ok(result)
}

#[pyfunction]
#[pyo3(signature = (
    archive_bytes, *, limits, from_commit = None, to = None, commit_names = None,
    password = None, passwords = None, on_progress = None, is_cancelled = None
))]
#[allow(clippy::too_many_arguments)]
fn list_archive_bytes<'py>(
    py: Python<'py>,
    archive_bytes: Vec<u8>,
    limits: HashMap<String, u64>,
    from_commit: Option<String>,
    to: Option<String>,
    commit_names: Option<Vec<String>>,
    password: Option<Vec<u8>>,
    passwords: Option<HashMap<String, Vec<u8>>>,
    on_progress: Option<Py<PyAny>>,
    is_cancelled: Option<Py<PyAny>>,
) -> PyResult<Bound<'py, PyList>> {
    let (listing, password_work, max_archive_bytes) = bounded_limits(&limits)?;
    let passwords = password_set(password, passwords)?;
    let names = commit_names.unwrap_or_default();
    let control = PythonProgress::new(py, on_progress, is_cancelled, None)?;
    let progress = control.as_ref().map(|value| value as &dyn Progress);
    let toc = finish_control(
        &control,
        py.detach(move || {
            with_bounded_bytes_reader(
                archive_bytes,
                listing,
                Some(password_work),
                max_archive_bytes,
                progress,
                |reader| {
                    operations::list_archive_reader_with_selection_and_limits(
                        reader,
                        operations::CommitSelection {
                            from: from_commit.as_deref(),
                            to: to.as_deref(),
                            names: &names,
                        },
                        &passwords,
                        listing,
                    )
                    .map_err(|error| error.to_string())
                },
            )
        }),
    )?;
    toc_dicts(py, toc, None)
}

#[pyfunction]
#[pyo3(signature = (
    archive_bytes, *, limits, from_commit = None, to = None, commit_names = None,
    password = None, passwords = None, on_progress = None, is_cancelled = None
))]
#[allow(clippy::too_many_arguments)]
fn read_custom_metadata_bytes<'py>(
    py: Python<'py>,
    archive_bytes: Vec<u8>,
    limits: HashMap<String, u64>,
    from_commit: Option<String>,
    to: Option<String>,
    commit_names: Option<Vec<String>>,
    password: Option<Vec<u8>>,
    passwords: Option<HashMap<String, Vec<u8>>>,
    on_progress: Option<Py<PyAny>>,
    is_cancelled: Option<Py<PyAny>>,
) -> PyResult<Bound<'py, PyDict>> {
    let (listing, password_work, max_archive_bytes) = bounded_limits(&limits)?;
    let passwords = password_set(password, passwords)?;
    let names = commit_names.unwrap_or_default();
    let control = PythonProgress::new(py, on_progress, is_cancelled, None)?;
    let progress = control.as_ref().map(|value| value as &dyn Progress);
    let metadata = finish_control(
        &control,
        py.detach(move || {
            with_bounded_bytes_reader(
                archive_bytes,
                listing,
                Some(password_work),
                max_archive_bytes,
                progress,
                |reader| {
                    operations::read_selected_custom_metadata_from_reader_with_limits(
                        reader,
                        operations::CommitSelection {
                            from: from_commit.as_deref(),
                            to: to.as_deref(),
                            names: &names,
                        },
                        &passwords,
                        listing,
                    )
                    .map_err(|error| error.to_string())
                },
            )
        }),
    )?;
    metadata_dict(py, metadata)
}

#[pyfunction]
#[pyo3(signature = (archive_bytes, *, limits, on_progress = None, is_cancelled = None))]
fn list_commit_ids_bytes(
    py: Python<'_>,
    archive_bytes: Vec<u8>,
    limits: HashMap<String, u64>,
    on_progress: Option<Py<PyAny>>,
    is_cancelled: Option<Py<PyAny>>,
) -> PyResult<Vec<String>> {
    let (listing, _, max_archive_bytes) = bounded_limits(&limits)?;
    let control = PythonProgress::new(py, on_progress, is_cancelled, None)?;
    let progress = control.as_ref().map(|value| value as &dyn Progress);
    finish_control(
        &control,
        py.detach(move || {
            with_bounded_bytes_reader(
                archive_bytes,
                listing,
                None,
                max_archive_bytes,
                progress,
                |reader| {
                    operations::list_commit_ids_from_reader_with_limits(
                        reader,
                        listing.validation,
                        listing.max_commits,
                    )
                    .map(|ids| ids.iter().map(commit_id).collect())
                    .map_err(|error| error.to_string())
                },
            )
        }),
    )
}

#[pyfunction]
#[pyo3(signature = (archive_bytes, name, *, limits, password = None, passwords = None, on_progress = None, is_cancelled = None))]
#[allow(clippy::too_many_arguments)]
fn resolve_commit_name_bytes(
    py: Python<'_>,
    archive_bytes: Vec<u8>,
    name: String,
    limits: HashMap<String, u64>,
    password: Option<Vec<u8>>,
    passwords: Option<HashMap<String, Vec<u8>>>,
    on_progress: Option<Py<PyAny>>,
    is_cancelled: Option<Py<PyAny>>,
) -> PyResult<String> {
    let (listing, password_work, max_archive_bytes) = bounded_limits(&limits)?;
    let passwords = password_set(password, passwords)?;
    let control = PythonProgress::new(py, on_progress, is_cancelled, None)?;
    let progress = control.as_ref().map(|value| value as &dyn Progress);
    finish_control(
        &control,
        py.detach(move || {
            with_bounded_bytes_reader(
                archive_bytes,
                listing,
                Some(password_work),
                max_archive_bytes,
                progress,
                |reader| {
                    operations::resolve_commit_name_from_reader_with_limits(
                        reader, &name, &passwords, listing,
                    )
                    .map(|id| commit_id(&id))
                    .map_err(|error| error.to_string())
                },
            )
        }),
    )
}

#[pyfunction]
#[pyo3(signature = (
    archive_bytes, target_bytes, *, limits, from_commit = None, to = None,
    commit_names = None, password = None, passwords = None, include_files = None,
    exclude_files = None, include_folders = None, exclude_folders = None,
    include_metadata = true, include_special_entries = true, on_progress = None, is_cancelled = None
))]
#[allow(clippy::too_many_arguments)]
fn apply_selected_view_bytes<'py>(
    py: Python<'py>,
    archive_bytes: Vec<u8>,
    target_bytes: Vec<u8>,
    limits: HashMap<String, u64>,
    from_commit: Option<String>,
    to: Option<String>,
    commit_names: Option<Vec<String>>,
    password: Option<Vec<u8>>,
    passwords: Option<HashMap<String, Vec<u8>>>,
    include_files: Option<Vec<String>>,
    exclude_files: Option<Vec<String>>,
    include_folders: Option<Vec<String>>,
    exclude_folders: Option<Vec<String>>,
    include_metadata: bool,
    include_special_entries: bool,
    on_progress: Option<Py<PyAny>>,
    is_cancelled: Option<Py<PyAny>>,
) -> PyResult<Bound<'py, PyBytes>> {
    let (listing, password_work, max_archive_bytes) = bounded_limits(&limits)?;
    let passwords = password_set(password, passwords)?;
    let filters = filters(
        include_files,
        exclude_files,
        include_folders,
        exclude_folders,
    )?;
    let names = commit_names.unwrap_or_default();
    let control = PythonProgress::new(py, on_progress, is_cancelled, None)?;
    let progress = control.as_ref().map(|value| value as &dyn Progress);
    let output = finish_control(
        &control,
        py.detach(move || {
            with_bounded_bytes_reader(
                archive_bytes,
                listing,
                Some(password_work),
                max_archive_bytes,
                progress,
                |reader| {
                    operations::apply_selected_view_to_archive_from_reader_with_limits(
                        reader,
                        operations::CommitSelection {
                            from: from_commit.as_deref(),
                            to: to.as_deref(),
                            names: &names,
                        },
                        &passwords,
                        &filters,
                        &target_bytes,
                        operations::MaterializedArchiveOptions {
                            include_metadata,
                            include_special_entries,
                        },
                        listing,
                        max_archive_bytes,
                    )
                    .map_err(|error| error.to_string())
                },
            )
        }),
    )?;
    Ok(PyBytes::new(py, &output))
}

#[pyfunction]
#[pyo3(signature = (
    archive,
    from_id,
    to_id,
    new_password,
    *,
    output = None,
    aead = "aes-256-gcm",
    encryption_scope = "header-and-data",
    password = None,
    passwords = None,
    strict = false
))]
#[allow(clippy::too_many_arguments)]
fn encrypt_archive_commits(
    py: Python<'_>,
    archive: PathBuf,
    from_id: String,
    to_id: String,
    new_password: Vec<u8>,
    output: Option<PathBuf>,
    aead: &str,
    encryption_scope: &str,
    password: Option<Vec<u8>>,
    passwords: Option<HashMap<String, Vec<u8>>>,
    strict: bool,
) -> PyResult<()> {
    transform_encrypt_commits(
        py,
        archive,
        from_id,
        to_id,
        new_password,
        output,
        aead,
        encryption_scope,
        password,
        passwords,
        strict,
        false,
    )
}

#[pyfunction]
#[pyo3(signature = (
    archive, from_id, to_id, new_password, *,
    output = None, aead = "aes-256-gcm", encryption_scope = "header-and-data",
    password = None, passwords = None, strict = false
))]
#[allow(clippy::too_many_arguments)]
fn change_encryption_for_commits(
    py: Python<'_>,
    archive: PathBuf,
    from_id: String,
    to_id: String,
    new_password: Vec<u8>,
    output: Option<PathBuf>,
    aead: &str,
    encryption_scope: &str,
    password: Option<Vec<u8>>,
    passwords: Option<HashMap<String, Vec<u8>>>,
    strict: bool,
) -> PyResult<()> {
    transform_encrypt_commits(
        py,
        archive,
        from_id,
        to_id,
        new_password,
        output,
        aead,
        encryption_scope,
        password,
        passwords,
        strict,
        true,
    )
}

#[allow(clippy::too_many_arguments)]
fn transform_encrypt_commits(
    py: Python<'_>,
    archive: PathBuf,
    from_id: String,
    to_id: String,
    new_password: Vec<u8>,
    output: Option<PathBuf>,
    aead: &str,
    encryption_scope: &str,
    password: Option<Vec<u8>>,
    passwords: Option<HashMap<String, Vec<u8>>>,
    strict: bool,
    reencrypt: bool,
) -> PyResult<()> {
    let archive = archive_string(archive)?;
    let output = output.map(archive_string).transpose()?;
    let aead = content_aead(aead)?;
    let scope = parse_encryption_scope(encryption_scope)?;
    let passwords = password_set(password, passwords)?;
    let new_password = Zeroizing::new(new_password);
    py.detach(move || {
        let operation = if reencrypt {
            operations::change_encryption_for_commits
        } else {
            operations::encrypt_archive_commits
        };
        operation(
            &archive,
            operations::CommitRangeOptions {
                from_id: &from_id,
                to_id: &to_id,
                output: output.as_deref(),
                passwords: &passwords,
                strict,
            },
            &new_password,
            aead,
            scope,
        )
        .map_err(|error| error.to_string())
    })
    .map_err(runtime_error)
}

#[pyfunction]
#[pyo3(signature = (
    archive,
    from_id,
    to_id,
    *,
    output = None,
    password = None,
    passwords = None,
    strict = false
))]
#[allow(clippy::too_many_arguments)]
fn decrypt_archive_commits(
    py: Python<'_>,
    archive: PathBuf,
    from_id: String,
    to_id: String,
    output: Option<PathBuf>,
    password: Option<Vec<u8>>,
    passwords: Option<HashMap<String, Vec<u8>>>,
    strict: bool,
) -> PyResult<()> {
    let archive = archive_string(archive)?;
    let output = output.map(archive_string).transpose()?;
    let passwords = password_set(password, passwords)?;
    py.detach(move || {
        operations::decrypt_archive_commits(
            &archive,
            operations::CommitRangeOptions {
                from_id: &from_id,
                to_id: &to_id,
                output: output.as_deref(),
                passwords: &passwords,
                strict,
            },
        )
        .map_err(|error| error.to_string())
    })
    .map_err(runtime_error)
}

#[pyfunction]
#[pyo3(signature = (archive, *, recover = false, password = None, passwords = None, on_progress = None, is_cancelled = None))]
fn check_archive(
    py: Python<'_>,
    archive: PathBuf,
    recover: bool,
    password: Option<Vec<u8>>,
    passwords: Option<HashMap<String, Vec<u8>>>,
    on_progress: Option<Py<PyAny>>,
    is_cancelled: Option<Py<PyAny>>,
) -> PyResult<Bound<'_, PyDict>> {
    let archive = archive_string(archive)?;
    let passwords = password_set(password, passwords)?;
    let control = PythonProgress::new(py, on_progress, is_cancelled, None)?;
    let report = finish_control(
        &control,
        py.detach(|| {
            operations::check_archive_with_recovery_and_passwords_progress(
                &archive,
                recover,
                &passwords,
                control.as_ref().map(|value| value as &dyn Progress),
            )
            .map_err(|error| error.to_string())
        }),
    )?;
    check_report_dict(py, report)
}

#[pyfunction]
#[pyo3(signature = (archive, *, verbose = false, password = None, passwords = None, include_blocks = false))]
fn info_archive(
    py: Python<'_>,
    archive: PathBuf,
    verbose: bool,
    password: Option<Vec<u8>>,
    passwords: Option<HashMap<String, Vec<u8>>>,
    include_blocks: bool,
) -> PyResult<Bound<'_, PyList>> {
    let archive = archive_string(archive)?;
    let passwords = password_set(password, passwords)?;
    let commits = py
        .detach(|| {
            if include_blocks {
                operations::info_archive_with_blocks_and_passwords(&archive, true, &passwords)
            } else {
                operations::info_archive_with_passwords(&archive, verbose, &passwords).map(
                    |commits| {
                        commits
                            .into_iter()
                            .map(|commit| operations::CommitInfoWithBlocks {
                                commit,
                                blocks: Vec::new(),
                            })
                            .collect()
                    },
                )
            }
            .map_err(|error| error.to_string())
        })
        .map_err(runtime_error)?;
    let output = PyList::empty(py);
    for info in commits {
        let header_readable = info.commit.header_changes.is_some();
        let item = commit_info_dict(py, info.commit)?;
        if include_blocks {
            let blocks = PyList::empty(py);
            for block in info.blocks {
                let entry = PyDict::new(py);
                entry.set_item("index", block.index)?;
                entry.set_item("compressed_size", block.compressed_size)?;
                entry.set_item("ratio_percent", block.ratio_percent)?;
                entry.set_item("file_count", header_readable.then_some(block.file_count))?;
                entry.set_item("file_groups", header_readable.then_some(block.file_groups))?;
                blocks.append(entry)?;
            }
            item.set_item("blocks", blocks)?;
        }
        output.append(item)?;
    }
    Ok(output)
}

#[pyfunction]
#[pyo3(signature = (archive, *, password = None, passwords = None))]
fn cross_commit_references(
    py: Python<'_>,
    archive: PathBuf,
    password: Option<Vec<u8>>,
    passwords: Option<HashMap<String, Vec<u8>>>,
) -> PyResult<Bound<'_, PyList>> {
    let archive = archive_string(archive)?;
    let passwords = password_set(password, passwords)?;
    let references = py
        .detach(|| {
            operations::cross_commit_references_with_passwords(&archive, &passwords)
                .map_err(|error| error.to_string())
        })
        .map_err(runtime_error)?;
    let output = PyList::empty(py);
    for reference in references {
        let item = PyDict::new(py);
        item.set_item(
            "referencing_commit",
            format!("{:08x}", u32::from_le_bytes(reference.referencing_commit)),
        )?;
        item.set_item(
            "source_commit",
            format!("{:08x}", u32::from_le_bytes(reference.source_commit)),
        )?;
        item.set_item("path", reference.path.as_str())?;
        output.append(item)?;
    }
    Ok(output)
}

#[pyfunction]
#[pyo3(signature = (archive, *, from_commit = None, to = None, commit_names = None, password = None, passwords = None, details = false))]
#[allow(clippy::too_many_arguments)]
fn list_archive(
    py: Python<'_>,
    archive: PathBuf,
    from_commit: Option<String>,
    to: Option<String>,
    commit_names: Option<Vec<String>>,
    password: Option<Vec<u8>>,
    passwords: Option<HashMap<String, Vec<u8>>>,
    details: bool,
) -> PyResult<Bound<'_, PyList>> {
    let archive = archive_string(archive)?;
    let passwords = password_set(password, passwords)?;
    let names = commit_names.unwrap_or_default();
    let (toc, details) = py
        .detach(|| {
            let selection = operations::CommitSelection {
                from: from_commit.as_deref(),
                to: to.as_deref(),
                names: &names,
            };
            if details {
                operations::list_archive_with_selection(&archive, selection, &passwords).and_then(
                    |toc| {
                        operations::list_archive_with_details_and_selection(
                            &archive, selection, &passwords,
                        )
                        .map(|(_, details)| (toc, Some(details)))
                    },
                )
            } else {
                operations::list_archive_with_selection(&archive, selection, &passwords)
                    .map(|toc| (toc, None))
            }
            .map_err(|error| error.to_string())
        })
        .map_err(runtime_error)?;
    toc_dicts(py, toc, details.as_ref())
}

#[pyfunction]
#[pyo3(signature = (base, overlay, *, to = None, password = None, passwords = None, details = false))]
fn list_archive_with_overlay(
    py: Python<'_>,
    base: PathBuf,
    overlay: PathBuf,
    to: Option<String>,
    password: Option<Vec<u8>>,
    passwords: Option<HashMap<String, Vec<u8>>>,
    details: bool,
) -> PyResult<Bound<'_, PyList>> {
    let base = archive_string(base)?;
    let overlay = archive_string(overlay)?;
    let passwords = password_set(password, passwords)?;
    let (toc, entry_details) = py
        .detach(|| {
            operations::list_archive_with_overlay_through_and_passwords(
                &base,
                &overlay,
                to.as_deref(),
                &passwords,
            )
            .map_err(|error| error.to_string())
        })
        .map_err(runtime_error)?;
    toc_dicts(py, toc, details.then_some(&entry_details))
}

#[pyfunction]
#[pyo3(signature = (archive, start, end, *, password = None, passwords = None))]
fn diff_archive<'py>(
    py: Python<'py>,
    archive: PathBuf,
    start: String,
    end: String,
    password: Option<Vec<u8>>,
    passwords: Option<HashMap<String, Vec<u8>>>,
) -> PyResult<Bound<'py, PyDict>> {
    let archive = archive_string(archive)?;
    let passwords = password_set(password, passwords)?;
    let result = py
        .detach(|| {
            operations::diff_archive_with_passwords(&archive, &start, &end, &passwords)
                .map_err(|error| error.to_string())
        })
        .map_err(runtime_error)?;
    let output = PyDict::new(py);
    for (name, entries) in [
        ("added", result.added),
        ("removed", result.removed),
        ("changed", result.changed),
    ] {
        let category = PyDict::new(py);
        for (path, entry) in entries {
            let sizes = PyDict::new(py);
            sizes.set_item("old_size", entry.old_size)?;
            sizes.set_item("new_size", entry.new_size)?;
            category.set_item(path.as_str(), sizes)?;
        }
        output.set_item(name, category)?;
    }
    Ok(output)
}

#[pyfunction]
#[pyo3(signature = (archive, file_filter, pattern, *, before = 0, after = 0, to = None, password = None, passwords = None, on_progress = None, is_cancelled = None))]
#[allow(clippy::too_many_arguments)]
fn grep_archive<'py>(
    py: Python<'py>,
    archive: PathBuf,
    file_filter: String,
    pattern: String,
    before: usize,
    after: usize,
    to: Option<String>,
    password: Option<Vec<u8>>,
    passwords: Option<HashMap<String, Vec<u8>>>,
    on_progress: Option<Py<PyAny>>,
    is_cancelled: Option<Py<PyAny>>,
) -> PyResult<Bound<'py, PyList>> {
    let archive = archive_string(archive)?;
    let passwords = password_set(password, passwords)?;
    let control = PythonProgress::new(py, on_progress, is_cancelled, None)?;
    let results = finish_control(
        &control,
        py.detach(|| {
            operations::grep_archive_with_progress(
                &archive,
                &file_filter,
                &pattern,
                operations::GrepOptions {
                    before,
                    after,
                    to: to.as_deref(),
                    passwords: Some(&passwords),
                },
                control.as_ref().map(|value| value as &dyn Progress),
            )
            .map_err(|error| error.to_string())
        }),
    )?;
    let output = PyList::empty(py);
    for file in results {
        let item = PyDict::new(py);
        item.set_item("path", file.path.as_str())?;
        let lines = PyList::empty(py);
        for line in file.lines {
            let record = PyDict::new(py);
            record.set_item("line_number", line.line_number)?;
            record.set_item("bytes", PyBytes::new(py, &line.bytes))?;
            record.set_item("is_match", line.is_match)?;
            lines.append(record)?;
        }
        item.set_item("lines", lines)?;
        output.append(item)?;
    }
    Ok(output)
}

#[pyfunction]
#[pyo3(signature = (
    archive,
    destination,
    *,
    dry_run = false,
    from_commit = None,
    to = None,
    commit_names = None,
    password = None,
    passwords = None,
    collision = "rename",
    existing = "error",
    restore_metadata = false,
    restore_symlinks = false,
    allow_external_link_targets = false,
    restore_devices = false,
    strip_top_level = false,
    include_files = None,
    exclude_files = None,
    include_folders = None,
    exclude_folders = None,
    skip_unselected_frame_validation = false,
    validate_on_read = true,
    on_progress = None,
    is_cancelled = None,
    confirm_overwrite = None
))]
#[allow(clippy::too_many_arguments)]
fn extract_archive<'py>(
    py: Python<'py>,
    archive: PathBuf,
    destination: PathBuf,
    dry_run: bool,
    from_commit: Option<String>,
    to: Option<String>,
    commit_names: Option<Vec<String>>,
    password: Option<Vec<u8>>,
    passwords: Option<HashMap<String, Vec<u8>>>,
    collision: &str,
    existing: &str,
    restore_metadata: bool,
    restore_symlinks: bool,
    allow_external_link_targets: bool,
    restore_devices: bool,
    strip_top_level: bool,
    include_files: Option<Vec<String>>,
    exclude_files: Option<Vec<String>>,
    include_folders: Option<Vec<String>>,
    exclude_folders: Option<Vec<String>>,
    skip_unselected_frame_validation: bool,
    validate_on_read: bool,
    on_progress: Option<Py<PyAny>>,
    is_cancelled: Option<Py<PyAny>>,
    confirm_overwrite: Option<Py<PyAny>>,
) -> PyResult<Bound<'py, PyDict>> {
    let archive = archive_string(archive)?;
    let collision_policy = collision_policy(collision)?;
    let existing_policy = existing_policy(existing)?;
    let filters = filters(
        include_files,
        exclude_files,
        include_folders,
        exclude_folders,
    )?;
    let passwords = password_set(password, passwords)?;
    let names = commit_names.unwrap_or_default();
    let control = PythonProgress::new(py, on_progress, is_cancelled, confirm_overwrite)?;
    let plan = finish_control(
        &control,
        py.detach(|| {
            let options = ExtractionOptions {
                dry_run,
                to: to.as_deref(),
                collision_policy,
                existing_policy,
                restore_metadata,
                restore_symlinks,
                allow_external_link_targets,
                restore_devices,
                strip_top_level,
            };
            let validation = operations::ExtractionFrameValidation {
                skip_unselected: skip_unselected_frame_validation,
                validate_on_read,
            };
            if from_commit.is_some() || !names.is_empty() {
                operations::extract_archive_with_selection(
                    &archive,
                    &destination,
                    options,
                    operations::CommitSelection {
                        from: from_commit.as_deref(),
                        to: to.as_deref(),
                        names: &names,
                    },
                    &passwords,
                    control.as_ref().map(|value| value as &dyn Progress),
                    &filters,
                    validation,
                )
            } else {
                operations::extract_archive_with_validation_options(
                    &archive,
                    &destination,
                    options,
                    &passwords,
                    control.as_ref().map(|value| value as &dyn Progress),
                    &filters,
                    validation,
                )
            }
            .map_err(|error| error.to_string())
        }),
    )?;
    let result = PyDict::new(py);
    result.set_item(
        "directories",
        plan.directories
            .iter()
            .map(|path| display_path(path))
            .collect::<Vec<_>>(),
    )?;
    let files = PyList::empty(py);
    for (path, entry, kind) in plan.files {
        let file = PyDict::new(py);
        file.set_item("path", display_path(&path))?;
        file.set_item("size", entry.size)?;
        file.set_item("block_indices", entry.block_indices)?;
        match kind {
            ExtractedKind::File => file.set_item("type", "file")?,
            ExtractedKind::Symlink(target) => {
                file.set_item("type", "symlink")?;
                file.set_item("target", target)?;
            }
            ExtractedKind::WindowsReparsePoint {
                tag,
                data,
                is_directory,
                allow_external_targets,
            } => {
                file.set_item("type", "windows_reparse_point")?;
                file.set_item("tag", tag)?;
                file.set_item("data", data)?;
                file.set_item("is_directory", is_directory)?;
                file.set_item("allow_external_targets", allow_external_targets)?;
            }
            ExtractedKind::NamedPipe => file.set_item("type", "named_pipe")?,
            ExtractedKind::UnixSocket => file.set_item("type", "unix_socket")?,
            ExtractedKind::Device { kind, major, minor } => {
                file.set_item("type", "device")?;
                file.set_item(
                    "device_kind",
                    match kind {
                        DeviceKind::Character => "character",
                        DeviceKind::Block => "block",
                    },
                )?;
                file.set_item("major", major)?;
                file.set_item("minor", minor)?;
            }
        }
        files.append(file)?;
    }
    result.set_item("files", files)?;
    result.set_item("dry_run", dry_run)?;
    Ok(result)
}

#[pyfunction]
#[pyo3(signature = (
    archive,
    *,
    from_commit = None,
    to = None,
    commit_names = None,
    password = None,
    passwords = None,
    size_limit = None,
    offset = 0,
    include_files = None,
    exclude_files = None,
    include_folders = None,
    exclude_folders = None
))]
#[allow(clippy::too_many_arguments)]
fn extract_archive_to_memory(
    py: Python<'_>,
    archive: PathBuf,
    from_commit: Option<String>,
    to: Option<String>,
    commit_names: Option<Vec<String>>,
    password: Option<Vec<u8>>,
    passwords: Option<HashMap<String, Vec<u8>>>,
    size_limit: Option<u64>,
    offset: u64,
    include_files: Option<Vec<String>>,
    exclude_files: Option<Vec<String>>,
    include_folders: Option<Vec<String>>,
    exclude_folders: Option<Vec<String>>,
) -> PyResult<Bound<'_, PyDict>> {
    let archive = archive_string(archive)?;
    let filters = filters(
        include_files,
        exclude_files,
        include_folders,
        exclude_folders,
    )?;
    let passwords = password_set(password, passwords)?;
    let names = commit_names.unwrap_or_default();
    let files = py
        .detach(|| {
            operations::extract_archive_to_memory_with_selection(
                &archive,
                operations::CommitSelection {
                    from: from_commit.as_deref(),
                    to: to.as_deref(),
                    names: &names,
                },
                &passwords,
                size_limit,
                offset,
                &filters,
            )
            .map_err(|error| error.to_string())
        })
        .map_err(runtime_error)?;
    let result = PyDict::new(py);
    for (path, contents) in files {
        result.set_item(path, PyBytes::new(py, &contents))?;
    }
    Ok(result)
}

#[pyfunction]
#[pyo3(signature = (archive, *, base = None))]
fn read_custom_metadata(
    py: Python<'_>,
    archive: PathBuf,
    base: Option<PathBuf>,
) -> PyResult<Bound<'_, PyDict>> {
    let archive = archive_string(archive)?;
    let base = base.map(archive_string).transpose()?;
    let metadata = py
        .detach(|| {
            match base.as_deref() {
                Some(base) => operations::read_custom_metadata_with_overlay(base, &archive),
                None => operations::read_custom_metadata(&archive),
            }
            .map_err(|error| error.to_string())
        })
        .map_err(runtime_error)?;
    metadata_dict(py, metadata)
}

fn metadata_dict(
    py: Python<'_>,
    metadata: BTreeMap<String, MetadataType>,
) -> PyResult<Bound<'_, PyDict>> {
    let result = PyDict::new(py);
    for (key, value) in metadata {
        match value {
            MetadataType::String(value) => result.set_item(key, value)?,
            MetadataType::I64(value) => result.set_item(key, value)?,
            MetadataType::F64(value) => result.set_item(key, value)?,
        }
    }
    Ok(result)
}

fn custom_metadata_value(value: &Bound<'_, PyAny>) -> PyResult<MetadataType> {
    if value.is_instance_of::<PyBool>() {
        return Err(value_error("metadata values cannot be booleans"));
    }
    if value.is_instance_of::<PyFloat>() {
        let value = value.extract::<f64>()?;
        if !value.is_finite() {
            return Err(value_error("metadata float values must be finite"));
        }
        return Ok(MetadataType::F64(value));
    }
    if let Ok(value) = value.extract::<i64>() {
        return Ok(MetadataType::I64(value));
    }
    if let Ok(value) = value.extract::<String>() {
        return Ok(MetadataType::String(value));
    }
    Err(value_error(
        "metadata values must be strings, signed integers, or finite floats",
    ))
}

#[pyfunction]
#[pyo3(signature = (archive, *, set = None, remove = None, base = None))]
fn update_custom_metadata<'py>(
    py: Python<'py>,
    archive: PathBuf,
    set: Option<Bound<'py, PyDict>>,
    remove: Option<Vec<String>>,
    base: Option<PathBuf>,
) -> PyResult<()> {
    let archive = archive_string(archive)?;
    let base = base.map(archive_string).transpose()?;
    let mut values = Vec::new();
    if let Some(set) = set {
        for (key, value) in set.iter() {
            let key = key.extract::<String>()?;
            values.push((key, custom_metadata_value(&value)?));
        }
    }
    let remove = remove.unwrap_or_default();
    py.detach(move || {
        match base.as_deref() {
            Some(base) => {
                operations::update_overlay_custom_metadata(base, &archive, &values, &remove)
            }
            None => operations::update_custom_metadata(&archive, &values, &remove),
        }
        .map_err(|error| error.to_string())
    })
    .map_err(runtime_error)
}

fn display_path(path: &std::path::Path) -> String {
    path.to_string_lossy().into_owned()
}

fn check_report_dict(py: Python<'_>, report: CheckReport) -> PyResult<Bound<'_, PyDict>> {
    let result = PyDict::new(py);
    result.set_item("commits", report.commits)?;
    result.set_item("checked_blocks", report.checked_blocks)?;
    result.set_item("encrypted_blocks", report.encrypted_blocks)?;
    result.set_item("recoveries", report.recoveries)?;
    result.set_item("logical_state_readable", report.logical_state_readable)?;
    result.set_item("recovery_messages", report.recovery_messages)?;
    Ok(result)
}

fn commit_info_dict(py: Python<'_>, commit: CommitInfo) -> PyResult<Bound<'_, PyDict>> {
    let result = PyDict::new(py);
    result.set_item("id", commit_id(&commit.id))?;
    result.set_item("size", commit.size)?;
    result.set_item("header_size", commit.header_size)?;
    result.set_item("data_size", commit.data_size)?;
    result.set_item("name", &commit.name)?;
    result.set_item("description", &commit.description)?;
    result.set_item("created_unix_millis", commit.created_unix_millis)?;
    result.set_item("user", &commit.user)?;
    if let Some(changes) = &commit.header_changes {
        result.set_item("header_changes", header_changes_dict(py, changes)?)?;
    } else {
        result.set_item("header_changes", py.None())?;
    }
    result.set_item(
        "cross_commit_reference_count",
        commit.cross_commit_references.as_ref().map(Vec::len),
    )?;
    if let Some(references) = &commit.cross_commit_references {
        let values = PyList::empty(py);
        for reference in references {
            let item = PyDict::new(py);
            item.set_item(
                "referencing_commit",
                commit_id(&reference.referencing_commit),
            )?;
            item.set_item("source_commit", commit_id(&reference.source_commit))?;
            item.set_item("path", reference.path.as_str())?;
            values.append(item)?;
        }
        result.set_item("cross_commit_references", values)?;
    } else {
        result.set_item("cross_commit_references", py.None())?;
    }
    result.set_item("uncompressed_size", commit.uncompressed_size)?;
    result.set_item("ratio_percent", commit.ratio_percent)?;
    result.set_item("header_encrypted", commit.header_encrypted)?;
    result.set_item("data_encrypted", commit.data_encrypted)?;
    result.set_item(
        "encryption_algorithm",
        commit
            .encryption_algorithm
            .map(|algorithm| match algorithm {
                ContentAead::Aes256Gcm => "aes-256-gcm",
                ContentAead::ChaCha20Poly1305 => "chacha20-poly1305",
            }),
    )?;
    if let Some(header) = commit.header_compression {
        let header_dict = PyDict::new(py);
        header_dict.set_item("compressed_size", header.compressed_size)?;
        header_dict.set_item("uncompressed_size", header.uncompressed_size)?;
        header_dict.set_item("ratio_percent", header.ratio_percent)?;
        result.set_item("header_compression", header_dict)?;
    } else {
        result.set_item("header_compression", py.None())?;
    }
    if let Some(details) = commit.details {
        let details_dict = PyDict::new(py);
        let groups = PyDict::new(py);
        for (name, group) in details.groups {
            let group_dict = PyDict::new(py);
            group_dict.set_item("files", group.files)?;
            group_dict.set_item("compressed_size", group.compressed_size)?;
            group_dict.set_item("uncompressed_size", group.uncompressed_size)?;
            group_dict.set_item("has_encrypted_blocks", group.has_encrypted_blocks)?;
            groups.set_item(name, group_dict)?;
        }
        details_dict.set_item("groups", groups)?;
        details_dict.set_item("deduplicated_files", details.deduplicated_files)?;
        details_dict.set_item(
            "deduplicated_uncompressed_size",
            details.deduplicated_uncompressed_size,
        )?;
        details_dict.set_item("symlinks", details.symlinks)?;
        details_dict.set_item("named_pipes", details.named_pipes)?;
        details_dict.set_item("unix_sockets", details.unix_sockets)?;
        details_dict.set_item("devices", details.devices)?;
        details_dict.set_item(
            "header_changes",
            header_changes_dict(py, &details.header_changes)?,
        )?;
        let metadata = PyDict::new(py);
        metadata.set_item("owner", details.entry_metadata.owner)?;
        metadata.set_item("group", details.entry_metadata.group)?;
        metadata.set_item("permissions", details.entry_metadata.permissions)?;
        metadata.set_item(
            "modification_times",
            details.entry_metadata.modification_times,
        )?;
        metadata.set_item("creation_times", details.entry_metadata.creation_times)?;
        metadata.set_item("access_times", details.entry_metadata.access_times)?;
        details_dict.set_item("entry_metadata", metadata)?;
        result.set_item("details", details_dict)?;
    } else {
        result.set_item("details", py.None())?;
    }
    Ok(result)
}

fn header_changes_dict<'py>(
    py: Python<'py>,
    changes: &operations::HeaderChangeStats,
) -> PyResult<Bound<'py, PyDict>> {
    let result = PyDict::new(py);
    result.set_item("files_added_or_updated", changes.files_added_or_updated)?;
    result.set_item(
        "directories_added_or_updated",
        changes.directories_added_or_updated,
    )?;
    result.set_item(
        "symlinks_added_or_updated",
        changes.symlinks_added_or_updated,
    )?;
    result.set_item(
        "named_pipes_added_or_updated",
        changes.named_pipes_added_or_updated,
    )?;
    result.set_item(
        "unix_sockets_added_or_updated",
        changes.unix_sockets_added_or_updated,
    )?;
    result.set_item("devices_added_or_updated", changes.devices_added_or_updated)?;
    result.set_item("files_removed", changes.files_removed)?;
    result.set_item("directories_removed", changes.directories_removed)?;
    Ok(result)
}

fn toc_dicts<'py>(
    py: Python<'py>,
    toc: Toc,
    details: Option<&BTreeMap<ArchivePath, operations::ArchiveEntryDetails>>,
) -> PyResult<Bound<'py, PyList>> {
    let output = PyList::empty(py);
    for (path, entry) in toc.iter() {
        let record = PyDict::new(py);
        record.set_item("path", path.as_str())?;
        match entry {
            TocEntry::File(file) => {
                record.set_item("type", "file")?;
                record.set_item("size", file.size)?;
                record.set_item("block_indices", file.block_indices.clone())?;
                record.set_item("checksum", file.checksum)?;
                if details.is_some() {
                    record.set_item("offset_in_block", file.offset_in_block)?;
                    record.set_item("source_commit", file.source_commit.as_ref().map(commit_id))?;
                }
            }
            TocEntry::Directory => record.set_item("type", "directory")?,
            TocEntry::Symlink { target } => {
                record.set_item("type", "symlink")?;
                record.set_item("target", target)?;
            }
            TocEntry::WindowsReparsePoint {
                tag,
                data,
                is_directory,
            } => {
                record.set_item("type", "windows_reparse_point")?;
                record.set_item("tag", tag)?;
                record.set_item("data", data)?;
                record.set_item("is_directory", is_directory)?;
            }
            TocEntry::NamedPipe => record.set_item("type", "named_pipe")?,
            TocEntry::UnixSocket => record.set_item("type", "unix_socket")?,
            TocEntry::Device { kind, major, minor } => {
                record.set_item("type", "device")?;
                record.set_item(
                    "device_kind",
                    match kind {
                        DeviceKind::Character => "character",
                        DeviceKind::Block => "block",
                    },
                )?;
                record.set_item("major", major)?;
                record.set_item("minor", minor)?;
            }
        }
        if let Some(details) = details {
            if let Some(detail) = details.get(path) {
                let entry = PyDict::new(py);
                entry.set_item("compressed_size", detail.compressed_size)?;
                entry.set_item("compression_ratio", detail.compression_ratio)?;
                entry.set_item("owner", detail.owner)?;
                entry.set_item("owner_name", detail.owner_name.as_deref())?;
                entry.set_item("group", detail.group)?;
                entry.set_item("group_name", detail.group_name.as_deref())?;
                entry.set_item("permissions", detail.permissions)?;
                entry.set_item("metadata_platform", &detail.metadata_platform)?;
                entry.set_item("modified_unix_millis", detail.modified_unix_millis)?;
                entry.set_item("created_unix_millis", detail.created_unix_millis)?;
                entry.set_item("accessed_unix_millis", detail.accessed_unix_millis)?;
                record.set_item("details", entry)?;
            } else {
                record.set_item("details", py.None())?;
            }
        }
        if let Some(group) = toc.hard_link_group(path) {
            record.set_item("hard_link_group", group)?;
        }
        output.append(record)?;
    }
    Ok(output)
}

#[pymodule(gil_used = false)]
fn _pyzarlib(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<stream::PythonCompressedStream>()?;
    module.add_function(wrap_pyfunction!(stream::send_recoverable_stream, module)?)?;
    module.add_function(wrap_pyfunction!(
        stream::receive_recoverable_stream,
        module
    )?)?;
    module.add_function(wrap_pyfunction!(create_archive, module)?)?;
    module.add_function(wrap_pyfunction!(
        stream::create_archive_from_streams,
        module
    )?)?;
    module.add_function(wrap_pyfunction!(stream::extract_file_to_stream, module)?)?;
    module.add_function(wrap_pyfunction!(stream::inspect_archive_stream, module)?)?;
    module.add_function(wrap_pyfunction!(add_archive, module)?)?;
    module.add_function(wrap_pyfunction!(export_archive, module)?)?;
    module.add_function(wrap_pyfunction!(remove_archive, module)?)?;
    module.add_function(wrap_pyfunction!(rename_archive_entries, module)?)?;
    module.add_function(wrap_pyfunction!(create_overlay_archive, module)?)?;
    module.add_function(wrap_pyfunction!(combine_archives, module)?)?;
    module.add_function(wrap_pyfunction!(remove_overlay_entries, module)?)?;
    module.add_function(wrap_pyfunction!(save_overlay_archive, module)?)?;
    module.add_function(wrap_pyfunction!(undo_archive, module)?)?;
    module.add_function(wrap_pyfunction!(remove_archive_commits, module)?)?;
    module.add_function(wrap_pyfunction!(join_archive, module)?)?;
    module.add_function(wrap_pyfunction!(join_archive_bytes, module)?)?;
    module.add_function(wrap_pyfunction!(change_encryption_for_commits, module)?)?;
    module.add_function(wrap_pyfunction!(encrypt_archive_commits, module)?)?;
    module.add_function(wrap_pyfunction!(decrypt_archive_commits, module)?)?;
    module.add_function(wrap_pyfunction!(check_archive, module)?)?;
    module.add_function(wrap_pyfunction!(info_archive, module)?)?;
    module.add_function(wrap_pyfunction!(cross_commit_references, module)?)?;
    module.add_function(wrap_pyfunction!(list_archive, module)?)?;
    module.add_function(wrap_pyfunction!(list_archive_with_overlay, module)?)?;
    module.add_function(wrap_pyfunction!(grep_archive, module)?)?;
    module.add_function(wrap_pyfunction!(diff_archive, module)?)?;
    module.add_function(wrap_pyfunction!(extract_archive, module)?)?;
    module.add_function(wrap_pyfunction!(extract_archive_to_memory, module)?)?;
    module.add_function(wrap_pyfunction!(extract_archive_bytes, module)?)?;
    module.add_function(wrap_pyfunction!(list_archive_bytes, module)?)?;
    module.add_function(wrap_pyfunction!(read_custom_metadata_bytes, module)?)?;
    module.add_function(wrap_pyfunction!(list_commit_ids_bytes, module)?)?;
    module.add_function(wrap_pyfunction!(resolve_commit_name_bytes, module)?)?;
    module.add_function(wrap_pyfunction!(apply_selected_view_bytes, module)?)?;
    module.add_function(wrap_pyfunction!(remove_archive_bytes, module)?)?;
    module.add_function(wrap_pyfunction!(rename_archive_bytes, module)?)?;
    module.add_function(wrap_pyfunction!(update_custom_metadata_bytes, module)?)?;
    module.add_function(wrap_pyfunction!(remove_archive_commits_bytes, module)?)?;
    module.add_function(wrap_pyfunction!(update_commit_details_bytes, module)?)?;
    module.add_function(wrap_pyfunction!(change_archive_encryption_bytes, module)?)?;
    module.add_function(wrap_pyfunction!(append_archive_bytes, module)?)?;
    module.add_function(wrap_pyfunction!(read_custom_metadata, module)?)?;
    module.add_function(wrap_pyfunction!(update_custom_metadata, module)?)?;
    module.add_function(wrap_pyfunction!(update_commit_details, module)?)?;
    Ok(())
}
