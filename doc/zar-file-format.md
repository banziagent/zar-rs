# ZAR file architecture

> The normative, implementation-oriented specification is
> [ZAR Archive Format Specification 1.0](./zar-format-1.0.md). This page is an
> informative architecture overview with physical-layout diagrams. File
> naming and platform identification are defined in the
> [ZAR File Standard Specification 1.0](./zar-file-standard-1.0.md).

A ZAR archive is a container header followed by one or more physically
contiguous commits. The container points to the first commit's header frame.
Each commit stores its data blocks before its compressed logical header, and
the offset fields link the commits in order.

## Physical layout

The diagram shows the byte order for a two-commit archive. A one-commit
archive ends after its first `this_header_offset`. Repeated commits use the
same structure.

```mermaid
flowchart TD
  subgraph container["Container header (12 bytes)"]
    magic["Magic: ZAR0<br/>4 bytes"] --> first_offset["first_header_offset<br/>u64, little-endian"]
  end
  subgraph commit1["Commit 1"]
    next1["next_header_offset<br/>u64; 0 if no next commit"]
    subgraph data1["Data section (data_section_size bytes)"]
      block1["Block frame 0"] --> block2["Block frame 1"] --> block_ellipsis["..."]
    end
    header1["Header frame<br/>header_frame_size bytes"]
    this1["this_header_offset<br/>u64; points to this header frame"]
    next1 --> block1
    block_ellipsis --> header1 --> this1
  end
  subgraph commit2["Commit 2 and later commits (same layout)"]
    next2["next_header_offset<br/>u64; 0 for final commit"]
    data2["Data section<br/>block frames"]
    header2["Header frame<br/>header_frame_size bytes"]
    this2["this_header_offset<br/>u64; final value is at end of file"]
    next2 --> data2 --> header2 --> this2
  end
  first_offset --> next1
  this1 --> next2
  first_offset -. "points to" .-> header1
  next1 -. "points to next header, or zero" .-> header2
  this1 -. "points to" .-> header1
  this2 -. "points to; located at EOF - 8" .-> header2
```

## Header frame

Each header frame begins at the offset named by the container or a commit
link. Its fixed fields are followed by the encryption descriptor and the
compressed (and, when configured, encrypted) logical-header payload.

Descriptor extension `0x81` stores the public commit name as 1–64 ASCII
letters, digits, underscores, or periods; an empty value denotes an unnamed
commit. At most one such extension is allowed. The name is also retained in
the logical header for older readers, and both copies must agree when the
logical header is readable. Legacy headers without this extension keep their
original behavior; an encrypted legacy name requires its password until the
commit is rewritten. The extension is authenticated as header AEAD associated
data when the header is encrypted, but cannot be authenticated until it is
unlocked. Names in unencrypted headers, including data-only encryption, have
no cryptographic authentication. Do not trust public names without verifying
an encrypted header or authenticating the archive externally.

```mermaid
flowchart LR
  commit_header["Commit header<br/>22 bytes"] --> compressed_len["compressed_header_len<br/>u32"]
  compressed_len --> header_checksum["header_checksum<br/>xxHash3, u64"]
  header_checksum --> descriptor_len["encryption_descriptor_len<br/>u32"]
  descriptor_len --> descriptor["Encryption descriptor<br/>variable length"]
  descriptor --> payload["Header payload<br/>compressed; optionally encrypted"]
  commit_header -.- header_note["ZCMT magic (4), framing version (1), flags (1),<br/>commit ID (4), data_section_size (u64), header_frame_size (u32).<br/>Integer fields are little-endian."]
  payload -.- payload_note["Decompressed logical header: ZHDR magic, versioned TOC changes,<br/>local block references, optional block-size and archive metadata,<br/>and optional entry metadata."]
```

Entry metadata can contain an optional signed Unix timestamp in milliseconds
for the source entry's modification time, followed by optional signed Unix
timestamps in milliseconds for its creation and access times, in that order.
Each timestamp is encoded as a one-byte presence marker followed by a
little-endian `i64` when present.
Each file entry also has an optional in-block offset following its optional checksum.
When present, it must refer to exactly one block; the file contains `size` bytes
starting at that offset.
This allows multiple small files to share a block. Without an offset, the file
consists of the complete contents of its referenced blocks.

