//! Shared input metadata kept available when foreign decoders are disabled.

#[cfg(feature = "foreign-archives")]
use crate::EntryMetadata;
use crate::operations::pipeline::TreeEntry;
use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};
use tempfile::TempDir;
use zeroize::Zeroizing;

/// Passwords for encrypted ZIP, 7z, and RAR source archives, keyed by input path.
///
/// Keys must match source paths passed to create/add or the archive path being extracted.
/// ZIP and RAR passwords are passed as bytes; 7z passwords must contain valid UTF-8 text.
#[derive(Default)]
pub struct InputArchivePasswords {
    entries: HashMap<PathBuf, Zeroizing<Vec<u8>>>,
}

impl InputArchivePasswords {
    /// Associates a source archive path with its password.
    pub fn insert(&mut self, path: impl Into<PathBuf>, password: impl AsRef<[u8]>) {
        self.entries
            .insert(path.into(), Zeroizing::new(password.as_ref().to_vec()));
    }

    /// Returns the password associated with a source archive path.
    pub fn get(&self, path: &Path) -> Option<&[u8]> {
        self.entries.get(path).map(|password| password.as_slice())
    }
}

impl fmt::Debug for InputArchivePasswords {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("InputArchivePasswords")
            .field("entry_count", &self.entries.len())
            .finish()
    }
}

pub(in crate::operations) struct ScannedInputs {
    pub entries: Vec<TreeEntry>,
    pub warnings: Vec<String>,
    pub(super) _temporary_dirs: Vec<TempDir>,
}

#[cfg(feature = "foreign-archives")]
#[derive(Debug)]
pub(in crate::operations) struct TarImportMetadata {
    pub(super) entries: HashMap<String, EntryMetadata>,
    pub(super) warnings: Vec<String>,
    pub(super) special_entries: Vec<TreeEntry>,
    pub(super) tree_entries: Vec<TreeEntry>,
}

#[cfg(feature = "foreign-archives")]
impl TarImportMetadata {
    pub(in crate::operations) fn apply_to_tree_entries(
        mut self,
        entries: &mut Vec<TreeEntry>,
    ) -> Vec<String> {
        for entry in entries.iter_mut() {
            if let Some(metadata) = self.entries.remove(&entry.archive_path) {
                entry.modified_unix_millis = metadata.modified_unix_millis;
                entry.created_unix_millis = metadata.created_unix_millis;
                entry.accessed_unix_millis = metadata.accessed_unix_millis;
                entry.archive_metadata = Some(metadata);
            }
        }
        entries.extend(self.special_entries);
        self.warnings
    }

    pub(in crate::operations) fn into_tree_entries(mut self) -> (Vec<TreeEntry>, Vec<String>) {
        let mut entries = std::mem::take(&mut self.tree_entries);
        let warnings = self.apply_to_tree_entries(&mut entries);
        (entries, warnings)
    }
}

#[derive(Clone, Copy)]
pub(in crate::operations) enum ImportArchiveKind {
    Zip,
    SevenZip,
    Rar,
    Iso,
    Tar,
    TarBzip2,
    TarGz,
    TarXz,
    TarLzma,
    TarZstd,
    Bzip2,
    Gzip,
    Xz,
    Zstd,
}
