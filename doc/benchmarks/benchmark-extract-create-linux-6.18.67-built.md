# Archive creation and extraction benchmark

Run date: 2026-12-19T17:26:24+01:00
- Host: Linux-7.2.15-070215-generic-x86_64-with-glibc2.43
- CPU: x86_64 (16 logical CPUs)
- Source archive: `/home/martin/Rust/zar-rs/testdata/linux-6.18.67-built.zar` (451.7 MiB)
- Extracted tree: `/tmp/zar-archive-benchmark-8lclrhe8/source/linux-6.18.67` (102,432 regular files, 2360.1 MiB)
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
| zip | native: zip | 558.0 MiB | 43.482 s | 43.482 s | 43.482 s | ok |
| 7z | native: 7z | 288.3 MiB | 83.695 s | 83.695 s | 83.695 s | ok |
| tar | native: tar | 2438.0 MiB | 2.151 s | 2.151 s | 2.151 s | ok |
| tar.gz | native: tar | 501.6 MiB | 40.698 s | 40.698 s | 40.698 s | ok |
| tar.xz | native: tar | 330.6 MiB | 71.221 s | 71.221 s | 71.221 s | ok |
| zar | zarc | 453.6 MiB | 3.495 s | 3.495 s | 3.495 s | ok |
| zip | zarc | 560.4 MiB | 13.452 s | 13.452 s | 13.452 s | ok |
| 7z | zarc | 455.1 MiB | 284.773 s | 284.773 s | 284.773 s | ok |
| tar | zarc | 2438.0 MiB | 2.623 s | 2.623 s | 2.623 s | ok |
| tar.gz | zarc | 508.8 MiB | 23.341 s | 23.341 s | 23.341 s | ok |
| tgz | zarc | 508.8 MiB | 23.438 s | 23.438 s | 23.438 s | ok |
| tar.xz | zarc | 327.0 MiB | 627.992 s | 627.992 s | 627.992 s | ok |
| txz | zarc | 327.0 MiB | 621.053 s | 621.053 s | 621.053 s | ok |

## Extraction

| Input format | Tool | Min | Median | Max | Verified | Status |
|---|---|---:|---:|---:|---|---|
| zip | unzip | 12.959 s | 12.959 s | 12.959 s | yes | ok |
| zip | zarc | 12.973 s | 12.973 s | 12.973 s | yes | ok |
| 7z | 7z | 5.222 s | 5.222 s | 5.222 s | yes | ok |
| 7z | zarc | 5.256 s | 5.256 s | 5.256 s | yes | ok |
| tar | tar | 2.384 s | 2.384 s | 2.384 s | yes | ok |
| tar | zarc | 2.411 s | 2.411 s | 2.411 s | yes | ok |
| tar.gz | tar | 4.566 s | 4.566 s | 4.566 s | yes | ok |
| tar.gz | zarc | 4.568 s | 4.568 s | 4.568 s | yes | ok |
| tar.xz | tar | 3.053 s | 3.053 s | 3.053 s | yes | ok |
| tar.xz | zarc | 3.039 s | 3.039 s | 3.039 s | yes | ok |
| zar | zarc | 2.795 s | 2.795 s | 2.795 s | yes | ok |
| zip (zarc) | unzip | 12.880 s | 12.880 s | 12.880 s | yes | ok |
| zip (zarc) | zarc | 12.882 s | 12.882 s | 12.882 s | yes | ok |
| 7z (zarc) | 7z | 16.133 s | 16.133 s | 16.133 s | yes | ok |
| 7z (zarc) | zarc | 16.177 s | 16.177 s | 16.177 s | yes | ok |
| tar (zarc) | tar | 2.325 s | 2.325 s | 2.325 s | yes | ok |
| tar (zarc) | zarc | 2.336 s | 2.336 s | 2.336 s | yes | ok |
| tar.gz (zarc) | tar | 4.438 s | 4.438 s | 4.438 s | yes | ok |
| tar.gz (zarc) | zarc | 4.418 s | 4.418 s | 4.418 s | yes | ok |
| tgz (zarc) | tar | 4.459 s | 4.459 s | 4.459 s | yes | ok |
| tgz (zarc) | zarc | 4.467 s | 4.467 s | 4.467 s | yes | ok |
| tar.xz (zarc) | tar | 8.788 s | 8.788 s | 8.788 s | yes | ok |
| tar.xz (zarc) | zarc | 8.877 s | 8.877 s | 8.877 s | yes | ok |
| txz (zarc) | tar | 8.844 s | 8.844 s | 8.844 s | yes | ok |
| txz (zarc) | zarc | 9.021 s | 9.021 s | 9.021 s | yes | ok |
| rar (rar) | unrar | 10.375 s | 10.375 s | 10.375 s | yes | ok |
| rar (rar) | zarc | 10.398 s | 10.398 s | 10.398 s | yes | ok |

## Notes

- The RAR archive is generated once with `rar` for extraction tests; RAR creation is not part of the timed creation comparison.
- Every supported direct output format is also created with `zarc create`; those rows measure zarc's native ZIP, 7z, TAR, TAR.GZ/TGZ, and TAR.XZ/TXZ writers.
- Each output archive is created with its format's ordinary defaults (native ZIP level 6, 7z LZMA2 level 5, tar gzip/xz defaults; zarc external formats default to level 6, ZAR uses ZAR defaults).
- Extraction rows compare each format's native extractor and `zarc`'s importer. RAR uses unrar when present; otherwise rar's own `x` command.
- A failed creation prevents extraction tests for that format; error details are included in the status cell.
