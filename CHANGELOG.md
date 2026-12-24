# Changelog

Notable changes to ZAR are recorded here. Entries remain under **Unreleased**
until a version is released.

## Unreleased

### Optimized

- Accelerated 7z and TAR.XZ extraction with bounded parallel decoding and reusable
  copy buffers. Unrestricted 7z extraction can now write directly to the destination,
  avoiding the temporary-tree rescan and rename phase; memory-constrained decodes
  retain a streaming serial fallback.
- Replaced `lzma-rust2` with `lzma-turbo` throughout, including streaming TAR.LZMA
  export and ZIP LZMA/XZ codecs through documented local dependency patches.

## 0.22.0 - 2026-12-20

### Added

- Implemented the Kotlin Android AAR for API 33+, targeting arm64-v8a and x86_64 only—no armv7 support.
- Added a simple Android example app to browse, create, and extract ZAR archives using the Kotlin binding.
- Added ZIP and 7z import support for symlinks and supported Windows reparse points, including password-protected source archives with per-input passwords.
- Added export from ZAR archives to ZIP, 7z, and TAR variants in the CLI and GUI,
  plus direct creation of those formats from source paths with `zarc create`,
  without an intermediate ZAR. Compression methods and 7z filters are selectable,
  with optional password protection for ZIP and 7z. ZIP codecs include Deflate64;
  ZIP imports add Deflate64, BZip2, Zstandard, XZ, PPMd, and LZMA decoding, and
  `.tar.lzma` exports can be imported.
- Added MacOS support in zarmount (using MacFUSE).
- Created the compatibility matrix, covering supported foreign formats, their limitations, and documented OS targets.
- Export now preserves symbolic links, Windows reparse points, and Unix special
  entries (FIFOs, sockets, and character/block devices) in ZIP, 7z, TAR.GZ, and
  TAR.XZ archives.
- Updated all bindings to match zarlib and added API documentation.
- Add some fuzz testing for zarlib.
- Extended `scripts/benchmark_extract_create.py` to compare native tools with
  `zarc create` for every supported direct output format, including native `rar`
  and `zarc` RAR creation cases.
- Added password-protected single-volume RAR reading across the Rust importer, `zarc` direct extraction and create/add/convert workflows, and zarg source archive forms; supports encrypted members and headers.
- Added optional RAR/unrar benchmarking, including encrypted archives, password
  prompting and redaction, package discovery, symlink limitations, and tests.
- Added native RAR5 export and direct `zarc create backup.rar` support, with
  native RAR/Copy compression, mapped compression levels, optional data and
  header encryption, timestamps, symlinks, and Unix special entry types. RAR
  rejects Windows reparse points and does not preserve device numbers. Updated
  the root, CLI, and GUI READMEs, binding API documentation, compatibility
  matrix, and benchmark documentation accordingly.
- Added case-collision and existing-file policies to `zarc export` and the zarg
  Export dialog. Supports error, rename/first/latest, skip, overwrite, and
  interactive ask behavior as applicable, with distinct skipped outcomes and
  policy-aware destination warnings. The legacy `--overwrite` flag remains supported.
- Added interactive, keyboard-accessible legends to RAM charts in both benchmark
  generators. Hovering or focusing a line or its legend entry highlights the pair
  and dims unrelated series.
- Added the full-featured ZAR Archive Manager for Android, with SAF document
  access, archive creation and extraction, history and encryption workflows,
  metadata editing, foreign-format export, benchmarks, and retained background
  operations.
- Added a unified detailed Android archive-information view with size and ratio
  summaries, custom metadata, cross-commit references, expandable commit cards,
  and lazily loaded block details. Tools, History, and Alt+I share this view.
- Replaced the extraction/creation benchmark with `benchmark_archivers2.py`,
  adding plain and encrypted cases, filesystem case-sensitivity detection,
  resumable result caches, interactive cross-platform reports, and packaged
  result archives. Added `merge_benchmark_results.py` to merge those archives
  into `docs/benchmarks.html`, and refreshed the Linux, Windows, and macOS results.

### Changed

- Improved installer for MacOS.
- Expanded benchmark CPU detection for Ryzen 7 and Core i3/i5 and refreshed the
  Linux 6.18.67 creation and extraction benchmark results.
