use cap_fs_ext::{DirExt, FollowSymlinks, OpenOptionsFollowExt};
use cap_std::{
    ambient_authority,
    fs::{Dir, OpenOptions},
};
use std::collections::{HashMap, HashSet};
use std::io::{self, Write};
use std::path::{Component, Path};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_STAGING_ID: AtomicU64 = AtomicU64::new(0);

fn open_destination(path: &Path) -> io::Result<Dir> {
    let absolute = if path.is_absolute() {
        path.to_owned()
    } else {
        std::env::current_dir()?.join(path)
    };
    let mut components = absolute.components().peekable();
    let mut root = std::path::PathBuf::new();
    if matches!(components.peek(), Some(Component::Prefix(_))) {
        root.push(components.next().unwrap().as_os_str());
    }
    if !matches!(components.next(), Some(Component::RootDir)) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "destination must be absolute",
        ));
    }
    root.push(std::path::MAIN_SEPARATOR.to_string());
    let mut directory = Dir::open_ambient_dir(root, ambient_authority())?;
    for component in components {
        match component {
            Component::Normal(name) => directory = directory.open_dir_nofollow(name)?,
            Component::CurDir => {}
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "invalid destination path",
                ));
            }
        }
    }
    Ok(directory)
}

fn components(path: &str) -> io::Result<Vec<&str>> {
    let parts: Vec<_> = path.split('/').collect();
    if parts.iter().any(|part| {
        part.is_empty() || *part == "." || *part == ".." || part.contains(['\\', ':', '\0'])
    }) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "unsafe archive path",
        ));
    }
    Ok(parts)
}

fn publish_file(root: &Dir, path: &str, data: &[u8], overwrite: bool) -> io::Result<()> {
    let parts = components(path)?;
    let (name, parents) = parts
        .split_last()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "empty archive path"))?;
    let mut directory = root.try_clone()?;
    for part in parents {
        match directory.create_dir(part) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
        directory = directory.open_dir_nofollow(part)?;
    }
    match directory.symlink_metadata(name) {
        Ok(metadata) if !metadata.is_file() || metadata.file_type().is_symlink() => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "destination is not a regular file",
            ));
        }
        Ok(_) if !overwrite => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "destination file exists",
            ));
        }
        Ok(_) => eprintln!("warning: replacing {path}"),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let mut options = OpenOptions::new();
    options
        .write(true)
        .create_new(true)
        .follow(FollowSymlinks::No);
    #[cfg(unix)]
    {
        use cap_std::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut staged = None;
    for _ in 0..128 {
        let id = NEXT_STAGING_ID.fetch_add(1, Ordering::Relaxed);
        let staging = format!(".zarclient-{}-{id:016x}.tmp", std::process::id());
        match directory.open_with(&staging, &options) {
            Ok(file) => {
                staged = Some((staging, file));
                break;
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    let (staging, mut file) = staged.ok_or_else(|| {
        io::Error::new(io::ErrorKind::AlreadyExists, "cannot create staging file")
    })?;
    let result = (|| {
        file.write_all(data)?;
        file.sync_all()?;
        drop(file);
        if overwrite {
            directory.rename(&staging, &directory, name)?;
        } else {
            directory.hard_link(&staging, &directory, name)?;
            let _ = directory.remove_file(&staging);
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = directory.remove_file(&staging);
    }
    result
}

#[cfg(test)]
fn publish(destination: &Path, files: HashMap<String, Vec<u8>>, overwrite: bool) -> io::Result<()> {
    publish_view(destination, files, &zarlib::Toc::default(), overwrite)
}

fn selected_target(path: &str, target: &str) -> io::Result<String> {
    let parts = components(path)?;
    let mut resolved = parts[..parts.len() - 1].to_vec();
    if target.is_empty() || target.starts_with('/') || target.contains(['\\', ':', '\0']) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "unsafe link target",
        ));
    }
    for part in target.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if resolved.pop().is_none() {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "link target escapes destination",
                    ));
                }
            }
            name => resolved.push(name),
        }
    }
    if resolved.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "link target must be a selected entry",
        ));
    }
    Ok(resolved.join("/"))
}

