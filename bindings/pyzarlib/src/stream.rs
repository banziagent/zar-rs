use crate::{
    PythonProgress, bounded_limits, content_aead, encoding_options, filters, finish_control,
    metadata_dict, parse_encryption_scope, password_set, runtime_error, toc_dicts,
    validate_bounded_reader,
};
use pyo3::exceptions::{
    PyBlockingIOError, PyBrokenPipeError, PyConnectionAbortedError, PyConnectionRefusedError,
    PyConnectionResetError, PyEOFError, PyOSError, PyTimeoutError, PyTypeError, PyValueError,
};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyBytes, PyDict};
use std::collections::{BTreeMap, HashMap};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use zarlib::operations::{self, StreamBlockId, StreamEncryption, StreamInput};
use zarlib::{ArchivePath, DeviceKind, EntryMetadata, TocChange};

type CallbackError = Arc<Mutex<Option<PyErr>>>;

struct PythonStream {
    object: Py<PyAny>,
    error: CallbackError,
}

impl PythonStream {
    fn call<T>(
        &self,
        f: impl FnOnce(Python<'_>, &Bound<'_, PyAny>) -> PyResult<T>,
    ) -> io::Result<T> {
        Python::attach(|py| match f(py, self.object.bind(py)) {
            Ok(value) => Ok(value),
            Err(error) => {
                let mut first = self.error.lock().expect("callback error lock poisoned");
                if first.is_none() {
                    *first = Some(error);
                }
                Err(io::Error::other("Python stream callback failed"))
            }
        })
    }
}

impl Read for PythonStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        self.call(|_, object| {
            let result = object.call_method1("read", (buf.len(),))?;
            let bytes = result
                .cast::<PyBytes>()
                .map_err(|_| PyTypeError::new_err("stream read() must return bytes"))?
                .as_bytes();
            if bytes.len() > buf.len() {
                return Err(PyValueError::new_err(
                    "stream read() returned too many bytes",
                ));
            }
            buf[..bytes.len()].copy_from_slice(bytes);
            Ok(bytes.len())
        })
    }
}

impl Write for PythonStream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        self.call(|py, object| {
            let result = object.call_method1("write", (PyBytes::new(py, buf),))?;
            if result.is_instance_of::<PyBool>() {
                return Err(PyTypeError::new_err(
                    "stream write() must return an integer byte count",
                ));
            }
            let count = result.extract::<usize>().map_err(|_| {
                PyTypeError::new_err("stream write() must return a nonnegative integer byte count")
            })?;
            if count == 0 || count > buf.len() {
                return Err(PyValueError::new_err(
                    "stream write() returned an invalid byte count",
                ));
            }
            Ok(count)
        })
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Seek for PythonStream {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.call(|_, object| {
            let result = match pos {
                SeekFrom::Start(offset) => object.call_method1("seek", (offset, 0))?,
                SeekFrom::Current(offset) => object.call_method1("seek", (offset, 1))?,
                SeekFrom::End(offset) => object.call_method1("seek", (offset, 2))?,
            };
            if result.is_instance_of::<PyBool>() {
                return Err(PyTypeError::new_err(
                    "stream seek() must return an integer position",
                ));
            }
            result.extract::<u64>().map_err(|_| {
                PyTypeError::new_err("stream seek() must return a nonnegative integer position")
            })
        })
    }
}

fn finish<T>(result: Result<T, String>, error: &CallbackError) -> PyResult<T> {
    if let Some(error) = error.lock().expect("callback error lock poisoned").take() {
        return Err(error);
    }
    result.map_err(runtime_error)
}

struct PythonTransport(PythonStream);

impl Read for PythonTransport {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.0.read(buf)
    }
}

impl Write for PythonTransport {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.call(|_, object| {
            object.call_method0("flush")?;
            Ok(())
        })
    }
}

