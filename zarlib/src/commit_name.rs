use crate::{DescriptorExtension, EncryptionDescriptor, FramingError, LogicalHeader, MetadataType};

pub(crate) const NAME_KEY: &str = "zar.commit.name";
const PUBLIC_NAME_TAG: u8 = 0x81;

fn invalid(message: &str) -> FramingError {
    FramingError::InvalidLogicalHeader(message.to_owned())
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'.')
}

/// Outer None means a legacy encrypted header whose name is unavailable.
pub(crate) fn name<'a>(
    extensions: &'a [DescriptorExtension],
    logical: Option<&'a LogicalHeader>,
) -> Result<Option<Option<&'a str>>, FramingError> {
    let mut public = None;
    for extension in extensions.iter().filter(|ext| ext.tag == PUBLIC_NAME_TAG) {
        if public.is_some() {
            return Err(invalid("duplicate public commit name"));
        }
        let value = std::str::from_utf8(&extension.value)
            .map_err(|_| invalid("invalid public commit name"))?;
        if !value.is_empty() && !valid_name(value) {
            return Err(invalid("invalid public commit name"));
        }
        public = Some((!value.is_empty()).then_some(value));
    }
    let stored = logical.map(|header| match header.metadata.get(NAME_KEY) {
        Some(MetadataType::String(value)) => Some(value.as_str()),
        _ => None,
    });
    if let (Some(public), Some(stored)) = (public, stored)
        && public != stored
    {
        return Err(invalid("public commit name does not match logical header"));
    }
    Ok(public.or(stored))
}

pub(crate) fn descriptor_with_name(
    bytes: &[u8],
    metadata: &std::collections::HashMap<String, MetadataType>,
) -> Result<Vec<u8>, FramingError> {
    let (descriptor, mut extensions) = EncryptionDescriptor::decode(bytes)?;
    extensions.retain(|ext| ext.tag != PUBLIC_NAME_TAG);
    let value = match metadata.get(NAME_KEY) {
        Some(MetadataType::String(value)) if valid_name(value) => value.as_bytes().to_vec(),
        None => Vec::new(),
        _ => return Err(invalid("invalid commit name")),
    };
    extensions.push(DescriptorExtension {
        tag: PUBLIC_NAME_TAG,
        value,
    });
    descriptor.encode_with_extensions(&extensions)
}

#[cfg(all(test, feature = "encryption"))]
mod tests {
    use super::*;
    use crate::operations::{
        CommitDetailsUpdate, CommitField, CommitRangeOptions, CommitSelection, PasswordSet,
        encrypt_archive_commits, info_archive, selected_commit_ids, update_commit_details,
    };
    use crate::{CommitHeader, ContentAead, EncryptionScope, HeaderFrame};
    use std::io::Write;
    use zeroize::Zeroizing;

    #[test]
    fn public_name_rejects_malformed_and_mismatched_metadata() {
        let valid = DescriptorExtension {
            tag: PUBLIC_NAME_TAG,
            value: b"one".to_vec(),
        };
        assert!(name(&[valid.clone(), valid.clone()], None).is_err());
        assert!(
            name(
                &[DescriptorExtension {
                    tag: PUBLIC_NAME_TAG,
                    value: b"invalid-name".to_vec()
                }],
                None
            )
            .is_err()
        );
        let mut logical = LogicalHeader::new(Vec::new());
        logical
            .metadata
            .insert(NAME_KEY.to_owned(), MetadataType::String("two".to_owned()));
        assert!(name(&[valid], Some(&logical)).is_err());
    }

    #[test]
    fn rewriting_legacy_encrypted_header_publishes_its_existing_name() {
        let directory = tempfile::tempdir().unwrap();
        let archive = directory.path().join("legacy.zar");
        let password = b"legacy password";
        let key = Zeroizing::new(crate::generate_dek().unwrap());
        let descriptor = EncryptionDescriptor::Password {
            scope: EncryptionScope::HeaderAndData,
            algorithm: ContentAead::Aes256Gcm,
            nonce: crate::generate_nonce().unwrap(),
            key_wrap: crate::wrap_dek_with_password(
                password,
                &key,
                ContentAead::Aes256Gcm,
                65_536,
                3,
                1,
            )
            .unwrap(),
        }
        .encode()
        .unwrap();
        let mut logical = LogicalHeader::new(Vec::new());
        logical.metadata.insert(
            NAME_KEY.to_owned(),
            MetadataType::String("legacy".to_owned()),
        );
        let logical = logical.encode().unwrap();
        let make_frame = |size| {
            HeaderFrame::from_uncompressed_encrypted(
                CommitHeader::new(0, 1u32.to_le_bytes(), 0, size).unwrap(),
                &logical,
                descriptor.clone(),
                3,
                &key,
            )
            .unwrap()
        };
        let frame = make_frame(u32::try_from(make_frame(0).encoded_size().unwrap()).unwrap());
        let header_offset = crate::CONTAINER_HEADER_SIZE + crate::HEADER_OFFSET_SIZE;
        let mut file = std::fs::File::create(&archive).unwrap();
        crate::ContainerHeader::new(header_offset)
            .write_to(&mut file)
            .unwrap();
        file.write_all(&0u64.to_le_bytes()).unwrap();
        frame.write_to(&mut file).unwrap();
        file.write_all(&header_offset.to_le_bytes()).unwrap();
        drop(file);
        let path = archive.to_str().unwrap();
        assert_eq!(info_archive(path, false).unwrap()[0].name, None);
        let names = vec!["legacy".to_owned()];
        let selection = CommitSelection {
            names: &names,
            ..Default::default()
        };
        assert!(selected_commit_ids(path, selection, &PasswordSet::default()).is_err());
        let transformed = directory.path().join("transformed.zar");
        encrypt_archive_commits(
            path,
            CommitRangeOptions {
                from_id: "00000001",
                to_id: "00000001",
                output: Some(transformed.to_str().unwrap()),
                passwords: &PasswordSet::new(Some(password.to_vec())),
                strict: true,
            },
            b"new password",
            ContentAead::Aes256Gcm,
            EncryptionScope::HeaderAndData,
        )
        .unwrap();
        assert_eq!(
            info_archive(transformed.to_str().unwrap(), false).unwrap()[0]
                .name
                .as_deref(),
            Some("legacy")
        );
        update_commit_details(
            path,
            "00000001",
            CommitDetailsUpdate {
                description: CommitField::Set("updated"),
                ..Default::default()
            },
            &PasswordSet::new(Some(password.to_vec())),
        )
        .unwrap();
        let info = info_archive(path, false).unwrap();
        assert_eq!(info[0].name.as_deref(), Some("legacy"));
        assert_eq!(info[0].description, None);
        assert_eq!(
            selected_commit_ids(path, selection, &PasswordSet::default()).unwrap(),
            vec![1u32.to_le_bytes()]
        );
    }
}
