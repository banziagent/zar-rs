use crate::{
    content_aead, encoding_options, encryption_scope, optional_string, password, passwords,
};
use serde_json::Value;
use std::ffi::{CStr, c_char, c_void};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::Duration;
use zarlib::operations::{self, StreamEncryption, StreamInput};
use zarlib::{ArchivePath, DeviceKind, EntryMetadata, TocChange};

/// Parses the non-file entries and metadata accepted by streaming creation.
pub fn parse_stream_entries_json(
    options_json: &str,
) -> Result<(Vec<TocChange>, Vec<EntryMetadata>), String> {
    let options: Value = serde_json::from_str(options_json).map_err(|error| error.to_string())?;
    if !options.is_object() {
        return Err("stream options must be an object".into());
    }
    let array = |key: &str| -> Result<&[Value], String> {
        match options.get(key) {
            None => Ok(&[]),
            Some(value) => value
                .as_array()
                .map(Vec::as_slice)
                .ok_or_else(|| format!("'{key}' must be an array")),
        }
    };
    let path = |value: &Value| -> Result<ArchivePath, String> {
        ArchivePath::new(crate::required_string(value, "path")?).map_err(|error| error.to_string())
    };
    let mut entries = Vec::new();
    for directory in array("directories")? {
        let directory = directory.as_str().ok_or("directory must be a string")?;
        entries.push(TocChange::PutDirectory {
            path: ArchivePath::new(directory).map_err(|error| error.to_string())?,
        });
    }
    for value in array("entries")? {
        let object = value.as_object().ok_or("stream entry must be an object")?;
        let path = path(value)?;
        let kind = crate::required_string(value, "type")?;
        let allowed: &[&str] = match kind {
            "directory" | "named_pipe" | "unix_socket" => &["path", "type"],
            "hard_link" => &["path", "type", "target"],
            "symlink" => &["path", "type", "target"],
            "windows_reparse_point" => &["path", "type", "tag", "data", "is_directory"],
            "character_device" | "block_device" => &["path", "type", "major", "minor"],
            _ => return Err(format!("unknown stream entry type: {kind}")),
        };
        if let Some(key) = object.keys().find(|key| !allowed.contains(&key.as_str())) {
            return Err(format!("unexpected stream entry field: {key}"));
        }
        let change = match kind {
            "directory" => TocChange::PutDirectory { path },
            "symlink" => TocChange::PutSymlink {
                path,
                target: crate::required_string(value, "target")?.to_owned(),
            },
            "hard_link" => TocChange::PutHardLink {
                path,
                target: ArchivePath::new(crate::required_string(value, "target")?)
                    .map_err(|error| format!("invalid hard-link target: {error}"))?,
            },
            "windows_reparse_point" => {
                let tag = value
                    .get("tag")
                    .and_then(Value::as_u64)
                    .and_then(|tag| u32::try_from(tag).ok())
                    .ok_or("'tag' must be an unsigned 32-bit integer")?;
                let bytes = value
                    .get("data")
                    .and_then(Value::as_array)
                    .ok_or("'data' must be an array of bytes")?;
                if bytes.len() > 16 * 1024 - 8 {
                    return Err("Windows reparse data exceeds the system limit".into());
                }
                let data = bytes
                    .iter()
                    .map(|byte| {
                        byte.as_u64()
                            .and_then(|byte| u8::try_from(byte).ok())
                            .ok_or("'data' values must be unsigned bytes")
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                let is_directory = value
                    .get("is_directory")
                    .and_then(Value::as_bool)
                    .ok_or("'is_directory' must be a boolean")?;
                TocChange::PutWindowsReparsePoint {
                    path,
                    tag,
                    data,
                    is_directory,
                }
            }
            "named_pipe" => TocChange::PutNamedPipe { path },
            "unix_socket" => TocChange::PutUnixSocket { path },
            "character_device" | "block_device" => {
                let number = |key: &str| -> Result<u32, String> {
                    value
                        .get(key)
                        .and_then(Value::as_u64)
                        .and_then(|n| u32::try_from(n).ok())
                        .ok_or_else(|| format!("'{key}' must be an unsigned 32-bit integer"))
                };
                TocChange::PutDevice {
                    path,
                    kind: if kind == "character_device" {
                        DeviceKind::Character
                    } else {
                        DeviceKind::Block
                    },
                    major: number("major")?,
                    minor: number("minor")?,
                }
            }
            _ => return Err(format!("unknown stream entry type: {kind}")),
        };
        entries.push(change);
    }
    let mut metadata = Vec::new();
    for value in array("entry_metadata")? {
        let object = value
            .as_object()
            .ok_or("entry metadata must be an object")?;
        let allowed = [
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
        ];
        if let Some(key) = object.keys().find(|key| !allowed.contains(&key.as_str())) {
            return Err(format!("unexpected entry metadata field: {key}"));
        }
        let uint = |key: &str| -> Result<Option<u32>, String> {
            match value.get(key) {
                None | Some(Value::Null) => Ok(None),
                Some(value) => value
                    .as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .map(Some)
                    .ok_or_else(|| format!("'{key}' must be an unsigned 32-bit integer")),
            }
        };
        let timestamp = |key: &str| -> Result<Option<i64>, String> {
            match value.get(key) {
                None | Some(Value::Null) => Ok(None),
                Some(value) => value
                    .as_i64()
                    .map(Some)
                    .ok_or_else(|| format!("'{key}' must be a signed 64-bit integer")),
            }
        };
        let optional_string = |key: &str| -> Result<Option<String>, String> {
            match value.get(key) {
                None | Some(Value::Null) => Ok(None),
                Some(value) => value
                    .as_str()
                    .map(str::to_owned)
                    .map(Some)
                    .ok_or_else(|| format!("'{key}' must be a string")),
            }
        };
        metadata.push(EntryMetadata {
            path: path(value)?,
            platform: crate::required_string(value, "platform")?.to_owned(),
            owner: uint("owner")?,
            owner_name: optional_string("owner_name")?,
            group: uint("group")?,
            group_name: optional_string("group_name")?,
            permissions: uint("permissions")?,
            modified_unix_millis: timestamp("modified_unix_millis")?,
            created_unix_millis: timestamp("created_unix_millis")?,
            accessed_unix_millis: timestamp("accessed_unix_millis")?,
        });
    }
    Ok((entries, metadata))
}

type ReadCallback = unsafe extern "C" fn(*mut c_void, *mut u8, usize, *mut usize) -> i32;
type WriteCallback = unsafe extern "C" fn(*mut c_void, *const u8, usize, *mut usize) -> i32;
type SeekCallback = unsafe extern "C" fn(*mut c_void, i32, i64, *mut u64) -> i32;
type FlushCallback = unsafe extern "C" fn(*mut c_void) -> i32;
type ReleaseCallback = unsafe extern "C" fn(*mut c_void);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct CStream {
    context: *mut c_void,
    read: Option<ReadCallback>,
    write: Option<WriteCallback>,
    seek: Option<SeekCallback>,
}

#[repr(C)]
pub struct CStreamInput {
    path: *const c_char,
    stream: CStream,
}

struct CallbackStream(CStream);

fn callback_error(operation: &str, status: i32) -> io::Error {
    io::Error::other(format!("{operation} callback failed with status {status}"))
}

impl Read for CallbackStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        callback_read(self.0, buf, callback_error)
    }
}

