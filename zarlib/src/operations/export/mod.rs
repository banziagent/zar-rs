//! Export archives to common external formats.

use crate::TocEntry;
use crate::operations::common::{OverwriteDecision, PasswordSet, Progress};
use crate::operations::extract::{ExistingPolicy, ExtractionOptions, PreparedExtraction};
use crate::operations::filters::FilterSet;
use crate::operations::pipeline::{archive_prefix, filter_tree_entries, scan_tree};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

mod common;
mod rar;
#[path = "7z.rs"]
mod seven_zip;
mod tar;
#[cfg(all(test, feature = "foreign-archives", feature = "encryption"))]
mod tests;
mod zip;

pub use common::{
    ExportCompressionMethod, ExportFormat, ExportOptions, ExportOutcome, ExternalCreateOptions,
    SevenZipFilter,
};
use common::{
    ExportEntry, ExportEntryKind, collect_export_entries, default_compression_for_path,
    external_entries_from_tree, paths_equal, validate_export_options,
    validate_external_output_path, validate_external_output_sources,
};
use rar::write_rar;
use seven_zip::{write_7z, write_7z_tree};
use tar::{write_tar, write_tar_tree};
use zip::{write_zip, write_zip_tree};

#[derive(Clone, Copy)]
enum ExistingDestinationAction {
    Absent,
    Overwrite,
    Skip,
}

fn resolve_existing_policy(
    options: &ExportOptions<'_>,
) -> Result<ExistingPolicy, Box<dyn std::error::Error>> {
    if options.overwrite {
        if options.existing_policy != ExistingPolicy::Error
            && options.existing_policy != ExistingPolicy::Overwrite
        {
            return Err(
                "overwrite cannot be combined with a different existing-file policy".into(),
            );
        }
        return Ok(ExistingPolicy::Overwrite);
    }
    Ok(options.existing_policy)
}

/// Creates an external archive from source paths using format defaults.
pub fn create_external_archive(
    output: &Path,
    paths: &[PathBuf],
) -> Result<(), Box<dyn std::error::Error>> {
    create_external_archive_with_progress(
        output,
        paths,
        ExternalCreateOptions::default(),
        None,
        &FilterSet::default(),
    )
}

/// Creates a ZIP, 7z, RAR, or TAR-family archive directly from source paths.
///
/// Unlike exporting a ZAR archive, this scans source files and writes them into
/// the selected external container without staging an intermediate ZAR archive.
/// The output format and default compression method are inferred from `output`.
pub fn create_external_archive_with_progress(
    output: &Path,
    paths: &[PathBuf],
    options: ExternalCreateOptions<'_>,
    progress: Option<&dyn Progress>,
    filters: &FilterSet,
) -> Result<(), Box<dyn std::error::Error>> {
    let format = ExportFormat::from_path(output)?;
    let compression_method = options
        .compression_method
        .unwrap_or_else(|| default_compression_for_path(format, output));
    validate_export_options(format, output, options, compression_method)?;
    validate_external_output_path(output, options.overwrite)?;
    let progress = crate::operations::common::ProgressReporter::new(progress);
    progress.check_cancelled()?;

    let cwd = std::env::current_dir()?;
    if paths.is_empty() {
        return Err("at least one source path is required".into());
    }
    validate_external_output_sources(output, paths, &cwd)?;
    let mut tree_entries = Vec::new();
    for path in paths {
        let path = if path.is_absolute() {
            path.clone()
        } else {
            cwd.join(path)
        };
        let prefix = archive_prefix(&path, &cwd)?;
        tree_entries.extend(scan_tree(&path, &prefix)?);
    }
    let tree_entries = filter_tree_entries(tree_entries, filters);
    let entries = external_entries_from_tree(tree_entries)?;
    let output_size = entries.iter().try_fold(0_u64, |total, entry| {
        total
            .checked_add(entry.output_size(format))
            .ok_or_else(|| io::Error::other("export size exceeds supported range"))
    })?;

    let output_parent = output
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    if !output_parent.is_dir() {
        return Err(format!(
            "output parent is not a directory: {}",
            output_parent.display()
        )
        .into());
    }
    let temporary_output = tempfile::Builder::new()
        .prefix(".zar-create-external-")
        .tempfile_in(output_parent)?
        .into_temp_path();
    progress.start_phase(
        match format {
            ExportFormat::Zip => "Writing ZIP archive",
            ExportFormat::SevenZip => "Writing 7-Zip archive",
            ExportFormat::Rar => "Writing RAR archive",
            ExportFormat::Tar => "Writing TAR archive",
        },
        if matches!(format, ExportFormat::SevenZip | ExportFormat::Rar) {
            0
        } else {
            output_size
        },
    );
    match format {
        ExportFormat::Zip => write_zip_tree(
            &temporary_output,
            &entries,
            options.compression_level,
            compression_method,
            options.password,
            progress.0,
        )?,
        ExportFormat::SevenZip => write_7z_tree(
            &temporary_output,
            &entries,
            options.compression_level,
            compression_method,
            options.seven_zip_filter,
            options.password,
            progress.0,
        )?,
        ExportFormat::Rar => write_rar(
            &temporary_output,
            &entries,
            options.compression_level,
            compression_method,
            options.password,
            progress.0,
        )?,
        ExportFormat::Tar => write_tar_tree(
            &temporary_output,
            &entries,
            compression_method,
            options.compression_level,
            progress.0,
        )?,
    }
    progress.check_cancelled()?;
    if options.overwrite {
        temporary_output.persist(output)?;
    } else {
        temporary_output.persist_noclobber(output)?;
    }
    Ok(())
}

