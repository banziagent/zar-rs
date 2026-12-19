# Archive creation and extraction benchmark

Run date: 2026-12-19T15:42:33+01:00
- Host: Linux-7.2.15-070215-generic-x86_64-with-glibc2.43
- CPU: x86_64 (16 logical CPUs)
- Source archive: `/home/martin/Rust/zar-rs/testdata/linux-6.18.67-built.zar` (451.7 MiB)
- Extracted tree: `/tmp/zar-archive-benchmark-b7sen723/source/linux-6.18.67` (102,432 regular files, 2360.1 MiB)
- Repetitions per case: 1
- Validation: every timed extraction is checked after timing against regular-file paths and sizes.
- Timing: wall-clock process time; cache is not dropped, and source trees are reused between runs.
- Symlinks and special files are excluded from verification; extraction of archive bytes is timed, verification is not.

## Tool versions

- `zarc`: zarc 0.22.0 (mimalloc)
- `zip`: Copyright (c) 1990-2008 Info-ZIP - Type 'zip "-L"' for software license.
- `unzip`: UnZip 6.00 of 20 April 2009, by Debian. Original by Info-ZIP.
- `7z`: 7-Zip 26.00 (x64) : Copyright (c) 1999-2026 Igor Pavlov : 2026-02-12
- `tar`: tar (GNU tar) 1.35
- `rar`: RAR 7.20   Copyright (c) 1993-2026 Alexander Roshal   1 Feb 2026
- `unrar`: UNRAR 7.20 freeware      Copyright (c) 1993-2026 Alexander Roshal

## Creation

| Format | Tool | Archive size | Min | Median | Max | Status |
|---|---|---:|---:|---:|---:|---|
| zip | zip | 558.0 MiB | 43.604 s | 43.604 s | 43.604 s | ok |
| 7z | 7z | 288.3 MiB | 85.197 s | 85.197 s | 85.197 s | ok |
| tar.gz | tar | 501.5 MiB | 40.798 s | 40.798 s | 40.798 s | ok |
| tar.xz | tar | 329.7 MiB | 74.624 s | 74.624 s | 74.624 s | ok |
| zar | zarc | 453.8 MiB | 3.337 s | 3.337 s | 3.337 s | ok |

## Extraction

| Input format | Tool | Min | Median | Max | Verified | Status |
|---|---|---:|---:|---:|---|---|
| zip | unzip | 12.952 s | 12.952 s | 12.952 s | yes | ok |
| zip | zarc | 12.925 s | 12.925 s | 12.925 s | yes | ok |
| 7z | 7z | 5.096 s | 5.096 s | 5.096 s | yes | ok |
| 7z | zarc | 5.136 s | 5.136 s | 5.136 s | yes | ok |
| tar.gz | tar | 4.663 s | 4.663 s | 4.663 s | yes | ok |
| tar.gz | zarc | 4.654 s | 4.654 s | 4.654 s | yes | ok |
| tar.xz | tar | 3.107 s | 3.107 s | 3.107 s | yes | ok |
| tar.xz | zarc | 3.167 s | 3.167 s | 3.167 s | yes | ok |
| zar | zarc | 2.463 s | 2.463 s | 2.463 s | yes | ok |
| rar | unrar | 10.600 s | 10.600 s | 10.600 s | yes | ok |
| rar | zarc | 10.620 s | 10.620 s | 10.620 s | yes | ok |

## Notes

- The RAR archive is generated once with `rar` for extraction tests; RAR creation is not part of the timed creation comparison.
- `zarc` creation produces ZAR, not ZIP/7z/TAR; its result is included as the native ZAR baseline.
- Each output archive is created with its format's ordinary command-line defaults (ZIP level 6, 7z LZMA2 level 5, gzip/xz defaults, ZAR defaults).
- Extraction rows compare each format's native extractor and `zarc`'s importer. RAR uses unrar when present; otherwise rar's own `x` command.
- A failed creation prevents extraction tests for that format; error details are included in the status cell.
