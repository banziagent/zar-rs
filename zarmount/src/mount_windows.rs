use clap::Parser;
use projfs_rs::{
    DirectoryEntry, FileDataWriter, NotificationMask, NotificationResult, NotificationType,
    PlaceholderInfo, ProjFsError, ProjFsProvider, VirtualizationSession,
};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};
use windows::Win32::Foundation::ERROR_ACCESS_DENIED;
use zarlib::{
    TocEntry,
    operations::{PasswordSet, PreparedExtraction, parse_commit_id},
};
use zeroize::Zeroizing;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Parser, Debug, Clone)]
#[command(
    version,
    about = "Mount a ZAR archive as a read-only Windows ProjFS filesystem"
)]
pub struct Options {
    /// Archive to mount.
    pub archive: PathBuf,
    /// Mount path or drive letter (e.g. C:\mount or Z:).
    #[arg(required = false)]
    pub target1: Option<String>,
    /// Optional drive letter when target1 is a path (e.g. Z:).
    #[arg(required = false)]
    pub target2: Option<String>,
    /// Open dialog with mount options.
    #[arg(long)]
    pub ask: bool,
    /// Select the archive state through this eight-digit commit ID.
    #[arg(long)]
    pub to: Option<String>,
    /// File containing the default password (one optional trailing newline is removed).
    #[arg(long)]
    pub password_file: Option<PathBuf>,
    /// Commit-specific password file, as COMMIT_ID=PATH. May be repeated.
    #[arg(long, value_name = "COMMIT_ID=PATH")]
    pub password_for: Vec<String>,
}

#[allow(dead_code)]
pub fn password_file(path: &Path) -> Result<Vec<u8>> {
    let mut password = Zeroizing::new(fs::read(path)?);
    if password.last() == Some(&b'\n') {
        password.pop();
        if password.last() == Some(&b'\r') {
            password.pop();
        }
    }
    if password.is_empty() {
        return Err(format!("password file {} is empty", path.display()).into());
    }
    Ok(std::mem::take(&mut *password))
}

/// Build a [`PasswordSet`] from the password-related options.
#[allow(dead_code)]
pub fn build_passwords(
    password_file_path: Option<&Path>,
    password_for: &[String],
) -> Result<PasswordSet> {
    let default = password_file_path.map(password_file).transpose()?;
    let mut passwords = PasswordSet::new(default);
    let mut ids = BTreeMap::new();
    for spec in password_for {
        let (id, path) = spec
            .split_once('=')
            .ok_or("--password-for must be COMMIT_ID=PATH")?;
        if path.is_empty() {
            return Err("--password-for requires a password file path".into());
        }
        let commit = parse_commit_id(id)?;
        if ids.insert(commit, ()).is_some() {
            return Err(format!("password for commit {id} specified more than once").into());
        }
        passwords.insert_for_commit(commit, password_file(Path::new(path))?);
    }
    Ok(passwords)
}

/// The resolved target of a symlink.
enum ResolvedTarget {
    File(u64),
    Directory,
}

/// Resolve a symlink target relative to the symlink's location in the archive.
///
/// Follows the chain of symlinks up to a maximum depth to prevent infinite loops.
/// Returns `None` if the target cannot be resolved (doesn't exist in the archive).
fn resolve_symlink(target: &str, symlink_path: &str, toc: &zarlib::Toc) -> Option<ResolvedTarget> {
    let mut visited = std::collections::HashSet::new();
    let mut current_target = target.to_string();
    let mut current_symlink_path = symlink_path.to_string();
    let max_depth = 64;

    for _ in 0..max_depth {
        if !visited.insert(current_target.clone()) {
            // Cycle detected
            return None;
        }

        // Resolve the target relative to the symlink's parent directory
        let resolved = if current_target.starts_with('/') {
            // Absolute path in the archive — strip leading slash
            current_target.trim_start_matches('/').to_string()
        } else {
            // Relative path — resolve against the symlink's parent
            let parent = match current_symlink_path.rsplit_once('/') {
                Some((parent, _)) => parent.to_string(),
                None => String::new(),
            };
            let mut result = if parent.is_empty() {
                String::new()
            } else {
                parent + "/"
            };
            // Normalize the relative path (handle .. and .)
            for component in current_target.split('/') {
                match component {
                    "." | "" => {}
                    ".." => {
                        let trimmed = result.trim_end_matches('/');
                        if let Some(pos) = trimmed.rfind('/') {
                            result.truncate(pos + 1);
                        } else {
                            result.clear();
                        }
                    }
                    _ => result.push_str(component),
                }
                if !result.is_empty() && !result.ends_with('/') {
                    result.push('/');
                }
            }
            // Remove trailing slash
            if result.ends_with('/') && result.len() > 1 {
                result.truncate(result.len() - 1);
            }
            result
        };

        // Look up the resolved path in the TOC
        let archive_path = zarlib::ArchivePath::new(&resolved).ok()?;
        match toc.get(&archive_path)? {
            TocEntry::File(file) => return Some(ResolvedTarget::File(file.size)),
            TocEntry::Directory => return Some(ResolvedTarget::Directory),
            TocEntry::Symlink { target } => {
                // Follow the chain
                current_target = target.clone();
                current_symlink_path = resolved;
            }
            point @ TocEntry::WindowsReparsePoint { .. } => {
                current_target = point.symbolic_link_target().ok()??;
                current_symlink_path = resolved;
            }
            TocEntry::NamedPipe | TocEntry::UnixSocket | TocEntry::Device { .. } => return None,
        }
    }

    None
}

