# `zarc` command-line guide

`zarc` creates and manages ZAR archives. Build it from the workspace root with
`cargo build -p zarlib-cli --release`; run `cargo run -p zarlib-cli -- <command>` during
development, or install it with `cargo install --path zarlib-cli`.
For an alternate release allocator, build with `--features mimalloc`.
For end-to-end usage, history, and backup guidance, see the
[user guide](../doc/user-guide.md); release installers are covered in
[installing ZAR](../doc/installing.md).

Get the full command list with:

```sh
zarc --help
zarc <command> --help
```

One-letter shortcuts are shown in the table.

| Command | Shortcut |
|---|---|
| `create` | `c` |
| `export` | - |
| `add` | `a` |
| `remove` | `r` |
| `rename` (`move`) | - |
| `join` | `j` |
| `remove-commits` | - |
| `convert` | - |
| `meta` | `m` |
| `encrypt` | - |
| `decrypt` | - |
| `check` | `k` |
| `info` | `i` |
| `references` | - |
| `list` | `l` |
| `grep` | - |
| `export` | - |
| `extract` | `e` |
| `export` | - |

For example, `zarc a backup.zar new-file.txt` is equivalent to
`zarc add backup.zar new-file.txt`. `check` uses `k` to keep `c` available for
`create`.

## Configuration defaults

`zarc` reads defaults from the first `zarc.json` found in this order:

1. The current working directory.
2. The per-user configuration directory: `$XDG_CONFIG_HOME` (or
   `~/.config`) on Linux, `~/Library/Application Support` on macOS, or
   `%APPDATA%` on Windows.

The files are not merged. Use canonical command names as sections and long
option names (without `--`) as keys:

```json
{
  "create": {
    "compression-level": 7,
    "block-size": "4M",
    "metadata": true,
    "include-file": ["*.rs", "*.txt"]
  },
  "add": {
    "compression-level": 7
  },
  "extract": {
    "collision": "error",
    "recheck-block-checksums": "auto"
  },
  "info": {
    "verbose": 1
  }
}
```

Use booleans for flags, strings or numbers for single-value options, arrays
for repeatable options, and an integer for the `info` verbosity level.
Command-line options override the corresponding defaults; explicitly supplied
repeatable options replace, rather than extend, the configured list. Command
aliases use the defaults of their canonical command. Positional arguments
(archive names and input paths), help, and configuration control cannot be
configured. Password flags only select how passwords are read; do not store
passwords in this file. Paths in defaults are relative to the current working directory.

Pass `--no-config` before or after the command to skip configuration entirely:

```sh
zarc --no-config create backup.zar docs/
zarc extract backup.zar --no-config
```

Malformed files, unknown options, and invalid settings produce an error
instead of silently falling back to another file. Help and version output
do not require a valid configuration file.

## Common workflows

### Export an archive

```sh
zarc export backup.zar backup.zip --compression-method deflate64
zarc export backup.zar backup.7z --compression-method lzma2 --filter bcj-x86
zarc export backup.zar backup.tar.bz2 --compression-method bzip2 --compression-level 9
```

The output suffix selects the container; `--compression-method` selects the
codec independently. Defaults are Deflate for ZIP, LZMA2 for 7-Zip, and Gzip
ZIP export supports Deflate, Deflate64 (files up to 64 MiB), BZip2, Zstandard, XZ, and PPMd;
ZIP LZMA decoding is import-only. Deflate64 output does not support password
encryption. 7-Zip supports Copy, LZMA/LZMA2, PPMd, BZip2, Deflate, Brotli,
LZ4, and Zstandard, with optional filters listed by `zarc export --help`. TAR
supports uncompressed Copy, Gzip, BZip2, XZ, LZMA (`.tar.lzma`), and Zstandard.
The compression level defaults to 6; output passwords are available for ZIP
and 7-Zip.

### Name and describe commits

```sh
zarc create backup.zar documents/ --commit-name initial --commit-description "First backup"
zarc add backup.zar documents/ --commit-name update
zarc commit-details backup.zar 00000001 --name renamed --remove-description
zarc info backup.zar
```

`commit-details` accepts `--name`, `--description`, `--remove-name`, and
`--remove-description`. Use `--password` for an encrypted selected commit.
The commit ID remains unchanged; the archive is rewritten through a temporary
file. Names contain 1-64 ASCII letters, digits, underscores, or periods;
descriptions contain at most 8 lines of up to 128 Unicode characters each.

### Compare commits

