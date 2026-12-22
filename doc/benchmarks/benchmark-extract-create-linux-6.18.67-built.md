# Archive creation and extraction benchmark

Run date: 2026-12-22T20:45:10+01:00
- Host: Linux-7.2.15-070215-generic-x86_64-with-glibc2.43
- CPU: x86_64 (16 logical CPUs)
- Source archive: `/home/martin/Rust/zar-rs/testdata/linux-6.18.67-built.zar` (451.7 MiB)
- Extracted tree: `/tmp/zar/zar-archive-benchmark-pgsg2sh_/source/linux-6.18.67` (102,432 regular files, 2360.1 MiB)
- Repetitions per case: 1
- Validation: every timed extraction is checked after timing against regular-file paths and sizes.
- Timing: wall-clock process time; cache is not dropped. One source tree is reused by creation cases and removed before exports.
- Symlinks and special files are excluded from verification; extraction of archive bytes is timed, verification is not.

<object data="./benchmark-extract-create-linux-6.18.67-built.svg" type="image/svg+xml" aria-label="Interactive archive benchmark charts">
![Archive size, creation time, extraction time, and RAM charts](./benchmark-extract-create-linux-6.18.67-built.svg)
</object>

[Open the interactive chart directly](./benchmark-extract-create-linux-6.18.67-built.svg). Hover over or focus a bar to highlight the same operation and archive format across archivers.

[Open the interactive web report](./benchmark-extract-create.html) to select an archive type and inspect size, timing, CPU, and RAM charts.

## Tool versions

- `zarc`: zarc 0.22.0 (mimalloc)
- `zip`: Copyright (c) 1990-2008 Info-ZIP - Type 'zip "-L"' for software license.
- `unzip`: UnZip 6.00 of 20 April 2009, by Debian. Original by Info-ZIP.
- `7z`: 7-Zip 26.00 (x64) : Copyright (c) 1999-2026 Igor Pavlov : 2026-02-12
- `tar`: tar (GNU tar) 1.35
- `rar`: RAR 7.20   Copyright (c) 1993-2026 Alexander Roshal   1 Feb 2026
- `unrar`: UNRAR 7.20 freeware      Copyright (c) 1993-2026 Alexander Roshal

- **Bold** values mark the native/`zarc` winner within each archive format (and each input producer for extraction): smallest archive, lowest value in each timing column, and lowest maximum RSS. Ties are all highlighted; failed/skipped rows and missing measurements are excluded.

## Creation

| Format | Tool | Archive size | Max RSS | Min | Median | Max | Status |
|---|---|---:|---:|---:|---:|---:|---|
| zar | zarc create | **454.2 MiB** | **1.13 GiB** | **3.058 s** | **3.058 s** | **3.058 s** | ok |
| zip | native: zip | **558.0 MiB** | **66.03 MiB** | 44.008 s | 44.008 s | 44.008 s | ok |
| zip | zarc create | 560.4 MiB | 675.77 MiB | **14.814 s** | **14.814 s** | **14.814 s** | ok |
| 7z | native: 7z | **288.3 MiB** | 3.83 GiB | 88.465 s | 88.465 s | 88.465 s | ok |
| 7z | zarc create | 332.9 MiB | 3.49 GiB | **71.973 s** | **71.973 s** | **71.973 s** | ok |
| tar | native: tar | 2438.0 MiB | **3.91 MiB** | **2.425 s** | **2.425 s** | **2.425 s** | ok |
| tar | zarc create | **2438.0 MiB** | 613.28 MiB | 2.713 s | 2.713 s | 2.713 s | ok |
| tar.gz | native: tar | **501.5 MiB** | **7.97 MiB** | 41.124 s | 41.124 s | 41.124 s | ok |
| tar.gz | zarc create | 509.8 MiB | 766.11 MiB | **2.876 s** | **2.876 s** | **2.876 s** | ok |
| tar.xz | native: tar | **329.6 MiB** | **2.01 GiB** | 74.985 s | 74.985 s | 74.985 s | ok |
| tar.xz | zarc create | 337.2 MiB | 2.13 GiB | **71.675 s** | **71.675 s** | **71.675 s** | ok |
| rar | native: rar | 483.5 MiB | **351.67 MiB** | **35.601 s** | **35.601 s** | **35.601 s** | ok |
| rar | zarc create | **482.0 MiB** | 1.46 GiB | 145.072 s | 145.072 s | 145.072 s | ok |
| zip | zarc export | 560.5 MiB | 910.38 MiB | 27.341 s | 27.341 s | 27.341 s | ok |
| 7z | zarc export | 332.9 MiB | **2.35 GiB** | 92.130 s | 92.130 s | 92.130 s | ok |
| tar | zarc export | 2438.0 MiB | 956.86 MiB | 5.586 s | 5.586 s | 5.586 s | ok |
| tar.gz | zarc export | 509.8 MiB | 1022.69 MiB | 5.787 s | 5.787 s | 5.787 s | ok |
| tar.xz | zarc export | 337.2 MiB | 2.18 GiB | 75.239 s | 75.239 s | 75.239 s | ok |
| rar | zarc export | 482.0 MiB | 1.68 GiB | 152.001 s | 152.001 s | 152.001 s | ok |

## Extraction