- Moved the Flatpak manifest to `packaging/linux/io.github.brmmm3.Zarg.yml`
  with a root-level symlink and added `scripts/update_commit_hash.py` to refresh
  PKGBUILD and Flatpak source revisions from HEAD or a specified tag.
- Table winner highlighting in both benchmark scripts is now calculated per
  archive format. Extraction also groups by input producer, while archiver
  comparisons group cache and encryption variants within each method.
- Made `zarlib` features opt-in with `default = []`. Library consumers must now
  select `foreign-archives` and/or `encryption` explicitly; workspace apps and
  bindings enable their required features. Disabled functionality reports
  explicit errors, and `archive-export` remains a compatibility alias.
- Added an Android build-and-run script using a full JDK 25 and updated the
  app’s build documentation for the current Gradle, SDK, and NDK setup.
- Moved the previous benchmark reports and methodology into the historical
  `doc/benchmarks/0.21.0/` directory and added current benchmark and result
  merging documentation.

### Optimized

- Accelerated direct 7z creation with LZMA2 parallelism up to the available CPU budget, memory-capped worker counts, batched independent files, and bounded solid folders.
- Parallelized TAR.XZ output with bounded XZ block workers and 8 MiB blocks on
  native targets. On `testdata/linux-6.18.67-built.zar`, wall time fell from
  1m43s to 1m30s and peak memory from 3.42 GB to 2.90 GB, with 2.22% larger output.
- Accelerated extraction with grouped parallel workers, bounded
  validation/decoded-block caches, authenticated block reuse, persistent
  reader/directory caches, and buffered progress reporting. Cache reuse is
  guarded by archive identity checks.
- Reduced create/add overhead with packed tiny files, hash-based
  deduplication, atomic work indexing, single-checksum block writes, one
  compression pass per logical header, and in-place local TOC replay.
- Accelerated 7z export using 16 MiB LZMA2 dictionaries/chunks and a 16-thread
  cap. On `testdata/linux-6.18.67-built.zar`, wall time fell from 4m45s to
  4m02s and peak memory from 6.67 GB to 2.26 GB, with 1.15% larger output.

### Fixed

- Fixed zarg crashes when a dialog is opened on MacOS.
- Fixed static Linux (musl) binary linking by using the `renameat2` system call
  directly when publishing newly created archives.
- Fixed compression-method inference for compound TAR suffixes: `.tar.xz` and
  `.txz` now select XZ automatically instead of defaulting to Gzip. Updated the
  CLI help accordingly.
- Fixed benchmark executable path resolution when creation commands use a
  different working directory and removed duplicate TGZ/TXZ benchmark cases by
  treating them as aliases of TAR.GZ and TAR.XZ.
- Prevented benchmark hangs and disk exhaustion with closed subprocess stdin,
  noninteractive RAR extraction, configurable `--timeout SECONDS`, free-space
  checks, sanitized paths, immediate command logging, and failed-output cleanup.
- Fixed Flatpak builds using a different commit from the requested tag. The
  workflow now fetches the provided tag, peels annotated tags, and writes and
  verifies the manifest tag and commit before building.
- Fixed macOS `zarlib` compilation by correcting platform-specific mode and
  device-number types, and fixed BSD tar extraction by removing the GNU-only
  `--overwrite` argument.
- Fixed Windows ZIP benchmark invocation and performance issues. Failed cached
  benchmark cases are now rerun, and empty macOS version tuples are omitted from
  packaged result archive filenames.

## 0.21.0 - 2026-12-12

### Added

- Added swift binding.
- Added TAR.XZ/TXZ, TAR.BZ2/TBZ2, and TAR.ZST/TZST import support, along with
  standalone `.bz2`, `.xz`, and `.zst` file extraction and import.
- Allow `zarc convert` to take external archive files directly, as well as
  folders, and report the current conversion step with byte progress.

### Fixed

- Improved reliability when opening the create-archive dialog from file-manager
  context actions.
- Restore recorded modification and access times when metadata restoration is
  requested during ZAR extraction. Restore creation times for files and
  directories on supported Windows and Apple filesystems, and warn when
  creation times cannot be restored.