```sh
zarc diff backup.zar 00000001 00000002
```

The command compares complete snapshots, including directories and links.
Lines begin with `+` for additions, `-` for removals, and `*` for changes,
followed by the human-readable size (or signed size difference for changes)
and archive path. Additions and removals are green and red on a terminal.
The summary reports category counts and the net end-minus-start size change.
Reverse the IDs to reverse the comparison. Equal IDs compare that commit with
its predecessor, or an empty snapshot for the first commit. Use `--password` and repeated
`--password-for COMMIT_ID` to unlock encrypted history.

### Search archived files

```sh
zarc grep backup.zar 'TODO|FIXME' --file-filter '*.rs' -B 1 -A 2
```

The glob matches archive-relative paths and defaults to `*`. `--before` (`-B`)
and `--after` (`-A`) select context lines; `--to`, `--password`, and
`--password-for` select history and unlock encrypted commits. Output is
`path:line:bytes` for matches and `path-line-bytes` for context. Line bytes
are written unchanged apart from line terminators. Exit status is 0 for matches,
1 for no matches, and nonzero for errors.
Matching lines are emitted as files are searched; output from different files
may be interleaved, and an error can follow partial output.
Patterns use fancy-regex, including lookaround and backreferences. Matching is
Unicode-aware; inline Unicode mode changes and matching individual invalid
UTF-8 bytes are not supported.

For repeated searches, start `zarc grep backup.zar --shell`. The shell keeps
command history for the current session (use the arrow keys) and accepts:

- `/find <fnmatch>` lists matching archive paths.
- `/grep <fnmatch> <pattern>` searches matching regular files.
- `/before <cnt>` and `/after <cnt>` set the number of context lines.
- `/chain 1` starts a new chain; `/chain 0` disables chaining.
- `/regex 0` searches literal text; `/regex 1` uses regular expressions (the default).
- `/case 0` searches case-insensitively; `/case 1` enables case sensitivity (the default).
- `/word 1` requires matches not adjacent to Unicode word characters;
  `/word 0` disables this restriction (the default). It applies to both literal
  and regex searches.
- `/help` shows the supported commands.
- `/quit` exits; EOF also exits.

Patterns match archive-relative paths. Quote a fnmatch containing spaces with
single or double quotes; the search pattern is the remainder of the line and is not
shell-unquoted. `--to`, `--password`, and `--password-for` apply throughout
the session, and `-B`/`-A` set the initial context counts. In a chain, each
successful `/grep` searches only files matched by the previous `/grep`, further
restricted by its own fnmatch. A search with no matches leaves the chain empty;
use `/chain 1` to start again. Failed or cancelled searches do not change the
chain. Press Esc to cancel a running grep in an interactive terminal. Errors
are reported without ending the session. The unlocked header is reused while
the archive remains unchanged, and history is not saved between sessions.

Rename or move an entry by recording a new commit without recompressing its data:

```sh
zarc rename backup.zar old.txt new.txt
zarc move backup.zar new.txt docs/new.txt
```

### Create an archive

```sh
zarc create backup.zar docs/ src/ report.txt
zarc create backup.zip docs/ src/
zarc create backup.7z --compression-method lzma2 docs/
zarc create backup.rar docs/
zarc create backup.tar docs/ src/
zarc create backup.tar.gz docs/
zarc create backup.tar.xz docs/
zarc create converted.zar downloaded.zip
zarc create converted-7z.zar downloaded.7z
zarc create converted-rar.zar downloaded.rar
zarc create converted-iso.zar disc.iso
zarc create converted-tar.zar downloaded.tar
zarc create converted-tar-gz.zar downloaded.tar.gz
zarc create converted-tgz.zar downloaded.tgz
zarc create --block-size 4M --compression-level 7 backup.zar dataset/
zarc create --password secrets.zar private/
zarc create --user backup.zar docs/
```

`create` makes a new archive and refuses to replace an existing output file by
default. Pass `--overwrite` to atomically replace an existing archive after the
new archive has been created and validated. Output suffixes `.zip`, `.7z`, `.rar`,
`.tar`, `.tar.gz`/`.tgz`, and `.tar.xz`/`.txz` create those formats directly from
source files without an intermediate ZAR archive. `.zar` keeps the native ZAR creation
path and its ZAR-specific options.
Directories are scanned recursively. Paths inside the current working
directory are stored relative to it; an absolute input outside it is stored
using its basename (for example, `/var/log` is stored as `log`). Empty files
are supported.
ZIP, 7z, RAR, ISO, TAR, and supported standalone compressed files passed as
input are imported by their contents rather than stored as a single source
file. This also applies to paths passed to `zarc add`. Use
`--import-password-for PATH` to provide a password for each protected ZIP, 7z,
or RAR source. For direct extraction of an encrypted RAR, use
`zarc extract source.rar --rar-password`; this source password is separate from
any ZAR commit password. See the [compatibility matrix](../doc/compatibility-matrix.md)
for supported suffixes, entry types, and format limitations.