fn callback_read(
    stream: CStream,
    buf: &mut [u8],
    make_error: fn(&str, i32) -> io::Error,
) -> io::Result<usize> {
    let callback = stream
        .read
        .ok_or_else(|| io::Error::other("missing read callback"))?;
    let mut count = 0;
    let status = unsafe { callback(stream.context, buf.as_mut_ptr(), buf.len(), &mut count) };
    if status != 0 {
        return Err(make_error("read", status));
    }
    if count > buf.len() {
        return Err(io::Error::other(
            "read callback returned an out-of-range count",
        ));
    }
    Ok(count)
}

impl Write for CallbackStream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        callback_write(self.0, buf, callback_error)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn callback_write(
    stream: CStream,
    buf: &[u8],
    make_error: fn(&str, i32) -> io::Error,
) -> io::Result<usize> {
    let callback = stream
        .write
        .ok_or_else(|| io::Error::other("missing write callback"))?;
    let mut count = 0;
    let status = unsafe { callback(stream.context, buf.as_ptr(), buf.len(), &mut count) };
    if status != 0 {
        return Err(make_error("write", status));
    }
    if count > buf.len() {
        return Err(io::Error::other(
            "write callback returned an out-of-range count",
        ));
    }
    Ok(count)
}

impl Seek for CallbackStream {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        let callback = self
            .0
            .seek
            .ok_or_else(|| io::Error::other("missing seek callback"))?;
        let (origin, offset) = match from {
            SeekFrom::Start(offset) => (
                0,
                i64::try_from(offset)
                    .map_err(|_| io::Error::other("seek offset exceeds INT64_MAX"))?,
            ),
            SeekFrom::Current(offset) => (1, offset),
            SeekFrom::End(offset) => (2, offset),
        };
        let mut position = 0;
        let status = unsafe { callback(self.0.context, origin, offset, &mut position) };
        if status != 0 {
            return Err(callback_error("seek", status));
        }
        if position > i64::MAX as u64 || (origin == 0 && position != offset as u64) {
            return Err(io::Error::other(
                "seek callback returned an invalid position",
            ));
        }
        Ok(position)
    }
}

struct CallbackTransport {
    stream: CallbackStream,
    flush: Option<FlushCallback>,
}

impl Read for CallbackTransport {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.stream.read(buf)
    }
}

impl Write for CallbackTransport {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.stream.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        if let Some(callback) = self.flush {
            let status = unsafe { callback(self.stream.0.context) };
            if status != 0 {
                return Err(callback_error("flush", status));
            }
        }
        Ok(())
    }
}

#[repr(C)]
pub struct CRecoveryConnection {
    stream: CStream,
    flush: Option<FlushCallback>,
    release: Option<ReleaseCallback>,
}

type ConnectCallback = unsafe extern "C" fn(*mut c_void, *mut CRecoveryConnection) -> i32;

struct RecoveryTransport(CRecoveryConnection);

fn recovery_callback_error(operation: &str, status: i32) -> io::Error {
    let kind = match status {
        2 => io::ErrorKind::UnexpectedEof,
        3 => io::ErrorKind::BrokenPipe,
        4 => io::ErrorKind::ConnectionAborted,
        5 => io::ErrorKind::ConnectionReset,
        6 => io::ErrorKind::ConnectionRefused,
        7 => io::ErrorKind::NotConnected,
        8 => io::ErrorKind::TimedOut,
        9 => io::ErrorKind::WouldBlock,
        _ => io::ErrorKind::Other,
    };
    io::Error::new(
        kind,
        format!("{operation} callback failed with status {status}"),
    )
}

impl Read for RecoveryTransport {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        callback_read(self.0.stream, buf, recovery_callback_error)
    }
}

impl Write for RecoveryTransport {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        callback_write(self.0.stream, buf, recovery_callback_error)
    }

    fn flush(&mut self) -> io::Result<()> {
        let callback = self.0.flush.expect("validated flush callback");
        let status = unsafe { callback(self.0.stream.context) };
        if status != 0 {
            return Err(recovery_callback_error("flush", status));
        }
        Ok(())
    }
}

impl Drop for RecoveryTransport {
    fn drop(&mut self) {
        if let Some(release) = self.0.release {
            unsafe { release(self.0.stream.context) };
        }
    }
}

fn connect_recovery(
    context: *mut c_void,
    connect: ConnectCallback,
) -> io::Result<RecoveryTransport> {
    let mut connection = CRecoveryConnection {
        stream: CStream {
            context: std::ptr::null_mut(),
            read: None,
            write: None,
            seek: None,
        },
        flush: None,
        release: None,
    };
    let status = unsafe { connect(context, &mut connection) };
    if status != 0 {
        return Err(recovery_callback_error("connect", status));
    }
    let transport = RecoveryTransport(connection);
    if transport.0.stream.read.is_none()
        || transport.0.stream.write.is_none()
        || transport.0.flush.is_none()
        || transport.0.release.is_none()
    {
        return Err(io::Error::other(
            "connected transport requires read, write, flush and release callbacks",
        ));
    }
    Ok(transport)
}

unsafe fn recoverable_transfer(
    endpoint: *const CStream,
    connector_context: *mut c_void,
    connector: Option<ConnectCallback>,
    max_reconnects: usize,
    reconnect_delay_ms: u64,
    error_message: *mut *mut c_char,
    sending: bool,
) -> i32 {
    if !initialize_error(error_message) {
        return 2;
    }
    if endpoint.is_null() || !endpoint.is_aligned() || connector.is_none() {
        return 2;
    }
    let endpoint = unsafe { *endpoint };
    if (sending && endpoint.read.is_none()) || (!sending && endpoint.write.is_none()) {
        return 2;
    }
    finish(
        catch_unwind(AssertUnwindSafe(|| {
            let mut endpoint = CallbackStream(endpoint);
            let connector = connector.expect("validated connector callback");
            let options = operations::StreamRecoveryOptions {
                max_reconnects,
                reconnect_delay: Duration::from_millis(reconnect_delay_ms),
            };
            let connect = || connect_recovery(connector_context, connector);
            if sending {
                operations::send_recoverable_stream(&mut endpoint, options, connect)
            } else {
                operations::receive_recoverable_stream(&mut endpoint, options, connect)
            }
            .map_err(|error| error.to_string())
        })),
        error_message,
    )
}

/// # Safety
/// Pointers, contexts, and callbacks must satisfy the C header contract.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn czarlib_send_recoverable_stream(
    source: *const CStream,
    connector_context: *mut c_void,
    connector: Option<ConnectCallback>,
    max_reconnects: usize,
    reconnect_delay_ms: u64,
    error_message: *mut *mut c_char,
) -> i32 {
    unsafe {
        recoverable_transfer(
            source,
            connector_context,
            connector,
            max_reconnects,
            reconnect_delay_ms,
            error_message,
            true,
        )
    }
}

