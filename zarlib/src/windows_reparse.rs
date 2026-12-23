#[cfg(windows)]
use std::io;

pub(crate) const SYMLINK_TAG: u32 = 0xa000_000c;
pub(crate) const MOUNT_POINT_TAG: u32 = 0xa000_0003;
pub(crate) const MAX_REPARSE_DATA_SIZE: usize = 16 * 1024 - 8;

fn name_ranges(tag: u32, data: &[u8]) -> Result<(usize, usize, usize), &'static str> {
    if data.len() > MAX_REPARSE_DATA_SIZE {
        return Err("Windows reparse data exceeds the system limit");
    }
    let path_buffer_offset = match tag {
        SYMLINK_TAG => 12,
        MOUNT_POINT_TAG => 8,
        _ => return Err("unsupported Windows reparse tag"),
    };
    if data.len() < path_buffer_offset {
        return Err("truncated Windows reparse data");
    }
    let substitute_offset = u16::from_le_bytes([data[0], data[1]]) as usize;
    let substitute_length = u16::from_le_bytes([data[2], data[3]]) as usize;
    let print_offset = u16::from_le_bytes([data[4], data[5]]) as usize;
    let print_length = u16::from_le_bytes([data[6], data[7]]) as usize;
    let path_buffer_length = data.len() - path_buffer_offset;
    if !path_buffer_length.is_multiple_of(2) {
        return Err("invalid Windows reparse path buffer length");
    }
    for (offset, length) in [
        (substitute_offset, substitute_length),
        (print_offset, print_length),
    ] {
        if offset % 2 != 0
            || length % 2 != 0
            || offset
                .checked_add(length)
                .is_none_or(|end| end > path_buffer_length)
        {
            return Err("invalid Windows reparse path offsets");
        }
    }
    Ok((path_buffer_offset, substitute_length, print_length))
}

fn read_name(
    data: &[u8],
    path_buffer_offset: usize,
    offset_field: usize,
    length_field: usize,
) -> Result<String, &'static str> {
    let offset = u16::from_le_bytes([data[offset_field], data[offset_field + 1]]) as usize;
    let length = u16::from_le_bytes([data[length_field], data[length_field + 1]]) as usize;
    let start = path_buffer_offset + offset;
    let end = start + length;
    let words = data[start..end]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect::<Vec<_>>();
    let value = String::from_utf16(&words).map_err(|_| "invalid UTF-16 in Windows reparse data")?;
    if value.is_empty() || value.contains('\0') {
        return Err("empty or NUL-containing Windows reparse target");
    }
    Ok(value)
}

fn normalize_target(value: &str) -> String {
    if let Some(unc) = value.strip_prefix(r"\??\UNC\") {
        format!(r"\\{unc}")
    } else if let Some(path) = value.strip_prefix(r"\??\") {
        format!(r"\\?\{path}")
    } else {
        value.to_owned()
    }
}

pub(crate) fn link_targets(tag: u32, data: &[u8]) -> Result<Vec<String>, &'static str> {
    let (path_buffer_offset, substitute_length, print_length) = name_ranges(tag, data)?;
    if tag == SYMLINK_TAG {
        let flags = u32::from_le_bytes(data[8..12].try_into().expect("fixed slice"));
        if flags & !1 != 0 {
            return Err("unsupported Windows symbolic-link flags");
        }
    }
    let substitute = normalize_target(&read_name(data, path_buffer_offset, 0, 2)?);
    let print = if print_length == 0 {
        None
    } else {
        Some(normalize_target(&read_name(
            data,
            path_buffer_offset,
            4,
            6,
        )?))
    };
    let mut targets = vec![substitute];
    if let Some(print) = print
        && !targets.contains(&print)
    {
        targets.push(print);
    }
    if substitute_length == 0 {
        return Err("empty Windows reparse substitute name");
    }
    Ok(targets)
}

pub(crate) fn validate(tag: u32, data: &[u8]) -> Result<(), &'static str> {
    link_targets(tag, data).map(|_| ())
}

