# ZAR

[![crates.io](https://img.shields.io/crates/v/zarlib?style=flat-square&logo=rust)](https://crates.io/crates/zarlib)
[![PyPI](https://img.shields.io/pypi/v/pyzarlib?style=flat-square&logo=pypi&logoColor=white&cacheSeconds=60)](https://pypi.org/project/pyzarlib/)
[![Downloads](https://img.shields.io/github/downloads/brmmm3/zar-rs/total?style=flat-square&logo=github)](https://github.com/brmmm3/zar-rs/releases)
[![CI](https://github.com/brmmm3/zar-rs/actions/workflows/ci.yml/badge.svg?branch=0.22.0)](https://github.com/brmmm3/zar-rs/actions/workflows/ci.yml)
[![docs.rs](https://img.shields.io/badge/docs.rs-zarlib-4c8bfd?logo=docs.rs&style=flat-square)](https://docs.rs/zarlib)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue?style=flat-square)](LICENSE-MIT)

<a href="https://www.emerged.app/p/zar?ref=badge" target="_blank" rel="noopener"><img src="https://www.emerged.app/api/badge/zar" alt="ZAR — Featured on Emerged" width="232" height="52"></a>

**ZAR is a modern archive format and toolkit for fast, versioned, and verifiable
file storage.** It is written in Rust and includes a reusable archive library,
CLI, desktop manager, virtual filesystem, network tools, and language bindings.

## What makes ZAR different

- **Fast and space-efficient:** parallel Zstandard compression, deduplication
  of matching files within an operation, and block-level random access. When
  adding to an archive, matching files can also reuse content from compatible
  earlier commits.
- **Versioned archives:** add and remove files as commits; inspect or restore
  earlier states until history is explicitly compacted or removed.
- **Verified and protected:** per-block checksums, recovery scans, and optional
  authenticated encryption with AES-256-GCM or ChaCha20-Poly1305.
- **One shared engine:** CLI, GUI, bindings, and streaming tools use the same
  Rust archive implementation.
- **Flexible workflows:** import and export common archive formats, search
  without extracting, mount read-only, and transfer files over a network.

## See it in action

This recording creates a Linux source archive, adds an edited Makefile as a
second commit, inspects history, and extracts the original Makefile. The final
`cmp` verifies it against the original.

![Terminal recording of creating a Linux kernel archive, adding a commit, viewing history, and restoring an earlier Makefile](./doc/media/zar-history.gif)

The desktop manager can browse the same archive:

![ZAR Archive Manager showing the Linux kernel archive with two commits](./doc/media/zarg-kernel.png)

## Quick start

Install `zarc` with `cargo install --path zarlib-cli`, or use an
[installer or package](./doc/installing.md). Then create, inspect, verify, and
restore and export an archive:

```sh
zarc create backup.zar documents/ src/
zarc info backup.zar
zarc check backup.zar
zarc extract backup.zar --output ./restored/
zarc export backup.zar backup.rar
```

External export supports ZIP, 7z, RAR5, and TAR variants. RAR export uses native
RAR compression and can encrypt both member data and headers.

For updates, history, encryption, metadata, import formats, and backup
guidance, see the [user guide](./doc/user-guide.md). The full command
reference is in the [`zarc` guide](./zarlib-cli/README.md).

## Choose your path

- **Users:** [install ZAR](./doc/installing.md), read the
  [user guide](./doc/user-guide.md), or open the [zarg GUI guide](./zarlib-gui/README.md).
- **Developers:** start with the [development guide](./doc/development.md),
  [library API guide](./doc/zarlib-developer-guide.md), and
  [language bindings overview](./doc/bindings.md).
- **Format implementers:** see the
  [ZAR format specification 1.0](./doc/zar-format-1.0.md) and the
  [architecture overview](./doc/zar-file-format.md), plus the
  [file standard specification 1.0](./doc/zar-file-standard-1.0.md) for
  naming and platform identification.
- **Operators:** use the user guide's
  [backup and restore](./doc/user-guide.md#backup-and-restore-operations),
  [limitations](./doc/user-guide.md#limitations), and
  [troubleshooting](./doc/user-guide.md#troubleshooting) sections.

## Applications and packages

- [`zarc`](./zarlib-cli/README.md) — command-line archive operations.
- [`zarg`](./zarlib-gui/README.md) — desktop archive manager.
- [`zarmount`](./zarmount/README.md) — read-only FUSE (Linux and macOS) and
  ProjFS (Windows) mounts.
- [`ZAR Archive Manager for Android`](./apps/zar-archive-manager/README.md) —
  full-featured mobile archive management. A
  [minimal Android example](./apps/zarlib-android-example/README.md) is also
  available.
- [`zarmcp`](./zarmcp/README.md) — local archive tools for MCP clients.
- [`zcopy`](./apps/zcopy/README.md) — network file transfer and synchronization.
- [`zarserver`](./apps/zarserver/README.md) and
  [`zarclient`](./apps/zarclient/README.md) — authenticated remote archive access.

The core Rust library is [`zarlib`](./zarlib/README.md). See the
[bindings overview](./doc/bindings.md) for Python, C, C++, Go, Java,
Kotlin/Android, C#, Lua, Swift, and WASI/Node.js packages and their individual
API guides. The Android AAR has a dedicated
[build and usage guide](./bindings/android/README.md), and the Swift package has
a [CoreZAR API reference](./bindings/swift/API.md) with types, methods, and examples.

## Documentation and project information

- [Installing ZAR and release compatibility](./doc/installing.md)
- [Compatibility matrix for foreign archives and operating systems](./doc/compatibility-matrix.md)
- [User guide](./doc/user-guide.md)
- [Development guide](./doc/development.md)
- [Interactive archive creation and extraction benchmarks](./docs/benchmarks.html)
- [Current benchmark guide and result merging](./doc/benchmarks/README.md)
- [Changelog](./CHANGELOG.md)
- [Contributing](./CONTRIBUTING.md)

## Credits

Many thanks to RuiNelson for providing the Swift binding.

## License

This workspace is licensed under either of the licenses listed in the
workspace manifests: [MIT](./LICENSE-MIT) or [Apache-2.0](./LICENSE-APACHE).

## AI assistance disclosure

zar-rs is a new implementation based on an older project that was written
entirely by hand. The code—including the application, tests, and workflows—and
the documentation were generated using AI tools. GPT-6.1 Terra was used for
most of the development, with GPT-6 Luna used for some parts.

The project was started at 1.11.2026 and after five weeks it contains approximately
222,000 lines of code, including comments and excluding blank lines. Only small
portions of the code have been manually reviewed/coded; the entire codebase has not
been reviewed. Functionality is supported by extensive
[test coverage](./doc/test-coverage.md) and manual testing. These tests provide
evidence about the tested behavior, but do not replace a full code review.
