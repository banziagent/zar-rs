//! Import supported external archives into ZAR operations.

use crate::ArchivePath;
use crate::operations::common::{Progress, ProgressReporter};
use crate::operations::pipeline::{archive_prefix, scan_tree};
#[cfg(feature = "foreign-archives")]
use bzip2::read::MultiBzDecoder;
#[cfg(feature = "foreign-archives")]
use flate2::read::MultiGzDecoder;
#[cfg(feature = "foreign-archives")]
use std::fs::File;
use std::path::{Path, PathBuf};

#[cfg(feature = "foreign-archives")]
mod common;
#[cfg(feature = "foreign-archives")]
#[path = "7z.rs"]
mod seven_zip;
#[cfg(all(test, feature = "foreign-archives", feature = "encryption"))]
mod tests;
mod types;
#[cfg(feature = "foreign-archives")]
mod zip;

#[cfg(feature = "foreign-archives")]
pub(crate) use common::extract_rar_with_password;
#[cfg(feature = "foreign-archives")]
pub(super) use common::{
    complete_external_tree_entries, extract_compressed_file, extract_iso, extract_tar,
    extract_tar_gzip, extract_tar_xz, open_xz_reader,
};
#[cfg(all(test, feature = "foreign-archives", feature = "encryption"))]
#[allow(unused_imports)]
pub(super) use seven_zip::extract_7z;
#[cfg(feature = "foreign-archives")]
pub(super) use seven_zip::{extract_7z_with_password, extract_7z_with_password_and_entries};
pub use types::InputArchivePasswords;
pub(super) use types::{ImportArchiveKind, ScannedInputs};
#[cfg(all(test, feature = "foreign-archives", feature = "encryption"))]
#[allow(unused_imports)]
pub(super) use zip::extract_zip;
#[cfg(feature = "foreign-archives")]
pub(super) use zip::extract_zip_parallel_with_password;

/// Returns whether a path has a supported archive format for importing into ZAR.
pub fn is_supported_import_archive(path: &Path) -> bool {
    cfg!(feature = "foreign-archives") && import_archive_kind(path).is_some()
}

#[cfg(all(test, feature = "foreign-archives", feature = "encryption"))]
pub(super) fn scan_input_paths(
    paths: &[PathBuf],
    cwd: &Path,
    temporary_parent: &Path,
    progress: Option<&dyn Progress>,
) -> Result<ScannedInputs, Box<dyn std::error::Error>> {
    scan_input_paths_with_passwords(
        paths,
        cwd,
        temporary_parent,
        progress,
        &InputArchivePasswords::default(),
    )
}

pub(super) fn scan_input_paths_with_passwords(
    paths: &[PathBuf],
    cwd: &Path,
    temporary_parent: &Path,
    progress: Option<&dyn Progress>,
    input_passwords: &InputArchivePasswords,
) -> Result<ScannedInputs, Box<dyn std::error::Error>> {
    scan_input_paths_in_folder_with_passwords(
        paths,
        cwd,
        temporary_parent,
        progress,
        None,
        input_passwords,
    )
}