### Changed

- Improve progress dialog in zarg.
- Remove -v3 builds as main components select CPU optimized paths automatically.

### Performance

- Improve extraction speed of ZIP and TAR.GZ.

## 0.20.0 - 2026-12-06

### Added

- Added remote control support in zarg and zarmount via AT-SPI (accesskit).
- Added `zarserver` and `zarclient` for authenticated remote archive access,
  including bounded reads, downloads, uploads, and archive mutations. See their
  documentation for supported operations, permissions, and limits.
- Added TLS and username/password authentication helpers and opt-in
  recoverable streaming transfers to zarlib. Streaming examples support TLS
  and optional authentication.
- Added TLS and optional named-user authentication to zcopy.
- Added binding support for selected-commit removal, archive entry renaming,
  base-aware overlay operations, metadata, and archive combining.
- Added encrypted entry removal, joining, and selective re-encryption to the
  language bindings.
- Added detailed entry, commit, and block inspection to the language bindings,
  including metadata counts and compression statistics.
- Added progress, cooperative cancellation, overwrite confirmation, extraction
  validation options, and bounded reader/byte-array operations to supported
  binding APIs.
- Added streaming creation with explicit directories, special entries, and
  entry metadata to the language bindings.
- Added arbitrary byte-password options across the bindings, including Go and
  C# commit removal and WASI/Node streaming.
- Added Python `save_user` and `strip_top_level` options for archive creation,
  addition, and extraction.
- Added the `zarg --context compress-to-zar` action for staging selected
  inputs in a new archive.
- Added CoreZAR, a Swift package wrapping the czarlib API, with streaming
  adapters, tests, and native-library build scripts for supported platforms.
- Added third-party license notices for egui's bundled fonts to desktop
  installers and binary archives.

### Changed

- Updated dependencies.
- Packaging workflows now use `SOURCE_DATE_EPOCH` for reproducible build
  timestamps, defaulting to the latest commit timestamp when it is unset.
- New and rewritten encrypted commits expose their names for selection without
  unlocking. Legacy encrypted names still require passwords until rewritten;
  names read while locked are not authenticated.
- The default WASI component now includes streaming and recoverable transfers
  and requires their host imports. JSON-only hosts can use the separate
  `wasizarlib-legacy.wasm` component; callback controls remain optional.
- Moved language bindings into `bindings/` and zcopy into `apps/zcopy/`.
- Expanded the illustrated zarg user guide and refreshed dialog screenshots.
- Updated the version and checksum scripts to maintain the WASI npm example,
  winget installation example, and winget release hashes.
- Switched Windows zarmount ProjFS support to `projfs-rs`, removing the
  GPL-2.0-licensed `windows-projfs` dependency.
- Replace testdata linux-6.1.1 by linux-6.18.67-built.
- zarg remembers the last extraction destination across launches.
- Aligned packaged Linux file-manager actions and macOS Finder Quick Actions
  with Windows context-menu actions; mounting remains unavailable on macOS.

### Optimized

- Added runtime CPU-feature dispatch for XXH3 checksum calculations, retaining
  a portable fallback.
- Reduced per-block decompression overhead with size-aware bulk decompression
  and a bounded streaming fallback for frames without a known output size.
- Optimized zarg drag-out preparation to avoid waiting for pending full-archive
  validation and to extract selected indexed frames.
- zarg's Extract here and Extract to actions extract foreign archives without
  creating a temporary ZAR. Independent ZIP entries decompress in parallel;
  extracted files are staged temporarily before being copied to the destination.

### Fixed

- Corrected zarg password, unlock, benchmark, and extract dialog sizing and
  scrollbar alignment; encrypted-archive prompts show commit names.
- Fixed archive positioning when combining or saving WASI overlays.
- Updated the winget rename test to check the actual source version directory.
- Windows Create Archive now opens one zarg window for the complete selection.
- Windows drag-out skips unsupported symbolic links and special entries.
- Improved foreground focus and centering of zarg's encrypted-archive password
  dialog where the window manager permits it.

### Fixed

- zarlib now compiles for Android: named pipes are created with `mknodat`,
  because the libc crate has no `mkfifoat` binding for Android.