#[cfg(feature = "foreign-archives")]
pub(crate) fn payload_from_target(tag: u32, target: &str) -> Result<Vec<u8>, &'static str> {
    if target.is_empty() || target.contains('\0') {
        return Err("empty or NUL-containing Windows reparse target");
    }
    let relative = !target.starts_with(['\\', '/'])
        && !(target.as_bytes().get(1) == Some(&b':')
            && target
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphabetic));
    if tag == MOUNT_POINT_TAG && relative {
        return Err("Windows mount-point targets must be absolute");
    }
    let substitute = if target.starts_with(r"\\") {
        format!(r"\??\UNC\{}", target.trim_start_matches('\\'))
    } else if target.as_bytes().get(1) == Some(&b':') {
        format!(r"\??\{target}")
    } else {
        target.to_owned()
    };
    let substitute = substitute.encode_utf16().collect::<Vec<_>>();
    let print = target.encode_utf16().collect::<Vec<_>>();
    let substitute_length = substitute
        .len()
        .checked_mul(2)
        .and_then(|length| u16::try_from(length).ok())
        .ok_or("Windows reparse target is too long")?;
    let print_offset = substitute_length
        .checked_add(2)
        .ok_or("Windows reparse target is too long")?;
    let print_length = print
        .len()
        .checked_mul(2)
        .and_then(|length| u16::try_from(length).ok())
        .ok_or("Windows reparse target is too long")?;
    let path_buffer_offset = match tag {
        SYMLINK_TAG => 12,
        MOUNT_POINT_TAG => 8,
        _ => return Err("unsupported Windows reparse tag"),
    };
    let mut data = vec![0_u8; path_buffer_offset];
    data[2..4].copy_from_slice(&substitute_length.to_le_bytes());
    data[4..6].copy_from_slice(&print_offset.to_le_bytes());
    data[6..8].copy_from_slice(&print_length.to_le_bytes());
    if tag == SYMLINK_TAG {
        data[8..12].copy_from_slice(&(u32::from(relative)).to_le_bytes());
    }
    data.extend(substitute.into_iter().flat_map(u16::to_le_bytes));
    data.extend_from_slice(&0_u16.to_le_bytes());
    data.extend(print.into_iter().flat_map(u16::to_le_bytes));
    data.extend_from_slice(&0_u16.to_le_bytes());
    validate(tag, &data)?;
    Ok(data)
}

#[cfg(all(test, feature = "foreign-archives"))]
mod tests {
    use super::*;

    fn payload(tag: u32, substitute: &str, print: &str) -> Vec<u8> {
        let path_buffer_offset = if tag == SYMLINK_TAG { 12 } else { 8 };
        let substitute = substitute.encode_utf16().collect::<Vec<_>>();
        let print = print.encode_utf16().collect::<Vec<_>>();
        let substitute_length = (substitute.len() * 2) as u16;
        let print_offset = substitute_length;
        let mut data = vec![0; path_buffer_offset];
        data[0..2].copy_from_slice(&0_u16.to_le_bytes());
        data[2..4].copy_from_slice(&substitute_length.to_le_bytes());
        data[4..6].copy_from_slice(&print_offset.to_le_bytes());
        data[6..8].copy_from_slice(&((print.len() * 2) as u16).to_le_bytes());
        if tag == SYMLINK_TAG {
            data[8..12].copy_from_slice(&1_u32.to_le_bytes());
        }
        data.extend(
            substitute
                .into_iter()
                .chain(print)
                .flat_map(u16::to_le_bytes),
        );
        data
    }