fn relative_target(path: &str, resolved: &str) -> io::Result<String> {
    let path_parts = components(path)?;
    let parent = &path_parts[..path_parts.len() - 1];
    let target = components(resolved)?;
    let shared = parent
        .iter()
        .zip(&target)
        .take_while(|(left, right)| left == right)
        .count();
    let relative = std::iter::repeat_n("..", parent.len() - shared)
        .chain(target[shared..].iter().copied())
        .collect::<Vec<_>>()
        .join("/");
    Ok(if relative.is_empty() {
        ".".into()
    } else {
        relative
    })
}

fn open_parent(root: &Dir, path: &str) -> io::Result<(Dir, String)> {
    let parts = components(path)?;
    let (name, parents) = parts
        .split_last()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "empty archive path"))?;
    let mut directory = root.try_clone()?;
    for part in parents {
        match directory.create_dir(part) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
        directory = directory.open_dir_nofollow(part)?;
    }
    Ok((directory, (*name).to_owned()))
}

fn publish_directory(root: &Dir, path: &str) -> io::Result<bool> {
    let (parent, name) = open_parent(root, path)?;
    let created = match parent.create_dir(&name) {
        Ok(()) => true,
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => false,
        Err(error) => return Err(error),
    };
    parent.open_dir_nofollow(&name)?;
    Ok(created)
}

fn publish_link(
    root: &Dir,
    path: &str,
    target: &str,
    target_is_directory: bool,
    overwrite: bool,
) -> io::Result<()> {
    let (parent, name) = open_parent(root, path)?;
    match parent.symlink_metadata(&name) {
        Ok(metadata) if !metadata.is_file() || metadata.file_type().is_symlink() => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "destination is not a regular file",
            ));
        }
        Ok(_) if !overwrite => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "destination file exists",
            ));
        }
        Ok(_) => eprintln!("warning: replacing {path}"),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let create = |link: &str| {
        #[cfg(windows)]
        {
            if target_is_directory {
                parent.symlink_dir(target, link)
            } else {
                parent.symlink_file(target, link)
            }
        }
        #[cfg(not(windows))]
        {
            let _ = target_is_directory;
            parent.symlink(target, link)
        }
    };
    if !overwrite {
        return create(&name);
    }
    for _ in 0..128 {
        let id = NEXT_STAGING_ID.fetch_add(1, Ordering::Relaxed);
        let staging = format!(".zarclient-{}-{id:016x}.tmp", std::process::id());
        match create(&staging) {
            Ok(()) => {
                let result = parent.rename(&staging, &parent, &name);
                if result.is_err() {
                    let _ = parent.remove_file(&staging);
                }
                return result;
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "cannot create staging link",
    ))
}