Options:

- `--block-size SIZE`: `64K` through `32M`, or `auto`. The default is 8 MiB;
  `auto` selects a size based on available memory.
- `--compression-level LEVEL`: ZAR Zstandard levels `-7` through `22` (default `3`); direct ZIP/7z/RAR/TAR creation accepts `0` through `9` (default `6`). RAR maps this range onto its native levels 0 through 5, so level 6 matches `rar -m3`.
- `--compression-method METHOD`: select the direct archive compression method (for example, `lzma2` for 7z, `rar` or `copy` for RAR, or `xz` for `.tar.xz`).
- `--filter FILTER`: optional 7z preprocessing filter for direct `.7z` creation.
- `--password`: prompt without echo; encrypt ZAR headers/data, direct ZIP/7z entries, or RAR data and headers.
- `--password-stdin`: encrypt using the first line from redirected standard input.
- `--overwrite`: replace the target archive if it already exists.
- `--metadata`: record supported platform-specific owner, group, and
  permission metadata.
- `--modification-time`, `--mt`: record each entry's modification time.
- `--creation-time`, `--ct`: record each entry's creation time; fail if it is
  unavailable for a stored entry.
- `--access-time`, `--at`: record each entry's access time; fail if it is
  unavailable for a stored entry. Filesystem policies and reads during scanning
  can affect access times. Timestamps are shown in `zarg`, but archive
  extraction does not restore them.
- `--special-files`: include named pipes, Unix sockets, and Unix device nodes; these are
  otherwise skipped with warnings.
- `--verbose`: print the warning when storing a symbolic link. By default,
  symlinks are stored without this warning.
- `--strict`: reject symlinks and unsupported special input types. Without
  strict mode, symlinks are recorded in the archive and require
  `extract --symlinks` to restore; unreadable files are skipped with a warning;
  named pipes, Unix sockets, and device nodes are skipped unless
  `--special-files` is set.
- `--include-file PATTERN` / `--exclude-file PATTERN` (aliases `--if` / `--ef`):
  filter files using fnmatch patterns. Repeat either option to provide multiple
  patterns.
- `--include-folder PATTERN` / `--exclude-folder PATTERN` (aliases `--id` /
  `--ed`): filter matching folders; matching a folder includes or excludes its
  entire subtree.
- `--filelist PATH`: read patterns from a text file, one per line. Lines
  beginning with `-` exclude the pattern; other lines include it. File-list
  patterns apply to files and folders.
Patterns match archive-relative paths with `/` separators. `*`, `?`, and
bracket expressions such as `[ab]` are supported; `*` can match across `/`.
When any include patterns are provided, unmatched files are omitted. Excludes
always override includes. Folder rules in file lists apply to matching folders
and their descendants.

The same file, folder, and file-list filters can be used with `zarc list` to
show only matching archive entries. For example, `zarc list backup.zar
--include-file '*.txt' --exclude-folder private` lists matching text files
while omitting the `private` subtree. Unlike extraction, listing does not add
unmatched parent directories to the filtered output.

The scanner deduplicates identical content within the created commit. Some
already-compressed formats and media types are stored without another
compression pass.

### Convert external archives

```sh
zarc convert downloads/
zarc convert downloads/ --filter '*.zip'
zarc convert downloads/ --output-folder converted/ --filter '*.tar.gz'
zarc convert downloads/ --overwrite
zarc convert backup.zip
zarc convert backup.zip photos.tar.xz --output-folder converted/
```

`convert` accepts one or more external archive files or folders. Each folder is
scanned only one level deep; explicitly provided files are converted directly.
Supported formats include ZIP, 7z, RAR, ISO, TAR, TAR.GZ/TGZ, TAR.BZ2/TBZ2,
TAR.XZ/TXZ, TAR.ZST/TZST, and standalone GZ/BZ2/XZ/ZST files. The fnmatch
`--filter` is matched against source filenames and defaults to `*`; unsupported
files found inside folders are ignored. Without `--output-folder`, each ZAR
file is placed alongside its source. With it, all outputs go to that folder.
The source archive extension is replaced with `.zar`, so `backup.tar.gz`
becomes `backup.zar`.
For each source, the command prints its position in the batch and displays
byte progress while creating the corresponding ZAR archive.