## 0.19.0 - 2026-12-02

### Added

- Added a first-commit selector to zarg's main window for browsing and
  extracting an inclusive commit range.
- Added inclusive commit-range and commit-name pattern selection for listing
  and extraction in zarlib, zarc, and the language bindings. Unnamed commits
  are excluded from name matches, and earlier commits can supply referenced data.
- Added commit-name pattern selection to zarg's main window and Extract dialog.

### Changed

- Accelerated archive checks by verifying blocks in parallel and reusing
  decoded data for file checksums. Verification respects `ZARLIB_MAX_CPU_COUNT`.

## 0.18.0 - 2026-11-28

### Added

- Added optional commit names and descriptions to create/add, commit
  inspection, and commit-detail editing in zarlib, zarc, and the bindings.
  Editing encrypted commits preserves their encryption and commit IDs.
- Added commit snapshot diffing to zarlib, zarc, and the language bindings,
  including directional size changes and encrypted history support.
- Added **Tools > Diff commits** to zarg for comparing an inclusive commit range.
  The dialog lists added, removed, and changed paths and summarizes their net
  size change; available passwords are used to read encrypted commit headers.

### Changed

- Comparing a commit to itself shows its changes relative to its predecessor,
  or an empty snapshot for the first commit.
- Custom metadata keys are limited to 64 ASCII letters, digits, underscores,
  or periods, and string values to 1024 characters.
- Replaced the LGPL Crystal artwork with original, project-licensed glossy
  icons in zarg and zarmount, retaining the existing icon theme settings.
- Commit descriptions are limited to 8 lines of up to 128 characters each.
- Named commits in zarg's Archive Information dialog now include their name and
  stored size in the collapsing-header label.

## 0.17.1 - 2026-11-28

### Changed

- Expanded zarlib, zarc, and zarg tests for archive information, extraction,
  encryption, GUI operations, and interactive CLI password handling.
- Added a per-crate Rust coverage checker and enabled isolated X11 drag tests
  in Linux CI.

## 0.17.0 - 2026-11-28

### Added

- Added `ZARLIB_CPU_PRIORITY` to lower the scheduling priority of zarlib worker
  threads on Linux, macOS, and Windows.
- Added `ZARLIB_MAX_CPU_COUNT` to configure parallel compression and extraction
  workers, with negative values reserving cores.
- Added a NixOS package expression for all five binaries and GUI desktop assets.
- Added interoperable single-entry TCP streaming server and client examples
  for the language bindings and the Node.js WASI adapter.
- Added archive grep to zarlib, zarc, and the language bindings, with filename
  glob filters, regex matching, and optional before/after line context. Searches
  run in parallel on native targets and sequentially on WASI.
- Added a Linux zarmount tray daemon for multiple FUSE mounts, mount and
  password dialogs, settings, and opening mounts in the default file manager.
  Use `--foreground` for the previous terminal-only behavior.
- Added `/regex`, `/case`, and `/word` search settings to the zarc grep shell.
- Added `zarc grep --shell` for interactive archive path and content searches
  with session command history, adjustable context, chained searches, and
  Escape cancellation.
- Added Ctrl+I to invert the zarg file-list selection and Enter to open the
  first selected entry, alongside existing Ctrl+A and Delete shortcuts.
- Added zarg **Edit > Find**, with themed icons and a virtualized result list,
  to search archive file contents by glob and regex, with optional surrounding
  lines and double-click to open matching files.
- Added zarg Performance settings for archive worker CPU priority and maximum
  CPU count, with live updates for new worker pools.

### Changed

- Updated the `scandir` dependency to 4.0 in zarlib and zcopy.
- Open the folder/files picker automatically when zarg's Add to archive dialog opens.
- Show only archive filenames in the Linux zarmount tray menu.
- Matched the zarmount About, Settings, and mount dialogs to zarg's styling.
- Added Alt+N, Alt+A, and Alt+E shortcuts to the New, Add, and Extract dialogs.
- Retained partial results when cancelling a zarg Find search and added Escape
  as a cancellation shortcut.
- Enabled system clipboard support in edit fields and added Alt+F to open Find
  from the main window.