fn recovery_error(error: PyErr) -> io::Error {
    let kind = Python::attach(|py| {
        if error.is_instance_of::<PyBrokenPipeError>(py) {
            io::ErrorKind::BrokenPipe
        } else if error.is_instance_of::<PyConnectionAbortedError>(py) {
            io::ErrorKind::ConnectionAborted
        } else if error.is_instance_of::<PyConnectionResetError>(py) {
            io::ErrorKind::ConnectionReset
        } else if error.is_instance_of::<PyConnectionRefusedError>(py) {
            io::ErrorKind::ConnectionRefused
        } else if error.is_instance_of::<PyTimeoutError>(py) {
            io::ErrorKind::TimedOut
        } else if error.is_instance_of::<PyBlockingIOError>(py) {
            io::ErrorKind::WouldBlock
        } else if error.is_instance_of::<PyEOFError>(py) {
            io::ErrorKind::UnexpectedEof
        } else if error.is_instance_of::<PyOSError>(py) {
            error
                .value(py)
                .getattr("errno")
                .and_then(|value| value.extract::<i32>())
                .map(|code| io::Error::from_raw_os_error(code).kind())
                .unwrap_or(io::ErrorKind::Other)
        } else {
            io::ErrorKind::Other
        }
    });
    io::Error::new(kind, error)
}

struct PythonRecoveryTransport(PythonTransport);

impl PythonRecoveryTransport {
    fn callback_result<T>(&self, result: io::Result<T>) -> io::Result<T> {
        result.map_err(|error| {
            match self
                .0
                .0
                .error
                .lock()
                .expect("callback error lock poisoned")
                .take()
            {
                Some(error) => recovery_error(error),
                None => error,
            }
        })
    }
}

impl Read for PythonRecoveryTransport {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let result = self.0.read(buf);
        self.callback_result(result)
    }
}

impl Write for PythonRecoveryTransport {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let result = self.0.write(buf);
        self.callback_result(result)
    }

    fn flush(&mut self) -> io::Result<()> {
        let result = self.0.0.call(|_, object| {
            if !object.call_method0("flush")?.is_none() {
                return Err(PyTypeError::new_err("transport flush() must return None"));
            }
            Ok(())
        });
        self.callback_result(result)
    }
}

fn recovery_result(result: io::Result<()>, error: &CallbackError) -> PyResult<()> {
    if let Some(error) = error.lock().expect("callback error lock poisoned").take() {
        return Err(error);
    }
    match result {
        Ok(()) => Ok(()),
        Err(error) => {
            let message = error.to_string();
            if let Some(inner) = error.into_inner()
                && let Ok(error) = inner.downcast::<PyErr>()
            {
                return Err(*error);
            }
            Err(runtime_error(message))
        }
    }
}

fn recoverable_transfer(
    py: Python<'_>,
    endpoint: Py<PyAny>,
    connector: Py<PyAny>,
    max_reconnects: usize,
    reconnect_delay_ms: u64,
    sending: bool,
) -> PyResult<()> {
    let error = Arc::new(Mutex::new(None));
    let mut endpoint = PythonStream {
        object: endpoint,
        error: error.clone(),
    };
    let options = operations::StreamRecoveryOptions {
        max_reconnects,
        reconnect_delay: Duration::from_millis(reconnect_delay_ms),
    };
    let result = py.detach(|| {
        let connect = || {
            let object = Python::attach(|py| connector.bind(py).call0().map(Bound::unbind))
                .map_err(recovery_error)?;
            Ok(PythonRecoveryTransport(PythonTransport(PythonStream {
                object,
                error: Arc::new(Mutex::new(None)),
            })))
        };
        if sending {
            operations::send_recoverable_stream(&mut endpoint, options, connect)
        } else {
            operations::receive_recoverable_stream(&mut endpoint, options, connect)
        }
    });
    recovery_result(result, &error)
}

/// Sends bytes over reconnectable, bidirectional Python streams.
#[pyfunction]
#[pyo3(signature = (source, connector, *, max_reconnects = 3, reconnect_delay_ms = 100))]
pub(crate) fn send_recoverable_stream(
    py: Python<'_>,
    source: Py<PyAny>,
    connector: Py<PyAny>,
    max_reconnects: usize,
    reconnect_delay_ms: u64,
) -> PyResult<()> {
    recoverable_transfer(
        py,
        source,
        connector,
        max_reconnects,
        reconnect_delay_ms,
        true,
    )
}