Existing destination files are refused unless `--overwrite` is specified.
When multiple selected source names map to the same output name, that collision
is rejected even with `--overwrite`. The command continues after an individual
conversion failure, reports each failure, and returns exit code 1 if any
conversion fails or no supported archives match. `--block-size` and
`--compression-level` use the same options as `create`.

### Export an archive

```sh
zarc export backup.zar backup.zip --compression-method deflate
zarc export backup.zar backup.7z --compression-method lzma2 --filter bcj-x86
zarc export backup.zar backup.rar --compression-method rar
zarc export backup.zar backup.tar.bz2 --compression-method bzip2 --compression-level 9
zarc export backup.zar backup.zip --collision rename --existing skip
```

Export writes the selected archive state (latest by default, or `--to COMMIT_ID`).
The output suffix selects the container (`.zip`, `.7z`, `.rar`, or TAR suffix),
while `--compression-method` selects its codec. Defaults are Deflate for ZIP,
LZMA2 for 7-Zip, native RAR for RAR5, and Gzip for TAR. ZIP supports Deflate,
Deflate64, BZip2, Zstandard, XZ, and PPMd export; ZIP LZMA is import-only. ZIP AES
encryption cannot be combined with Deflate64. 7-Zip supports Copy, LZMA/LZMA2,
PPMd, BZip2, Deflate, Brotli, LZ4, and Zstandard; `--filter` selects an optional
7-Zip filter. RAR supports native RAR compression and Copy. TAR supports Copy,
Gzip, BZip2, XZ, LZMA (`.tar.lzma`), and Zstandard.
Compression level defaults to 6; use `--output-password` to encrypt ZIP/7-Zip
output or RAR member data and headers. RAR preserves symlinks and Unix special
entry types, but not Windows reparse points or device numbers (imported devices
use `0:0`).

- `--collision POLICY`: handle case-only path collisions on case-insensitive
  filesystems: `error` (default), `rename`, `first`, `latest`, or interactive `ask`.
- `--existing POLICY`: handle an existing output file: `error` (default),
  `overwrite`, `skip`, or interactive `ask`. Skip leaves the destination unchanged
  and reports that export was skipped. The legacy `--overwrite` flag is a shortcut
  for `--existing overwrite` and cannot be combined with an explicit `--existing`.
  `ask` requires an interactive terminal.

### Append, remove, and compact commits

```sh
zarc add backup.zar new-file.txt updated-docs/
zarc add --user backup.zar source/
zarc add --special-files backup.zar /dev/
zarc remove backup.zar obsolete.txt old-directory/
zarc join backup.zar --from 00000001 --to 00000004
zarc remove-commits backup.zar 00000002 00000004 --output reduced.zar
zarc meta backup.zar --set author=Jane --remove old_key
zarc meta backup.zar
```

`meta` lists, sets (`--set KEY=VALUE`) or removes (`--remove KEY`) custom
key/value metadata. Repeat `--set` or `--remove` to change multiple keys.
Values that parse as integers or finite floating-point numbers are stored
numerically; other values are strings. Changes append a metadata-only commit,
so existing commits are not rewritten. Later values override earlier ones,
and removing a key hides its earlier value. Keys contain at most 64 ASCII
letters, digits, underscores, or periods; keys starting with `zar.` are
reserved. String values are limited to 1024 Unicode characters. Existing
legacy keys can still be removed. `meta` currently requires an unencrypted archive.

- `add` appends a commit. New or modified paths replace the corresponding
  entries in the latest TOC; untouched entries remain available.
- `remove` appends tombstones. Removing a directory removes its descendants
  from the effective TOC but does not reclaim historical data.
- `join` compacts an inclusive, contiguous range of commits into one commit at
  the same position, preserving the resulting TOC state and commits outside the
  range. Commit IDs are eight hexadecimal digits.
- `remove-commits` removes the specified commit IDs, preserving the other
  commits in order. At least one commit must remain; the first can be removed.
  Use `--output` to write a different archive, otherwise the input is replaced.
  Retained commits are replayed, so removing one can change subsequent state.
  An incompatible remaining history is rejected when all retained headers are
  readable. Encrypted headers are copied without passwords and their effects
  cannot be validated by this command.

