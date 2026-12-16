# ZAR Archive Format Specification 1.0

**Status:** Specification of the ZAR archive encoding currently implemented by
`zarlib`.

**Specification version:** 1.0

**On-disk framing version:** 0

**Logical-header versions:** 8, 9, 10, and 11

This specification version is a document release, not a change to the bytes
stored in an archive. All integers described below are unsigned or signed as
indicated and encoded little-endian unless stated otherwise. Byte offsets are
absolute from the beginning of the archive unless identified as relative.

The terms **MUST**, **MUST NOT**, **SHOULD**, and **MAY** are normative.
Version 1.0 describes the existing encoding; it does not define cryptographic
recipient-key wrapping beyond the descriptor structure documented below.

## 1. Overview

A ZAR archive is a sequence of commits. Each commit contains a data section
made of block frames and a header frame containing an encrypted or unencrypted
logical header. The logical header records ordered table-of-contents (TOC)
changes, including file-to-block references. Commits are linked by absolute
header offsets, allowing readers to find the newest state while preserving
earlier commits.

The archive uses:

- Zstandard streams for compressed headers and blocks;
- XXH3-64 for non-cryptographic checksums;
- AES-256-GCM or ChaCha20-Poly1305 for authenticated encryption;
- Argon2id v1.3 to derive password wrapping keys when password encryption is
  used.

Compression, checksums, and encryption are independent: an unencrypted block
can be compressed or stored raw; an encrypted block can contain compressed or
raw bytes.

## 2. Primitive encodings

- Fixed-width integers, lengths, and offsets use little-endian byte order.
- Strings are UTF-8 encoded and are not NUL-terminated.
- A length-prefixed byte string is `u32 byte_length` followed by exactly that
  many bytes.
- Presence markers are one byte: `0` means absent and `1` means present.
  Other values are invalid unless a field explicitly defines them.
- An XXH3-64 checksum is the 64-bit XXH3 result over the indicated bytes,
  stored as a little-endian `u64`. It is not a cryptographic authenticator.

Readers MUST check integer arithmetic and every length against the containing
frame and implementation resource limits before allocating or seeking.

## 3. Physical archive layout

### 3.1 Container header

The archive begins with exactly 12 bytes:

| Offset | Size | Field | Value |
|---:|---:|---|---|
| 0 | 4 | Magic | ASCII `ZAR0` |
| 4 | 8 | `first_header_offset` | Absolute offset of the first commit's header frame |

`first_header_offset` MUST be nonzero for an archive containing a commit.
Readers MUST reject an invalid magic value or an offset outside the archive.

### 3.2 Commit chain and physical ordering

The first commit's `next_header_offset` link occupies bytes 12–19. For each
commit, the physical layout is:

```text
u64 next_header_offset
data section                 data_section_size bytes
header frame                 header_frame_size bytes
u64 this_header_offset
```

The `next_header_offset` is immediately before the data section. It points to
the next commit's header frame, or is zero for the last commit. The
`this_header_offset` is immediately after the header frame and points back to
that commit's header frame. In the final commit, this trailer is the last
eight bytes of the file.

Given a commit's `header_offset` and decoded `data_section_size`, a reader
computes:

```text
data_start             = header_offset - data_section_size
next_link_position     = data_start - 8
next_header_offset     = LE_u64(file[next_link_position .. next_link_position + 8])
this_header_position   = header_offset + header_frame_size
```

The data section contains only block frames; its size excludes the preceding
link, header frame, and trailing back-pointer. A reader MUST ensure that
offsets and ranges remain within the archive and that the final trailer
identifies the final header frame. Readers SHOULD reject cycles and duplicate
commit IDs.

The container's `first_header_offset` points to the first header frame, not
the first `next_header_offset`. To enumerate commits, read a commit header,
derive its data start, read the link immediately before that data, and follow
the resulting absolute offset until it is zero.

### 3.3 Fixed commit header

Every header frame starts with this 22-byte fixed header:

| Offset | Size | Field | Meaning |
|---:|---:|---|---|
| 0 | 4 | Magic | ASCII `ZCMT` |
| 4 | 1 | `framing_version` | `0` |
| 5 | 1 | `flags` | Reserved; current writers set `0` |
| 6 | 4 | `commit_id` | Commit identifier, a little-endian `u32` |
| 10 | 8 | `data_section_size` | Size of this commit's block frames |
| 18 | 4 | `header_frame_size` | Total size of the header frame, including these 22 bytes |

Version 1.0 writers MUST set `flags` to zero. No flag bits are currently
defined. A reader SHOULD reject a nonzero flag value as unsupported unless it
implements an extension defining those bits. The current writer starts commit
IDs at 1 and allocates increasing IDs; IDs are unique within an archive.

`header_frame_size` MUST be nonzero and MUST equal the number of bytes consumed
by the complete header frame.

### 3.4 Header frame

Immediately after the fixed commit header:

| Size | Field |
|---:|---|
| 4 | `compressed_header_length` (`u32`) |
| 8 | `header_payload_checksum` (XXH3-64) |
| 4 | `encryption_descriptor_length` (`u32`) |
| variable | Encryption descriptor |
| variable | Header payload, exactly `compressed_header_length` bytes |

The fixed portion is 38 bytes including the commit header. Thus:

```text
header_frame_size = 38 + encryption_descriptor_length + compressed_header_length
```

The checksum covers the stored header payload bytes: compressed bytes when
unencrypted, or ciphertext (including the AEAD tag) when encrypted. The
descriptor length MUST NOT exceed 65,536 bytes.

The header payload is a Zstandard stream. If the descriptor encrypts the
header, the stored payload is AEAD ciphertext of the compressed logical
header. Otherwise it is the compressed logical header directly.

For an encrypted header, associated data is the following concatenation:

```text
the complete 22-byte fixed commit header
compressed_header_length (u32 LE)
encryption_descriptor_length (u32 LE)
the complete encryption descriptor
```

The descriptor's header nonce and selected AEAD algorithm are used. The
header-payload checksum is not part of this associated data.

## 4. Encryption descriptor

The descriptor is a byte string whose initial mode selects its fixed fields.
Any trailing bytes are optional extensions encoded as repeated TLVs:

```text
u8 tag
u32 value_length
byte[value_length] value
```

Tags `0x00–0x7f` are mandatory/critical: unknown tags in this range MUST be
rejected. Tags `0x80–0xff` are optional: readers MAY ignore unknown tags but
MUST preserve them when rewriting a descriptor if lossless preservation is
required.

### 4.1 Descriptor modes

| Mode | Value | Fields following the mode |
|---|---:|---|
| Unencrypted | `0` | None |
| Symmetric key | `1` | Scope, AEAD algorithm, 12-byte header nonce |
| Password | `2` | Scope, AEAD algorithm, 12-byte header nonce, password key wrap |
| Recipient keys | `3` | Scope, AEAD algorithm, 12-byte header nonce, recipient list |
| Password and recipient keys | `4` | Scope, AEAD algorithm, 12-byte header nonce, password key wrap, recipient list |

For encrypted modes:

| Field | Values |
|---|---|
| Scope (`u8`) | `1` header; `2` data; `3` header and data |
| AEAD algorithm (`u8`) | `1` AES-256-GCM; `2` ChaCha20-Poly1305 |
| Header nonce | 12 bytes, used for the encrypted header payload |

An unencrypted descriptor is exactly `[0]` unless optional extensions follow.
Unknown mode, scope, algorithm, or mandatory extension values MUST be rejected.
A symmetric-key descriptor does not carry its DEK; the 32-byte key is supplied
out of band. Password descriptors carry a password-wrapped DEK.

### 4.2 Password key wrap

A password key wrap is encoded as:

| Size | Field |
|---:|---|
| 1 | KDF tag: `1` means Argon2id v1.3 |
| 1 | Wrapping AEAD tag: `1` AES-256-GCM; `2` ChaCha20-Poly1305 |
| 16 | Argon2 salt |
| 4 | Argon2 memory in KiB |
| 4 | Argon2 iteration count |
| 4 | Argon2 parallelism |
| 12 | Wrapping nonce |
| variable | Length-prefixed wrapped DEK |