pub(crate) fn publish_view(
    destination: &Path,
    files: HashMap<String, Vec<u8>>,
    toc: &zarlib::Toc,
    overwrite: bool,
) -> io::Result<()> {
    let root = open_destination(destination)?;
    let mut directories = HashSet::new();
    for path in files.keys() {
        let mut current = path.as_str();
        while let Some((parent, _)) = current.rsplit_once('/') {
            directories.insert(parent.to_owned());
            current = parent;
        }
    }
    let mut links = Vec::new();
    for (path, entry) in toc.iter() {
        components(path.as_str())?;
        match entry {
            zarlib::TocEntry::Directory => {
                directories.insert(path.as_str().to_owned());
            }
            zarlib::TocEntry::Symlink { target } => links.push((
                path.as_str().to_owned(),
                target.clone(),
                selected_target(path.as_str(), target)?,
            )),
            zarlib::TocEntry::WindowsReparsePoint { .. } => {
                let target = entry
                    .symbolic_link_target()
                    .map_err(|message| io::Error::new(io::ErrorKind::InvalidData, message))?
                    .ok_or_else(|| {
                        io::Error::new(io::ErrorKind::InvalidData, "missing link target")
                    })?;
                links.push((
                    path.as_str().to_owned(),
                    target.clone(),
                    selected_target(path.as_str(), &target)?,
                ));
            }
            zarlib::TocEntry::NamedPipe
            | zarlib::TocEntry::UnixSocket
            | zarlib::TocEntry::Device { .. } => {
                eprintln!("warning: skipping unsupported special entry {path}")
            }
            zarlib::TocEntry::File(_) => {}
        }
    }
    for (path, _, target) in &links {
        if !files.contains_key(target) && !directories.contains(target) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("link {path} does not target a selected file or directory"),
            ));
        }
        #[cfg(windows)]
        if path.to_lowercase() == target.to_lowercase() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "link target collides with its destination",
            ));
        }
        #[cfg(windows)]
        if components(target)?
            .iter()
            .any(|part| reserved_windows_name(part))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "link target has a reserved Windows name",
            ));
        }
    }
    let mut directories: Vec<_> = directories.into_iter().collect();
    directories.sort_unstable();
    let mut created_directories = 0;
    for path in directories {
        #[cfg(windows)]
        if components(&path)?
            .iter()
            .any(|part| reserved_windows_name(part))
        {
            eprintln!("warning: skipping reserved Windows path {path}");
            continue;
        }
        match publish_directory(&root, &path) {
            Ok(true) => created_directories += 1,
            Ok(false) => {}
            Err(error) => {
                return Err(io::Error::new(
                    error.kind(),
                    format!(
                        "{error} while publishing {path}; {created_directories} directory(s) already created"
                    ),
                ));
            }
        }
    }
    let mut ordered_files: Vec<_> = files.iter().collect();
    ordered_files.sort_unstable_by(|left, right| left.0.cmp(right.0));
    let mut published = 0;
    for (path, data) in ordered_files {
        let result = components(path).and_then(|parts| {
            #[cfg(windows)]
            if parts.iter().any(|part| reserved_windows_name(part)) {
                eprintln!("warning: skipping reserved Windows path {path}");
                return Ok(false);
            }
            #[cfg(not(windows))]
            let _ = parts;
            publish_file(&root, path, data, overwrite).map(|()| true)
        });
        match result {
            Ok(true) => published += 1,
            Ok(false) => {}
            Err(error) => {
                return Err(io::Error::new(
                    error.kind(),
                    format!(
                        "{error} while publishing {path}; {published} file(s) already published; {created_directories} directory(s) created"
                    ),
                ));
            }
        }
    }
    links.sort_unstable_by(|left, right| left.0.cmp(&right.0));
    for (path, _target, resolved) in links {
        #[cfg(windows)]
        if components(&path)?
            .iter()
            .any(|part| reserved_windows_name(part))
        {
            eprintln!("warning: skipping reserved Windows path {path}");
            continue;
        }
        let target_is_directory = !files.contains_key(&resolved);
        let target_check = (|| {
            let (target_parent, target_name) = open_parent(&root, &resolved)?;
            let metadata = target_parent.symlink_metadata(target_name)?;
            if metadata.file_type().is_symlink()
                || (target_is_directory && !metadata.is_dir())
                || (!target_is_directory && !metadata.is_file())
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "link target is not a regular selected entry",
                ));
            }
            Ok(())
        })();
        if let Err(error) = target_check {
            return Err(io::Error::new(
                error.kind(),
                format!(
                    "{error} while publishing {path}; {published} file(s) already published; {created_directories} directory(s) created"
                ),
            ));
        }
        let target = relative_target(&path, &resolved)?;
        let result = publish_link(&root, &path, &target, target_is_directory, overwrite);
        #[cfg(windows)]
        let result = match result {
            Err(error)
                if !target_is_directory
                    && (error.kind() == io::ErrorKind::PermissionDenied
                        || error.raw_os_error() == Some(1314)) =>
            {
                eprintln!("warning: materializing link target for {path}");
                publish_file(&root, &path, &files[&resolved], overwrite)
            }
            result => result,
        };
        if let Err(error) = result {
            return Err(io::Error::new(
                error.kind(),
                format!(
                    "{error} while publishing {path}; {published} file(s) already published; {created_directories} directory(s) created"
                ),
            ));
        }
        published += 1;
    }
    Ok(())
}

