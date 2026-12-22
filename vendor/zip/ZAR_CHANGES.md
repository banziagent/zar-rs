# ZAR local changes

This directory is based on the crates.io `zip` 9.10.1 package.

- Replaced the optional `lzma-rust2` dependency with `lzma-turbo` 0.12.4 for the
  `lzma` and `xz` features.
- Ported ZIP method 14 (raw LZMA) decoding and method 95 (XZ) decoding/encoding
  to `lzma-turbo`, preserving streaming readers and writers.
- Preserved the previous unlimited XZ decoder budget and first-footer behavior
  for trailing bytes, including valid XZ stream padding.
- Added a patch to the sibling `lzma-turbo` directory so standalone builds use
  the same reader/writer accessor additions as the main workspace.

The patch is required because upstream ZIP 9.10.1 directly depends on
`lzma-rust2`; disabling its `lzma` or `xz` feature would remove supported ZAR
functionality. See the root `[patch.crates-io]` section and `zarlib/Cargo.toml`.
