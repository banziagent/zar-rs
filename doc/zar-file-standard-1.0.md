# ZAR File Standard Specification 1.0

**Status:** ZAR project standard

**Version:** 1.0

**Scope:** File naming, identification, media type, and operating-system
associations

This document defines how a ZAR archive is named and identified by
applications and operating systems. It does not redefine the bytes inside an
archive. For the container, commit, frame, and logical-header encodings, see
[ZAR Archive Format Specification 1.0](./zar-format-1.0.md).

The terms **MUST**, **MUST NOT**, **SHOULD**, and **MAY** are normative.
Identifiers marked *proposed* below are the project's canonical choices;
their external registration or namespace ownership is not asserted by this
document.

## 1. Canonical identifiers

| Property | ZAR 1.0 convention |
|---|---|
| Filename suffix | `.zar` (lowercase) |
| Canonical media type | `application/vnd.zar` (proposed; registration status must be verified before claiming registration) |
| Legacy media type | `application/x-zar` |
| Container signature | ASCII `ZAR0` at byte offset 0 |
| Windows ProgID | `ZAR.Archive` |
| Proposed macOS type identifier | `org.zar.archive` |
| Existing macOS compatibility identifier | `io.github.brmmm3.zar-archive` |
| Suggested display name | `ZAR archive` |
| Suggested application | ZAR Archive Manager (`zarg`) |

The canonical media type and proposed macOS identifier are ecosystem choices,
not claims that either has been registered with an external authority. Until
their registration and namespace status are confirmed, software MUST continue
to recognize the legacy identifiers used by existing installations.

The repository currently declares `application/x-zar` in its Linux MIME
definition and desktop entry. Its macOS bundle declares
`io.github.brmmm3.zar-archive`; its Windows installer uses `ZAR.Archive`.
These identifiers are compatibility requirements during any transition.

## 2. File naming

1. A writer MUST use `.zar` as the final filename suffix.
2. A writer MUST NOT append compression or encryption suffixes to an ordinary
   ZAR archive. Names such as `backup.zar.zst`, `backup.zar.gz`, and
   `backup.zar.enc` are not standard ZAR archive names.
3. Compression and encryption are properties of the archive contents and do
   not change its filename suffix or media type.
4. A reader SHOULD recognize `.zar` without case sensitivity where the
   operating system's filename conventions make case-insensitive matching
   appropriate. Writers still use the lowercase spelling.
5. A filename suffix is only a discovery hint. It MUST NOT be treated as proof
   that a file is a valid ZAR archive.

The suffix is the last component of the filename; earlier dots are permitted
(for example, `backup.2026.zar`).

## 3. Content identification

### 3.1 Signature and validation levels

The four bytes at offset zero of a ZAR container are:

```text
5A 41 52 30    ASCII "ZAR0"
```

Applications SHOULD use the signature as well as the filename suffix or
operating-system media type when identifying a candidate file. The signature
confirms only the container magic; it does not prove that offsets, frames,
checksums, encryption, or logical contents are valid.

Applications MUST distinguish at least these states:

1. **Candidate:** identified by a suffix or media-type hint.
2. **ZAR container:** the file begins with `ZAR0`.
3. **Structurally valid archive:** the container and commit chain pass the
   applicable structural and bounds checks.
4. **Verified content:** all content the application claims to have verified
   has passed checksum and, where encrypted, authentication checks.

The `ZAR0` signature alone MUST NOT be reported as a successful integrity
check. ZAR implementations can use the library validation operation or
`zarc check` for archive verification.

### 3.2 Conflicting hints

If a suffix or media-type hint says “ZAR” but the magic is absent, an
application MUST NOT silently process or overwrite the file as a ZAR archive.
It SHOULD explain the mismatch and allow the user to cancel or explicitly
choose another handling path.

If the magic is `ZAR0` but the suffix or media type differs, an application
MAY offer to open the file as a ZAR candidate after normal structural
validation. It MUST NOT silently change the filename or replace another file.

Media types and filename metadata can be forged. Applications MUST treat the
file contents as untrusted input and apply normal parser limits and safe
extraction rules.

## 4. Media type and compatibility

`application/vnd.zar` is the canonical media type proposed by this standard.
It is the type new integrations SHOULD advertise after confirming its
registration and deployment requirements.

`application/x-zar` is the legacy media type currently used by repository
Linux integration. Installers and applications MUST continue to recognize it
for backward compatibility. During migration, Linux MIME metadata SHOULD
declare the canonical type with the `.zar` glob and `ZAR0` magic, and alias
the legacy type to it where the platform's MIME database supports aliases.
Desktop application metadata SHOULD advertise both identifiers during the
transition.

