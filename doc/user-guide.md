# ZAR user guide

This guide covers common archive workflows, history, import support, backup
and restore practices, and user-facing limitations. For command syntax, see
the [`zarc` guide](../zarlib-cli/README.md); for installation, see
[installing ZAR](./installing.md).

## What makes ZAR different

| Feature | ZAR | zip | tar.gz | 7z |
| --- | --- | --- | --- | --- |
| Fast parallel compression (zstd, block based) | ✅ | ❌ (deflate) | ❌ (single-threaded gzip) | ❌ (slow LZMA) |
| Random access to a single file | ✅ | ✅ | ❌ (stream must be read) | ⚠️ solid blocks |
| Commit-based updates and compaction | ✅ | ⚠️ append only | ❌ | ❌ |
| History retained until explicitly compacted or removed | ✅ | ❌ | ❌ | ❌ |
| Content deduplication (within one create/add) | ✅ | ❌ | ❌ | ⚠️ solid only |
| Modern authenticated encryption (AES-256-GCM / ChaCha20-Poly1305, Argon2id) | ✅ | ⚠️ weak ZipCrypto or AES | ❌ needs wrapper | ✅ AES-CBC |
| Encrypt data only, header only, or both; per-commit passwords | ✅ | ❌ | ❌ | ⚠️ |
| Per-block checksums and damage recovery (`check --recover`) | ✅ | ⚠️ CRC | ❌ | ⚠️ |
| Safe extraction (no path traversal, no-follow on Unix) | ✅ | varies | varies | varies |
| Library integrations: Python, C, C++, Go, Java, C#, Lua, WASI | ✅ | varies | ❌ | varies |

ZAR splits data into blocks compressed in parallel with Zstandard. Archive
history, deduplication, random access, authenticated encryption, and integrity
checks are provided by the same core library used by the CLI, GUI, and language
bindings. See the [benchmark index](./benchmarks/0.21.0/README.md) for measurements
and methodology.

## Supported import formats

Pass a `.zip`, `.7z`, `.rar`, `.iso`, `.tar`, `.tar.gz`, `.tgz`, `.tar.bz2`,
`.tbz2`, `.tar.xz`, `.txz`, `.tar.zst`, or `.tzst` file to `zarc extract` to
extract it without first creating a ZAR archive. Standalone `.gz`, `.bz2`,
`.xz`, and `.zst` files are also supported. Entries are staged temporarily and
written to the destination in parallel;
multiple ZIP entries can also be decompressed in parallel. For standalone
compressed files, extraction removes the compression suffix from the output
filename.

See the [compatibility matrix](./compatibility-matrix.md) for the complete
format and operating system summary.

These formats can also be passed to `create` or `add`; their contents are
imported under their archive paths. Import is provided by `zarlib`, and is
available through `zarc`, `zarg`, and the language bindings.

Supported 7z entry compression methods are COPY, LZMA/LZMA2, BZip2, PPMD,
DEFLATE, Brotli, LZ4, and Zstandard. Password-protected ZIP, 7z, and
single-volume RAR archives are supported when a source password is provided;
for direct `zarc extract`, use `--rar-password` separately from ZAR commit passwords.
ZIP and 7z symbolic links and supported Windows reparse points are imported.
RAR links and special entries, and multi-volume RAR archives, are not supported.

ISO images use their ISO 9660 filesystem, preferring Rock Ridge, then Joliet,
then the primary filesystem. ISO links, special entries, and UDF-only images
are not supported. ISO import is limited to 100,000 entries, 16 MiB of
directory metadata, and 64 directory levels.

TAR symbolic links are preserved where the host supports them. Hard links are
preserved in the ZAR TOC and recreated during extraction where the destination
filesystem supports hard links. FIFOs and character/block devices are imported
as special entries, and Unix sockets are recognized through the PAX
`SCHILY.filetype=socket` field. TAR paths with harmless `.` components are
normalized; parent traversal is rejected. Local and global PAX path and
link-path overrides are honored. PAX `uname`/`gname`, `mtime`/`atime`,
`uid`/`gid`, `SCHILY.mode`, `SCHILY.devmajor`/`SCHILY.devminor`, and
`LIBARCHIVE.creationtime` are retained where representable by ZAR; timestamps
are stored to millisecond precision. Unknown or unrepresentable PAX fields
produce warnings, and global PAX `size` overrides are rejected because they
cannot be safely applied by the TAR reader. TAR header and PAX timestamps are
retained when their corresponding timestamp options are enabled.