pub(super) fn scan_input_paths_in_folder_with_passwords(
    paths: &[PathBuf],
    cwd: &Path,
    temporary_parent: &Path,
    progress: Option<&dyn Progress>,
    folder: Option<&ArchivePath>,
    input_passwords: &InputArchivePasswords,
) -> Result<ScannedInputs, Box<dyn std::error::Error>> {
    let mut entries = Vec::new();
    #[allow(unused_mut)]
    let mut warnings = Vec::new();
    #[allow(unused_mut)]
    let mut temporary_dirs = Vec::new();
    #[allow(unused_mut)]
    let mut temporary_roots = Vec::new();
    let progress = ProgressReporter::new(progress);
    #[cfg(not(feature = "foreign-archives"))]
    let _ = (temporary_parent, input_passwords);

    for input in paths {
        progress.check_cancelled()?;
        let source = if input.is_absolute() {
            input.clone()
        } else {
            cwd.join(input)
        };
        let kind = import_archive_kind(input).filter(|_| source.is_file());
        #[cfg(not(feature = "foreign-archives"))]
        if kind.is_some() {
            return Err(format!(
                "foreign archive support is disabled for {}",
                input.display()
            )
            .into());
        }
        if let Some(kind) = kind {
            #[cfg(not(feature = "foreign-archives"))]
            let _ = kind;
            #[cfg(feature = "foreign-archives")]
            {
                let temporary_dir = tempfile::Builder::new()
                    .prefix(".zarlib-archive-import-")
                    .tempdir_in(temporary_parent)?;
                let temporary_root = temporary_dir.path().canonicalize()?;
                let mut special_entries = Vec::new();
                let input_password = input_passwords.get(input);
                let tar_metadata = match kind {
                    ImportArchiveKind::Zip => {
                        special_entries = extract_zip_parallel_with_password(
                            &source,
                            &temporary_root,
                            &progress,
                            input_password,
                        )?;
                        None
                    }
                    ImportArchiveKind::SevenZip => {
                        special_entries = extract_7z_with_password(
                            &source,
                            &temporary_root,
                            &progress,
                            input_password,
                        )?;
                        None
                    }
                    ImportArchiveKind::Rar => {
                        special_entries = extract_rar_with_password(
                            &source,
                            &temporary_root,
                            &progress,
                            input_password,
                        )?;
                        None
                    }
                    ImportArchiveKind::Iso => {
                        extract_iso(&source, &temporary_root, &progress)?;
                        None
                    }
                    ImportArchiveKind::Tar => Some(extract_tar(
                        File::open(&source)?,
                        &temporary_root,
                        &progress,
                    )?),
                    ImportArchiveKind::TarBzip2 => Some(extract_tar(
                        MultiBzDecoder::new(File::open(&source)?),
                        &temporary_root,
                        &progress,
                    )?),
                    ImportArchiveKind::TarGz => {
                        Some(extract_tar_gzip(&source, &temporary_root, &progress)?)
                    }
                    ImportArchiveKind::TarXz => {
                        Some(extract_tar_xz(&source, &temporary_root, &progress)?)
                    }
                    ImportArchiveKind::TarLzma => Some(extract_tar(
                        lzma_turbo::LzmaReader::with_memory_limit(File::open(&source)?, u64::MAX)?,
                        &temporary_root,
                        &progress,
                    )?),
                    ImportArchiveKind::TarZstd => Some(extract_tar(
                        zstd::stream::read::Decoder::new(File::open(&source)?)?,
                        &temporary_root,
                        &progress,
                    )?),
                    ImportArchiveKind::Bzip2 => extract_compressed_file(
                        MultiBzDecoder::new(File::open(&source)?),
                        &temporary_root,
                        input,
                        ".bz2",
                        &progress,
                    )
                    .map(|()| None)?,
                    ImportArchiveKind::Gzip => extract_compressed_file(
                        MultiGzDecoder::new(File::open(&source)?),
                        &temporary_root,
                        input,
                        ".gz",
                        &progress,
                    )
                    .map(|()| None)?,
                    ImportArchiveKind::Xz => extract_compressed_file(
                        open_xz_reader(&source)?,
                        &temporary_root,
                        input,
                        ".xz",
                        &progress,
                    )
                    .map(|()| None)?,
                    ImportArchiveKind::Zstd => extract_compressed_file(
                        zstd::stream::read::Decoder::new(File::open(&source)?)?,
                        &temporary_root,
                        input,
                        ".zst",
                        &progress,
                    )
                    .map(|()| None)?,
                };
                let scanned_entries = if let Some(tar_metadata) = tar_metadata {
                    let (entries, metadata_warnings) = tar_metadata.into_tree_entries();
                    warnings.extend(metadata_warnings);
                    entries
                } else {
                    let mut entries = scan_tree(&temporary_root, "")?;
                    entries.extend(special_entries);
                    entries
                };
                progress.check_cancelled()?;
                entries.extend(scanned_entries);
                temporary_roots.push(temporary_root);
                temporary_dirs.push(temporary_dir);
            }
        } else {
            let prefix = if folder.is_some() {
                source
                    .file_name()
                    .and_then(|name| name.to_str())
                    .ok_or("input path has no UTF-8 file name")?
                    .to_owned()
            } else {
                archive_prefix(input, cwd)?
            };
            let scanned_entries = scan_tree(&source, &prefix)?;
            progress.check_cancelled()?;
            entries.extend(scanned_entries.into_iter().filter(|entry| {
                !temporary_roots
                    .iter()
                    .any(|root: &PathBuf| entry.source_path.starts_with(root))
            }));
        }
    }

    if let Some(folder) = folder {
        for entry in &mut entries {
            entry.archive_path = format!("{}/{}", folder.as_str(), entry.archive_path);
        }
    }
    Ok(ScannedInputs {
        entries,
        warnings,
        _temporary_dirs: temporary_dirs,
    })
}

pub(super) fn import_archive_kind(path: &Path) -> Option<ImportArchiveKind> {
    let filename = path.file_name()?.to_str()?;
    let filename = filename.to_ascii_lowercase();
    if filename.ends_with(".tar.gz") || filename.ends_with(".tgz") {
        return Some(ImportArchiveKind::TarGz);
    }
    if filename.ends_with(".tar.bz2") || filename.ends_with(".tbz2") {
        return Some(ImportArchiveKind::TarBzip2);
    }
    if filename.ends_with(".tar.xz") || filename.ends_with(".txz") {
        return Some(ImportArchiveKind::TarXz);
    }
    if filename.ends_with(".tar.zst") || filename.ends_with(".tzst") {
        return Some(ImportArchiveKind::TarZstd);
    }
    if filename.ends_with(".tar.lzma") {
        return Some(ImportArchiveKind::TarLzma);
    }
    if filename.ends_with(".gz") {
        return Some(ImportArchiveKind::Gzip);
    }
    if filename.ends_with(".bz2") {
        return Some(ImportArchiveKind::Bzip2);
    }
    if filename.ends_with(".xz") {
        return Some(ImportArchiveKind::Xz);
    }
    if filename.ends_with(".zst") {
        return Some(ImportArchiveKind::Zstd);
    }

    let extension = path.extension()?.to_str()?;
    if extension.eq_ignore_ascii_case("zip") {
        Some(ImportArchiveKind::Zip)
    } else if extension.eq_ignore_ascii_case("7z") {
        Some(ImportArchiveKind::SevenZip)
    } else if extension.eq_ignore_ascii_case("rar") {
        Some(ImportArchiveKind::Rar)
    } else if extension.eq_ignore_ascii_case("iso") {
        Some(ImportArchiveKind::Iso)
    } else if extension.eq_ignore_ascii_case("tar") {
        Some(ImportArchiveKind::Tar)
    } else {
        None
    }
}