    #[test]
    fn parses_relative_symlink_and_junction_targets() {
        let symlink = payload(SYMLINK_TAG, r"..\target.txt", r"..\target.txt");
        assert_eq!(
            link_targets(SYMLINK_TAG, &symlink).unwrap(),
            [r"..\target.txt"]
        );

        let junction = payload(MOUNT_POINT_TAG, r"\??\C:\target", r"C:\target");
        assert_eq!(
            link_targets(MOUNT_POINT_TAG, &junction).unwrap(),
            [r"\\?\C:\target", r"C:\target"]
        );

        let imported = payload_from_target(SYMLINK_TAG, r"..\target.txt").unwrap();
        assert_eq!(
            link_targets(SYMLINK_TAG, &imported).unwrap(),
            [r"..\target.txt"]
        );
        let imported_junction = payload_from_target(MOUNT_POINT_TAG, r"C:\target").unwrap();
        assert_eq!(
            link_targets(MOUNT_POINT_TAG, &imported_junction).unwrap(),
            [r"\\?\C:\target", r"C:\target"]
        );
    }

    #[test]
    fn rejects_unknown_tags_and_invalid_name_ranges() {
        let valid = payload(SYMLINK_TAG, "target", "target");
        assert_eq!(
            validate(0x1234, &valid),
            Err("unsupported Windows reparse tag")
        );

        let mut invalid = valid;
        invalid[0..2].copy_from_slice(&u16::MAX.to_le_bytes());
        assert_eq!(
            validate(SYMLINK_TAG, &invalid),
            Err("invalid Windows reparse path offsets")
        );

        let mut unsupported_flags = payload(SYMLINK_TAG, "target", "target");
        unsupported_flags[8..12].copy_from_slice(&2_u32.to_le_bytes());
        assert_eq!(
            validate(SYMLINK_TAG, &unsupported_flags),
            Err("unsupported Windows symbolic-link flags")
        );
    }

    #[test]
    fn rejects_oversized_truncated_odd_and_misaligned_names() {
        assert_eq!(
            name_ranges(SYMLINK_TAG, &vec![0; MAX_REPARSE_DATA_SIZE + 1]),
            Err("Windows reparse data exceeds the system limit")
        );
        assert_eq!(
            name_ranges(SYMLINK_TAG, &[0; 11]),
            Err("truncated Windows reparse data")
        );
        assert_eq!(
            name_ranges(MOUNT_POINT_TAG, &[0; 7]),
            Err("truncated Windows reparse data")
        );

        let mut odd_path_buffer = payload(SYMLINK_TAG, "target", "target");
        odd_path_buffer.push(0);
        assert_eq!(
            name_ranges(SYMLINK_TAG, &odd_path_buffer),
            Err("invalid Windows reparse path buffer length")
        );

        let mut odd_offset = payload(SYMLINK_TAG, "target", "target");
        odd_offset[0..2].copy_from_slice(&1_u16.to_le_bytes());
        assert_eq!(
            name_ranges(SYMLINK_TAG, &odd_offset),
            Err("invalid Windows reparse path offsets")
        );

        let mut odd_length = payload(SYMLINK_TAG, "target", "target");
        odd_length[2..4].copy_from_slice(&1_u16.to_le_bytes());
        assert_eq!(
            name_ranges(SYMLINK_TAG, &odd_length),
            Err("invalid Windows reparse path offsets")
        );

        let mut out_of_bounds = payload(SYMLINK_TAG, "target", "target");
        out_of_bounds[0..2].copy_from_slice(&(u16::MAX - 1).to_le_bytes());
        out_of_bounds[2..4].copy_from_slice(&2_u16.to_le_bytes());
        assert_eq!(
            name_ranges(SYMLINK_TAG, &out_of_bounds),
            Err("invalid Windows reparse path offsets")
        );
    }

    #[test]
    fn rejects_empty_nul_and_invalid_utf16_names() {
        let empty = payload(SYMLINK_TAG, "", "target");
        assert_eq!(
            read_name(&empty, 12, 0, 2),
            Err("empty or NUL-containing Windows reparse target")
        );

        let mut nul = payload(SYMLINK_TAG, "target", "target");
        nul[12..14].copy_from_slice(&0_u16.to_le_bytes());
        assert_eq!(
            read_name(&nul, 12, 0, 2),
            Err("empty or NUL-containing Windows reparse target")
        );

        let mut invalid_utf16 = payload(SYMLINK_TAG, "target", "target");
        invalid_utf16[12..14].copy_from_slice(&0xd800_u16.to_le_bytes());
        assert_eq!(
            read_name(&invalid_utf16, 12, 0, 2),
            Err("invalid UTF-16 in Windows reparse data")
        );
    }

