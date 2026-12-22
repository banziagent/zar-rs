# ZAR local changes

This directory is based on the crates.io `lzma-turbo` 0.12.4 package.

- Added `into_inner`, `inner`, and `inner_mut` accessors to `LzmaReader`.
- Added `inner` and `inner_mut` accessors to `XzReader` and `XzWriter`.
- Added the opt-in `XzOptions::ignore_trailing` mode for container formats that
  stop at the first XZ footer instead of rejecting subsequent padding or bytes.

These accessors preserve the underlying-reader/writer behavior required by the
local ZIP 9.10.1 codec adapter in `../zip`. No compression or decompression
algorithms were changed.