The DEK is 32 bytes. Argon2id v1.3 derives a 32-byte wrapping key from the
password bytes and the salt. Validated parameter ranges are memory 65,536 to
1,048,576 KiB, iterations 2 to 10, and parallelism 1 to 16. The DEK is
encrypted with the selected AEAD and wrapping nonce, using the exact ASCII
bytes `ZAR0 DEK wrap` as associated data. A successful wrap of a 32-byte DEK
has a 48-byte ciphertext (32 bytes plus the 16-byte AEAD tag).

### 4.3 Recipient key wrap

A recipient list is encoded as a `u32` count followed by that many entries.
Each entry is:

```text
length-prefixed recipient_id
u8 suite
length-prefixed enc
length-prefixed wrapped_dek
```

The currently recognized suite value `1` identifies
`DHKEM(X25519, HKDF-SHA256)`, `HKDF-SHA256`, and `AES-128-GCM` as the HPKE
suite. The current code validates and parses this wire structure but does not
define the HPKE `info` and AAD values or implement recipient-key
encapsulation/decapsulation. Therefore descriptor modes 3 and the recipient
portion of mode 4 are not a complete interoperable key-wrapping profile in
specification 1.0. Implementations MUST NOT assume a recipient can be
unwrapped from this document alone. Mode 4 can still be opened through its
password wrap.

The current parser limits recipient counts to 1,024; recipient IDs to 1–256
bytes; encapsulated keys to 1,024 bytes; and wrapped keys to 48–4,096 bytes.
Recipient IDs in one list MUST be unique.

### 4.4 Public commit-name extension

Extension tag `0x81` stores a public commit name in its TLV value. The value is
either empty (unnamed) or 1–64 ASCII bytes, each a letter, digit, underscore,
or period. At most one `0x81` extension is permitted. If the logical header is
available, the public name MUST match the string value of logical metadata
key `zar.commit.name`.

When the header is encrypted, the complete descriptor (including extensions)
is authenticated as part of header AEAD associated data. In an unencrypted or
data-only encrypted commit, the public name is not cryptographically
authenticated.

## 5. Data block frames

The data section is a concatenation of block frames. A block frame is:

| Size | Field |
|---:|---|
| 4 | `payload_length` (`u32`), not including frame metadata or nonce |
| 2 | `flags` (`u16`) |
| 2 | `reserved` (`u16`), MUST be zero |
| 4 | `block_index` (`u32`) |
| 0 or 12 | Nonce, present when flag bit 1 is set |
| 8 | Payload checksum (XXH3-64) |
| variable | Payload, exactly `payload_length` bytes |

Flag bits:

| Bit | Mask | Meaning |
|---:|---:|---|
| 0 | `0x0001` | Payload is encrypted |
| 1 | `0x0002` | 12-byte nonce is present |
| 2 | `0x0004` | Payload is raw, uncompressed bytes |

All other bits are reserved and MUST be zero. Bits 0 and 1 MUST either both
be set or both be clear. If bit 0 is set, the nonce MUST be present. The
encrypted bit MUST agree with the commit descriptor's data-encryption scope.
Bit 2 is independent of encryption.

The checksum covers the stored payload bytes, including any AEAD tag. For
unencrypted blocks, the payload is either a Zstandard stream (bit 2 clear) or
raw bytes (bit 2 set). For encrypted blocks, decrypt first, then either
decompress the plaintext or return it as raw bytes according to bit 2.
Writers SHOULD store raw bytes when compression does not reduce payload size.

`block_index` values MUST be unique within a commit. File records may reference
the same block more than once, and multiple files may share a block. The
encoded frame size is:

```text
20 + (nonce present ? 12 : 0) + payload_length
```

When encrypted, each AEAD invocation MUST use a nonce unique under that
commit's DEK. Encryption uses a 32-byte DEK and the AEAD selected in the
descriptor. The block's associated data is this exact byte sequence:

```text
commit identity bytes (magic, framing_version, flags, commit_id; 10 bytes)
payload_length (u32 LE)
flags (u16 LE)
reserved (u16 LE; zero)
block_index (u32 LE)
nonce (12 bytes)
```

The `data_section_size` and `header_frame_size` fields are not included in
block associated data.

## 6. Logical header

The decompressed header payload starts with a 22-byte prefix:

| Size | Field |
|---:|---|
| 4 | Magic `ZHDR` |
| 2 | Logical-header version (`u16`) |
| 4 | `block_size` (`u32`; zero means unspecified) |
| 4 | Archive metadata entry count |
| variable | Archive metadata entries |
| 4 | Entry metadata count |
| variable | Entry metadata records |
| 4 | TOC change count |
| variable | TOC change records |
| variable | Version-dependent block index |

No trailing bytes are permitted after the fields defined by the selected
logical-header version.

### 6.1 Archive metadata

Each archive metadata entry is:

```text
u32 key_length
byte[key_length] UTF-8 key
u8 value_type
value
```

Value types:

| Type | Value |
|---:|---|
| `1` | `u32 byte_length` followed by UTF-8 string bytes |
| `2` | Signed `i64` |
| `3` | IEEE-754 binary64 bit pattern as `u64` |

Keys MUST be unique within the map. The current writer sorts them
lexicographically when encoding, but readers MUST NOT depend on their order.
The metadata namespace is extensible. Common keys include
`zar.commit.name`, `zar.commit.description`, `zar.created_unix_millis`, and
`zar.user`; unknown keys MUST be preserved when rewriting metadata if lossless
preservation is required.

### 6.2 Entry metadata

Each entry metadata record is encoded as:

```text
path                       (u32 byte_length + UTF-8 bytes)
platform_length            (u16)
platform                   (UTF-8 bytes)
owner                      (presence u8; if 1, u32)
group                      (presence u8; if 1, u32)
permissions                (presence u8; if 1, u32)
modified_unix_millis       (presence u8; if 1, i64)
created_unix_millis        (presence u8; if 1, i64)
accessed_unix_millis       (presence u8; if 1, i64)
```

For logical-header version 11, each record appends `owner_name` and
`group_name` after `accessed_unix_millis`. Each is encoded as a presence byte;
when present, it is followed by a little-endian `u32` byte length and UTF-8
bytes. These fields are absent from versions 8 through 10.

`platform` MUST be 1–64 bytes. Timestamps are signed milliseconds since the
Unix epoch. The path MUST identify exactly one entry created by a put record
in the same commit. A path MUST appear at most once in the entry metadata
section.

### 6.3 Archive paths

Paths identify entries inside the archive and MUST:

- be non-empty UTF-8 strings using `/` separators;
- be relative (no leading `/`);
- contain no NUL byte or backslash;
- contain no empty, `.` or `..` path component;
- have no drive prefix in the first component (for example `C:`).

Paths are case-sensitive. No Unicode normalization or case folding is applied.
These restrictions apply to entry paths, not symlink targets.

### 6.4 TOC change records

Every record starts with a `u8` type and a length-prefixed archive path.
Record types and additional fields are:

| Type | Record | Additional fields after path |
|---:|---|---|
| `1` | Put file | File entry, defined below |
| `2` | Put directory | None |
| `3` | Remove file | None |
| `4` | Remove directory | None |
| `5` | Put symlink | Length-prefixed, non-empty UTF-8 link target; target MUST NOT contain NUL |
| `6` | Put named pipe | None |
| `7` | Put device | `u8` kind (`1` character, `2` block), `u32` major, `u32` minor |
| `8` | Put Unix-domain socket | None |
| `9` | Put hard link | Length-prefixed archive path of an existing regular-file target |
| `10` | Put Windows reparse point | `u32` Windows reparse tag, `u8` directory marker (`0` or `1`), `u32` reparse-data length, and that many reparse-data bytes |

A file entry is:

```text
u64 file_size
u32 block_reference_count
u32[block_reference_count] block_indices
if file_size > 0:
    u8 checksum_present
    if checksum_present == 1: u64 file_checksum
u8 offset_present
if offset_present == 1: u32 offset_in_block
if logical_header_version >= 10:
    u8 source_commit_present
    if source_commit_present == 1: byte[4] source_commit_id
```

For a non-empty file, a present file checksum is XXH3-64 over the complete
uncompressed file bytes. The checksum is optional. Empty files have zero
block references and no checksum field. Non-empty files MUST have at least
one block reference. Block references within one file MUST be unique.