/// Receives bytes over reconnectable, bidirectional Python streams.
#[pyfunction]
#[pyo3(signature = (destination, connector, *, max_reconnects = 3, reconnect_delay_ms = 100))]
pub(crate) fn receive_recoverable_stream(
    py: Python<'_>,
    destination: Py<PyAny>,
    connector: Py<PyAny>,
    max_reconnects: usize,
    reconnect_delay_ms: u64,
) -> PyResult<()> {
    recoverable_transfer(
        py,
        destination,
        connector,
        max_reconnects,
        reconnect_delay_ms,
        false,
    )
}

type PythonBlockId = (Vec<u8>, u32);

fn block_id(value: Option<PythonBlockId>) -> PyResult<Option<StreamBlockId>> {
    value
        .map(|(stream_id, block_index)| {
            let stream_id = stream_id
                .try_into()
                .map_err(|_| PyValueError::new_err("stream ID must contain exactly 16 bytes"))?;
            Ok(StreamBlockId {
                stream_id,
                block_index,
            })
        })
        .transpose()
}

fn python_block_id<'py>(
    py: Python<'py>,
    value: Option<StreamBlockId>,
) -> Option<(Bound<'py, PyBytes>, u32)> {
    value.map(|id| (PyBytes::new(py, &id.stream_id), id.block_index))
}

/// A checksummed, compressed, bidirectional transport over a Python binary stream.
#[pyclass(name = "CompressedStream")]
pub(crate) struct PythonCompressedStream {
    stream: Option<operations::CompressedStream<PythonTransport>>,
    error: CallbackError,
}

#[pymethods]
impl PythonCompressedStream {
    #[new]
    #[pyo3(signature = (stream, *, legacy = false, next_write = None, next_read = None))]
    fn new(
        stream: Py<PyAny>,
        legacy: bool,
        next_write: Option<PythonBlockId>,
        next_read: Option<PythonBlockId>,
    ) -> PyResult<Self> {
        if legacy && (next_write.is_some() || next_read.is_some()) {
            return Err(PyValueError::new_err("legacy streams cannot be resumed"));
        }
        let next_write = block_id(next_write)?;
        let next_read = block_id(next_read)?;
        let error = Arc::new(Mutex::new(None));
        let inner = PythonTransport(PythonStream {
            object: stream,
            error: error.clone(),
        });
        let stream = if legacy {
            operations::CompressedStream::new_legacy(inner)
        } else {
            operations::CompressedStream::resume(inner, next_write, next_read)
        };
        Ok(Self {
            stream: Some(stream),
            error,
        })
    }

    /// Reads up to size bytes. An empty result indicates EOF.
    fn read<'py>(&mut self, py: Python<'py>, size: usize) -> PyResult<Bound<'py, PyBytes>> {
        let stream = self
            .stream
            .as_mut()
            .ok_or_else(|| PyValueError::new_err("stream is finished"))?;
        let mut bytes = vec![0; size.min(operations::COMPRESSED_STREAM_BLOCK_SIZE)];
        let result = py.detach(|| stream.read(&mut bytes).map_err(|e| e.to_string()));
        let count = finish(result, &self.error)?;
        Ok(PyBytes::new(py, &bytes[..count]))
    }

    /// Buffers bytes and returns the number accepted; large writes may be partial.
    fn write(&mut self, py: Python<'_>, data: &[u8]) -> PyResult<usize> {
        let stream = self
            .stream
            .as_mut()
            .ok_or_else(|| PyValueError::new_err("stream is finished"))?;
        let result = py.detach(|| stream.write(data).map_err(|e| e.to_string()));
        finish(result, &self.error)
    }

    /// Emits buffered blocks and flushes the underlying transport.
    fn flush(&mut self, py: Python<'_>) -> PyResult<()> {
        let stream = self
            .stream
            .as_mut()
            .ok_or_else(|| PyValueError::new_err("stream is finished"))?;
        let result = py.detach(|| stream.flush().map_err(|e| e.to_string()));
        finish(result, &self.error)
    }

    /// Flushes and returns the underlying object without closing it.
    fn finish(&mut self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let stream = self
            .stream
            .take()
            .ok_or_else(|| PyValueError::new_err("stream is finished"))?;
        let result = py.detach(|| stream.finish().map_err(|e| e.to_string()));
        Ok(finish(result, &self.error)?.0.object)
    }

    fn last_written_block<'py>(
        &self,
        py: Python<'py>,
    ) -> PyResult<Option<(Bound<'py, PyBytes>, u32)>> {
        let stream = self
            .stream
            .as_ref()
            .ok_or_else(|| PyValueError::new_err("stream is finished"))?;
        Ok(python_block_id(py, stream.last_written_block()))
    }

    fn last_read_block<'py>(
        &self,
        py: Python<'py>,
    ) -> PyResult<Option<(Bound<'py, PyBytes>, u32)>> {
        let stream = self
            .stream
            .as_ref()
            .ok_or_else(|| PyValueError::new_err("stream is finished"))?;
        Ok(python_block_id(py, stream.last_read_block()))
    }

    fn next_write_block<'py>(
        &self,
        py: Python<'py>,
    ) -> PyResult<Option<(Bound<'py, PyBytes>, u32)>> {
        let stream = self
            .stream
            .as_ref()
            .ok_or_else(|| PyValueError::new_err("stream is finished"))?;
        Ok(python_block_id(py, stream.next_write_block()))
    }
}