/// # Safety
/// Pointers, contexts, and callbacks must satisfy the C header contract.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn czarlib_receive_recoverable_stream(
    destination: *const CStream,
    connector_context: *mut c_void,
    connector: Option<ConnectCallback>,
    max_reconnects: usize,
    reconnect_delay_ms: u64,
    error_message: *mut *mut c_char,
) -> i32 {
    unsafe {
        recoverable_transfer(
            destination,
            connector_context,
            connector,
            max_reconnects,
            reconnect_delay_ms,
            error_message,
            false,
        )
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct CStreamBlockId {
    stream_id: [u8; 16],
    block_index: u32,
}

impl From<CStreamBlockId> for operations::StreamBlockId {
    fn from(value: CStreamBlockId) -> Self {
        Self {
            stream_id: value.stream_id,
            block_index: value.block_index,
        }
    }
}

impl From<operations::StreamBlockId> for CStreamBlockId {
    fn from(value: operations::StreamBlockId) -> Self {
        Self {
            stream_id: value.stream_id,
            block_index: value.block_index,
        }
    }
}

pub struct CCompressedStream {
    stream: operations::CompressedStream<CallbackTransport>,
    readable: bool,
    writable: bool,
}

fn initialize_error(error: *mut *mut c_char) -> bool {
    if error.is_null() || !error.is_aligned() {
        return false;
    }
    unsafe { *error = std::ptr::null_mut() };
    true
}

/// # Safety
/// All pointers, callback contexts, and output slots must satisfy the C header
/// contract and remain valid until the handle is freed. Calls must be serialized.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn czarlib_compressed_stream_new(
    transport: *const CStream,
    flush: Option<FlushCallback>,
    legacy: i32,
    next_write: *const CStreamBlockId,
    next_read: *const CStreamBlockId,
    result: *mut *mut CCompressedStream,
    error: *mut *mut c_char,
) -> i32 {
    if !initialize_error(error) || result.is_null() || !result.is_aligned() {
        return 2;
    }
    unsafe { *result = std::ptr::null_mut() };
    if transport.is_null()
        || !transport.is_aligned()
        || !(0..=1).contains(&legacy)
        || (!next_write.is_null() && !next_write.is_aligned())
        || (!next_read.is_null() && !next_read.is_aligned())
        || (legacy == 1 && (!next_write.is_null() || !next_read.is_null()))
    {
        return 2;
    }
    let transport = unsafe { *transport };
    if (transport.read.is_none() && transport.write.is_none())
        || (transport.write.is_some() && flush.is_none())
    {
        return 2;
    }
    finish(
        catch_unwind(AssertUnwindSafe(|| {
            let inner = CallbackTransport {
                stream: CallbackStream(transport),
                flush,
            };
            let wrapped = if legacy == 1 {
                operations::CompressedStream::new_legacy(inner)
            } else {
                operations::CompressedStream::resume(
                    inner,
                    unsafe { next_write.as_ref() }.copied().map(Into::into),
                    unsafe { next_read.as_ref() }.copied().map(Into::into),
                )
            };
            unsafe {
                *result = Box::into_raw(Box::new(CCompressedStream {
                    stream: wrapped,
                    readable: transport.read.is_some(),
                    writable: transport.write.is_some(),
                }))
            };
            Ok(())
        })),
        error,
    )
}

/// # Safety
/// The handle, buffer, and output slots must be valid as documented in the C
/// header. The handle must not be used concurrently or reentrantly.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn czarlib_compressed_stream_read(
    stream: *mut CCompressedStream,
    buffer: *mut u8,
    capacity: usize,
    count: *mut usize,
    error: *mut *mut c_char,
) -> i32 {
    if !initialize_error(error) || count.is_null() || !count.is_aligned() {
        return 2;
    }
    unsafe { *count = 0 };
    if stream.is_null()
        || !stream.is_aligned()
        || capacity > isize::MAX as usize
        || (capacity != 0 && buffer.is_null())
    {
        return 2;
    }
    finish(
        catch_unwind(AssertUnwindSafe(|| {
            let buffer = if capacity == 0 {
                &mut []
            } else {
                unsafe { std::slice::from_raw_parts_mut(buffer, capacity) }
            };
            let stream = unsafe { &mut *stream };
            if !stream.readable {
                return Err("transport has no read callback".into());
            }
            let n = stream.stream.read(buffer).map_err(|e| e.to_string())?;
            unsafe { *count = n };
            Ok(())
        })),
        error,
    )
}

/// # Safety
/// The handle, buffer, and output slots must be valid as documented in the C
/// header. The handle must not be used concurrently or reentrantly.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn czarlib_compressed_stream_write(
    stream: *mut CCompressedStream,
    buffer: *const u8,
    length: usize,
    count: *mut usize,
    error: *mut *mut c_char,
) -> i32 {
    if !initialize_error(error) || count.is_null() || !count.is_aligned() {
        return 2;
    }
    unsafe { *count = 0 };
    if stream.is_null()
        || !stream.is_aligned()
        || length > isize::MAX as usize
        || (length != 0 && buffer.is_null())
    {
        return 2;
    }
    finish(
        catch_unwind(AssertUnwindSafe(|| {
            let bytes = if length == 0 {
                &[]
            } else {
                unsafe { std::slice::from_raw_parts(buffer, length) }
            };
            let stream = unsafe { &mut *stream };
            if !stream.writable {
                return Err("transport has no write callback".into());
            }
            let n = stream.stream.write(bytes).map_err(|e| e.to_string())?;
            unsafe { *count = n };
            Ok(())
        })),
        error,
    )
}

/// # Safety
/// The handle and error slot must be valid as documented in the C header.
/// The handle must not be used concurrently or reentrantly.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn czarlib_compressed_stream_flush(
    stream: *mut CCompressedStream,
    error: *mut *mut c_char,
) -> i32 {
    if !initialize_error(error) || stream.is_null() || !stream.is_aligned() {
        return 2;
    }
    finish(
        catch_unwind(AssertUnwindSafe(|| {
            unsafe { &mut *stream }
                .stream
                .flush()
                .map_err(|e| e.to_string())
        })),
        error,
    )
}

/// # Safety
/// The handle and output slots must be valid as documented in the C header.
/// The handle must not be used concurrently or reentrantly.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn czarlib_compressed_stream_block_id(
    stream: *const CCompressedStream,
    which: i32,
    id: *mut CStreamBlockId,
    present: *mut i32,
    error: *mut *mut c_char,
) -> i32 {
    if !initialize_error(error)
        || id.is_null()
        || !id.is_aligned()
        || present.is_null()
        || !present.is_aligned()
    {
        return 2;
    }
    unsafe {
        *id = CStreamBlockId::default();
        *present = 0;
    }
    if stream.is_null() || !stream.is_aligned() || !(0..=2).contains(&which) {
        return 2;
    }
    finish(
        catch_unwind(AssertUnwindSafe(|| {
            let stream = &unsafe { &*stream }.stream;
            let value = match which {
                0 => stream.last_written_block(),
                1 => stream.last_read_block(),
                2 => stream.next_write_block(),
                _ => unreachable!(),
            };
            if let Some(value) = value {
                unsafe {
                    *id = value.into();
                    *present = 1;
                }
            }
            Ok(())
        })),
        error,
    )
}

/// # Safety
/// The handle must be null or a live handle created by
/// `czarlib_compressed_stream_new`, not previously freed or in use.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn czarlib_compressed_stream_free(stream: *mut CCompressedStream) {
    if !stream.is_null() {
        unsafe { drop(Box::from_raw(stream)) };
    }
}

unsafe fn text<'a>(ptr: *const c_char, name: &str) -> Result<&'a str, String> {
    unsafe { CStr::from_ptr(ptr) }
        .to_str()
        .map_err(|_| format!("{name} is not valid UTF-8"))
}

unsafe fn options(ptr: *const c_char) -> Result<Value, String> {
    let text = unsafe { text(ptr, "options JSON") }?;
    let value: Value =
        serde_json::from_str(text).map_err(|error| format!("invalid options JSON: {error}"))?;
    if !value.is_object() {
        return Err("options JSON must be an object".into());
    }
    Ok(value)
}

fn finish(result: std::thread::Result<Result<(), String>>, error: *mut *mut c_char) -> i32 {
    match result {
        Ok(Ok(())) => 0,
        Ok(Err(message)) => {
            // C strings cannot represent embedded NULs in paths or error messages.
            if crate::write_string(error, message.replace('\0', "\\0")).is_ok() {
                1
            } else {
                2
            }
        }
        Err(_) => {
            let _ = crate::write_string(error, "internal Rust panic".into());
            3
        }
    }
}