pub fn export_archive_with_progress(
    archive: &str,
    output: &Path,
    options: ExportOptions<'_>,
    passwords: &PasswordSet,
    progress: Option<&dyn Progress>,
) -> Result<(), Box<dyn std::error::Error>> {
    export_archive_with_progress_outcome(archive, output, options, passwords, progress).map(|_| ())
}

/// Exports an archive and reports whether the destination was written or skipped.
pub fn export_archive_with_progress_outcome(
    archive: &str,
    output: &Path,
    options: ExportOptions<'_>,
    passwords: &PasswordSet,
    progress: Option<&dyn Progress>,
) -> Result<ExportOutcome, Box<dyn std::error::Error>> {
    let format = ExportFormat::from_path(output)?;
    let compression_method = options
        .compression_method
        .unwrap_or_else(|| default_compression_for_path(format, output));
    validate_export_options(
        format,
        output,
        ExternalCreateOptions {
            compression_level: options.compression_level,
            compression_method: Some(compression_method),
            seven_zip_filter: options.seven_zip_filter,
            password: options.password,
            overwrite: options.overwrite,
        },
        compression_method,
    )?;
    let existing_policy = resolve_existing_policy(&options)?;
    let progress = crate::operations::common::ProgressReporter::new(progress);
    crate::operations::extract::validate_interactive_policies(
        progress.0.is_some_and(Progress::is_interactive),
        options.collision_policy,
        existing_policy,
    )?;
    validate_export_paths(archive, output)?;
    progress.check_cancelled()?;
    let existing_action = existing_destination_action(output, existing_policy, &progress)?;
    if matches!(existing_action, ExistingDestinationAction::Skip) {
        return Ok(ExportOutcome::Skipped);
    }

    progress.set_message("Validating archive contents");
    let prepared =
        PreparedExtraction::new_complete_with_progress(archive, options.to, passwords, progress.0)?;
    let extraction_directory = tempfile::Builder::new()
        .prefix("zar-export-contents-")
        .tempdir()?;
    progress.set_message("Preparing archive contents");
    prepared.extract(
        extraction_directory.path(),
        ExtractionOptions {
            dry_run: false,
            to: options.to,
            collision_policy: options.collision_policy,
            existing_policy,
            restore_metadata: true,
            restore_symlinks: false,
            allow_external_link_targets: false,
            restore_devices: false,
            strip_top_level: false,
        },
        progress.0,
        &FilterSet::default(),
    )?;
    progress.check_cancelled()?;

    let mut entries = collect_export_entries(extraction_directory.path())?;
    for (path, entry) in prepared.toc().iter() {
        let kind = match entry {
            TocEntry::File(_) | TocEntry::Directory => continue,
            TocEntry::Symlink { target } => ExportEntryKind::Symlink(target.clone()),
            TocEntry::WindowsReparsePoint {
                tag,
                data,
                is_directory,
            } => ExportEntryKind::WindowsReparsePoint {
                tag: *tag,
                data: data.clone(),
                is_directory: *is_directory,
            },
            TocEntry::NamedPipe => ExportEntryKind::NamedPipe,
            TocEntry::UnixSocket => ExportEntryKind::UnixSocket,
            TocEntry::Device { kind, major, minor } => ExportEntryKind::Device {
                kind: *kind,
                major: *major,
                minor: *minor,
            },
        };
        let metadata = prepared.entry_metadata().get(path);
        let permissions = metadata
            .filter(|metadata| metadata.platform == "unix")
            .and_then(|metadata| metadata.permissions);
        let modified = metadata
            .and_then(|metadata| metadata.modified_unix_millis)
            .and_then(crate::operations::common::unix_millis_to_system_time);
        let created = metadata
            .and_then(|metadata| metadata.created_unix_millis)
            .and_then(crate::operations::common::unix_millis_to_system_time);
        let accessed = metadata
            .and_then(|metadata| metadata.accessed_unix_millis)
            .and_then(crate::operations::common::unix_millis_to_system_time);
        let is_directory = matches!(
            kind,
            ExportEntryKind::WindowsReparsePoint {
                is_directory: true,
                ..
            }
        );
        let payload = ExportEntry::embedded_data(&kind)?;
        entries.push(ExportEntry {
            source: PathBuf::new(),
            archive_path: path.as_str().to_owned(),
            kind,
            payload,
            is_directory,
            size: 0,
            #[cfg(unix)]
            mode: permissions.unwrap_or(0),
            permissions,
            modified,
            created,
            accessed,
        });
    }
    entries.sort_by(|left, right| left.archive_path.cmp(&right.archive_path));
    let output_size = entries.iter().try_fold(0_u64, |total, entry| {
        total
            .checked_add(entry.output_size(format))
            .ok_or_else(|| io::Error::other("export size exceeds supported range"))
    })?;
    let output_parent = output
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let temporary_output = tempfile::Builder::new()
        .prefix(".zar-export-")
        .tempfile_in(output_parent)?
        .into_temp_path();

    progress.start_phase(
        match format {
            ExportFormat::Zip => "Writing ZIP archive",
            ExportFormat::SevenZip => "Writing 7-Zip archive",
            ExportFormat::Rar => "Writing RAR archive",
            ExportFormat::Tar => "Writing TAR archive",
        },
        if matches!(format, ExportFormat::SevenZip | ExportFormat::Rar) {
            0
        } else {
            output_size
        },
    );
    match format {
        ExportFormat::Zip => write_zip(
            &temporary_output,
            &entries,
            options.compression_level,
            compression_method,
            options.password,
            progress.0,
        )?,
        ExportFormat::SevenZip => write_7z(
            &temporary_output,
            &entries,
            options.compression_level,
            compression_method,
            options.seven_zip_filter,
            options.password,
            progress.0,
        )?,
        ExportFormat::Rar => write_rar(
            &temporary_output,
            &entries,
            options.compression_level,
            compression_method,
            options.password,
            progress.0,
        )?,
        ExportFormat::Tar => write_tar(
            &temporary_output,
            &entries,
            compression_method,
            options.compression_level,
            progress.0,
        )?,
    }
    progress.check_cancelled()?;
    let existing_action =
        if output.exists() && matches!(existing_action, ExistingDestinationAction::Absent) {
            existing_destination_action(output, existing_policy, &progress)?
        } else {
            existing_action
        };
    match existing_action {
        ExistingDestinationAction::Absent => {
            temporary_output.persist_noclobber(output)?;
        }
        ExistingDestinationAction::Overwrite => {
            temporary_output.persist(output)?;
        }
        ExistingDestinationAction::Skip => return Ok(ExportOutcome::Skipped),
    }
    Ok(ExportOutcome::Exported)
}