#[pyfunction]
#[pyo3(signature = (archive, inputs, *, block_size = 8388608, compression_level = 3, password = None, aead = "aes-256-gcm", encryption_scope = "header-and-data", directories = None, entries = None, entry_metadata = None))]
#[allow(clippy::too_many_arguments)]
pub(crate) fn create_archive_from_streams(
    py: Python<'_>,
    archive: Py<PyAny>,
    inputs: Vec<(String, Py<PyAny>)>,
    block_size: usize,
    compression_level: i32,
    password: Option<Vec<u8>>,
    aead: &str,
    encryption_scope: &str,
    directories: Option<Vec<String>>,
    entries: Option<Vec<Bound<'_, PyDict>>>,
    entry_metadata: Option<Vec<Bound<'_, PyDict>>>,
) -> PyResult<()> {
    let options = encoding_options(block_size, compression_level)?;
    if block_size == 0 {
        return Err(PyValueError::new_err(
            "streaming block_size must be between 64 KiB and 32 MiB",
        ));
    }
    let algorithm = content_aead(aead)?;
    let scope = parse_encryption_scope(encryption_scope)?;
    let required = |value: &Bound<'_, PyDict>, key: &str| -> PyResult<String> {
        value
            .get_item(key)?
            .ok_or_else(|| PyValueError::new_err(format!("'{key}' is required")))?
            .extract()
    };
    let path = |value: &Bound<'_, PyDict>| -> PyResult<ArchivePath> {
        ArchivePath::new(required(value, "path")?)
            .map_err(|error| PyValueError::new_err(error.to_string()))
    };
    let check_fields = |value: &Bound<'_, PyDict>, allowed: &[&str]| -> PyResult<()> {
        for (key, _) in value.iter() {
            let key: String = key.extract()?;
            if !allowed.contains(&key.as_str()) {
                return Err(PyValueError::new_err(format!("unexpected field: {key}")));
            }
        }
        Ok(())
    };
    let check_numeric_fields = |value: &Bound<'_, PyDict>, fields: &[&str]| -> PyResult<()> {
        for field in fields {
            if value
                .get_item(*field)?
                .is_some_and(|item| item.is_instance_of::<PyBool>())
            {
                return Err(PyTypeError::new_err(format!(
                    "'{field}' must be an integer"
                )));
            }
        }
        Ok(())
    };
    let mut changes = Vec::new();
    for directory in directories.unwrap_or_default() {
        changes.push(TocChange::PutDirectory {
            path: ArchivePath::new(directory)
                .map_err(|error| PyValueError::new_err(error.to_string()))?,
        });
    }
    for entry in entries.unwrap_or_default() {
        let path = path(&entry)?;
        let kind = required(&entry, "type")?;
        let allowed: &[&str] = match kind.as_str() {
            "directory" | "named_pipe" | "unix_socket" => &["path", "type"],
            "hard_link" => &["path", "type", "target"],
            "symlink" => &["path", "type", "target"],
            "windows_reparse_point" => &["path", "type", "tag", "data", "is_directory"],
            "character_device" | "block_device" => &["path", "type", "major", "minor"],
            _ => {
                return Err(PyValueError::new_err(format!(
                    "unknown stream entry type: {kind}"
                )));
            }
        };
        check_fields(&entry, allowed)?;
        check_numeric_fields(&entry, &["major", "minor", "tag"])?;
        changes.push(match kind.as_str() {
            "directory" => TocChange::PutDirectory { path },
            "symlink" => TocChange::PutSymlink {
                path,
                target: required(&entry, "target")?,
            },
            "hard_link" => TocChange::PutHardLink {
                path,
                target: ArchivePath::new(required(&entry, "target")?)
                    .map_err(|error| PyValueError::new_err(error.to_string()))?,
            },
            "windows_reparse_point" => {
                let tag = entry
                    .get_item("tag")?
                    .ok_or_else(|| PyValueError::new_err("'tag' is required"))?
                    .extract::<u32>()?;
                let data = entry
                    .get_item("data")?
                    .ok_or_else(|| PyValueError::new_err("'data' is required"))?;
                if data.len()? > 16 * 1024 - 8 {
                    return Err(PyValueError::new_err(
                        "Windows reparse data exceeds the system limit",
                    ));
                }
                let data = data.extract::<Vec<u8>>()?;
                let is_directory = entry
                    .get_item("is_directory")?
                    .ok_or_else(|| PyValueError::new_err("'is_directory' is required"))?;
                if !is_directory.is_instance_of::<PyBool>() {
                    return Err(PyTypeError::new_err("'is_directory' must be a boolean"));
                }
                TocChange::PutWindowsReparsePoint {
                    path,
                    tag,
                    data,
                    is_directory: is_directory.extract()?,
                }
            }
            "named_pipe" => TocChange::PutNamedPipe { path },
            "unix_socket" => TocChange::PutUnixSocket { path },
            "character_device" | "block_device" => TocChange::PutDevice {
                path,
                kind: if kind == "character_device" {
                    DeviceKind::Character
                } else {
                    DeviceKind::Block
                },
                major: entry
                    .get_item("major")?
                    .ok_or_else(|| PyValueError::new_err("'major' is required"))?
                    .extract()?,
                minor: entry
                    .get_item("minor")?
                    .ok_or_else(|| PyValueError::new_err("'minor' is required"))?
                    .extract()?,
            },
            _ => {
                return Err(PyValueError::new_err(format!(
                    "unknown stream entry type: {kind}"
                )));
            }
        });
    }
    let mut metadata = Vec::new();
    for entry in entry_metadata.unwrap_or_default() {
        check_fields(
            &entry,
            &[
                "path",
                "platform",
                "owner",
                "owner_name",
                "group",
                "group_name",
                "permissions",
                "modified_unix_millis",
                "created_unix_millis",
                "accessed_unix_millis",
            ],
        )?;
        check_numeric_fields(
            &entry,
            &[
                "owner",
                "group",
                "permissions",
                "modified_unix_millis",
                "created_unix_millis",
                "accessed_unix_millis",
            ],
        )?;
        let optional_string = |key: &str| -> PyResult<Option<String>> {
            match entry.get_item(key)? {
                None => Ok(None),
                Some(value) if value.is_none() => Ok(None),
                Some(value) => value.extract().map(Some),
            }
        };
        metadata.push(EntryMetadata {
            path: path(&entry)?,
            platform: required(&entry, "platform")?,
            owner: entry
                .get_item("owner")?
                .map(|v| v.extract())
                .transpose()?
                .flatten(),
            owner_name: optional_string("owner_name")?,
            group: entry
                .get_item("group")?
                .map(|v| v.extract())
                .transpose()?
                .flatten(),
            group_name: optional_string("group_name")?,
            permissions: entry
                .get_item("permissions")?
                .map(|v| v.extract())
                .transpose()?
                .flatten(),
            modified_unix_millis: entry
                .get_item("modified_unix_millis")?
                .map(|v| v.extract())
                .transpose()?
                .flatten(),
            created_unix_millis: entry
                .get_item("created_unix_millis")?
                .map(|v| v.extract())
                .transpose()?
                .flatten(),
            accessed_unix_millis: entry
                .get_item("accessed_unix_millis")?
                .map(|v| v.extract())
                .transpose()?
                .flatten(),
        });
    }
    let error = Arc::new(Mutex::new(None));
    let mut archive = PythonStream {
        object: archive,
        error: error.clone(),
    };
    let mut streams: Vec<_> = inputs
        .into_iter()
        .map(|(path, object)| {
            (
                path,
                PythonStream {
                    object,
                    error: error.clone(),
                },
            )
        })
        .collect();
    let result = py.detach(|| {
        let mut inputs: Vec<_> = streams
            .iter_mut()
            .map(|(path, reader)| StreamInput { path, reader })
            .collect();
        let encryption = password.as_deref().map(|password| StreamEncryption {
            password,
            algorithm,
            scope,
        });
        operations::create_archive_from_readers_with_entries(
            &mut archive,
            &mut inputs,
            &changes,
            &metadata,
            options,
            encryption,
        )
        .map_err(|error| error.to_string())
    });
    finish(result, &error)
}