/// # Safety
/// All non-null pointers must be correctly aligned and valid for their documented
/// reads/writes. Callback contexts and buffers must remain valid during the call.
/// Callbacks must not unwind, and output slots must not alias any input or each other.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn czarlib_create_archive_from_readers(
    archive: *const CStream,
    inputs: *const CStreamInput,
    input_count: usize,
    options_json: *const c_char,
    error_message: *mut *mut c_char,
) -> i32 {
    if error_message.is_null() || !error_message.is_aligned() {
        return 2;
    }
    unsafe {
        *error_message = std::ptr::null_mut();
    }
    if archive.is_null()
        || !archive.is_aligned()
        || options_json.is_null()
        || input_count > isize::MAX as usize / std::mem::size_of::<CStreamInput>()
        || (input_count != 0 && (inputs.is_null() || !inputs.is_aligned()))
    {
        return 2;
    }
    let archive = unsafe { *archive };
    if archive.write.is_none() || archive.seek.is_none() {
        return 2;
    }
    let inputs = if input_count == 0 {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(inputs, input_count) }
    };
    if inputs
        .iter()
        .any(|input| input.path.is_null() || input.stream.read.is_none())
    {
        return 2;
    }
    finish(
        catch_unwind(AssertUnwindSafe(|| {
            let request = unsafe { options(options_json) }?;
            let (entries, metadata) = parse_stream_entries_json(&request.to_string())?;
            let encoding_request = match request.get("encoding_options") {
                Some(value) => {
                    if !value.is_object() {
                        return Err("'encoding_options' must be an object".into());
                    }
                    if request.get("block_size").is_some()
                        || request.get("compression_level").is_some()
                    {
                        return Err("do not mix nested and flat encoding options".into());
                    }
                    value
                }
                None => &request,
            };
            let encoding = encoding_options(encoding_request)?;
            for key in ["aead", "encryption_scope"] {
                if request.get(key).is_some_and(|v| !v.is_string()) {
                    return Err(format!("'{key}' must be a string"));
                }
            }
            let pass = password(&request)?;
            let algorithm = content_aead(&request)?;
            let scope = encryption_scope(&request)?;
            let names = inputs
                .iter()
                .map(|input| unsafe { text(input.path, "input path") })
                .collect::<Result<Vec<_>, _>>()?;
            let mut readers: Vec<_> = inputs
                .iter()
                .map(|input| CallbackStream(input.stream))
                .collect();
            let mut stream_inputs: Vec<_> = names
                .iter()
                .zip(readers.iter_mut())
                .map(|(path, reader)| StreamInput { path, reader })
                .collect();
            let encryption = pass.as_deref().map(|password| StreamEncryption {
                password,
                algorithm,
                scope,
            });
            operations::create_archive_from_readers_with_entries(
                &mut CallbackStream(archive),
                &mut stream_inputs,
                &entries,
                &metadata,
                encoding,
                encryption,
            )
            .map_err(|error| error.to_string())
        })),
        error_message,
    )
}

/// # Safety
/// All pointers and callback contexts must remain valid during the call; output
/// slots must not alias inputs or each other. Callbacks must not unwind.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn czarlib_extract_single_file_to_writer(
    archive: *const CStream,
    path: *const c_char,
    output: *const CStream,
    options_json: *const c_char,
    written: *mut u64,
    error_message: *mut *mut c_char,
) -> i32 {
    if error_message.is_null() || !error_message.is_aligned() {
        return 2;
    }
    unsafe {
        *error_message = std::ptr::null_mut();
    }
    if written.is_null() || !written.is_aligned() {
        return 2;
    }
    unsafe {
        *written = 0;
    }
    if archive.is_null()
        || !archive.is_aligned()
        || output.is_null()
        || !output.is_aligned()
        || path.is_null()
        || options_json.is_null()
    {
        return 2;
    }
    let archive = unsafe { *archive };
    let output = unsafe { *output };
    if archive.read.is_none() || archive.seek.is_none() || output.write.is_none() {
        return 2;
    }
    finish(
        catch_unwind(AssertUnwindSafe(|| {
            let request = unsafe { options(options_json) }?;
            let path = unsafe { text(path, "path") }?;
            let passwords = passwords(&request)?;
            let to = optional_string(&request, "to")?;
            let count = operations::extract_single_file_to_writer(
                &mut CallbackStream(archive),
                path,
                &mut CallbackStream(output),
                &passwords,
                to,
            )
            .map_err(|error| error.to_string())?;
            unsafe {
                *written = count;
            }
            Ok(())
        })),
        error_message,
    )
}

/// # Safety
/// Pointers and stream callbacks must remain valid during the call, must not
/// unwind, and output slots must not alias each other or the inputs.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn czarlib_execute_reader_json(
    archive: *const CStream,
    operation: *const c_char,
    options_json: *const c_char,
    response_json: *mut *mut c_char,
    error_message: *mut *mut c_char,
) -> i32 {
    if error_message.is_null()
        || !error_message.is_aligned()
        || response_json.is_null()
        || !response_json.is_aligned()
        || response_json == error_message
    {
        return 2;
    }
    unsafe {
        *error_message = std::ptr::null_mut();
        *response_json = std::ptr::null_mut();
    }
    if archive.is_null() || !archive.is_aligned() || operation.is_null() || options_json.is_null() {
        return 2;
    }
    let archive = unsafe { *archive };
    if archive.read.is_none() || archive.seek.is_none() {
        return 2;
    }
    finish(
        catch_unwind(AssertUnwindSafe(|| {
            let request = unsafe { options(options_json) }?;
            let operation = unsafe { text(operation, "operation") }?;
            let response =
                crate::bounded_reader_operation(&request, operation, &mut CallbackStream(archive))?;
            let response = serde_json::to_string(&response).map_err(|error| error.to_string())?;
            crate::write_string(response_json, response)
                .map_err(|_| "could not allocate JSON response".to_owned())
        })),
        error_message,
    )
}

/// # Safety
/// Pointers follow `czarlib_execute_reader_json`; callbacks and their context
/// must remain valid during the call and must not unwind.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn czarlib_execute_reader_json_with_callbacks(
    archive: *const CStream,
    operation: *const c_char,
    options_json: *const c_char,
    callbacks: *const crate::CProgressCallbacks,
    response_json: *mut *mut c_char,
    error_message: *mut *mut c_char,
) -> i32 {
    if error_message.is_null()
        || !error_message.is_aligned()
        || response_json.is_null()
        || !response_json.is_aligned()
        || response_json == error_message
    {
        return 2;
    }
    unsafe {
        *error_message = std::ptr::null_mut();
        *response_json = std::ptr::null_mut();
    }
    if archive.is_null()
        || !archive.is_aligned()
        || operation.is_null()
        || options_json.is_null()
        || callbacks.is_null()
        || !callbacks.is_aligned()
    {
        return 2;
    }
    let archive = unsafe { *archive };
    if archive.read.is_none() || archive.seek.is_none() {
        return 2;
    }
    finish(
        catch_unwind(AssertUnwindSafe(|| {
            let operation = unsafe { text(operation, "operation") }?;
            let options = unsafe { text(options_json, "options JSON") }?;
            let progress = crate::CallbackProgress {
                callbacks: unsafe { &*callbacks },
                failed: std::sync::atomic::AtomicBool::new(false),
            };
            let result = crate::execute_reader_json_with_progress(
                operation,
                options,
                &mut CallbackStream(archive),
                Some(&progress),
            );
            if progress.failed.load(std::sync::atomic::Ordering::Acquire) {
                return Err("progress callback failed".to_owned());
            }
            crate::write_string(response_json, result?)
                .map_err(|_| "could not allocate JSON response".to_owned())
        })),
        error_message,
    )
}

