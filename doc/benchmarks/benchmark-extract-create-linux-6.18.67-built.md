# Archive creation and extraction benchmark

Run date: 2026-12-20T17:02:24+01:00
- Host: Linux-7.2.15-070215-generic-x86_64-with-glibc2.43
- CPU: x86_64 (16 logical CPUs)
- Source archive: `/home/martin/Rust/zar-rs/testdata/linux-6.18.67-built.zar` (451.7 MiB)
- Extracted tree: `/tmp/zar-archive-benchmark-wq4mwl88/source/linux-6.18.67` (102,432 regular files, 2360.1 MiB)
- Repetitions per case: 1
- Validation: every timed extraction is checked after timing against regular-file paths and sizes.
- Timing: wall-clock process time; cache is not dropped, and source trees are reused between runs.
- Symlinks and special files are excluded from verification; extraction of archive bytes is timed, verification is not.

<object data="./benchmark-extract-create-linux-6.18.67-built.svg" type="image/svg+xml" aria-label="Interactive archive benchmark charts">
![Archive size, creation time, extraction time, and RAM charts](./benchmark-extract-create-linux-6.18.67-built.svg)
</object>

[Open the interactive chart directly](./benchmark-extract-create-linux-6.18.67-built.svg). Hover over or focus a bar to highlight other results for the same tool.

## Tool versions

- `zarc`: zarc 0.22.0 (mimalloc)
- `zip`: Copyright (c) 1990-2008 Info-ZIP - Type 'zip "-L"' for software license.
- `unzip`: UnZip 6.00 of 20 April 2009, by Debian. Original by Info-ZIP.
- `7z`: 7-Zip 26.00 (x64) : Copyright (c) 1999-2026 Igor Pavlov : 2026-02-12
- `tar`: tar (GNU tar) 1.35
- `rar`: RAR 7.20   Copyright (c) 1993-2026 Alexander Roshal   1 Feb 2026
- `unrar`: UNRAR 7.20 freeware      Copyright (c) 1993-2026 Alexander Roshal

- **Bold** values mark winners: smallest archive, lowest value in each timing column, and lowest maximum RSS. Ties are all highlighted; failed/skipped rows and missing measurements are excluded.

## Creation

| Format | Tool | Archive size | Max RSS | Min | Median | Max | Status |
|---|---|---:|---:|---:|---:|---:|---|
| zip | native: zip | 558.0 MiB | 66.13 MiB | 44.087 s | 44.087 s | 44.087 s | ok |
| zip | zarc | 560.4 MiB | 361.44 MiB | 14.474 s | 14.474 s | 14.474 s | ok |
| 7z | native: 7z | **288.3 MiB** | 3.82 GiB | 91.638 s | 91.638 s | 91.638 s | ok |
| 7z | zarc | 332.8 MiB | 2.09 GiB | 83.291 s | 83.291 s | 83.291 s | ok |
| rar | native: rar | 483.5 MiB | 351.73 MiB | 36.702 s | 36.702 s | 36.702 s | ok |
| rar | zarc | 482.0 MiB | 1.59 GiB | 157.632 s | 157.632 s | 157.632 s | ok |
| tar | native: tar | 2438.0 MiB | **3.89 MiB** | **2.122 s** | **2.122 s** | **2.122 s** | ok |
| tar | zarc | 2438.0 MiB | 336.27 MiB | 3.327 s | 3.327 s | 3.327 s | ok |
| tar.gz | native: tar | 501.5 MiB | 8.00 MiB | 41.427 s | 41.427 s | 41.427 s | ok |
| tar.gz | zarc | 509.8 MiB | 440.79 MiB | 6.235 s | 6.235 s | 6.235 s | ok |
| tar.xz | native: tar | 329.8 MiB | 2.00 GiB | 82.643 s | 82.643 s | 82.643 s | ok |
| tar.xz | zarc | 337.3 MiB | 2.52 GiB | 89.051 s | 89.051 s | 89.051 s | ok |
| zar | zarc | 453.1 MiB | 1.56 GiB | 3.357 s | 3.357 s | 3.357 s | ok |

## Extraction