Use `zarc convert FOLDER` to convert supported archive files directly inside a
folder into separate `.zar` files. An optional fnmatch filename filter and a
separate output folder are available; see
[`zarc convert`](../zarlib-cli/README.md#convert-a-folder-of-archives).

## Archive history

A ZAR archive contains a container header followed by one or more commits. Each
commit carries data blocks and a header describing its changes; offset fields
connect commits. This simplified diagram shows their physical order:

```text
ZAR archive
┌──────────────────┐
│ Container header │
├──────────────────┤
│ Commit 1         │  data blocks + header (file additions)
├──────────────────┤
│ Commit 2         │  data blocks + header (updates or additions)
├──────────────────┤
│ Commit 3         │  header (removals or metadata)
└──────────────────┘
```

**Current contents** are the files you see when commit changes are applied in
order through the latest commit. **Retained history** lets you inspect or
extract an earlier state, even after a later commit updates or removes a file.
**Compaction** with `join` combines a chosen contiguous range of commits into
one, keeping the state at the end of that range but discarding the individual
intermediate states within it.

Custom archive-level key/value metadata is also stored in commits; later
values replace earlier ones, and removals hide earlier values. Metadata
updates append a commit with no file changes rather than rewriting existing
commits. This is separate from optional per-file metadata such as permissions
and timestamps.

### Example: a file changes over time

Run these commands in a new, empty directory. The shown commit IDs are for
this fresh archive; use `zarc info` to find the IDs in an existing archive.

```sh
printf 'draft\n' > notes.txt
printf 'obsolete\n' > old.txt
zarc create history.zar notes.txt old.txt       # commit 00000001

printf 'final\n' > notes.txt
zarc add history.zar notes.txt                  # commit 00000002
zarc remove history.zar old.txt                 # commit 00000003

zarc info history.zar                           # show all three commits
zarc list history.zar                           # current contents: notes.txt
zarc extract history.zar --to 00000001 -o before # draft and old.txt
```

| After | Current contents | What history retains |
| --- | --- | --- |
| `create` | `notes.txt` = `draft`, plus `old.txt` | The initial state in commit 1 |
| `add` | `notes.txt` = `final`, plus `old.txt` | The draft in commit 1 and the update in commit 2 |
| `remove` | `notes.txt` = `final` | Both earlier states, including `old.txt`; removal records a deletion rather than erasing its earlier data |

`remove` changes the archive, not the original files on disk. Compact all
three commits with:

```sh
zarc join history.zar --from 00000001 --to 00000003
zarc info history.zar                           # one new joined commit
zarc list history.zar                           # still just notes.txt
```

The joined archive still contains `notes.txt` with `final`, but the original
three commit IDs and the earlier `draft` and `old.txt` states from that range
are no longer available through that archive. Joining can rewrite data and may
reduce size, but does not guarantee a smaller archive. Commits outside a
joined range remain in place. Keep a separate copy before joining if you need
the individual historical states. See the
[CLI guide](../zarlib-cli/README.md#append-remove-and-compact-commits) for
command details and encrypted-archive limitations.

`zarc info` and `zarc references` show cross-commit references; the GUI has a
reference viewer. `remove-commits` removes selected commits while retaining at
least one, subject to dependency validation for readable history. The GUI
also supports undo for unsaved edits.

## Search, metadata, and desktop workflows

Search archive contents without extracting them using
[`zarc grep`](../zarlib-cli/README.md#search-archived-files), zarg Find, or the
[Python API](../bindings/pyzarlib/README.md#searching-archive-files). Search
supports filename filters, regular expressions, and optional context.

Store arbitrary key/value pairs alongside archive history, independently of
per-file permissions and timestamps. Use `zarc meta` to list, set, or remove
values; each update appends a metadata-only commit. Values may be strings,
signed integers, or finite floating-point numbers; `zar.` keys are reserved.
These operations currently require an unencrypted archive. The Rust API and
language bindings also expose custom metadata operations; see the
[developer guide](./zarlib-developer-guide.md#custom-archive-metadata) and
[bindings overview](./bindings.md).

`zarg` supports drag-and-drop, selected-file extraction, archive testing and
benchmarking, and file-manager context actions for creating, opening,
extracting, and testing archives. Dragging entries out prepares the selected
files for the desktop's file-transfer operation. See the [zarg guide](../zarlib-gui/README.md).

For repeatable CLI defaults, `zarc.json` supplies per-command defaults from
the current directory or user configuration directory. Command-line options
override these settings, and `--no-config` disables them. See
[configuration defaults](../zarlib-cli/README.md#configuration-defaults).

## Backup and restore operations

1. Archive a consistent source snapshot where possible. Review warnings and
   nonzero exit statuses: unreadable or unsupported inputs can be skipped, so
   an archive is not necessarily a complete backup of the source tree.
2. Run `zarc check backup.zar` after creation and updates. For encrypted
   archives, supply the relevant passwords, such as with `--password`; locked
   content cannot be fully verified without them.
3. Keep independent backup copies and protect the passwords separately.
   Before `join`, `remove-commits`, or `create --overwrite`, retain a separate
   copy if the existing history is needed.
4. Periodically restore to a separate directory and compare the results with
   the intended source, including metadata important to your use case.
   `zarc extract backup.zar --dry-run` previews the extraction; `--to ID`
   selects an earlier commit. Read [limitations](#limitations) before relying
   on timestamp, symlink, device, or encrypted-history restoration.

For off-machine transfer, see the [zcopy guide](../apps/zcopy/README.md);
unpack mode is a one-way update, not a deletion-propagating mirror.

`zcopy` transfers files missing from the destination or newer by modification
time, or sends a complete packed archive. Encryption is optional; without a
password, the connection is not authenticated. See the
[zcopy guide](../apps/zcopy/README.md) for its cache and concurrency behavior.

## Limitations

- `zarc extract` restores symlinks and devices only when explicitly requested.
  Device creation may require privileges, and symlink targets must remain
  within the extraction root.
- Unix sockets can be included with `create --special-files` or
  `add --special-files`. Extraction recreates a filesystem socket node; it
  does not restore the listening process or a working service.
- `create` and `add` can record entry modification times with
  `--modification-time` (`--mt`), creation times with `--creation-time`
  (`--ct`), and access times with `--access-time` (`--at`). Creation- or
  access-time recording fails if a stored entry's filesystem does not provide
  it. Access times can change as files or directories are read and depend on
  filesystem policies. ZAR extraction with `--metadata` restores recorded
  modification and access times; creation times are restored for files and
  directories on Windows and Apple platforms when supported, and otherwise
  produce warnings. The single-file-to-path API does not restore timestamps.
  `zcopy` transfers and restores file modification times separately in its
  unpack mode.
- `zarc add` can use passwords for existing encrypted commits. The CLI
  `remove` and `join` commands do not accept those passwords: `remove` cannot
  operate when encrypted commits need passwords, and `join` skips locked
  commits rather than including them. Password-aware Rust library operations
  support removal and joining with credentials, subject to their own
  validation rules.
- Listing and extraction without passwords can omit commits with locked
  headers, producing a partial view. A visible data-encrypted commit still
  requires its password for extraction. Use passwords for all relevant
  commits when a complete result is required.
- `zcopy` is a one-way copy, not a mirror: it does not propagate deletions
  and compares whole-second modification times rather than file contents.
  See its [README](../apps/zcopy/README.md) for cache and concurrency details.
- Compression ratio depends on data and settings. Some 7z configurations
  produce smaller archives in the provided benchmarks.

## Troubleshooting

- **Files are missing from a backup or restore:** inspect command warnings and
  filters, run `zarc list backup.zar`, and check whether encrypted headers need
  passwords. A passwordless view can be partial.
- **Verification reports damage:** preserve the original and other backup
  copies. `zarc check --recover backup.zar` scans past damaged framing and
  reports gaps; it does not repair the archive or establish that a recovered
  view is complete.
- **Restore encounters existing files or unexpected metadata:** use a
  separate destination, review `zarc extract --help`, and see the
  [extraction options](../zarlib-cli/README.md#extract-files) and
  [limitations](#limitations).
- **A command fails or reports warnings:** inspect its diagnostics and
  nonzero exit status; see [CLI exit behavior](../zarlib-cli/README.md#exit-behavior).
  For encrypted archives, also confirm the correct passwords and operation
  restrictions.
- **The system reacts slowly while ZAR is compressing or decompressing:** by
  default ZAR uses all CPU cores. Set `ZARLIB_CPU_PRIORITY` to reduce the
  priority of compression/decompression threads, or set
  `ZARLIB_MAX_CPU_COUNT` to cap workers. A negative worker count reserves
  cores while retaining at least one worker.

## Format and safety notes

- The `.zar` format uses a `ZAR0` container header and ordered commits. Each
  commit stores data blocks followed by its header frame. See the
  [format specification 1.0](./zar-format-1.0.md) and its
  [architecture overview](./zar-file-format.md).
- Frame checksums detect accidental corruption; they are not authentication.
  Encrypted frames use authenticated encryption. See the
  [encryption and operation constraints](./zarlib-developer-guide.md#encryption-and-operation-constraints).
- `zarc check` verifies readable framing, checksums, and logical state.
  Without the password, encrypted payloads cannot be authenticated or
  decrypted and password-encrypted headers cannot be interpreted.
- `zarc extract` does not restore symlinks or device nodes unless their
  corresponding options are enabled. Stored Unix sockets restore as filesystem
  nodes only; no process listens on them. Symlink targets are restricted to the
  extraction root. Unix extraction uses no-follow directory-relative file
  operations; the non-Unix fallback does not provide equivalent resistance
  to path races.
- `zarc add` accepts passwords for existing encrypted commits; `remove` and
  `join` do not. `join` operates on readable commits and leaves locked commits
  unchanged; some histories cannot be joined without unlocking a preceding
  header. The password-aware Rust library API provides more options.
- `zarc check --recover` scans past damaged framing without modifying the
  archive. It reports recovered gaps as warnings; logical state is restarted
  after each gap.

For format implementation details, use the
[format specification 1.0](./zar-format-1.0.md) and
[framing and validation APIs](./zarlib-developer-guide.md#framing-and-validation-apis).