If `offset_in_block` is present, the file MUST be non-empty and reference
exactly one block. The file consists of `file_size` bytes starting at that
offset in the decompressed block. `offset_in_block + file_size` MUST be at
most 2^32. When `block_size` is nonzero, a local offset range MUST fit within
that block. Otherwise, concatenate the referenced blocks in the listed order;
the resulting bytes MUST equal `file_size`.

Changes MUST be applied in the order encoded. A put record inserts or replaces
the entry at its path subject to the tree constraints: a non-directory entry
cannot be an ancestor of another entry, and an entry with descendants cannot
be replaced by a non-directory entry. `RemoveFile` removes a non-directory
entry at exactly its path and is a no-op if absent. `RemoveDirectory` removes
the directory and its descendants; it also removes descendants if the directory
record itself is absent. Removing a path of the wrong kind is invalid.

A hard-link record requires its target path to identify a regular file already
present when the record is applied. The new path is a regular file with the
same file entry and content as the target, and both paths refer to the same
hard-link group. Hard-link records cannot target themselves, directories, or
special entries. Replacing or removing one path does not change the content or
link-group membership of other paths in that group.

### 6.5 Logical-header versions

Readers conforming to this specification MUST support versions 8 through 11.

| Version | Additional encoding and behavior |
|---:|---|
| `8` | File records end after `offset_in_block`; no block index follows the TOC records. Block frame offsets must be found by scanning the data section. |
| `9` | A block index is mandatory after the TOC records. |
| `10` | Every file record includes the `source_commit_present` marker. After all TOC records, a one-byte block-index marker follows (`0` absent, `1` present); if present, the version-9 block index follows. |
| `11` | Uses the version-10 file and block-index encodings, adds TOC record types `8` (Unix-domain socket), `9` (hard link), and `10` (Windows reparse point), and appends optional owner-name and group-name strings to each entry-metadata record. |

In version 11, each optional name is encoded as a one-byte marker (`0` absent,
`1` present). A present name is followed by a little-endian `u32` byte length
and that many UTF-8 bytes. Other marker values are invalid. Versions 8 through
10 do not contain these fields and MUST decode both names as absent. For
compatibility with archives written before this version-11 extension, readers
SHOULD also accept version-11 entry metadata records without the appended name
fields. Names are descriptive metadata; ownership restoration continues to use
the numeric owner and group IDs when available.

For versions 9 and 10, a block index is encoded as:

```text
u32 entry_count
repeated entry_count times:
    u32 block_index
    u64 offset_from_data_section_start
    u64 encoded_frame_size
```

Each entry describes one block frame in physical order. The index MUST have
one entry per local block frame and MUST match the frame's block index, byte
offset, and encoded size. Offsets start at zero and the entries are contiguous
with respect to frame sizes. A reader MUST validate the entries against the
actual frames before trusting them.

In version 10, `source_commit_present = 1` is valid only for a non-empty file.
The source ID MUST identify an earlier commit whose local file entry exactly
matches this entry's size, checksum, block indices, and in-block offset.
References MUST NOT chain through another source reference. The block indices
then refer to the earlier commit, not the current commit. Marker values other
than zero or one are invalid.

In version 11, record type `8` represents a socket filesystem node, not a live
socket connection. Writers MUST use version 11 when encoding this record.
Readers MUST reject record type `8` in earlier logical-header versions.

In version 11, record type `9` is followed by a length-prefixed target archive
path. It represents a regular-file hard link to a target that must already
exist when the record is applied. Writers MUST use version 11 for this record;
readers MUST reject it in earlier logical-header versions.