| Input format | Tool | Max RSS | Min | Median | Max | Verified | Status |
|---|---|---:|---:|---:|---:|---|---|
| zar | zarc | **927.16 MiB** | **2.670 s** | **2.670 s** | **2.670 s** | yes | ok |
| zip | unzip | **5.50 MiB** | 13.017 s | 13.017 s | 13.017 s | yes | ok |
| zip | zarc | 741.23 MiB | **3.009 s** | **3.009 s** | **3.009 s** | yes | ok |
| 7z | 7z | 2.26 GiB | **5.157 s** | **5.157 s** | **5.157 s** | yes | ok |
| 7z | zarc | **700.89 MiB** | 6.904 s | 6.904 s | 6.904 s | yes | ok |
| tar | tar | **3.45 MiB** | **2.413 s** | **2.413 s** | **2.413 s** | yes | ok |
| tar | zarc | 236.17 MiB | 2.546 s | 2.546 s | 2.546 s | yes | ok |
| tar.gz | tar | **5.33 MiB** | 4.639 s | 4.639 s | 4.639 s | yes | ok |
| tar.gz | zarc | 258.27 MiB | **2.841 s** | **2.841 s** | **2.841 s** | yes | ok |
| tar.xz | tar | 961.87 MiB | **3.187 s** | **3.187 s** | **3.187 s** | yes | ok |
| tar.xz | zarc | **734.71 MiB** | 3.192 s | 3.192 s | 3.192 s | yes | ok |
| rar | unrar | **49.82 MiB** | 10.623 s | 10.623 s | 10.623 s | yes | ok |
| rar | zarc | 593.39 MiB | **5.115 s** | **5.115 s** | **5.115 s** | yes | ok |

## Resource totals

| Operation | Format | Tool | CPU total (s) | Avg CPU (%) | Max RSS |
|---|---|---|---:|---:|---:|
| create | zar | zarc create | 35.120 | 1148.5% | 1.13 GiB |
| create | zip | native: zip | 43.910 | 99.8% | 66.03 MiB |
| create | zip | zarc create | 55.030 | 371.5% | 675.77 MiB |
| create | 7z | native: 7z | 798.180 | 902.3% | 3.83 GiB |
| create | 7z | zarc create | 659.100 | 915.8% | 3.49 GiB |
| create | tar | native: tar | 2.330 | 96.1% | 3.91 MiB |
| create | tar | zarc create | 6.400 | 235.9% | 613.28 MiB |
| create | tar.gz | native: tar | 43.490 | 105.8% | 7.97 MiB |
| create | tar.gz | zarc create | 35.960 | 1250.2% | 766.11 MiB |
| create | tar.xz | native: tar | 1046.410 | 1395.5% | 2.01 GiB |
| create | tar.xz | zarc create | 869.080 | 1212.5% | 2.13 GiB |
| create | rar | native: rar | 202.100 | 567.7% | 351.67 MiB |
| create | rar | zarc create | 746.450 | 514.5% | 1.46 GiB |
| create | zip | zarc export | 40.000 | 146.3% | 910.38 MiB |
| create | 7z | zarc export | 648.520 | 703.9% | 2.35 GiB |
| create | tar | zarc export | 25.560 | 457.6% | 956.86 MiB |
| create | tar.gz | zarc export | 51.630 | 892.2% | 1022.69 MiB |
| create | tar.xz | zarc export | 885.430 | 1176.8% | 2.18 GiB |
| create | rar | zarc export | 769.350 | 506.1% | 1.68 GiB |
| extract | zar | zarc | 15.990 | 598.8% | 927.16 MiB |
| extract | zip | unzip | 12.870 | 98.9% | 5.50 MiB |
| extract | zip | zarc | 21.910 | 728.1% | 741.23 MiB |
| extract | 7z | 7z | 15.980 | 309.8% | 2.26 GiB |
| extract | 7z | zarc | 11.190 | 162.1% | 700.89 MiB |
| extract | tar | tar | 2.340 | 97.0% | 3.45 MiB |
| extract | tar | zarc | 2.420 | 95.0% | 236.17 MiB |
| extract | tar.gz | tar | 6.960 | 150.0% | 5.33 MiB |
| extract | tar.gz | zarc | 4.390 | 154.5% | 258.27 MiB |
| extract | tar.xz | tar | 16.010 | 502.3% | 961.87 MiB |
| extract | tar.xz | zarc | 14.400 | 451.1% | 734.71 MiB |
| extract | rar | unrar | 13.200 | 124.3% | 49.82 MiB |
| extract | rar | zarc | 27.150 | 530.8% | 593.39 MiB |

## Notes

- RAR creation is timed with native `rar`, `zarc export`, and `zarc create`; only the native RAR output is extracted, using unrar when present or rar's own `x` command otherwise.
- Every selected foreign output format is measured through `zarc export --existing overwrite` from the source ZAR and through direct `zarc create` from the extracted tree; Windows export adds `--collision rename`. Creation cases cover ZIP, 7z, TAR, TAR.GZ, TAR.XZ, and RAR in that order. Direct-create outputs are deleted before extraction, and exports run after source-tree cleanup. TGZ and TXZ aliases are not benchmarked separately.
- Compression levels match native benchmark settings where comparable: ZIP 6, 7z 5, RAR -m3 (zarc level 6), and TAR.GZ/TAR.XZ 6. TAR is uncompressed; ZAR uses ZAR defaults.
- Extraction rows compare each selected format's native extractor and `zarc`'s importer. RAR uses unrar when present; otherwise rar's own `x` command.
- Extraction input names are plain because only native-tool outputs are extracted; direct-create and export outputs are deleted without extraction. The Tool column identifies the extractor.
- Max RSS is the maximum sampled resident set size of each archiver process tree, and the maximum across repetitions. RAM charts average samples into 100 ms buckets across repetitions. Short operations may have no samples and show —.
- CPU totals sum user and system CPU seconds across each process tree and all repetitions. Average CPU percentage is total CPU seconds divided by summed wall-clock seconds times 100, so multicore results can exceed 100%.
- A failed native creation (or zarc creation in zarc-only mode) prevents extraction tests for that format; error details are retained with the result.