    #[test]
    fn target_payloads_validate_names_and_normalize_unc_targets() {
        assert_eq!(
            payload_from_target(SYMLINK_TAG, ""),
            Err("empty or NUL-containing Windows reparse target")
        );
        assert_eq!(
            payload_from_target(SYMLINK_TAG, "bad\0target"),
            Err("empty or NUL-containing Windows reparse target")
        );
        assert_eq!(
            payload_from_target(MOUNT_POINT_TAG, "relative"),
            Err("Windows mount-point targets must be absolute")
        );
        assert_eq!(
            payload_from_target(0x1234, "target"),
            Err("unsupported Windows reparse tag")
        );
        assert_eq!(
            payload_from_target(SYMLINK_TAG, &"x".repeat(usize::from(u16::MAX) / 2 + 1)),
            Err("Windows reparse target is too long")
        );

        let unc = payload(MOUNT_POINT_TAG, r"\??\UNC\server\share", r"\\server\share");
        assert_eq!(
            link_targets(MOUNT_POINT_TAG, &unc).unwrap(),
            [r"\\server\share"]
        );
        let without_print_name = payload(MOUNT_POINT_TAG, r"\??\UNC\server\share", "");
        assert_eq!(
            link_targets(MOUNT_POINT_TAG, &without_print_name).unwrap(),
            [r"\\server\share"]
        );
    }

    #[cfg(windows)]
    #[test]
    fn decodes_device_io_control_buffers_and_rejects_bad_lengths() {
        let data = payload(MOUNT_POINT_TAG, r"\??\C:\target", r"C:\target");
        let mut buffer = Vec::new();
        buffer.extend_from_slice(&MOUNT_POINT_TAG.to_le_bytes());
        buffer.extend_from_slice(&(data.len() as u16).to_le_bytes());
        buffer.extend_from_slice(&0_u16.to_le_bytes());
        buffer.extend_from_slice(&data);
        assert_eq!(
            decode_reparse_buffer(&buffer, buffer.len()).unwrap(),
            (MOUNT_POINT_TAG, data)
        );
        assert_eq!(
            decode_reparse_buffer(&buffer, 7).unwrap_err().kind(),
            std::io::ErrorKind::InvalidData
        );
        assert_eq!(
            decode_reparse_buffer(&buffer, buffer.len() + 1)
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::InvalidData
        );

        let mut truncated = buffer.clone();
        truncated[4..6].copy_from_slice(&u16::MAX.to_le_bytes());
        assert_eq!(
            decode_reparse_buffer(&truncated, buffer.len())
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::InvalidData
        );
    }

