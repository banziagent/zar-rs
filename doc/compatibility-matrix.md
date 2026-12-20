# Compatibility matrix

This page summarizes foreign-file import and export support and the documented
operating system targets for ZAR. Unless a limitation is listed below, the shared
`zarlib` importer handles the same input formats on supported native
platforms. Restoring links and special filesystem entries can still depend on
the destination filesystem and its permissions.

## Foreign archive and file formats

All listed archive formats can be imported while creating or adding to a ZAR
archive, and can be extracted directly without first creating a ZAR archive.

| Input format | Recognized suffixes | Support and limitations |
| --- | --- | --- |
| ZIP | `.zip` | Password-protected inputs are supported with a separate password for each source archive. Symbolic links and supported Windows reparse points are imported. |
| 7-Zip | `.7z` | Password-protected inputs are supported with a separate password for each source archive. Symbolic links and supported Windows reparse points are imported. Supported entry compression methods: COPY, LZMA/LZMA2, BZip2, PPMD, DEFLATE, Brotli, LZ4, and Zstandard. |
| RAR | `.rar` | Single-volume archives with per-file or header encryption are supported when a password is supplied for that source archive. Symlinks, RAR 5 junctions/reparse points, archive-internal hard links and file copies, and Unix FIFOs, sockets, and device entries are imported. Hard-link and file-copy targets must resolve to regular files inside the archive. RAR does not store device numbers, so imported devices use `0:0`. Split entries and multi-volume archives are not supported. |
| ISO 9660 | `.iso` | Rock Ridge is preferred, followed by Joliet and the primary namespace. UDF-only images, links, and special entries are not supported. Limits: 100,000 entries, 16 MiB of directory metadata, and 64 directory levels. |
| TAR | `.tar` | TAR metadata and PAX extensions are imported where representable. Symbolic links, hard links, and supported special entries are preserved in the ZAR archive; restoration depends on the destination filesystem. |
| Compressed TAR | `.tar.gz`, `.tgz`, `.tar.bz2`, `.tbz2`, `.tar.xz`, `.txz`, `.tar.zst`, `.tzst` | Same TAR entry and metadata support as uncompressed TAR. |
| Single compressed file | `.gz`, `.bz2`, `.xz`, `.zst` | The compressed contents are imported or extracted as one file, with the compression suffix removed from its output name. These are not archive formats. |

ZIP and 7z input passwords are distinct from passwords used to encrypt the
resulting ZAR archive. The CLI, GUI, and password-aware Rust APIs support
per-source passwords.

## External archive export

The container is selected from the destination filename suffix and its
compression method is selected independently. The default methods are Deflate
for ZIP, LZMA2 for 7-Zip, native RAR for RAR5, and Gzip for TAR. Compression
levels range from 0 (fastest) to 9 (best compression), with level 6 as the
default. RAR maps this range onto native levels 0 through 5; level 6 matches
`rar -m3`.

| Output format | Suffix | Compression | Password protection |
| --- | --- | --- | --- |
| ZIP | `.zip` | Deflate, Deflate64 (files limited to 64 MiB; ZIP32 only), BZip2, Zstandard, XZ, PPMd | Optional AES-256 encryption (not with Deflate64) |
| 7-Zip | `.7z` | Copy, LZMA, LZMA2, PPMd, BZip2, Deflate, Brotli, LZ4, Zstandard; optional filters | Optional password encryption |
| RAR5 | `.rar` | Native RAR compression or Copy | Optional data and header encryption |
| TAR | `.tar`, `.tar.gz`, `.tar.bz2`, `.tar.xz`, `.tar.lzma`, `.tar.zst` | Copy, Gzip, BZip2, XZ, LZMA, Zstandard | Not supported |

Export includes regular files, directories, symbolic links, Windows reparse
points, and Unix special entries. ZIP and 7-Zip record Unix special types and
device numbers as entry metadata; TAR uses native link, FIFO, and device
records, with a ZAR PAX extension for Windows reparse points. Export does not
create special nodes on the host filesystem. ZIP cannot preserve distinctions
between Windows reparse points and symbolic links. RAR preserves symbolic links
and Unix special entry types, but rejects Windows reparse points and does not
preserve device numbers (devices are imported as `0:0`). Output passwords are
supported for ZIP, 7-Zip, and RAR; RAR passwords encrypt data and headers.
Deflate64 import and export use ZIP method 9;
ZIP LZMA decoding (method 14) is import-only. See the [user guide](./user-guide.md) and
[`zarc` command reference](../zarlib-cli/README.md) for usage.

## Operating systems

| Operating system | Documented targets | Applications and platform-specific notes |
| --- | --- | --- |
| Linux | x86-64 and ARM64 | `zarc`, `zarg`, and native library bindings. `zarmount` uses FUSE 3. Linux musl release targets are also available. |
| Windows | x86-64 and ARM64 | `zarc`, `zarg`, and native library bindings. `zarmount` uses ProjFS. |
| macOS | x86-64 and ARM64 | `zarc`, `zarg`, and native library bindings. `zarmount` is not available. |
| Android | API 33 or newer; `arm64-v8a` and `x86_64` | Kotlin/JNI AAR. 32-bit ARM (`armeabi-v7a`) is not included; desktop applications are not provided for Android. |

The Android AAR's API and ABI requirements are documented in the
[Android binding guide](../bindings/android/README.md). The WASI binding also
builds for `wasm32-wasip2`; WASI is a runtime target, not an operating system.

These are documented product and release targets, not a claim that every
format/platform combination has been independently qualified. Filesystem
features such as symlink creation may require platform-specific permissions.
