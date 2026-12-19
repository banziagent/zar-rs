# Archive creation and extraction benchmark

Run date: 2026-12-19T23:20:38+01:00
- Host: Linux-7.2.15-070215-generic-x86_64-with-glibc2.43
- CPU: x86_64 (16 logical CPUs)
- Source archive: `/home/martin/Rust/zar-rs/testdata/linux-6.18.67-built.zar` (451.7 MiB)
- Extracted tree: `/tmp/zar-archive-benchmark-u25_uux_/source/linux-6.18.67` (102,432 regular files, 2360.1 MiB)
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
| zip | native: zip | 558.0 MiB | 43.573 s | 43.573 s | 43.573 s | ok |
| zip | zarc | 560.4 MiB | 13.698 s | 13.698 s | 13.698 s | ok |
| 7z | native: 7z | 288.3 MiB | 84.190 s | 84.190 s | 84.190 s | ok |
| 7z | zarc | 314.9 MiB | 91.248 s | 91.248 s | 91.248 s | ok |
| tar | native: tar | 2438.0 MiB | 2.174 s | 2.174 s | 2.174 s | ok |
| tar | zarc | 2438.0 MiB | 2.599 s | 2.599 s | 2.599 s | ok |
| tar.gz | native: tar | 501.5 MiB | 40.870 s | 40.870 s | 40.870 s | ok |
| tar.gz | zarc | 509.8 MiB | 5.130 s | 5.130 s | 5.130 s | ok |
| tar.xz | native: tar | 329.4 MiB | 70.637 s | 70.637 s | 70.637 s | ok |
| tar.xz | zarc | 329.9 MiB | 92.755 s | 92.755 s | 92.755 s | ok |
| zar | zarc | 454.1 MiB | 3.109 s | 3.109 s | 3.109 s | ok |

## Extraction

| Input format | Tool | Min | Median | Max | Verified | Status |
|---|---|---:|---:|---:|---|---|
| zip | unzip | 13.021 s | 13.021 s | 13.021 s | yes | ok |
| zip | zarc | 12.979 s | 12.979 s | 12.979 s | yes | ok |
| zip (zarc) | unzip | 13.028 s | 13.028 s | 13.028 s | yes | ok |
| zip (zarc) | zarc | 12.989 s | 12.989 s | 12.989 s | yes | ok |
| 7z | 7z | 5.325 s | 5.325 s | 5.325 s | yes | ok |
| 7z | zarc | 5.080 s | 5.080 s | 5.080 s | yes | ok |
| 7z (zarc) | 7z | 5.685 s | 5.685 s | 5.685 s | yes | ok |
| 7z (zarc) | zarc | 5.634 s | 5.634 s | 5.634 s | yes | ok |
| tar | tar | 2.393 s | 2.393 s | 2.393 s | yes | ok |
| tar | zarc | 2.380 s | 2.380 s | 2.380 s | yes | ok |
| tar (zarc) | tar | 2.329 s | 2.329 s | 2.329 s | yes | ok |
| tar (zarc) | zarc | 2.354 s | 2.354 s | 2.354 s | yes | ok |
| tar.gz | tar | 4.552 s | 4.552 s | 4.552 s | yes | ok |
| tar.gz | zarc | 4.573 s | 4.573 s | 4.573 s | yes | ok |
| tar.gz (zarc) | tar | 4.433 s | 4.433 s | 4.433 s | yes | ok |
| tar.gz (zarc) | zarc | 4.503 s | 4.503 s | 4.503 s | yes | ok |
| tar.xz | tar | 3.050 s | 3.050 s | 3.050 s | yes | ok |
| tar.xz | zarc | 3.085 s | 3.085 s | 3.085 s | yes | ok |
| tar.xz (zarc) | tar | 9.080 s | 9.080 s | 9.080 s | yes | ok |
| tar.xz (zarc) | zarc | 9.050 s | 9.050 s | 9.050 s | yes | ok |
| zar | zarc | 2.344 s | 2.344 s | 2.344 s | yes | ok |
| rar (rar) | unrar | 10.532 s | 10.532 s | 10.532 s | yes | ok |
| rar (rar) | zarc | 10.527 s | 10.527 s | 10.527 s | yes | ok |

## Notes

- The RAR archive is generated once with `rar` for extraction tests; RAR creation is not part of the timed creation comparison.
- Every supported direct output format is also created with `zarc create`; those rows measure zarc's native ZIP, 7z, TAR, TAR.GZ/TGZ, and TAR.XZ/TXZ writers.
- Compression levels match native benchmark settings where comparable: ZIP 6, 7z 5, and TAR.GZ/TGZ/TAR.XZ/TXZ 6. TAR is uncompressed; ZAR uses ZAR defaults.
- Extraction rows compare each format's native extractor and `zarc`'s importer. RAR uses unrar when present; otherwise rar's own `x` command.
- A failed creation prevents extraction tests for that format; error details are included in the status cell.