#[pyfunction]
#[pyo3(signature = (archive, path, output, *, to = None, password = None, passwords = None))]
pub(crate) fn extract_file_to_stream(
    py: Python<'_>,
    archive: Py<PyAny>,
    path: String,
    output: Py<PyAny>,
    to: Option<String>,
    password: Option<Vec<u8>>,
    passwords: Option<HashMap<String, Vec<u8>>>,
) -> PyResult<u64> {
    let passwords = password_set(password, passwords)?;
    let error = Arc::new(Mutex::new(None));
    let mut archive = PythonStream {
        object: archive,
        error: error.clone(),
    };
    let mut output = PythonStream {
        object: output,
        error: error.clone(),
    };
    let result = py.detach(|| {
        operations::extract_single_file_to_writer(
            &mut archive,
            &path,
            &mut output,
            &passwords,
            to.as_deref(),
        )
        .map_err(|error| error.to_string())
    });
    finish(result, &error)
}

enum BoundedReadResult {
    Listing(zarlib::Toc),
    Metadata(BTreeMap<String, zarlib::MetadataType>),
    Files(HashMap<String, Vec<u8>>),
    CommitIds(Vec<[u8; 4]>),
    CommitId([u8; 4]),
    Archive(Vec<u8>),
}

#[pyfunction]
#[pyo3(signature = (
    archive, operation, *, limits, max_total_size = None, from_commit = None, to = None,
    commit_names = None, password = None, passwords = None, include_files = None,
    exclude_files = None, include_folders = None, exclude_folders = None,
    name = None, target_bytes = None, include_metadata = true, include_special_entries = true,
    on_progress = None, is_cancelled = None
))]
#[allow(clippy::too_many_arguments)]
pub(crate) fn inspect_archive_stream(
    py: Python<'_>,
    archive: Py<PyAny>,
    operation: &str,
    limits: HashMap<String, u64>,
    max_total_size: Option<u64>,
    from_commit: Option<String>,
    to: Option<String>,
    commit_names: Option<Vec<String>>,
    password: Option<Vec<u8>>,
    passwords: Option<HashMap<String, Vec<u8>>>,
    include_files: Option<Vec<String>>,
    exclude_files: Option<Vec<String>>,
    include_folders: Option<Vec<String>>,
    exclude_folders: Option<Vec<String>>,
    name: Option<String>,
    target_bytes: Option<Vec<u8>>,
    include_metadata: bool,
    include_special_entries: bool,
    on_progress: Option<Py<PyAny>>,
    is_cancelled: Option<Py<PyAny>>,
) -> PyResult<Py<PyAny>> {
    let mode = match operation {
        "list" => 0,
        "metadata" => 1,
        "extract" => 2,
        "commit_ids" => 3,
        "resolve_name" => 4,
        "materialize" => 5,
        _ => {
            return Err(PyValueError::new_err(
                "operation must be list, metadata, extract, commit_ids, resolve_name, or materialize",
            ));
        }
    };
    if mode == 2 && max_total_size.is_none() {
        return Err(PyValueError::new_err(
            "max_total_size is required for extraction",
        ));
    }
    if mode == 4 && name.is_none() {
        return Err(PyValueError::new_err("name is required for resolve_name"));
    }
    if mode == 5 && target_bytes.is_none() {
        return Err(PyValueError::new_err(
            "target_bytes is required for materialize",
        ));
    }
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
    let error = Arc::new(Mutex::new(None));
    let mut archive = PythonStream {
        object: archive,
        error: error.clone(),
    };
    let result = py.detach(|| {
        let progress = control
            .as_ref()
            .map(|value| value as &dyn operations::Progress);
        let mut archive = operations::ProgressReader::new(&mut archive, progress);
        validate_bounded_reader(
            &mut archive,
            listing,
            (mode != 3).then_some(password_work),
            max_archive_bytes,
        )?;
        let selection = operations::CommitSelection {
            from: from_commit.as_deref(),
            to: to.as_deref(),
            names: &names,
        };
        let result = match mode {
            0 => operations::list_archive_reader_with_selection_and_limits(
                &mut archive,
                selection,
                &passwords,
                listing,
            )
            .map(BoundedReadResult::Listing),
            1 => operations::read_selected_custom_metadata_from_reader_with_limits(
                &mut archive,
                selection,
                &passwords,
                listing,
            )
            .map(BoundedReadResult::Metadata),
            2 => operations::extract_archive_reader_to_memory_with_limits(
                &mut archive,
                selection,
                &passwords,
                &filters,
                listing,
                max_total_size.expect("extraction size validated"),
            )
            .map(BoundedReadResult::Files),
            3 => operations::list_commit_ids_from_reader_with_limits(
                &mut archive,
                listing.validation,
                listing.max_commits,
            )
            .map(BoundedReadResult::CommitIds),
            4 => operations::resolve_commit_name_from_reader_with_limits(
                &mut archive,
                name.as_deref().expect("name validated"),
                &passwords,
                listing,
            )
            .map(BoundedReadResult::CommitId),
            5 => operations::apply_selected_view_to_archive_from_reader_with_limits(
                &mut archive,
                selection,
                &passwords,
                &filters,
                target_bytes.as_deref().expect("target validated"),
                operations::MaterializedArchiveOptions {
                    include_metadata,
                    include_special_entries,
                },
                listing,
                max_archive_bytes,
            )
            .map(BoundedReadResult::Archive),
            _ => unreachable!("reader operation validated"),
        }
        .map_err(|error| error.to_string())?;
        archive
            .check_cancelled()
            .map_err(|error| error.to_string())?;
        Ok(result)
    });
    finish(Ok(()), &error)?;
    match finish_control(&control, result)? {
        BoundedReadResult::Listing(toc) => Ok(toc_dicts(py, toc, None)?.into_any().unbind()),
        BoundedReadResult::Metadata(metadata) => {
            Ok(metadata_dict(py, metadata)?.into_any().unbind())
        }
        BoundedReadResult::Files(files) => {
            let result = PyDict::new(py);
            for (path, contents) in files {
                result.set_item(path, PyBytes::new(py, &contents))?;
            }
            Ok(result.into_any().unbind())
        }
        BoundedReadResult::CommitIds(ids) => {
            let ids: Vec<_> = ids.iter().map(crate::commit_id).collect();
            Ok(ids.into_pyobject(py)?.into_any().unbind())
        }
        BoundedReadResult::CommitId(id) => {
            Ok(crate::commit_id(&id).into_pyobject(py)?.into_any().unbind())
        }
        BoundedReadResult::Archive(bytes) => Ok(PyBytes::new(py, &bytes).into_any().unbind()),
    }
}
