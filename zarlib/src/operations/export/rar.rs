//! RAR 5 archive writer implementation.

use crate::operations::common::Progress;
use std::io;
use std::path::Path;
use std::time::SystemTime;
#[cfg(feature = "encryption")]
use zeroize::Zeroizing;

use super::common::{ExportCompressionMethod, ExportEntry, ExportEntryKind};

#[cfg(feature = "foreign-archives")]
pub(super) fn rar_compression_level(level: u8) -> u8 {
    // RAR accepts levels 0 through 5. Round the shared 0-through-9 setting
    // onto that scale; the default level 6 therefore matches native `rar -m3`.
    u8::try_from((u16::from(level) * 5 + 4) / 9).unwrap_or(5)
}

#[cfg(feature = "foreign-archives")]
pub(super) fn rar_timestamp(time: Option<SystemTime>) -> Option<rars::Timestamp> {
    time.and_then(|time| rars::Timestamp::try_from(time).ok())
}

#[cfg(feature = "foreign-archives")]
pub(super) fn set_rar_times(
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

#[cfg(feature = "foreign-archives")]
pub(super) struct RarWriteProgress<'a> {
    pub(super) progress: Option<&'a dyn Progress>,
}

#[cfg(feature = "foreign-archives")]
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

#[cfg(feature = "foreign-archives")]
pub(super) fn write_rar(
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

    #[cfg(not(feature = "encryption"))]
    if password.is_some() {
        return Err("encryption support is disabled for RAR export".into());
    }
    let mut builder = rars::Builder::new(rars::ArchiveVersion::Rar50)
        .compression_level(Some(rar_compression_level(compression_level)))
        .store(method == ExportCompressionMethod::Copy || compression_level == 0);
    #[cfg(feature = "encryption")]
    {
        let password = password.map(|value| Zeroizing::new(value.as_bytes().to_vec()));
        builder = builder
            .password(password.as_ref().map(|value| value.to_vec()))
            .header_encryption(password.is_some());
    }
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