- Disabled Find searches when the search field is empty.
- Added case, whole-word, regex, and chained-search toggles to the zarg Find
  dialog; Enter in its filename glob now starts a search.
- Grep now filters before scheduling workers, streams results, and reuses
  unlocked headers for repeated searches in zarg and the zarc grep shell.
- Switched zarlib grep to fancy-regex, adding lookaround and backreference
  support. Inline Unicode mode changes such as `(?-u:...)` are no longer
  supported, and invalid UTF-8 bytes cannot be matched individually.
- Expanded grep documentation and added search examples for all language
  bindings and the Node.js WASI adapter.
- Updated local CI and packaging runners to match current artifacts and added
  a local x86-64-v3 packaging runner.
- Include `zarmount` in Linux v3 binary archives and build it when packaging
  older v3 archives that lack it.

### Fixed

- Fixed Linux zarmount dialogs failing after the running binary is rebuilt.
- Fixed macOS packaging failing because it required the unsupported
  `zarmount` binary; removed the corresponding Finder mount action.

## 0.16.0 - 2026-11-21

### Fixed

- Unmount `zarmount` cleanly on Ctrl-C, SIGTERM, and SIGHUP.
- Fix GitHub Pages repository links to use the default branch.

### Added

- Added an Arch Linux PKGBUILD for `zarc`, `zarg`, `zcopy`, `zarmcp`, and
  `zarmount`.
- Added cargo-binstall metadata for `zarc`, `zarg`, `zcopy`, `zarmcp`, and
  Linux `zarmount`; release archives now include `zarmcp`.
- Added `zarmount`, a read-only Linux FUSE filesystem for ZAR archives.
- Added Lua 5.4 bindings with archive operations, streaming, examples, and tests.
- Added seekable-archive streaming APIs for creating archives from readers and
  extracting individual files to writers.
- Added streaming APIs, examples, and tests for the C, C++, C#, Go, Java,
  Python, and WASI/Node.js bindings.
- Added TCP streaming examples for individual files and case-sensitive
  selections from a directory of ZAR archives. The client supports archive
  listing, repeated fnmatch patterns, overwrite control, and a zarc-style
  progress bar. The server sends files as they are prepared and logs requests
  unless quiet mode is enabled.
- Added a Linux streaming bandwidth test for archive and extracted-tree
  transfers over isolated, rate-limited loopback, with CPU and RAM sampling.

## 0.15.0 - 2026-11-20

### Added

- Added `zarg --context` actions for creating, adding, opening, extracting, and
  testing archives from file-manager context menus.
- Added resumable archive benchmarks with per-run results in `.benchmark_cache`,
  progress-numbered filenames, and cache cleanup after successful report generation.
- Added benchmark coverage for the Linux 4.0.1 and precompiled Linux 6.1.1
  trees, plus the `duplicates`, `icons`, and `small_archive` datasets.
- Added `--dataset` to run a benchmark for one packaged dataset while preserving
  cached results for the other datasets.
- Added CPU-model and GitHub Actions postfixes to benchmark report and chart names.
- Added benchmark run counters, completion percentages, and periodic elapsed-time
  progress for long-running archive benchmark steps.
- Added `scripts/update_version.py` to update current package versions, lockfiles,
  and release URLs together, with a dry-run mode and unchanged download checksums.
- Added per-command defaults from `zarc.json`, searched in the current folder
  before the per-user configuration directory, and `--no-config` to skip it.
- Added `zarc extract --recheck-block-checksums auto|always|never`, defaulting
  to Auto with the same filesystem detection as `zarg`.

### Changed

- Run each archive benchmark dataset as a separate GitHub Actions job for every
  enabled platform, with optional dataset and OS selectors that default to all
  and a unique artifact per platform and dataset.
- Allow one missing extracted file on Windows benchmark runs while continuing to
  reject extra files, multiple missing files, and size mismatches.
- Include the Linux 4.0.1 dataset name in generated benchmark report and chart
  filenames, like the other datasets.
- Scale saved window dimensions and position by the configured UI scale when
  restoring the startup geometry.
