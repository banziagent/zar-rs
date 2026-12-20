# Archive creation and extraction benchmark

Run date: 2026-12-20T14:28:13+01:00
- Host: Linux-7.2.15-070215-generic-x86_64-with-glibc2.43
- CPU: x86_64 (16 logical CPUs)
- Source archive: `/home/martin/Rust/zar-rs/testdata/linux-6.18.67-built.zar` (451.7 MiB)
- Extracted tree: `/tmp/zar-archive-benchmark-recpg0s6/source/linux-6.18.67` (102,432 regular files, 2360.1 MiB)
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
| zip | native: zip | 558.0 MiB | 44.018 s | 44.018 s | 44.018 s | ok |
| zip | zarc | 560.4 MiB | 13.670 s | 13.670 s | 13.670 s | ok |
| 7z | native: 7z | 288.3 MiB | 84.516 s | 84.516 s | 84.516 s | ok |
| 7z | zarc | 332.8 MiB | 75.293 s | 75.293 s | 75.293 s | ok |
| tar | native: tar | 2438.0 MiB | 2.204 s | 2.204 s | 2.204 s | ok |
| tar | zarc | 2438.0 MiB | 2.635 s | 2.635 s | 2.635 s | ok |
| tar.gz | native: tar | 501.5 MiB | 40.803 s | 40.803 s | 40.803 s | ok |
| tar.gz | zarc | 509.8 MiB | 5.496 s | 5.496 s | 5.496 s | ok |
| tar.xz | native: tar | 329.7 MiB | 70.995 s | 70.995 s | 70.995 s | ok |
| tar.xz | zarc | 337.3 MiB | 80.258 s | 80.258 s | 80.258 s | ok |
| zar | zarc | 453.9 MiB | 3.050 s | 3.050 s | 3.050 s | ok |

## Extraction

| Input format | Tool | Min | Median | Max | Verified | Status |
|---|---|---:|---:|---:|---|---|
| zip | unzip | 12.969 s | 12.969 s | 12.969 s | yes | ok |
| zip | zarc | 13.005 s | 13.005 s | 13.005 s | yes | ok |
| zip (zarc) | unzip | 12.982 s | 12.982 s | 12.982 s | yes | ok |
| zip (zarc) | zarc | 12.941 s | 12.941 s | 12.941 s | yes | ok |
| 7z | 7z | 5.033 s | 5.033 s | 5.033 s | yes | ok |
| 7z | zarc | 5.032 s | 5.032 s | 5.032 s | yes | ok |
| 7z (zarc) | 7z | 5.014 s | 5.014 s | 5.014 s | yes | ok |
| 7z (zarc) | zarc | 5.061 s | 5.061 s | 5.061 s | yes | ok |
| tar | tar | 2.306 s | 2.306 s | 2.306 s | yes | ok |
| tar | zarc | 2.311 s | 2.311 s | 2.311 s | yes | ok |
| tar (zarc) | tar | 2.309 s | 2.309 s | 2.309 s | yes | ok |
| tar (zarc) | zarc | 2.284 s | 2.284 s | 2.284 s | yes | ok |
| tar.gz | tar | 4.510 s | 4.510 s | 4.510 s | yes | ok |
| tar.gz | zarc | 4.514 s | 4.514 s | 4.514 s | yes | ok |
| tar.gz (zarc) | tar | 4.427 s | 4.427 s | 4.427 s | yes | ok |
| tar.gz (zarc) | zarc | 4.491 s | 4.491 s | 4.491 s | yes | ok |
| tar.xz | tar | 3.142 s | 3.142 s | 3.142 s | yes | ok |
| tar.xz | zarc | 3.042 s | 3.042 s | 3.042 s | yes | ok |
| tar.xz (zarc) | tar | 8.930 s | 8.930 s | 8.930 s | yes | ok |
| tar.xz (zarc) | zarc | 8.946 s | 8.946 s | 8.946 s | yes | ok |
| zar | zarc | 2.354 s | 2.354 s | 2.354 s | yes | ok |
| rar (rar) | unrar | 10.395 s | 10.395 s | 10.395 s | yes | ok |
| rar (rar) | zarc | 10.363 s | 10.363 s | 10.363 s | yes | ok |

## Notes

- The RAR archive is generated once with `rar` for extraction tests; RAR creation is not part of the timed creation comparison.
- Every supported direct output format is also created with `zarc create`; those rows measure zarc's native ZIP, 7z, TAR, TAR.GZ/TGZ, and TAR.XZ/TXZ writers.
- Compression levels match native benchmark settings where comparable: ZIP 6, 7z 5, and TAR.GZ/TGZ/TAR.XZ/TXZ 6. TAR is uncompressed; ZAR uses ZAR defaults.
- Extraction rows compare each format's native extractor and `zarc`'s importer. RAR uses unrar when present; otherwise rar's own `x` command.
- A failed creation prevents extraction tests for that format; error details are included in the status cell.