#[cfg(windows)]
fn reserved_windows_name(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end_matches([' ', '.'])
        .to_ascii_uppercase();
    name.ends_with([' ', '.'])
        || name
            .chars()
            .any(|character| character < ' ' || "<>:\"|?*".contains(character))
        || matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        )
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && matches!(stem.as_bytes()[3], b'1'..=b'9'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_link_targets_before_publication() {
        assert_eq!(selected_target("link", "alias/../file").unwrap(), "file");
        assert_eq!(relative_target("link", "file").unwrap(), "file");
        assert_eq!(relative_target("nested/link", "file").unwrap(), "../file");
        assert_eq!(
            relative_target("nested/link", "nested/target").unwrap(),
            "target"
        );
        assert_eq!(relative_target("nested/link", "nested").unwrap(), ".");

        let temp = tempfile::tempdir().unwrap();
        let mut toc = zarlib::Toc::default();
        toc.apply_commit(&[zarlib::TocChange::PutSymlink {
            path: zarlib::ArchivePath::new("link").unwrap(),
            target: "alias/../file".into(),
        }])
        .unwrap();
        publish_view(
            temp.path(),
            HashMap::from([("file".into(), b"contents".to_vec())]),
            &toc,
            false,
        )
        .unwrap();
        assert_eq!(
            std::fs::read(temp.path().join("link")).unwrap(),
            b"contents"
        );
        if std::fs::symlink_metadata(temp.path().join("link"))
            .unwrap()
            .file_type()
            .is_symlink()
        {
            assert_eq!(
                std::fs::read_link(temp.path().join("link")).unwrap(),
                Path::new("file")
            );
        }
    }

    #[test]
    fn publishes_empty_directories_and_safe_links() {
        let temp = tempfile::tempdir().unwrap();
        let mut toc = zarlib::Toc::default();
        toc.apply_commit(&[
            zarlib::TocChange::PutDirectory {
                path: zarlib::ArchivePath::new("empty").unwrap(),
            },
            zarlib::TocChange::PutSymlink {
                path: zarlib::ArchivePath::new("link").unwrap(),
                target: "file".into(),
            },
            zarlib::TocChange::PutNamedPipe {
                path: zarlib::ArchivePath::new("pipe").unwrap(),
            },
        ])
        .unwrap();
        publish_view(
            temp.path(),
            HashMap::from([("file".into(), b"contents".to_vec())]),
            &toc,
            false,
        )
        .unwrap();
        assert!(temp.path().join("empty").is_dir());
        assert_eq!(
            std::fs::read(temp.path().join("link")).unwrap(),
            b"contents"
        );
        assert!(!temp.path().join("pipe").exists());
    }

    #[cfg(unix)]
    #[test]
    fn publishes_link_to_selected_parent_directory() {
        let temp = tempfile::tempdir().unwrap();
        let mut toc = zarlib::Toc::default();
        toc.apply_commit(&[
            zarlib::TocChange::PutDirectory {
                path: zarlib::ArchivePath::new("nested").unwrap(),
            },
            zarlib::TocChange::PutSymlink {
                path: zarlib::ArchivePath::new("nested/link").unwrap(),
                target: ".".into(),
            },
        ])
        .unwrap();
        publish_view(temp.path(), HashMap::new(), &toc, false).unwrap();
        assert_eq!(
            std::fs::read_link(temp.path().join("nested/link")).unwrap(),
            Path::new(".")
        );
    }

    #[test]
    fn rejects_unsafe_or_unselected_link_targets_before_publication() {
        for target in ["../escape", "/absolute", "missing", "C:/outside"] {
            let temp = tempfile::tempdir().unwrap();
            let mut toc = zarlib::Toc::default();
            toc.apply_commit(&[zarlib::TocChange::PutSymlink {
                path: zarlib::ArchivePath::new("link").unwrap(),
                target: target.into(),
            }])
            .unwrap();
            assert!(
                publish_view(
                    temp.path(),
                    HashMap::from([("file".into(), b"contents".to_vec())]),
                    &toc,
                    false
                )
                .is_err()
            );
            assert!(!temp.path().join("file").exists());
        }
    }

    #[test]
    fn publishes_without_overwriting_and_rejects_escaping_paths() {
        let temp = tempfile::tempdir().unwrap();
        publish(
            temp.path(),
            HashMap::from([("nested/file".into(), b"original".to_vec())]),
            false,
        )
        .unwrap();
        assert!(
            publish(
                temp.path(),
                HashMap::from([("nested/file".into(), b"replacement".to_vec())]),
                false
            )
            .is_err()
        );
        assert_eq!(
            std::fs::read(temp.path().join("nested/file")).unwrap(),
            b"original"
        );
        publish(
            temp.path(),
            HashMap::from([("nested/file".into(), b"replacement".to_vec())]),
            true,
        )
        .unwrap();
        assert_eq!(
            std::fs::read(temp.path().join("nested/file")).unwrap(),
            b"replacement"
        );
        assert!(
            publish(
                temp.path(),
                HashMap::from([("../escape".into(), vec![])]),
                false
            )
            .is_err()
        );
    }

    #[test]
    fn reports_files_published_before_a_conflict() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(temp.path().join("z"), b"existing").unwrap();
        let error = publish(
            temp.path(),
            HashMap::from([("a".into(), b"new".to_vec()), ("z".into(), vec![])]),
            false,
        )
        .unwrap_err();
        assert!(error.to_string().contains("1 file(s) already published"));
        assert_eq!(std::fs::read(temp.path().join("a")).unwrap(), b"new");
        assert_eq!(std::fs::read(temp.path().join("z")).unwrap(), b"existing");
    }

    #[cfg(unix)]
    #[test]
    fn refuses_symlinked_destination_and_parent() {
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir().unwrap();
        std::fs::create_dir(temp.path().join("outside")).unwrap();
        std::fs::create_dir(temp.path().join("destination")).unwrap();
        symlink(
            temp.path().join("outside"),
            temp.path().join("destination/link"),
        )
        .unwrap();
        symlink(temp.path().join("destination"), temp.path().join("alias")).unwrap();
        let file = || HashMap::from([("link/file".into(), b"bad".to_vec())]);
        assert!(publish(&temp.path().join("destination"), file(), true).is_err());
        assert!(publish(&temp.path().join("alias"), file(), true).is_err());
        assert!(!temp.path().join("outside/file").exists());
    }

    #[cfg(windows)]
    #[test]
    fn skips_reserved_names_and_handles_case_collisions() {
        let temp = tempfile::tempdir().unwrap();
        let files = || {
            HashMap::from([
                ("CON.txt".into(), vec![]),
                ("Name".into(), b"first".to_vec()),
                ("name".into(), b"second".to_vec()),
            ])
        };
        assert!(publish(temp.path(), files(), false).is_err());
        assert_eq!(std::fs::read(temp.path().join("Name")).unwrap(), b"first");
        publish(temp.path(), files(), true).unwrap();
        assert_eq!(std::fs::read(temp.path().join("Name")).unwrap(), b"second");
    }

    #[cfg(windows)]
    #[test]
    fn refuses_symlinked_destination_and_parent_when_available() {
        use std::os::windows::fs::symlink_dir;
        let temp = tempfile::tempdir().unwrap();
        std::fs::create_dir(temp.path().join("outside")).unwrap();
        std::fs::create_dir(temp.path().join("destination")).unwrap();
        if let Err(error) = symlink_dir(
            temp.path().join("outside"),
            temp.path().join("destination/link"),
        ) {
            assert!(matches!(error.raw_os_error(), Some(5 | 1314)), "{error}");
            return;
        }
        symlink_dir(temp.path().join("destination"), temp.path().join("alias")).unwrap();
        let files = || HashMap::from([("link/file".into(), b"bad".to_vec())]);
        assert!(publish(&temp.path().join("destination"), files(), true).is_err());
        assert!(publish(&temp.path().join("alias"), files(), true).is_err());
        assert!(!temp.path().join("outside/file").exists());
    }
}