fn validate_export_paths(archive: &str, output: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let archive = fs::canonicalize(archive)?;
    let output_parent = output
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let output_name = output.file_name().ok_or("export path must name a file")?;
    let output_parent = fs::canonicalize(output_parent)?;
    let destination = output_parent.join(output_name);
    let existing_destination = if destination.exists() {
        fs::canonicalize(&destination)?
    } else {
        destination
    };
    if paths_equal(&archive, &existing_destination) {
        return Err("export destination must differ from the source archive".into());
    }
    if output.is_dir() {
        return Err("export destination is a directory".into());
    }
    Ok(())
}

fn existing_destination_action(
    output: &Path,
    policy: ExistingPolicy,
    progress: &crate::operations::common::ProgressReporter,
) -> Result<ExistingDestinationAction, Box<dyn std::error::Error>> {
    if !output.exists() {
        return Ok(ExistingDestinationAction::Absent);
    }
    match policy {
        ExistingPolicy::Overwrite => Ok(ExistingDestinationAction::Overwrite),
        ExistingPolicy::Skip => Ok(ExistingDestinationAction::Skip),
        ExistingPolicy::Error => {
            Err(format!("export destination already exists: {}", output.display()).into())
        }
        ExistingPolicy::Ask => {
            let decision = progress
                .0
                .ok_or_else(|| io::Error::other("interactive confirmation is required"))?
                .confirm_overwrite(&format!(
                    "Overwrite `{}`? [y/N/Always/Never] ",
                    output.display()
                ))?;
            match decision {
                OverwriteDecision::Yes | OverwriteDecision::Always => {
                    Ok(ExistingDestinationAction::Overwrite)
                }
                OverwriteDecision::No | OverwriteDecision::Never => {
                    Ok(ExistingDestinationAction::Skip)
                }
            }
        }
    }
}