- Reuse validated archive headers and the table of contents throughout extraction
  instead of reparsing headers for reference discovery and source preparation.
  Filter validated TOC entries directly instead of replaying them as new commits.

### Fixed

- Fix archive creation when an input directory contains a child with the same
  name as the input root.
- Accept 7-Zip's errors for a subset of source-tree symlinks while still failing
  other extraction errors.

## 0.14.0 - 2026-11-18

### Added

- Added `CrossCommitReference` and the `cross_commit_references` and
  `cross_commit_references_with_passwords` APIs to inspect references between
  commits in an archive.
- Added Delete-key removal of selected files and folders from the `zarg` main
  window's file tree.
- Added reference listings to `zarc info`, capped at 10 unless `-vv` is used,
  and a counted, collapsible cross-commit reference section to the `zarg` Info
  dialog.
- Added cancellation to archive testing in the `zarg` GUI.

### Changed

- Default `zarg` extraction to automatically rechecking block checksums on
  network and older filesystems, with Always and Never options in Settings.
- Validate dependencies between commits before removal, track file origins and
  source commits in `Toc`, and require passwords for both sides of cross-commit
  references during archive transformations.

### Fixed

- Improve errors for duplicate commit IDs and invalid source commits.
- Enable dragging archive entries out of `zarg` on X11.

## 0.13.0 - 2026-11-15

### Added

- Added APIs to read and update custom archive-level metadata in the Python,
  C, C++, Go, Java FFM/JNI, and C# bindings. Updates append a metadata-only
  commit.

### Fixed

- Fixed macOS JNI native-library linking and added a distribution smoke test.
- Fixed Java native-library artifact layout in CI.

## 0.12.0 - 2026-11-14

### Added

- Added drag-and-drop of files and folders into `zarg` and extraction by
  dragging archive entries out on Windows, macOS, and Wayland.
- Added an option to extract only the entries selected in `zarg`.

### Changed

- Publish v3 and baseline v1 assets to one `x.y.z` release through sequential
  CI and packaging workflows. Baseline wheels are grouped in `-v1` ZIP assets.

## 0.11.0 - 2026-11-12

### Changed

- Normal CI and packaging tag-push releases now use tags matching `*.*.*-v3`;
  baseline x86-64 releases use a separate stable source tag and `-v1` release.
- Renamed the CLI and GUI workspace packages to `zarlib-cli` and
  `zarlib-gui`; their executables remain `zarc` and `zarg`.
- Renamed the `zcopy` workspace package to `zarlib-zcopy`; its executable
  remains `zcopy`.
- Write and read only logical-header version 8. Archives containing earlier
  unreleased logical-header versions 0–7 are no longer supported.
- Renamed the create/add `--dates` option to `--modification-time` (`--mt`)
  and the corresponding public `save_dates` option to
  `save_modification_time`. The unreleased version 8 entry-metadata layout
  changed in place; archives using its earlier layout may be unreadable.

### Added

- Added local winget, Chocolatey, and Scoop package definitions for `zarc`,
  `zarg`, and `zcopy`; their installation behavior differs by package.
- Added a separate `x.y.z-v1` GitHub release for baseline x86-64 binaries
  and Python wheels, with Linux, Windows, and macOS installer packages.
- Added `zarmcp`, a local stdio MCP server for inspecting, reading, and
  managing ZAR archives, including password-encrypted commits and configurable
  read-only or tool-allowlist restrictions.
- Added ISO 9660 image import for create/add, direct extraction, and `zarc convert`,
  including Rock Ridge and Joliet filenames. ISO links and special entries are rejected.
- Added RAR archive import for create/add, direct extraction, and `zarc convert`.
  Encrypted and multi-volume RAR archives, links, and special entries are rejected.
- Added opt-in creation- and access-time recording for create/add via
  `--creation-time` (`--ct`), `--access-time` (`--at`), and binding options
  `save_creation_time` and `save_access_time`. Extraction does not restore
  timestamps; recording fails when a requested timestamp is unavailable.
- `zarg` now has a Qt6 Fusion appearance and follows the system light/dark
  theme, including runtime changes. On Linux the theme is detected through the
  XDG settings portal with desktop-specific fallbacks, since winit does not
  report it there.