Logical-header version 9 appends a block index after the TOC records. It
contains a little-endian `u32` count followed by entries consisting of a
`u32` block index, a `u64` offset relative to the commit's data-section start,
and a `u64` encoded frame length. Entries describe consecutive frames in
physical order. Version 8 has no block index and remains readable, but
single-file extraction must scan its block frames to discover their offsets.
Readers that only support version 8 cannot read version 9 headers.

Logical-header version 10 represents file data stored by an earlier commit.
Each file record appends a one-byte source marker after the optional in-block
offset: `0` means local data and `1` is followed by the four-byte source commit
ID. The referenced file record must match a local file record in that earlier
commit, including its size, checksum, block indices, and in-block offset.
References do not chain through another reference. After the TOC records, a
one-byte marker indicates whether a version 9 block index follows (`0` absent,
`1` present). Other marker values are invalid. Writers use version 10 only
when a commit contains a cross-commit reference; older readers cannot read
those commits.

Logical-header version 11 adds TOC record type `8` for a Unix-domain socket
filesystem entry, retains version 10's source-commit and optional-index
markers, and appends optional owner-name and group-name strings to each entry
metadata record after the access-time field. Each name uses a one-byte marker
(`0` absent, `1` present); a present value is followed by a little-endian `u32`
byte length and UTF-8 bytes. Versions 8 through 10 decode both names as absent.
Readers should also accept legacy version-11 metadata records without the name
fields. The names are descriptive metadata; extraction continues to use
numeric IDs for ownership restoration. Readers supporting the current format
accept logical-header versions 8 through 11.

## Data block frame

The data section is a sequence of block frames. A file entry in the logical
header refers to one or more block indices in that commit, or in its earlier
source commit when a version 10 source marker is present. Blocks may
be compressed or stored uncompressed; encrypted blocks carry a nonce.

```mermaid
flowchart LR
  payload_size["payload_size<br/>u32"] --> flags["flags<br/>u16"]
  flags --> reserved["reserved<br/>u16; must be zero"]
  reserved --> block_index["block_index<br/>u32"]
  block_index --> nonce["nonce<br/>12 bytes, only when flag is set"]
  nonce --> checksum["payload_checksum<br/>xxHash3, u64"]
  checksum --> payload["payload<br/>variable length"]
  flags -.- flags_note["Flags identify encrypted, nonce-present, and stored-uncompressed payloads.<br/>Integer fields are little-endian."]
  payload -.- payload_note["File bytes are split into blocks. A block is compressed when that reduces its size<br/>(unless the file type skips compression), then encrypted when enabled by the commit descriptor."]
```

## Reading the structure

- `first_header_offset` is an absolute offset to the first header frame. A
  reader locates that frame, derives the commit data start by subtracting
  `data_section_size`, then reads the `next_header_offset` immediately before
  that data section to continue the chain.
- `this_header_offset` at the end of each commit points back to its header
  frame. The final value makes it possible to find the last commit from EOF.
- `data_section_size` covers only that commit's block frames. The 22-byte
  commit header and `header_frame_size` are part of the header frame.
- The header payload describes TOC operations, not a fully materialized final
  TOC. Applying commit changes in chain order reconstructs the archive's
  effective contents.
- Block checksums cover stored payload bytes; the header checksum covers the
  header payload bytes. Encrypted payloads also require successful AEAD
  authentication to read.
- Indexed single-file extraction validates the index and selected frames, but
  does not inspect unrelated frames. Use the archive check operation to
  validate all frames and compare them with the index.

The frame definitions are implemented in
[`zarlib/src/lib.rs`](../zarlib/src/lib.rs) and
[`zarlib/src/frames.rs`](../zarlib/src/frames.rs); the logical-header encoding
is in [`zarlib/src/header.rs`](../zarlib/src/header.rs).