    #[cfg(windows)]
    #[test]
    fn reads_symlink_reparse_data_and_rejects_regular_files() {
        use std::os::windows::fs::symlink_file;

        let directory = tempfile::tempdir().unwrap();
        let target = directory.path().join("target.txt");
        let link = directory.path().join("link.txt");
        let regular_file = directory.path().join("regular.txt");
        std::fs::write(&target, b"target").unwrap();
        std::fs::write(&regular_file, b"regular").unwrap();
        symlink_file(&target, &link).unwrap();

        let (tag, data) = read(&link).unwrap();
        assert_eq!(tag, SYMLINK_TAG);
        assert!(!link_targets(tag, &data).unwrap().is_empty());
        assert!(read(&regular_file).is_err());
        assert!(read(&directory.path().join("missing")).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn creates_junctions_and_cleans_up_failed_mount_points() {
        let directory = tempfile::tempdir().unwrap();
        let target = directory.path().join("target");
        std::fs::create_dir(&target).unwrap();
        let junction = directory.path().join("junction");
        let data = payload_from_target(MOUNT_POINT_TAG, target.to_str().unwrap()).unwrap();
        create_mount_point(&junction, &data).unwrap();
        assert_eq!(read(&junction).unwrap(), (MOUNT_POINT_TAG, data.clone()));
        std::fs::remove_dir(&junction).unwrap();

        let failed = directory.path().join("failed-junction");
        assert!(create_mount_point(&failed, &[]).is_err());
        assert!(!failed.exists());

        let oversized = directory.path().join("oversized-junction");
        let error =
            create_mount_point(&oversized, &vec![0; MAX_REPARSE_DATA_SIZE + 1]).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
        assert!(!oversized.exists());

        let missing_parent = directory.path().join("missing/junction");
        assert!(create_mount_point(&missing_parent, &data).is_err());
    }
}

#[cfg(windows)]
pub(crate) fn read(path: &std::path::Path) -> io::Result<(u32, Vec<u8>)> {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows_sys::Win32::System::IO::DeviceIoControl;

    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const FSCTL_GET_REPARSE_POINT: u32 = 0x0009_00a8;

    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)?;
    let mut buffer = vec![0_u8; MAX_REPARSE_DATA_SIZE + 8];
    let mut returned = 0_u32;
    let result = unsafe {
        DeviceIoControl(
            file.as_raw_handle() as _,
            FSCTL_GET_REPARSE_POINT,
            std::ptr::null(),
            0,
            buffer.as_mut_ptr().cast(),
            buffer.len() as u32,
            &mut returned,
            std::ptr::null_mut(),
        )
    };
    if result == 0 {
        return Err(io::Error::last_os_error());
    }
    decode_reparse_buffer(&buffer, returned as usize)
}

#[cfg(windows)]
fn decode_reparse_buffer(buffer: &[u8], returned: usize) -> io::Result<(u32, Vec<u8>)> {
    if returned < 8 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "truncated Windows reparse buffer",
        ));
    }
    if returned > buffer.len() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid Windows reparse buffer length",
        ));
    }
    let tag = u32::from_le_bytes(buffer[..4].try_into().expect("fixed slice"));
    let data_length = u16::from_le_bytes(buffer[4..6].try_into().expect("fixed slice")) as usize;
    let end = 8_usize
        .checked_add(data_length)
        .filter(|&end| end <= returned as usize)
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid Windows reparse buffer length",
            )
        })?;
    let data = buffer[8..end].to_vec();
    validate(tag, &data).map_err(|message| io::Error::new(io::ErrorKind::InvalidData, message))?;
    Ok((tag, data))
}

#[cfg(windows)]
pub(crate) fn create_mount_point(path: &std::path::Path, data: &[u8]) -> io::Result<()> {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows_sys::Win32::System::IO::DeviceIoControl;

    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const FSCTL_SET_REPARSE_POINT: u32 = 0x0009_00a4;

    if data.len() > MAX_REPARSE_DATA_SIZE || data.len() > u16::MAX as usize {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Windows reparse data exceeds the system limit",
        ));
    }
    std::fs::create_dir(path)?;
    let result = (|| {
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
            .open(path)?;
        let mut buffer = Vec::with_capacity(data.len() + 8);
        buffer.extend_from_slice(&MOUNT_POINT_TAG.to_le_bytes());
        buffer.extend_from_slice(&(data.len() as u16).to_le_bytes());
        buffer.extend_from_slice(&0_u16.to_le_bytes());
        buffer.extend_from_slice(data);
        let mut returned = 0_u32;
        let result = unsafe {
            DeviceIoControl(
                file.as_raw_handle() as _,
                FSCTL_SET_REPARSE_POINT,
                buffer.as_ptr().cast(),
                buffer.len() as u32,
                std::ptr::null_mut(),
                0,
                &mut returned,
                std::ptr::null_mut(),
            )
        };
        if result == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    })();
    if let Err(error) = result {
        return match std::fs::remove_dir(path) {
            Ok(()) => Err(error),
            Err(cleanup_error) => Err(io::Error::new(
                error.kind(),
                format!("{error}; failed to remove incomplete junction: {cleanup_error}"),
            )),
        };
    }
    Ok(())
}