- Added undo support to remove a positive number of trailing commits while
  retaining the first commit. The operation is available in `zarc`, `zarg`,
  Python, C/C++, Go, Java FFM/JNI, C#, and WASI interfaces.
- Added "Convert to ZAR" context menu integration for desktop file managers
  (Windows Explorer, Linux Dolphin/Nautilus/Thunar, and macOS) to convert
  selected archives or folders containing supported archives into ZAR archives.

### Fixed

- Build x86-64 v3 release binaries and packages with explicit v3 CPU flags,
  preserve the CPU target for static builds, and include `zcopy` in reusable
  Windows binary archives. Distinguish v3 package filenames from v1 packages.
- Small files are now packed together into configured-size blocks. Logical
  header version 8 records each packed file's offset, preserving extraction and
  join behavior.
- The `zarg` operation dialogs (Create, Add, Extract, ...) keep their action
  buttons pinned to the bottom, so Create and Cancel stay visible when the
  dialog is small; only the form fields scroll.

## 0.9.0 - 2026-11-11

### Added

- Added `.zip`, `.7z`, `.tar`, `.tar.gz`, and `.tgz` input support for create
  and add operations across the CLI, GUI, and language bindings. Entries retain
  their internal paths; safe `.` components are normalized, while traversal,
  links, and special entries are rejected.

### Changed

- Bumped the project version to 0.9.0.

## 0.8.0 - 2026-11-01

### Added

- Added custom commit-level metadata: `zarc meta` lists, sets
  (`--set KEY=VALUE`) and removes (`--remove KEY`) keys, each change stored as a
  header-only commit. Join carries the effective metadata into the merged
  commit; keys starting with `zar.` are reserved. `zarc info --meta` prints the
  pairs.
- Added `zarc extract --strip-top-level` and the matching `zarg` option and
  `zarlib` `ExtractionOptions::strip_top_level` to extract without the archive's
  top-level folder.
- Added fast single-file extraction in `zarlib`, used by `zarg` double-click
  open.
- `zarg`: graphical Info window, Custom metadata dialog, Benchmark dialog with
  cancel, About dialog, Recent archives menu (last 10, stale paths pruned in the
  background), filter field with regex and case toggles, Invert Selection,
  resizable/sortable columns with horizontal scrolling, and persisted settings
  and window geometry.
- `zarg` Join dialog uses commit comboboxes (through never precedes from) and
  can write the result to another file.
- Added opt-in per-entry modification timestamps (`zarc create/add --dates`, a
  `zarg` checkbox, and `save_dates` in the bindings) stored in logical-header
  version 7, plus sorting by name, date, compressed size, uncompressed size,
  ratio, and type in `zarg`.
- Commit headers now store the compressed size of each file group (as
  `zar.group.compressed_size.<group>` header metadata), so `zarc info -v` reads
  only the headers. Archives without these entries fall back to scanning the
  data section.
- Added `wasizarlib`, a server-side WASI Preview 2 component with a WIT
  interface backed by the existing JSON operation API.
- Added Node.js support for `wasizarlib` using Jco and the WASI Preview 2 shim.
- Added CI and release artifacts for `wasizarlib`.
- Added cross-platform CI builds for `zarc` and `zarg`, including Linux ARM,
  Linux static, and Windows ARM targets.
- Added OS-specific Java JAR builds for Linux, macOS, and Windows.
- Added Windows x64 and ARM64 C# NuGet packages.
- Added Python CI coverage for CPython 3.15 and free-threaded 3.15t.
- Added PyPI and TestPyPI publishing workflows for `pyzarlib`.

### Changed

- Removed the `zarg` Favorites and Archive menus.
- Bumped the project version to 0.8.0.
- Updated the Java bindings to target Java 25.
- Added WASI-specific directory traversal and sequential archive/extraction
  processing for runtimes without worker threads.

### Fixed

- Kept extraction dry runs from creating their destination directories and
  displayed paths relative to the requested destination in the Python CLI.
- Activated a virtual environment before running `maturin develop` in CI.
- Made the C integration workflow derive commit IDs from archive metadata
  instead of relying on fixed IDs.
- Addressed Clippy warnings in the archive-processing code.