In version 11, record type `10` stores a Windows reparse point. Its
`reparse_data` is the payload of the Windows `REPARSE_DATA_BUFFER` after the
common 8-byte tag/data-length/reserved prefix; it MUST NOT include that prefix.
The only supported tags are `IO_REPARSE_TAG_SYMLINK` (`0xA000000C`) and
`IO_REPARSE_TAG_MOUNT_POINT` (`0xA0000003`). For either tag, the payload MUST
start with four little-endian `u16` values: substitute-name offset and length,
then print-name offset and length. Offsets are relative to the beginning of
the UTF-16LE path buffer that follows the fixed fields. A symbolic-link payload
then has a little-endian `u32` flags field (`0` or `1`, where bit zero marks a
relative link) before its path buffer; a mount-point payload has no flags
field. The substitute name MUST be non-empty; the print name MAY be empty.
Offsets and lengths MUST be even, and each name range MUST be contained in the
path buffer. Decoded names MUST NOT be empty when used as targets or contain
NUL. The complete payload MUST NOT exceed 16,376 bytes. Unknown tags,
unsupported symbolic-link flags, malformed names, and invalid directory
markers MUST be rejected. The directory marker MUST be `1` for mount points;
for symbolic links it records the source filesystem's directory attribute.

Writers MUST use version 11 for this record, and readers MUST reject it in
earlier logical-header versions. An implementation that does not support
Windows reparse points MUST reject record type `10`, not reinterpret it as a
regular symlink or file. Reparse payload bytes are preserved as stored.

When extracting links and reparse points, implementations SHOULD reject
absolute targets and targets that escape the extraction root by default.
They MAY provide an explicit unsafe opt-in, which permits restoring those
targets as recorded. This extraction policy does not alter the stored record.

The current writer emits version 11 when an owner or group name, Unix-domain
socket entry, hard-link entry, or Windows reparse-point entry is present,
version 10 when a file uses a cross-commit reference, version 9 when a block
index is present, and version 8 otherwise. Version 8 is retained for legacy
compatibility. Version 11 retains the source-commit marker and optional
block-index marker from version 10.

## 7. Commit interpretation and data recovery

To materialize the archive:

1. Read the container header and follow `first_header_offset`.
2. For each commit header frame, validate its framing version, sizes, and
   descriptor; locate and validate its data section and link.
3. If the header is encrypted, obtain a valid DEK before decoding its logical
   header. Otherwise, decompress and decode it directly.
4. Validate block frames and any block index. Apply TOC changes in commit-chain
   order to the effective TOC.
5. Resolve cross-commit file references only to earlier commits as specified
   for logical-header version 10.

An encrypted header hides its logical header and TOC changes until unlocked.
Data-only encryption leaves the logical header readable but encrypts data
block payloads. Encryption is per commit; different commits may use different
descriptors and keys.

Frame checksums detect accidental corruption but do not authenticate data.
Encrypted content MUST pass AEAD authentication before it is used. A reader
MUST bound decompressed output to prevent resource exhaustion and SHOULD
validate all block frames, even when extracting only a subset of files.

## 8. Resource limits and forward compatibility

The wire fields impose representational limits (for example, `u32` payload
lengths and counts); readers also need implementation-defined allocation and
decompression limits. The current `zarlib` defaults include a maximum frame
payload of 64 MiB, maximum uncompressed block of 32 MiB, one million blocks,
and 64 MiB logical header. These are implementation defaults, not format
constants; implementations MAY impose lower limits and MUST report limit
failures rather than treating truncated or oversized data as valid.

Unknown logical-header record types, logical-header versions, encryption
modes, and mandatory descriptor tags MUST be rejected. Unknown optional
descriptor extensions MAY be ignored. This version does not define extension
semantics beyond the public commit-name extension. Writers MUST NOT assign new
meaning to reserved bits or values without a later specification.

## 9. Current implementation references

These source files are useful for cross-checking this specification:

- [`lib.rs`](../zarlib/src/lib.rs) — container and commit headers;
- [`frames.rs`](../zarlib/src/frames.rs) — header and block frames;
- [`header.rs`](../zarlib/src/header.rs) — logical-header encoding;
- [`encryption.rs`](../zarlib/src/encryption.rs) and
  [`crypto.rs`](../zarlib/src/crypto.rs) — descriptor and cryptographic
  primitives;
- [`commit.rs`](../zarlib/src/commit.rs) — commit validation;
- [`operations/common.rs`](../zarlib/src/operations/common.rs) — archive commit
  traversal and block validation;
- [`toc.rs`](../zarlib/src/toc.rs) — file entries and TOC semantics;
- [`archive_path.rs`](../zarlib/src/archive_path.rs) — path validation.

The [architecture overview](./zar-file-format.md) provides the existing
physical-layout diagrams.