Progress bars, speed, and transfer summaries are displayed by default for
create, add, remove, join, check, and extract. Pass `--no-progress` to suppress
them.

`add` accepts `--block-size`, `--compression-level`, `--metadata`,
`--modification-time` (`--mt`), `--creation-time` (`--ct`), `--access-time` (`--at`),
`--special-files`, `--strict`, `--verbose`, the include/exclude filter options
above, and `--no-progress`. Unreadable files are skipped with a warning unless
`--strict` is set, in which case a permission error fails the operation. Named
pipes and Unix device nodes are skipped with warnings unless `--special-files`
is set. Device nodes are only created during extraction with `extract --devices`
and may require privileges. `join` accepts `--from`, `--to`, `--block-size`,
`--compression-level`, and `--no-progress`. The commands stage and validate the
replacement before publishing it. These state-changing operations currently
reject archives whose accumulated TOC depends on encrypted headers; encrypted
archive append/removal/compaction is not supported. `remove-commits` copies
retained commits without decrypting them and does not require passwords.

### Encrypt and decrypt commit ranges

```sh
zarc encrypt backup.zar --from 00000002 --to 00000003
zarc encrypt backup.zar --from 00000002 --to 00000003 --output encrypted-copy.zar
zarc decrypt encrypted-copy.zar --from 00000002 --to 00000003 --password --strict
```

`encrypt` and `decrypt` transform the inclusive range of commit IDs in physical
commit order. Without `--output`, the archive is transformed in place; when
specified, `--output FILE` (`-o FILE`) must identify a different path.
References to earlier commits outside the range are copied into the transformed
commit; their earlier copies retain their original encryption. Transforming a
source referenced by an unchanged later commit remains unsupported.
`encrypt` always prompts without echo for the new encryption password. It
accepts `--aead` and `--encryption-scope` to select the algorithm and encrypted
content.

For already-encrypted commits in the range, `--password` prompts for a default
current password and repeatable `--password-for COMMIT_ID` options prompt for
commit-specific current passwords. Without `--strict`, selected encrypted
commits that have no supplied current password are preserved unchanged;
`--strict` makes a missing password an error. A supplied but incorrect password
always fails the operation. For `decrypt`, `--password` and `--password-for`
provide the credentials used to decrypt commits.

### Inspect and verify

```sh
zarc list backup.zar
zarc list backup.zar --to 00000002
zarc list backup.zar --from 00000002 --to 00000004
zarc extract backup.zar --commit-name 'backup_*' -o ./restored
zarc info backup.zar
zarc info -v backup.zar
zarc info --json backup.zar
zarc references backup.zar
zarc check backup.zar
zarc check --password backup.zar
zarc check --recover backup.zar
```

- `list` displays the effective TOC without reading or decompressing block
  payloads. `--to ID` shows the state after that commit.
- `list` and `extract` accept inclusive `--from ID` and `--to ID` endpoints,
  or repeated `--commit-name PATTERN` fnmatch patterns instead of a range.
  Only changes in selected commits are applied; unnamed commits do not match.
  Earlier commits can still supply referenced blocks. New and rewritten
  commit names are public even when headers are encrypted. Legacy encrypted
  names require their passwords until rewritten. Names read without unlocking
  the header are not authenticated. Extraction still requires passwords for
  encrypted content and does not validate unselected, unreferenced data.
- `info` shows per-commit header content changes, commit IDs, stored sizes,
  creation date/time, optional username, logical uncompressed file sizes, and
  the ratio of commit size to uncompressed size. Descriptions show one line by
  default, up to four lines with `-v`, and the full text with `-vv`; truncated
  output ends with `...`. Header-encrypted commits show the uncompressed size as
  unavailable without credentials. `-v` adds
  per-file-group compression and deduplication statistics, plus counts for
  stored symlinks, pipes, Unix sockets, and devices; use `list` to see their paths and device
  numbers. `-vv` additionally lists each block's compressed size, compression
  ratio, file count, and file groups. Both verbose levels read frame metadata
  without decompressing file contents. `--json` includes the header content
  change counts, formatted creation times and Unix-millisecond timestamps, and
  optional usernames in its machine-readable summary. `create --user` and
  `add --user` store the current OS username with the new commit; commit
  timestamps are always recorded. These statistics use frame metadata and do not
  verify or decompress data payloads.
- `references` lists each historical reference as referencing commit, source
  commit, and archive path. `info` includes per-commit and total reference
  counts; `--json` uses `null` when an encrypted header is unavailable. Use
  `--password` or repeated `--password-for ID` with either command to unlock
  encrypted headers. Removing a source commit is rejected while a retained
  commit refers to it; the error identifies the references.