| Input format | Tool | Max RSS | Min | Median | Max | Verified | Status |
|---|---|---:|---:|---:|---:|---|---|
| zip | unzip | 5.57 MiB | 13.255 s | 13.255 s | 13.255 s | yes | ok |
| zip | zarc | 5.48 MiB | 13.194 s | 13.194 s | 13.194 s | yes | ok |
| zip (zarc) | unzip | 5.22 MiB | 13.209 s | 13.209 s | 13.209 s | yes | ok |
| zip (zarc) | zarc | 5.21 MiB | 13.258 s | 13.258 s | 13.258 s | yes | ok |
| 7z | 7z | 2.26 GiB | 5.255 s | 5.255 s | 5.255 s | yes | ok |
| 7z | zarc | 2.26 GiB | 5.187 s | 5.187 s | 5.187 s | yes | ok |
| 7z (zarc) | 7z | 436.50 MiB | 5.297 s | 5.297 s | 5.297 s | yes | ok |
| 7z (zarc) | zarc | 436.49 MiB | 5.301 s | 5.301 s | 5.301 s | yes | ok |
| rar | unrar | 49.82 MiB | 10.947 s | 10.947 s | 10.947 s | yes | ok |
| rar | zarc | 49.82 MiB | 10.886 s | 10.886 s | 10.886 s | yes | ok |
| rar (zarc) | unrar | 21.31 MiB | 10.079 s | 10.079 s | 10.079 s | yes | ok |
| rar (zarc) | zarc | 21.33 MiB | 10.088 s | 10.088 s | 10.088 s | yes | ok |
| tar | tar | 3.40 MiB | 2.396 s | 2.396 s | 2.396 s | yes | ok |
| tar | zarc | 3.43 MiB | 2.387 s | 2.387 s | 2.387 s | yes | ok |
| tar (zarc) | tar | **3.07 MiB** | 2.362 s | 2.362 s | 2.362 s | yes | ok |
| tar (zarc) | zarc | 3.12 MiB | 2.350 s | 2.350 s | 2.350 s | yes | ok |
| tar.gz | tar | 5.38 MiB | 4.696 s | 4.696 s | 4.696 s | yes | ok |
| tar.gz | zarc | 5.38 MiB | 4.728 s | 4.728 s | 4.728 s | yes | ok |
| tar.gz (zarc) | tar | 5.05 MiB | 4.620 s | 4.620 s | 4.620 s | yes | ok |
| tar.gz (zarc) | zarc | 5.01 MiB | 4.644 s | 4.644 s | 4.644 s | yes | ok |
| tar.xz | tar | 977.27 MiB | 3.165 s | 3.165 s | 3.165 s | yes | ok |
| tar.xz | zarc | 961.89 MiB | 3.158 s | 3.158 s | 3.158 s | yes | ok |
| tar.xz (zarc) | tar | 14.03 MiB | 9.081 s | 9.081 s | 9.081 s | yes | ok |
| tar.xz (zarc) | zarc | 14.03 MiB | 9.040 s | 9.040 s | 9.040 s | yes | ok |
| zar | zarc | 931.12 MiB | **2.341 s** | **2.341 s** | **2.341 s** | yes | ok |
| rar (rar) | unrar | 49.84 MiB | 10.438 s | 10.438 s | 10.438 s | yes | ok |
| rar (rar) | zarc | 49.83 MiB | 10.402 s | 10.402 s | 10.402 s | yes | ok |

## Notes

- RAR creation is timed with native `rar` and `zarc create`; an additional untimed RAR fixture supports extractor comparison.
- Every supported direct output format is also created with `zarc create`; those rows measure zarc's native ZIP, 7z, RAR, TAR, TAR.GZ, and TAR.XZ writers. TGZ and TXZ aliases are not benchmarked separately.
- Compression levels match native benchmark settings where comparable: ZIP 6, 7z 5, RAR -m3 (zarc level 6), and TAR.GZ/TAR.XZ 6. TAR is uncompressed; ZAR uses ZAR defaults.
- Extraction rows compare each format's native extractor and `zarc`'s importer. RAR uses unrar when present; otherwise rar's own `x` command.
- Max RSS is the maximum sampled resident set size of each archiver process tree, and the maximum across repetitions. RAM charts average samples into 100 ms buckets across repetitions. Short operations may have no samples and show —.
- A failed creation prevents extraction tests for that format; error details are included in the status cell.