pub struct ZarSource {
    archive: PreparedExtraction,
    /// Maps path -> entry info (symlinks resolved to their target)
    entries: BTreeMap<String, EntryInfo>,
}

struct EntryInfo {
    is_directory: bool,
    size: u64,
}

impl ZarSource {
    fn new(archive: PreparedExtraction) -> Result<Self> {
        let toc = archive.toc();
        let mut entries: BTreeMap<String, EntryInfo> = BTreeMap::new();

        // Add root directory
        entries.insert(
            String::new(),
            EntryInfo {
                is_directory: true,
                size: 0,
            },
        );

        // First pass: collect all paths and their raw entries
        struct RawEntry {
            entry: TocEntry,
            path: String,
        }
        let mut raw_entries: Vec<RawEntry> = Vec::new();

        for (archive_path, entry) in toc.iter() {
            let path_str = archive_path.as_str().to_string();
            match entry {
                TocEntry::NamedPipe | TocEntry::UnixSocket | TocEntry::Device { .. } => {
                    return Err(format!("unsupported special file in archive: {path_str}").into());
                }
                _ => {}
            }
            raw_entries.push(RawEntry {
                entry: entry.clone(),
                path: path_str,
            });

            // Ensure all parent directory entries exist
            let mut parent = String::new();
            for component in archive_path.as_str().split('/') {
                if !parent.is_empty() {
                    parent.push('/');
                }
                parent.push_str(component);
                entries.entry(parent.clone()).or_insert(EntryInfo {
                    is_directory: true,
                    size: 0,
                });
            }
        }

        // Second pass: resolve symlinks and insert resolved entries
        for raw in &raw_entries {
            match &raw.entry {
                TocEntry::File(file) => {
                    entries.insert(
                        raw.path.clone(),
                        EntryInfo {
                            is_directory: false,
                            size: file.size,
                        },
                    );
                }
                TocEntry::Directory => {
                    entries.insert(
                        raw.path.clone(),
                        EntryInfo {
                            is_directory: true,
                            size: 0,
                        },
                    );
                }
                TocEntry::Symlink { target } => {
                    let resolved = resolve_symlink(target, &raw.path, toc);
                    match resolved {
                        Some(ResolvedTarget::File(size)) => {
                            entries.insert(
                                raw.path.clone(),
                                EntryInfo {
                                    is_directory: false,
                                    size,
                                },
                            );
                        }
                        Some(ResolvedTarget::Directory) => {
                            entries.insert(
                                raw.path.clone(),
                                EntryInfo {
                                    is_directory: true,
                                    size: 0,
                                },
                            );
                        }
                        None => {}
                    }
                }
                TocEntry::WindowsReparsePoint { .. } => {
                    let target = raw
                        .entry
                        .symbolic_link_target()?
                        .ok_or_else(|| format!("missing reparse target for {}", raw.path))?;
                    let resolved = resolve_symlink(&target, &raw.path, toc);
                    match resolved {
                        Some(ResolvedTarget::File(size)) => {
                            entries.insert(
                                raw.path.clone(),
                                EntryInfo {
                                    is_directory: false,
                                    size,
                                },
                            );
                        }
                        Some(ResolvedTarget::Directory) => {
                            entries.insert(
                                raw.path.clone(),
                                EntryInfo {
                                    is_directory: true,
                                    size: 0,
                                },
                            );
                        }
                        None => {}
                    }
                }
                TocEntry::NamedPipe | TocEntry::UnixSocket | TocEntry::Device { .. } => {
                    // Already rejected above, unreachable
                }
            }
        }

        Ok(Self { archive, entries })
    }

    fn list_children(&self, path: &Path) -> Vec<DirectoryEntry> {
        let prefix = path_to_zar_path(path);

        let mut children: Vec<DirectoryEntry> = Vec::new();
        let prefix_slash = if prefix.is_empty() {
            String::new()
        } else {
            format!("{prefix}/")
        };

        for (entry_path, info) in &self.entries {
            if entry_path == &prefix {
                continue;
            }
            if !entry_path.starts_with(&prefix_slash) {
                continue;
            }
            // Only direct children (one level deep)
            let rest = &entry_path[prefix_slash.len()..];
            if rest.contains('/') {
                continue;
            }
            if info.is_directory {
                children.push(DirectoryEntry::directory(rest));
            } else {
                children.push(DirectoryEntry::file(rest, info.size));
            }
        }
        children
    }
}

