use std::path::Path;

use zarlib::operations::{create_archive, extract_archive, is_supported_import_archive};
use zarlib::{
    AEAD_NONCE_SIZE, ContentAead, DEK_SIZE, FramingError, decrypt_content, encrypt_content,
    generate_dek,
};

#[test]
fn foreign_archive_feature_controls_import_support() {
    let foreign = Path::new("input.zip");
    assert_eq!(
        is_supported_import_archive(foreign),
        cfg!(feature = "foreign-archives")
    );

    if !cfg!(feature = "foreign-archives") {
        let directory = tempfile::tempdir().unwrap();
        let input = directory.path().join("input.zip");
        std::fs::write(&input, b"foreign archive placeholder").unwrap();
        let output = directory.path().join("output.zar");

        let create_error =
            create_archive(output.to_str().unwrap(), std::slice::from_ref(&input)).unwrap_err();
        assert!(
            create_error
                .to_string()
                .contains("foreign archive support is disabled"),
            "{create_error}"
        );

        let extract_error = extract_archive(
            input.to_str().unwrap(),
            &directory.path().join("extracted"),
            false,
        )
        .err()
        .expect("foreign extraction should be disabled");
        assert!(
            extract_error
                .to_string()
                .contains("foreign archive support is disabled"),
            "{extract_error}"
        );
    }
}

#[cfg(feature = "foreign-archives")]
#[test]
fn foreign_archive_feature_enables_plain_export() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("input.txt");
    std::fs::write(&input, b"plain foreign export").unwrap();
    let output = directory.path().join("output.zip");

    zarlib::operations::create_external_archive(&output, std::slice::from_ref(&input)).unwrap();

    assert!(std::fs::read(output).unwrap().starts_with(b"PK"));
}

#[cfg(all(feature = "foreign-archives", not(feature = "encryption")))]
#[test]
fn foreign_export_rejects_passwords_without_encryption_feature() {
    use zarlib::operations::{
        ExternalCreateOptions, FilterSet, create_external_archive_with_progress,
    };

    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("input.txt");
    std::fs::write(&input, b"encrypted foreign export").unwrap();
    let output = directory.path().join("output.zip");
    let error = create_external_archive_with_progress(
        &output,
        std::slice::from_ref(&input),
        ExternalCreateOptions {
            password: Some("secret"),
            ..Default::default()
        },
        None,
        &FilterSet::default(),
    )
    .unwrap_err();

    assert!(
        error.to_string().contains("encryption support is disabled"),
        "{error}"
    );
}

#[test]
fn encryption_feature_controls_cryptographic_operations() {
    let key = [7; DEK_SIZE];
    let nonce = [3; AEAD_NONCE_SIZE];
    let encrypted = encrypt_content(
        ContentAead::Aes256Gcm,
        &key,
        &nonce,
        b"feature test",
        b"payload",
    );

    if cfg!(feature = "encryption") {
        let encrypted = encrypted.unwrap();
        assert_eq!(
            decrypt_content(
                ContentAead::Aes256Gcm,
                &key,
                &nonce,
                b"feature test",
                &encrypted,
            )
            .unwrap(),
            b"payload"
        );
        generate_dek().unwrap();
    } else {
        assert!(matches!(encrypted, Err(FramingError::EncryptionDisabled)));
        assert!(matches!(
            generate_dek(),
            Err(FramingError::EncryptionDisabled)
        ));
    }
}