The media type identifies the outer ZAR container. It MUST NOT vary based on
the archive's compression method, encryption scope, commit count, or logical
header version.

## 5. Operating-system integration

### 5.1 Linux and freedesktop desktops

- Shared MIME metadata SHOULD associate `*.zar` with `application/vnd.zar`,
  identify `ZAR0` at offset zero, and retain `application/x-zar` as a
  compatibility alias.
- The ZAR desktop entry SHOULD advertise both media types while the alias is
  supported.
- The desktop entry SHOULD use an argument form that supports multiple
  selected files, such as `zarg %F`.
- Installation MAY register ZAR as an application capable of opening these
  files. It MUST NOT silently replace the user's global default application.

### 5.2 Windows

- An installer SHOULD register `.zar` as a ZAR archive file type and use
  `ZAR.Archive` as its ProgID.
- The ProgID SHOULD provide a descriptive display name and an open action for
  `zarg`.
- An installer MAY add ZAR to “Open with” or offer an explicit association
  option. It MUST NOT silently override a user's existing default handler.
- Registration MUST use the appropriate user or system scope for the
  installation permissions.

Windows shell associations are authoritative for opening behavior; MIME
registration is not required for this platform.

### 5.3 macOS

- The proposed canonical Uniform Type Identifier (UTI) is
  `org.zar.archive`; it SHOULD conform to `public.data` and declare the
  `zar` filename-extension tag.
- The currently shipped `io.github.brmmm3.zar-archive` identifier MUST remain
  recognized until applications and bundles have migrated. Bundles MAY
  declare both identifiers during that period.
- A ZAR app SHOULD register as a viewer for the type, with an alternate
  handler rank so the user remains in control of the default application.
- Apps MUST validate the `ZAR0` magic and archive structure after opening a
  document; extension/UTI matching is not sufficient.

The proposed `org.zar.archive` identifier requires namespace review before
being treated as a globally established identifier. Until confirmed, existing
bundles SHOULD continue to declare the implementation-specific UTI.

### 5.4 Other platforms

Other platforms SHOULD use `.zar` and the `ZAR0` signature as the common
filename and content identifiers. Platform-specific application registration
MUST respect the platform's normal user-choice and permission model.

## 6. Versioning

The filename suffix and media type identify the ZAR container family, not a
particular revision. An application MUST inspect the on-disk format fields to
determine supported framing and logical-header versions.

The four-byte `ZAR0` value is a magic signature; its trailing `0` MUST NOT be
interpreted as the current framing version. The current framing version and
logical-header versions are defined in the
[byte-format specification](./zar-format-1.0.md).

An incompatible future container revision MUST define an unambiguous version
or signature-dispatch rule. It MUST NOT be identified by inventing a new
filename suffix such as `.zar2` while continuing to claim the same
`application/vnd.zar` contents without version negotiation.

## 7. Conformance

### 7.1 ZAR archive writer

A conforming writer:

- writes the `.zar` suffix in lowercase when it creates a filename;
- writes the `ZAR0` container signature and conforms to a supported ZAR byte
  format;
- does not add a suffix for internal compression or encryption;
- supplies canonical media-type metadata where supported and appropriate.

### 7.2 ZAR-aware application

A conforming application:

- recognizes the canonical suffix and media type, plus the legacy
  `application/x-zar` and existing macOS UTI during migration;
- verifies `ZAR0` before treating a candidate as a ZAR container;
- validates archive structure before relying on its contents;
- warns about conflicting identification hints and does not silently
  overwrite files;
- respects user-selected default applications and platform permissions.

## 8. Security considerations

Filename suffixes, media types, desktop metadata, and UTIs are not security
boundaries. Attackers can rename files or supply forged metadata. Parsers MUST
validate lengths, offsets, frame boundaries, and supported versions before
using content. Decompression MUST be bounded. Encrypted payloads MUST pass
authenticated decryption before the plaintext is trusted. Extraction MUST
enforce safe path handling independently of the archive's extension or MIME
type.

## 9. Related specifications and implementation references

- [ZAR Archive Format Specification 1.0](./zar-format-1.0.md) — normative
  container, commit, frame, and logical-header encoding.
- [ZAR file architecture overview](./zar-file-format.md) — physical-layout
  diagrams.
- [`zarg.desktop`](../zarlib-gui/data/zarg.desktop) — current Linux desktop
  entry.
- [`zarg-mime.xml`](../packaging/linux/zarg-mime.xml) — current Linux media
  type definition.
- [`Info.plist`](../packaging/macos/Info.plist) — current macOS document type
  and UTI declaration.
- [`zar-rs.iss`](../packaging/windows/zar-rs.iss) — Windows installer file
  associations.