/// Convert a Windows path (relative to the ProjFS root) to a ZAR archive path.
fn path_to_zar_path(path: &Path) -> String {
    let s = path.to_string_lossy();
    // Strip leading backslash and convert backslashes to forward slashes
    let s = s.trim_start_matches('\\');
    s.replace('\\', "/")
}

impl ProjFsProvider for ZarSource {
    fn list_directory(&self, path: &Path) -> projfs_rs::Result<Vec<DirectoryEntry>> {
        let info = self
            .entries
            .get(&path_to_zar_path(path))
            .ok_or(ProjFsError::NotFound)?;
        if !info.is_directory {
            return Err(ProjFsError::NotFound);
        }
        Ok(self.list_children(path))
    }

    fn get_placeholder_info(&self, path: &Path) -> projfs_rs::Result<PlaceholderInfo> {
        let zar_path = path_to_zar_path(path);
        self.entries
            .get(&zar_path)
            .map(|info| {
                if info.is_directory {
                    PlaceholderInfo::directory()
                } else {
                    PlaceholderInfo::file(info.size)
                }
            })
            .ok_or(ProjFsError::NotFound)
    }

    fn read_file_data(
        &self,
        path: &Path,
        byte_offset: u64,
        length: usize,
        writer: &FileDataWriter<'_>,
    ) -> projfs_rs::Result<()> {
        let zar_path = path_to_zar_path(path);
        let data = self
            .archive
            .read_file_range(&zar_path, byte_offset, length as u64)
            .map_err(|error| ProjFsError::Other(error.to_string()))?;
        writer.write(byte_offset, &data)
    }

    fn on_notification(
        &self,
        _path: &Path,
        _is_directory: bool,
        notification: NotificationType,
    ) -> NotificationResult {
        if matches!(
            notification,
            NotificationType::PreDelete
                | NotificationType::PreRename
                | NotificationType::PreSetHardlink
                | NotificationType::FilePreConvertToFull
        ) {
            NotificationResult::Deny(ERROR_ACCESS_DENIED)
        } else {
            NotificationResult::Allow
        }
    }
}