#[cfg(test)]
mod recovery_tests {
    use super::*;
    use std::io::Cursor;
    use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::thread;

    #[derive(Clone, Copy)]
    enum Fault {
        PartialBlock,
        LostAcknowledgement,
    }

    struct Connection {
        socket: TcpStream,
        fault: Option<Fault>,
        writes: usize,
        releases: Arc<AtomicUsize>,
    }

    struct Connector {
        address: SocketAddr,
        listener: Option<TcpListener>,
        fault: Option<Fault>,
        attempts: usize,
        releases: Arc<AtomicUsize>,
    }

    fn status(error: io::Error) -> i32 {
        match error.kind() {
            io::ErrorKind::UnexpectedEof => 2,
            io::ErrorKind::BrokenPipe => 3,
            io::ErrorKind::ConnectionAborted => 4,
            io::ErrorKind::ConnectionReset => 5,
            io::ErrorKind::ConnectionRefused => 6,
            io::ErrorKind::NotConnected => 7,
            io::ErrorKind::TimedOut => 8,
            io::ErrorKind::WouldBlock => 9,
            _ => 1,
        }
    }

    unsafe extern "C" fn socket_read(
        context: *mut c_void,
        buffer: *mut u8,
        capacity: usize,
        count: *mut usize,
    ) -> i32 {
        let connection = unsafe { &mut *context.cast::<Connection>() };
        let buffer = unsafe { std::slice::from_raw_parts_mut(buffer, capacity) };
        match connection.socket.read(buffer) {
            Ok(n) => {
                if n != 0 && matches!(connection.fault, Some(Fault::LostAcknowledgement)) {
                    connection.fault = None;
                    let _ = connection.socket.shutdown(Shutdown::Both);
                    return 5;
                }
                unsafe { *count = n };
                0
            }
            Err(error) => status(error),
        }
    }

    unsafe extern "C" fn socket_write(
        context: *mut c_void,
        buffer: *const u8,
        length: usize,
        count: *mut usize,
    ) -> i32 {
        let connection = unsafe { &mut *context.cast::<Connection>() };
        connection.writes += 1;
        if matches!(connection.fault, Some(Fault::PartialBlock)) && connection.writes > 2 {
            connection.fault = None;
            let _ = connection.socket.shutdown(Shutdown::Both);
            return 5;
        }
        let length =
            if matches!(connection.fault, Some(Fault::PartialBlock)) && connection.writes == 2 {
                length.min(20)
            } else {
                length
            };
        let buffer = unsafe { std::slice::from_raw_parts(buffer, length) };
        match connection.socket.write(buffer) {
            Ok(n) => {
                unsafe { *count = n };
                0
            }
            Err(error) => status(error),
        }
    }

    unsafe extern "C" fn flush(_context: *mut c_void) -> i32 {
        0
    }

    unsafe extern "C" fn release(context: *mut c_void) {
        let connection = unsafe { Box::from_raw(context.cast::<Connection>()) };
        connection.releases.fetch_add(1, Ordering::SeqCst);
    }

    unsafe extern "C" fn connect(context: *mut c_void, output: *mut CRecoveryConnection) -> i32 {
        let connector = unsafe { &mut *context.cast::<Connector>() };
        connector.attempts += 1;
        let socket = match &connector.listener {
            Some(listener) => listener.accept().map(|(socket, _)| socket),
            None => TcpStream::connect(connector.address),
        };
        let socket = match socket {
            Ok(socket) => socket,
            Err(error) => return status(error),
        };
        if let Err(error) = socket
            .set_read_timeout(Some(Duration::from_secs(3)))
            .and_then(|_| socket.set_write_timeout(Some(Duration::from_secs(3))))
        {
            return status(error);
        }
        let connection = Box::new(Connection {
            socket,
            fault: if connector.attempts == 1 {
                connector.fault
            } else {
                None
            },
            writes: 0,
            releases: connector.releases.clone(),
        });
        unsafe {
            *output = CRecoveryConnection {
                stream: CStream {
                    context: Box::into_raw(connection).cast(),
                    read: Some(socket_read),
                    write: Some(socket_write),
                    seek: None,
                },
                flush: Some(flush),
                release: Some(release),
            };
        }
        0
    }

    unsafe extern "C" fn read_cursor(
        context: *mut c_void,
        buffer: *mut u8,
        capacity: usize,
        count: *mut usize,
    ) -> i32 {
        let cursor = unsafe { &mut *context.cast::<Cursor<Vec<u8>>>() };
        let buffer = unsafe { std::slice::from_raw_parts_mut(buffer, capacity) };
        match cursor.read(buffer) {
            Ok(n) => {
                unsafe { *count = n };
                0
            }
            Err(_) => 1,
        }
    }

    unsafe extern "C" fn write_cursor(
        context: *mut c_void,
        buffer: *const u8,
        length: usize,
        count: *mut usize,
    ) -> i32 {
        let cursor = unsafe { &mut *context.cast::<Cursor<Vec<u8>>>() };
        let buffer = unsafe { std::slice::from_raw_parts(buffer, length) };
        match cursor.write(buffer) {
            Ok(n) => {
                unsafe { *count = n };
                0
            }
            Err(_) => 1,
        }
    }

    fn cursor_stream(cursor: &mut Cursor<Vec<u8>>) -> CStream {
        CStream {
            context: (cursor as *mut Cursor<Vec<u8>>).cast(),
            read: Some(read_cursor),
            write: Some(write_cursor),
            seek: None,
        }
    }

    fn assert_success(status: i32, error: *mut c_char) {
        let message = if error.is_null() {
            String::new()
        } else {
            let message = unsafe { CStr::from_ptr(error) }
                .to_string_lossy()
                .into_owned();
            unsafe { crate::czarlib_string_free(error) };
            message
        };
        assert_eq!(status, 0, "{message}");
    }