- `check` validates framing, readable TOC updates, block references, and
  checksums; it decompresses unencrypted blocks and checks decoded file sizes.
  Pass `--password` to authenticate/decrypt encrypted content. Without the
  required password, encrypted portions remain unverified or unreadable.
- `--recover` permits `check` to scan past damaged framing to a later valid
  commit. It does not repair or change the file. The command reports recovery
  warnings and checks the recovered suffix independently.

### Extract files

```sh
zarc extract backup.zar --output ./restored/
zarc extract backup.zar -o ./restored/ --to 00000002
zarc extract backup.zar --dry-run
zarc extract backup.zar --output ./restored/ --strip-top-level
zarc extract backup.zar --collision rename --existing skip
zarc extract --password secrets.zar --output ./private/
zarc extract encrypted.rar --rar-password --output ./restored/
```

`--output DIR` (`-o DIR`) selects the output directory; its default is the
current directory. Extraction plans and validates
the selected archive state, then streams decoded blocks to files and verifies
reconstructed file sizes.

- `--dry-run`: display planned directories and files without writing them.
- `--recheck-block-checksums auto|always|never`: control the second block
  checksum check while writing extracted files. The default, `auto`, rechecks
  archives on network drives and older filesystems such as FAT and exFAT.
  Detection uses the archive's filesystem, not the output directory. If
  detection fails or the filesystem is unknown, it warns and rechecks.
  `always` rechecks on every filesystem; `never` disables this second check.
  Initial validation, file checksum checks, and encrypted-data authentication
  remain enabled. Without rechecking, changes after validation may go
  undetected.
- `--to ID`: extract the state as of the selected commit.
- `--collision POLICY`: handle case-only path collisions on case-insensitive filesystems:
  `error` (default), `rename`, `first`, `latest`, or interactive `ask`.
- `--existing POLICY`: handle files already at the destination: `error`
  (default), `skip`, `overwrite`, or interactive `ask`.
- `--metadata`: restore supported owner, group, permissions, and recorded ZAR
  modification and access times. Creation times are restored for files and
  directories on Windows and Apple platforms when supported; otherwise
  extraction warns.
- `--symlinks`: create symlinks whose targets remain within the extraction
  root. This is disabled by default.
- `--devices`: create archived Unix character and block devices; privileges
  may be required.
- Archived Unix sockets are recreated as filesystem socket nodes during
  extraction; no listening process or service is restored.
- `--password`: prompt for a password to unlock ZAR encrypted headers and blocks.
- `--rar-password`: prompt separately for a password when extracting an encrypted
  RAR source archive. Only applies to `.rar` inputs and cannot be combined with
  ZAR commit selection options.
- `--password-stdin`: read the default password from redirected standard input;
  cannot be combined with `--password` or `--password-for`.
- `--include-file`, `--exclude-file`, `--include-folder`, `--exclude-folder`,
  and `--filelist`: select archive-relative paths using the filter rules
  described above.
- `--no-progress`: suppress extraction progress.

`ask` requires an interactive terminal. Unix extraction uses directory-relative
no-follow operations to guard against symlink traversal and path-component
swaps. The non-Unix fallback uses standard path-based operations and does not
provide equivalent race resistance.

## Exit behavior

Successful commands return status `0`. The CLI uses distinct nonzero statuses
for usage errors, I/O errors, corrupt framing/container data, and warnings;
`check --recover` and warning-only unsupported inputs can complete with a
warning status. Treat any nonzero status as requiring attention and read the
reported diagnostic.

## Archive paths and encryption

Archive paths are canonical UTF-8 paths separated by `/`. Absolute paths,
drive prefixes, empty components, `.` and `..` components, NUL bytes, and
backslashes are not stored. During input scanning, entries whose archive path
contains a literal backslash are skipped with a `W_INVALID_ARCHIVE_PATH`
warning; `create --strict` fails instead. This preserves portable, unambiguous
archive paths.

Password-encrypted archives use Argon2id for password-based key wrapping and
AES-256-GCM for content encryption. Interactive password prompts require a Unix
terminal and disable echo. For automation, `create` and `extract` accept
`--password-stdin` with redirected input; avoid exposing passwords in shell
history, command arguments, or unprotected files.
Do not treat frame checksums as a security feature: checksums detect accidental
corruption but do not authenticate unencrypted data.