/// Mount a ZAR archive onto a directory using ProjFS.
///
/// The returned `VirtualizationSession` must be kept alive for the mount to
/// remain active. Dropping it unmounts the filesystem.
pub fn mount_archive(
    archive: &Path,
    mountpoint: &Path,
    to: Option<&str>,
    passwords: &PasswordSet,
) -> Result<VirtualizationSession<ZarSource>> {
    // ProjFS requires the root directory to exist and be empty.
    // Create it if it doesn't exist yet.
    if !mountpoint.exists() {
        fs::create_dir_all(mountpoint)?;
    } else if !mountpoint.is_dir() {
        return Err(format!("mountpoint must be a directory: {}", mountpoint.display()).into());
    } else if mountpoint.read_dir()?.next().is_some() {
        return Err(format!("mountpoint must be empty: {}", mountpoint.display()).into());
    }

    if archive.starts_with(mountpoint) {
        return Err("archive must not be inside the mountpoint".into());
    }

    let archive_name = archive.to_str().ok_or("archive path must be UTF-8")?;
    let prepared = PreparedExtraction::new_complete(archive_name, to, passwords)?;
    let source = ZarSource::new(prepared)?;

    eprintln!(
        "zarmount: mounting {} on {} (ProjFS)",
        archive.display(),
        mountpoint.display()
    );

    let pfs = VirtualizationSession::builder(mountpoint, source)
        .add_notification_mapping("", NotificationMask::ALL)
        .build()?;
    eprintln!("zarmount: mounted successfully");
    Ok(pfs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires Windows ProjFS and permission to create a virtualization root"]
    fn projfs_mount_lists_and_reads_archive() {
        let directory = tempfile::tempdir().unwrap();
        let input = directory.path().join("input");
        fs::create_dir(&input).unwrap();
        fs::write(input.join("file.txt"), b"content").unwrap();
        let archive = directory.path().join("test.zar");
        zarlib::operations::create_archive(archive.to_str().unwrap(), &[input]).unwrap();
        let mountpoint = directory.path().join("mount");
        let session = mount_archive(&archive, &mountpoint, None, &PasswordSet::default()).unwrap();

        let paths = fs::read_dir(mountpoint.join("input"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect::<Vec<_>>();
        assert_eq!(paths, [std::ffi::OsString::from("file.txt")]);
        let file = mountpoint.join("input").join("file.txt");
        let output = std::process::Command::new("cmd")
            .args(["/C", "type"])
            .arg(&file)
            .output()
            .unwrap();
        assert!(output.status.success(), "file read failed: {output:?}");
        assert_eq!(output.stdout, b"content");
        let output = std::process::Command::new("cmd")
            .args(["/C", "del", "/F", "/Q"])
            .arg(&file)
            .output()
            .unwrap();
        assert!(file.exists(), "delete unexpectedly succeeded: {output:?}");
        drop(session);
    }

    #[test]
    fn provider_exposes_archive_entries_and_denies_mutations() {
        let directory = tempfile::tempdir().unwrap();
        let input = directory.path().join("input");
        fs::create_dir_all(input.join("nested")).unwrap();
        fs::write(input.join("nested").join("file.txt"), b"content").unwrap();
        let archive = directory.path().join("test.zar");
        zarlib::operations::create_archive(archive.to_str().unwrap(), &[input]).unwrap();
        let prepared = PreparedExtraction::new_complete(
            archive.to_str().unwrap(),
            None,
            &PasswordSet::default(),
        )
        .unwrap();
        let source = ZarSource::new(prepared).unwrap();

        assert!(
            source
                .get_placeholder_info(Path::new(""))
                .unwrap()
                .is_directory
        );
        let entries = source.list_directory(Path::new("input\\nested")).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "file.txt");
        assert_eq!(entries[0].file_size, 7);
        let file = source
            .get_placeholder_info(Path::new("input\\nested\\file.txt"))
            .unwrap();
        assert!(!file.is_directory);
        assert_eq!(file.file_size, 7);
        assert!(matches!(
            source.get_placeholder_info(Path::new("missing")),
            Err(ProjFsError::NotFound)
        ));
        assert!(matches!(
            source.list_directory(Path::new("input\\nested\\file.txt")),
            Err(ProjFsError::NotFound)
        ));
        assert_eq!(
            source
                .archive
                .read_file_range("input/nested/file.txt", 1, 3)
                .unwrap(),
            b"ont"
        );
        for notification in [
            NotificationType::PreDelete,
            NotificationType::PreRename,
            NotificationType::PreSetHardlink,
            NotificationType::FilePreConvertToFull,
        ] {
            assert_eq!(
                source.on_notification(Path::new("input"), false, notification),
                NotificationResult::Deny(ERROR_ACCESS_DENIED)
            );
        }
        assert_eq!(
            source.on_notification(Path::new("input"), false, NotificationType::FileOpened),
            NotificationResult::Allow
        );
    }

    #[test]
    fn test_cli_parsing_archive_only() {
        let args = ["zarmount", "archive.zar"];
        let opts = Options::try_parse_from(args).unwrap();
        assert_eq!(opts.archive, PathBuf::from("archive.zar"));
        assert_eq!(opts.target1, None);
        assert_eq!(opts.target2, None);
        assert!(!opts.ask);
    }

    #[test]
    fn test_cli_parsing_archive_and_path() {
        let args = ["zarmount", "archive.zar", "/path/to/mount"];
        let opts = Options::try_parse_from(args).unwrap();
        assert_eq!(opts.archive, PathBuf::from("archive.zar"));
        assert_eq!(opts.target1, Some("/path/to/mount".into()));
        assert_eq!(opts.target2, None);
        assert!(!opts.ask);
    }

    #[test]
    fn test_cli_parsing_archive_and_drive() {
        let args = ["zarmount", "archive.zar", "Z:"];
        let opts = Options::try_parse_from(args).unwrap();
        assert_eq!(opts.archive, PathBuf::from("archive.zar"));
        assert_eq!(opts.target1, Some("Z:".into()));
        assert_eq!(opts.target2, None);
        assert!(!opts.ask);
    }

    #[test]
    fn test_cli_parsing_archive_path_and_drive() {
        let args = ["zarmount", "archive.zar", "path/to/mount", "Z:"];
        let opts = Options::try_parse_from(args).unwrap();
        assert_eq!(opts.archive, PathBuf::from("archive.zar"));
        assert_eq!(opts.target1, Some("path/to/mount".into()));
        assert_eq!(opts.target2, Some("Z:".into()));
        assert!(!opts.ask);
    }

    #[test]
    fn test_cli_parsing_ask_flag() {
        let args1 = ["zarmount", "archive.zar", "--ask"];
        let opts1 = Options::try_parse_from(args1).unwrap();
        assert_eq!(opts1.archive, PathBuf::from("archive.zar"));
        assert!(opts1.ask);

        let args2 = ["zarmount", "--ask", "archive.zar"];
        let opts2 = Options::try_parse_from(args2).unwrap();
        assert_eq!(opts2.archive, PathBuf::from("archive.zar"));
        assert!(opts2.ask);
    }
}