    fn test_reconnect(fault: Fault) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let receiver_releases = Arc::new(AtomicUsize::new(0));
        let receiver_releases_thread = receiver_releases.clone();
        let receiver = thread::spawn(move || {
            let mut connector = Connector {
                address,
                listener: Some(listener),
                fault: None,
                attempts: 0,
                releases: receiver_releases_thread,
            };
            let mut output = Cursor::new(Vec::new());
            let stream = cursor_stream(&mut output);
            let mut error = std::ptr::null_mut();
            let result = unsafe {
                czarlib_receive_recoverable_stream(
                    &stream,
                    (&mut connector as *mut Connector).cast(),
                    Some(connect),
                    3,
                    0,
                    &mut error,
                )
            };
            assert_success(result, error);
            (output.into_inner(), connector.attempts)
        });
        let payload: Vec<u8> = (0..1_060_000).map(|i| (i % 251) as u8).collect();
        let mut source = Cursor::new(payload.clone());
        let stream = cursor_stream(&mut source);
        let sender_releases = Arc::new(AtomicUsize::new(0));
        let mut connector = Connector {
            address,
            listener: None,
            fault: Some(fault),
            attempts: 0,
            releases: sender_releases.clone(),
        };
        let mut error = std::ptr::null_mut();
        let result = unsafe {
            czarlib_send_recoverable_stream(
                &stream,
                (&mut connector as *mut Connector).cast(),
                Some(connect),
                3,
                0,
                &mut error,
            )
        };
        assert_success(result, error);
        let (output, receiver_attempts) = receiver.join().unwrap();
        assert_eq!(output, payload);
        assert_eq!(connector.attempts, 2);
        assert_eq!(receiver_attempts, 2);
        assert_eq!(sender_releases.load(Ordering::SeqCst), 2);
        assert_eq!(receiver_releases.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn retransmits_partial_blocks_and_lost_acknowledgements() {
        test_reconnect(Fault::PartialBlock);
        test_reconnect(Fault::LostAcknowledgement);
    }

    unsafe extern "C" fn refused(context: *mut c_void, _: *mut CRecoveryConnection) -> i32 {
        let attempts = unsafe { &mut *context.cast::<usize>() };
        *attempts += 1;
        6
    }

    unsafe extern "C" fn malformed(context: *mut c_void, out: *mut CRecoveryConnection) -> i32 {
        unsafe {
            (*out).stream.context = context;
            (*out).release = Some(release_counter);
        }
        0
    }

    unsafe extern "C" fn release_counter(context: *mut c_void) {
        let releases = unsafe { &mut *context.cast::<usize>() };
        *releases += 1;
    }

    #[test]
    fn validates_callbacks_and_limits_retries() {
        let mut source = Cursor::new(vec![1]);
        let stream = cursor_stream(&mut source);
        let mut error = std::ptr::null_mut();
        let mut attempts = 0_usize;
        let status = unsafe {
            czarlib_send_recoverable_stream(
                &stream,
                (&mut attempts as *mut usize).cast(),
                Some(refused),
                2,
                0,
                &mut error,
            )
        };
        assert_eq!(status, 1);
        assert_eq!(attempts, 3);
        assert!(
            unsafe { CStr::from_ptr(error) }
                .to_string_lossy()
                .contains("status 6")
        );
        unsafe { crate::czarlib_string_free(error) };
        let mut releases = 0_usize;
        source.set_position(0);
        let status = unsafe {
            czarlib_send_recoverable_stream(
                &stream,
                (&mut releases as *mut usize).cast(),
                Some(malformed),
                2,
                0,
                &mut error,
            )
        };
        assert_eq!(status, 1);
        assert_eq!(releases, 1);
        assert!(
            unsafe { CStr::from_ptr(error) }
                .to_string_lossy()
                .contains("requires read")
        );
        unsafe { crate::czarlib_string_free(error) };
        let status = unsafe {
            czarlib_send_recoverable_stream(&stream, std::ptr::null_mut(), None, 0, 0, &mut error)
        };
        assert_eq!(status, 2);
        assert!(error.is_null());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CString;
    use std::io::Cursor;

    #[derive(Default)]
    struct ReaderProgress {
        bytes: u64,
        cancel_after: Option<u64>,
        fail: bool,
    }

    unsafe extern "C" fn reader_event(
        context: *mut c_void,
        kind: u32,
        _message: *const c_char,
        value: u64,
    ) -> i32 {
        let state = unsafe { &mut *context.cast::<ReaderProgress>() };
        assert_eq!(kind, 1);
        state.bytes += value;
        i32::from(state.fail)
    }

    unsafe extern "C" fn reader_cancel(context: *mut c_void) -> i32 {
        let state = unsafe { &*context.cast::<ReaderProgress>() };
        i32::from(state.cancel_after.is_some_and(|limit| state.bytes >= limit))
    }

    unsafe extern "C" fn read(
        context: *mut c_void,
        buffer: *mut u8,
        capacity: usize,
        count: *mut usize,
    ) -> i32 {
        let reader = unsafe { &mut *context.cast::<Cursor<Vec<u8>>>() };
        let buffer = unsafe { std::slice::from_raw_parts_mut(buffer, capacity.min(37)) };
        match reader.read(buffer) {
            Ok(n) => {
                unsafe { *count = n };
                0
            }
            Err(_) => 1,
        }
    }

    unsafe extern "C" fn write(
        context: *mut c_void,
        buffer: *const u8,
        length: usize,
        count: *mut usize,
    ) -> i32 {
        let writer = unsafe { &mut *context.cast::<Cursor<Vec<u8>>>() };
        let buffer = unsafe { std::slice::from_raw_parts(buffer, length.min(41)) };
        match writer.write(buffer) {
            Ok(n) => {
                unsafe { *count = n };
                0
            }
            Err(_) => 1,
        }
    }

    unsafe extern "C" fn seek(
        context: *mut c_void,
        origin: i32,
        offset: i64,
        position: *mut u64,
    ) -> i32 {
        let stream = unsafe { &mut *context.cast::<Cursor<Vec<u8>>>() };
        let from = match origin {
            0 if offset >= 0 => SeekFrom::Start(offset as u64),
            1 => SeekFrom::Current(offset),
            2 => SeekFrom::End(offset),
            _ => return 1,
        };
        match stream.seek(from) {
            Ok(pos) => {
                unsafe { *position = pos };
                0
            }
            Err(_) => 1,
        }
    }

    unsafe extern "C" fn invalid_read(
        _context: *mut c_void,
        _buffer: *mut u8,
        capacity: usize,
        count: *mut usize,
    ) -> i32 {
        unsafe { *count = capacity + 1 };
        0
    }

    fn stream(cursor: &mut Cursor<Vec<u8>>) -> CStream {
        CStream {
            context: (cursor as *mut Cursor<Vec<u8>>).cast(),
            read: Some(read),
            write: Some(write),
            seek: Some(seek),
        }
    }

    unsafe extern "C" fn flush(_context: *mut c_void) -> i32 {
        0
    }

    unsafe extern "C" fn invalid_write(
        _context: *mut c_void,
        _buffer: *const u8,
        length: usize,
        count: *mut usize,
    ) -> i32 {
        unsafe { *count = length + 1 };
        0
    }

    fn take_error(error: *mut c_char) -> String {
        assert!(!error.is_null());
        let message = unsafe { CStr::from_ptr(error) }
            .to_string_lossy()
            .into_owned();
        unsafe { crate::czarlib_string_free(error) };
        message
    }

    #[test]
    fn compressed_transport_legacy_and_partial_writes() {
        let mut cursor = Cursor::new(Vec::new());
        let transport = stream(&mut cursor);
        let mut handle = std::ptr::null_mut();
        let mut error = std::ptr::null_mut();
        let mut count = 0;
        let data = vec![42; operations::COMPRESSED_STREAM_BLOCK_SIZE + 13];
        unsafe {
            assert_eq!(
                czarlib_compressed_stream_new(
                    &transport,
                    Some(flush),
                    1,
                    std::ptr::null(),
                    std::ptr::null(),
                    &mut handle,
                    &mut error,
                ),
                0
            );
            assert_eq!(
                czarlib_compressed_stream_write(
                    handle,
                    data.as_ptr(),
                    data.len(),
                    &mut count,
                    &mut error,
                ),
                0
            );
            assert_eq!(count, operations::COMPRESSED_STREAM_BLOCK_SIZE);
            assert_eq!(
                czarlib_compressed_stream_write(
                    handle,
                    data[count..].as_ptr(),
                    data.len() - count,
                    &mut count,
                    &mut error,
                ),
                0
            );
            assert_eq!(count, 13);
            assert_eq!(czarlib_compressed_stream_flush(handle, &mut error), 0);
            let mut id = CStreamBlockId::default();
            let mut present = -1;
            assert_eq!(
                czarlib_compressed_stream_block_id(handle, 0, &mut id, &mut present, &mut error),
                0
            );
            assert_eq!(present, 0);
            czarlib_compressed_stream_free(handle);
            cursor.set_position(0);
            assert_eq!(
                czarlib_compressed_stream_new(
                    &transport,
                    Some(flush),
                    1,
                    std::ptr::null(),
                    std::ptr::null(),
                    &mut handle,
                    &mut error,
                ),
                0
            );
            let mut result = vec![0; data.len()];
            let mut offset = 0;
            while offset < result.len() {
                assert_eq!(
                    czarlib_compressed_stream_read(
                        handle,
                        result[offset..].as_mut_ptr(),
                        result.len() - offset,
                        &mut count,
                        &mut error,
                    ),
                    0
                );
                assert!(count > 0);
                offset += count;
            }
            assert_eq!(result, data);
            assert_eq!(
                czarlib_compressed_stream_block_id(handle, 1, &mut id, &mut present, &mut error),
                0
            );
            assert_eq!(present, 0);
            czarlib_compressed_stream_free(handle);
        }
        assert!(error.is_null());
    }

    #[test]
    fn compressed_transport_rejects_bad_inputs_and_callbacks() {
        let mut cursor = Cursor::new(Vec::new());
        let mut transport = stream(&mut cursor);
        let mut handle = std::ptr::null_mut();
        let mut error = std::ptr::null_mut();
        let mut count = 99;
        let mut byte = 0;
        unsafe {
            assert_eq!(
                czarlib_compressed_stream_new(
                    &transport,
                    None,
                    0,
                    std::ptr::null(),
                    std::ptr::null(),
                    &mut handle,
                    &mut error,
                ),
                2
            );
            assert!(handle.is_null() && error.is_null());
            let resume = CStreamBlockId::default();
            assert_eq!(
                czarlib_compressed_stream_new(
                    &transport,
                    Some(flush),
                    1,
                    &resume,
                    std::ptr::null(),
                    &mut handle,
                    &mut error,
                ),
                2
            );
            transport.write = None;
            assert_eq!(
                czarlib_compressed_stream_new(
                    &transport,
                    None,
                    0,
                    std::ptr::null(),
                    std::ptr::null(),
                    &mut handle,
                    &mut error,
                ),
                0
            );
            assert_eq!(
                czarlib_compressed_stream_write(handle, &byte, 1, &mut count, &mut error),
                1
            );
            assert_eq!(count, 0);
            assert!(take_error(error).contains("no write callback"));
            count = 99;
            assert_eq!(
                czarlib_compressed_stream_read(
                    handle,
                    std::ptr::null_mut(),
                    1,
                    &mut count,
                    &mut error
                ),
                2
            );
            assert_eq!(count, 0);
            assert!(error.is_null());
            assert_eq!(
                czarlib_compressed_stream_read(
                    handle,
                    &mut byte,
                    usize::MAX,
                    &mut count,
                    &mut error
                ),
                2
            );
            let mut id = resume;
            let mut present = -1;
            assert_eq!(
                czarlib_compressed_stream_block_id(handle, 9, &mut id, &mut present, &mut error),
                2
            );
            assert_eq!(present, 0);
            assert_eq!(id.block_index, 0);
            czarlib_compressed_stream_free(handle);

            transport.read = None;
            transport.write = Some(invalid_write);
            assert_eq!(
                czarlib_compressed_stream_new(
                    &transport,
                    Some(flush),
                    0,
                    std::ptr::null(),
                    std::ptr::null(),
                    &mut handle,
                    &mut error,
                ),
                0
            );
            assert_eq!(
                czarlib_compressed_stream_read(handle, &mut byte, 1, &mut count, &mut error),
                1
            );
            assert!(take_error(error).contains("no read callback"));
            assert_eq!(
                czarlib_compressed_stream_write(handle, &byte, 1, &mut count, &mut error),
                0
            );
            assert_eq!(czarlib_compressed_stream_flush(handle, &mut error), 1);
            assert!(take_error(error).contains("out-of-range count"));
            assert_eq!(czarlib_compressed_stream_flush(handle, &mut error), 1);
            assert!(take_error(error).contains("resume on a new stream"));
            czarlib_compressed_stream_free(handle);
        }
    }

    #[test]
    fn streaming_creation_accepts_explicit_entries_and_metadata() {
        let options = CString::new(
            r#"{
            "directories":["empty"],
            "entries":[
                {"type":"symlink","path":"link","target":"file"},
                {"type":"named_pipe","path":"pipe"},
                {"type":"unix_socket","path":"socket"},
                {"type":"character_device","path":"char","major":1,"minor":2},
                {"type":"block_device","path":"block","major":3,"minor":4}
            ],
            "entry_metadata":[{"path":"empty","platform":"unix","owner":42,
                "group":43,"permissions":448,"modified_unix_millis":-123,
                "created_unix_millis":456,"accessed_unix_millis":789}]
        }"#,
        )
        .unwrap();
        let mut archive = Cursor::new(Vec::new());
        let archive_stream = stream(&mut archive);
        let mut error = std::ptr::null_mut();
        assert_eq!(
            unsafe {
                czarlib_create_archive_from_readers(
                    &archive_stream,
                    std::ptr::null(),
                    0,
                    options.as_ptr(),
                    &mut error,
                )
            },
            0
        );
        assert!(error.is_null());
        let offset = u64::from_le_bytes(archive.get_ref()[4..12].try_into().unwrap());
        archive.set_position(offset);
        let frame = zarlib::HeaderFrame::read_from(&mut archive, 4 * 1024 * 1024).unwrap();
        let header =
            zarlib::LogicalHeader::decode(&frame.uncompressed(4 * 1024 * 1024).unwrap()).unwrap();
        assert_eq!(header.changes.len(), 6);
        assert!(header.changes.iter().any(|entry| matches!(entry, zarlib::TocChange::PutSymlink { target, .. } if target == "file")));
        assert!(header.changes.iter().any(|entry| matches!(entry, zarlib::TocChange::PutUnixSocket { path } if path.as_str() == "socket")));
        assert!(header.changes.iter().any(|entry| matches!(
            entry,
            zarlib::TocChange::PutDevice {
                kind: zarlib::DeviceKind::Character,
                major: 1,
                minor: 2,
                ..
            }
        )));
        assert!(header.changes.iter().any(|entry| matches!(
            entry,
            zarlib::TocChange::PutDevice {
                kind: zarlib::DeviceKind::Block,
                major: 3,
                minor: 4,
                ..
            }
        )));
        let metadata = &header.entry_metadata[0];
        assert_eq!(
            (metadata.owner, metadata.group, metadata.permissions),
            (Some(42), Some(43), Some(448))
        );
        assert_eq!(
            (
                metadata.modified_unix_millis,
                metadata.created_unix_millis,
                metadata.accessed_unix_millis
            ),
            (Some(-123), Some(456), Some(789))
        );

        for invalid in [
            r#"{"entries":[{"type":"symlink","path":"bad"}]}"#,
            r#"{"entries":[{"type":"named_pipe","path":"bad","target":"x"}]}"#,
            r#"{"entry_metadata":[{"path":"empty","platform":"unix","owner":-1}]}"#,
        ] {
            assert!(parse_stream_entries_json(invalid).is_err());
        }
        let duplicate = CString::new(r#"{"directories":["dup","dup"]}"#).unwrap();
        let mut empty = Cursor::new(Vec::new());
        let output = stream(&mut empty);
        assert_eq!(
            unsafe {
                czarlib_create_archive_from_readers(
                    &output,
                    std::ptr::null(),
                    0,
                    duplicate.as_ptr(),
                    &mut error,
                )
            },
            1
        );
        assert!(take_error(error).contains("duplicate"));
        assert!(empty.get_ref().is_empty());
    }

    #[test]
    fn stream_entry_parser_accepts_supported_windows_reparse_points() {
        let json = r#"{"entries":[{"type":"windows_reparse_point","path":"link","tag":2684354572,"data":[0,0,2,0,2,0,2,0,1,0,0,0,120,0,120,0],"is_directory":false}]}"#;
        let (entries, _) = parse_stream_entries_json(json).unwrap();
        assert!(matches!(
            &entries[0],
            TocChange::PutWindowsReparsePoint {
                path,
                tag: 0xa000000c,
                data,
                is_directory: false,
            } if path.as_str() == "link" && data.len() == 16
        ));
    }

    #[test]
    fn callback_streams_round_trip_and_reject_bad_callbacks() {
        let data: Vec<u8> = (0..150_000).map(|i| (i % 251) as u8).collect();
        let mut input = Cursor::new(data.clone());
        let mut archive = Cursor::new(Vec::new());
        let name = CString::new("folder/data").unwrap();
        let options = CString::new(r#"{"block_size":65536}"#).unwrap();
        let input_stream = CStreamInput {
            path: name.as_ptr(),
            stream: stream(&mut input),
        };
        let archive_stream = stream(&mut archive);
        let mut error = std::ptr::null_mut();
        let status = unsafe {
            czarlib_create_archive_from_readers(
                &archive_stream,
                &input_stream,
                1,
                options.as_ptr(),
                &mut error,
            )
        };
        assert_eq!(status, 0);
        assert!(error.is_null());

        let limits = serde_json::json!({
            "max_archive_bytes": 1000000, "max_commits": 20,
            "max_total_header_size": 1000000, "max_frame_payload_size": 1000000,
            "max_uncompressed_block_size": 1000000, "max_blocks": 100,
            "max_logical_header_size": 1000000, "max_memory_kib": 0,
            "max_iterations": 0, "max_parallelism": 0, "max_total_kib_iterations": 0
        });
        let request = CString::new(
            serde_json::json!({
                "limits": limits, "max_total_size": data.len()
            })
            .to_string(),
        )
        .unwrap();
        let operation = CString::new("extract").unwrap();
        let mut response = std::ptr::null_mut();
        let status = unsafe {
            czarlib_execute_reader_json(
                &archive_stream,
                operation.as_ptr(),
                request.as_ptr(),
                &mut response,
                &mut error,
            )
        };
        assert_eq!(status, 0);
        assert!(error.is_null());
        let extracted: serde_json::Value =
            serde_json::from_str(unsafe { CStr::from_ptr(response) }.to_str().unwrap()).unwrap();
        assert_eq!(extracted["folder/data"], serde_json::json!(data));
        unsafe { crate::czarlib_string_free(response) };

        let mut state = ReaderProgress::default();
        let callbacks = crate::CProgressCallbacks {
            context: (&mut state as *mut ReaderProgress).cast(),
            event: Some(reader_event),
            is_cancelled: Some(reader_cancel),
            confirm_overwrite: None,
        };
        let status = unsafe {
            czarlib_execute_reader_json_with_callbacks(
                &archive_stream,
                operation.as_ptr(),
                request.as_ptr(),
                &callbacks,
                &mut response,
                &mut error,
            )
        };
        assert_eq!(status, 0);
        assert!(state.bytes > 0);
        unsafe { crate::czarlib_string_free(response) };
        state.bytes = 0;
        state.cancel_after = Some(100);
        assert_eq!((state.bytes, state.cancel_after), (0, Some(100)));
        let status = unsafe {
            czarlib_execute_reader_json_with_callbacks(
                &archive_stream,
                operation.as_ptr(),
                request.as_ptr(),
                &callbacks,
                &mut response,
                &mut error,
            )
        };
        assert_eq!(status, 1);
        assert!(response.is_null());
        assert!(take_error(error).contains("cancel"));
        state.cancel_after = None;
        state.fail = true;
        assert!(state.cancel_after.is_none() && state.fail);
        let status = unsafe {
            czarlib_execute_reader_json_with_callbacks(
                &archive_stream,
                operation.as_ptr(),
                request.as_ptr(),
                &callbacks,
                &mut response,
                &mut error,
            )
        };
        assert_eq!(status, 1);
        assert!(response.is_null());
        assert!(take_error(error).contains("progress callback failed"));
        error = std::ptr::null_mut();

        let ids = CString::new("commit_ids").unwrap();
        let status = unsafe {
            czarlib_execute_reader_json(
                &archive_stream,
                ids.as_ptr(),
                request.as_ptr(),
                &mut response,
                &mut error,
            )
        };
        assert_eq!(status, 0);
        assert_eq!(
            unsafe { CStr::from_ptr(response) }.to_str().unwrap(),
            r#"["00000001"]"#
        );
        unsafe { crate::czarlib_string_free(response) };

        let request = CString::new(
            serde_json::json!({
                "limits": { "max_archive_bytes": 1, "max_commits": 20,
                    "max_total_header_size": 1000000, "max_frame_payload_size": 1000000,
                    "max_uncompressed_block_size": 1000000, "max_blocks": 100,
                    "max_logical_header_size": 1000000, "max_memory_kib": 0,
                    "max_iterations": 0, "max_parallelism": 0, "max_total_kib_iterations": 0 },
                "max_total_size": data.len()
            })
            .to_string(),
        )
        .unwrap();
        let status = unsafe {
            czarlib_execute_reader_json(
                &archive_stream,
                operation.as_ptr(),
                request.as_ptr(),
                &mut response,
                &mut error,
            )
        };
        assert_eq!(status, 1);
        assert!(response.is_null());
        assert!(take_error(error).contains("limit"));
        error = std::ptr::null_mut();

        let mut output = Cursor::new(Vec::new());
        let output_stream = stream(&mut output);
        let mut written = 0;
        let status = unsafe {
            czarlib_extract_single_file_to_writer(
                &archive_stream,
                name.as_ptr(),
                &output_stream,
                options.as_ptr(),
                &mut written,
                &mut error,
            )
        };
        assert_eq!(status, 0);
        assert!(error.is_null());
        assert_eq!(written, data.len() as u64);
        assert_eq!(output.into_inner(), data);

        let mut archive = Cursor::new(Vec::new());
        let archive_stream = stream(&mut archive);
        let bad_input = CStreamInput {
            path: name.as_ptr(),
            stream: CStream {
                read: Some(invalid_read),
                ..stream(&mut input)
            },
        };
        let status = unsafe {
            czarlib_create_archive_from_readers(
                &archive_stream,
                &bad_input,
                1,
                options.as_ptr(),
                &mut error,
            )
        };
        assert_eq!(status, 1);
        assert!(
            unsafe { CStr::from_ptr(error) }
                .to_str()
                .unwrap()
                .contains("out-of-range count")
        );
        unsafe { crate::czarlib_string_free(error) };

        let automatic = CString::new(r#"{"block_size":0}"#).unwrap();
        let mut archive = Cursor::new(Vec::new());
        let archive_stream = stream(&mut archive);
        let status = unsafe {
            czarlib_create_archive_from_readers(
                &archive_stream,
                std::ptr::null(),
                0,
                automatic.as_ptr(),
                &mut error,
            )
        };
        assert_eq!(status, 1);
        assert!(
            unsafe { CStr::from_ptr(error) }
                .to_str()
                .unwrap()
                .contains("block size")
        );
        unsafe { crate::czarlib_string_free(error) };
    }
}
