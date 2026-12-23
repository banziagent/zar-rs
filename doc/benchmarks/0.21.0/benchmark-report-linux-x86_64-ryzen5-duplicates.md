# duplicates Archive Benchmark

Run date: 2026-12-07T14:21:17+01:00
- Operating system: Linux-7.2.15-070215-generic-x86_64-with-glibc2.43
- CPU: AMD Ryzen 5 2400G with Radeon Vega Graphics (x86_64, 8 logical cores)
- Benchmark storage (Source and archives): SSD / non-rotational (may be virtual); model: Samsung SSD 980 1TB; device: nvme1n1
- Benchmark storage (Extraction output): SSD / non-rotational (may be virtual); model: Samsung SSD 980 1TB; device: nvme1n1

![Host OS, CPU and storage information, archive size, compression time, full and three-file extraction times, and separate CPU and RAM charts](./benchmark-charts-linux-x86_64-ryzen5-duplicates.svg)

## Results

Source: [`duplicates.zar`](../../../testdata/duplicates.zar)
Dataset: duplicate icon tree from a ZAR archive
Uncompressed source size: 57.9 MiB
Regular files verified: 15,383
Symbolic links excluded from path/size verification: 0

| Format | Encryption | Cache | Archive size | Compression (min-max) | Extraction (min-max) | Extract 3 files (min-max) | Temp space (3 files) | CPU / RAM (compress) | CPU / RAM (extract) |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| zarlib | No | hot | 23.6 MiB | 0.23-0.23 s (251.2-252.2 MiB/s) | 0.42-0.46 s (124.9-138.1 MiB/s) | 0.056-0.062 s | 0 B | N/A | N/A |
| zarlib | Yes | hot | 23.6 MiB | 0.39-0.40 s (144.0-149.3 MiB/s) | 0.62-0.65 s (89.1-92.9 MiB/s) | 0.231-0.235 s | 0 B | N/A | 11 % / 0.16 GiB |
| zip | No | hot | 60.9 MiB | 1.96-1.97 s (29.4-29.5 MiB/s) | 1.21-1.22 s (47.2-47.9 MiB/s) | 0.016-0.017 s | 0 B | 12 % / 0.01 GiB | 14 % / 0.00 GiB |
| zip | Yes | hot | 61.3 MiB | 2.26-2.27 s (25.5-25.6 MiB/s) | 1.81-1.82 s (31.8-32.0 MiB/s) | 0.027-0.030 s | 0 B | 13 % / 0.01 GiB | 14 % / 0.00 GiB |
| 7z | No | hot | 22.0 MiB | 7.02-7.15 s (8.1-8.2 MiB/s) | 1.48-1.50 s (38.7-39.2 MiB/s) | 0.571-0.577 s | 0 B | 21 % / 0.26 GiB | 14 % / 0.07 GiB |
| 7z | Yes | hot | 22.0 MiB | 7.03-7.08 s (8.2-8.2 MiB/s) | 1.54-1.55 s (37.3-37.7 MiB/s) | 0.626-0.629 s | 0 B | 18 % / 0.22 GiB | 19 % / 0.07 GiB |
| tar | No | hot | 69.2 MiB | 0.21-0.22 s (266.6-272.8 MiB/s) | 0.59-0.61 s (95.5-98.4 MiB/s) | 0.032-0.033 s | 0 B | N/A | 17 % / 0.00 GiB |
| tar | Yes | hot | 69.2 MiB | 0.62-0.66 s (87.4-93.1 MiB/s) | 0.91-0.98 s (59.3-63.9 MiB/s) | 0.429-0.436 s | 0 B | 9 % / 0.10 GiB | 14 % / 0.00 GiB |
| tar.gz | No | hot | 55.1 MiB | 1.75-1.75 s (33.0-33.0 MiB/s) | 0.61-0.61 s (95.0-95.3 MiB/s) | 0.244-0.249 s | 0 B | 8 % / 0.01 GiB | 21 % / 0.01 GiB |
| tar.gz | Yes | hot | 55.1 MiB | 2.08-2.13 s (27.2-27.9 MiB/s) | 0.90-0.95 s (60.9-64.4 MiB/s) | 0.579-0.617 s | 0 B | 13 % / 0.01 GiB | 16 % / 0.01 GiB |
| zarlib | No | cold | 23.6 MiB | 0.38-0.38 s (152.4-152.4 MiB/s) | 0.43-0.43 s (134.0-134.0 MiB/s) | 0.075-0.075 s | 0 B | N/A | N/A |
| zarlib | Yes | cold | 23.6 MiB | 0.60-0.60 s (95.7-95.7 MiB/s) | 0.66-0.66 s (87.9-87.9 MiB/s) | 0.245-0.245 s | 0 B | 16 % / 0.25 GiB | 33 % / 0.17 GiB |
| zip | No | cold | 60.9 MiB | 3.31-3.31 s (17.5-17.5 MiB/s) | 1.24-1.24 s (46.6-46.6 MiB/s) | 0.015-0.015 s | 0 B | 12 % / 0.01 GiB | 14 % / 0.00 GiB |
| zip | Yes | cold | 61.3 MiB | 3.64-3.64 s (15.9-15.9 MiB/s) | 1.85-1.85 s (31.2-31.2 MiB/s) | 0.028-0.028 s | 0 B | 14 % / 0.01 GiB | 13 % / 0.00 GiB |
| 7z | No | cold | 22.0 MiB | 7.38-7.38 s (7.8-7.8 MiB/s) | 1.53-1.53 s (37.7-37.7 MiB/s) | 0.576-0.576 s | 0 B | 20 % / 0.26 GiB | 14 % / 0.07 GiB |
| 7z | Yes | cold | 22.0 MiB | 7.70-7.70 s (7.5-7.5 MiB/s) | 1.57-1.57 s (36.9-36.9 MiB/s) | 0.644-0.644 s | 0 B | 23 % / 0.26 GiB | 14 % / 0.07 GiB |
| tar | No | cold | 69.2 MiB | 1.55-1.55 s (37.4-37.4 MiB/s) | 0.64-0.64 s (90.6-90.6 MiB/s) | 0.052-0.052 s | 0 B | 14 % / 0.00 GiB | 19 % / 0.00 GiB |
| tar | Yes | cold | 69.2 MiB | 2.04-2.04 s (28.4-28.4 MiB/s) | 1.01-1.01 s (57.1-57.1 MiB/s) | 0.429-0.429 s | 0 B | 11 % / 0.00 GiB | 17 % / 0.00 GiB |
| tar.gz | No | cold | 55.1 MiB | 2.18-2.18 s (26.5-26.5 MiB/s) | 0.68-0.68 s (84.8-84.8 MiB/s) | 0.265-0.265 s | 0 B | 13 % / 0.01 GiB | 16 % / 0.01 GiB |
| tar.gz | Yes | cold | 55.1 MiB | 2.52-2.52 s (22.9-22.9 MiB/s) | 1.00-1.00 s (57.6-57.6 MiB/s) | 0.589-0.589 s | 0 B | 14 % / 0.01 GiB | 14 % / 0.01 GiB |



"Extract 3 files" is the time to extract only `duplicates/128x128/actions/address-book-new.png`, `duplicates/128x128/places/folder.png`, `icons/128x128/actions/address-book-new.png`
from the archive (for encrypted tar/tar.gz this includes decrypting the archive). "Temp space"
is the peak disk usage of the extraction output and the runner's temporary
directory during that extraction minus the size of the extracted files, sampled
every 5 ms (the maximum over all runs). Temporary files outside these
directories (e.g. in the system temp directory) are not captured.

Throughput uses the uncompressed regular-file size. Each extraction was run into
a freshly emptied `testresults/extracted/` directory, then checked against the source tree
for matching regular-file paths and sizes. During its 4 extraction run(s), `zarlib` renamed 0 path(s) total (0 per run) due to case-folded collisions; generated suffixes are normalized only for comparison. The results
directory was emptied again after each check. Symlink entries are excluded
from verification. `zarlib` stores links but does not restore them by default;
on POSIX, ZIP and tar restore links, and 7z may skip unsafe relative links
during extraction, as noted above. Windows datasets are extracted without links.

CPU utilisation and RAM consumption were sampled at 1-second intervals during
each compression and extraction operation using `psutil`. CPU is system-wide;
RAM is the summed resident set size (RSS) of the archiver process and its
children, excluding the runner and unrelated processes. Shared memory may be
counted more than once. Samples are taken only while a benchmark process is
running; short operations may have no samples and are shown as N/A. The table
shows the average CPU % and RAM GiB across available samples for each phase.
Runtime values show
the minimum and maximum measured time for each phase. The charts plot full
extraction times and the times to extract the three selected files separately.
The time-series charts plot CPU and RAM on separate axes for compression and
extraction, with one line per archive format (solid = plain, dashed = encrypted).
The CPU model and operating system are collected from the host. Storage details
describe the volumes holding the source/archive files and extraction output.
On Linux, visible backing block devices are followed through layered storage.
The operating system may not expose physical media; such cases are identified
as unknown or non-rotational/possibly virtual.

## Method

- **Cache state**: `hot` runs read every file of the source tree (and, before
  extraction, the archive) once before the measured operation. `cold` runs drop
  the operating system file cache before every measured operation: `sync` plus
  writing `3` to `/proc/sys/vm/drop_caches` on Linux (root required), or
  `RAMMap.exe -Et` on Windows (elevation required). Cold runs are skipped with
  a warning when the privileges are missing.
- The installed 7-Zip does not support the zstd codec (only forks such as 7-Zip-zstd do); the `7z-zstd` benchmark is skipped.
- `zarlib`: `zarc` release build, default Zstandard compression level 3;
  encrypted runs use AES-256-GCM and the default header-and-data scope.
- `zip`: Info-ZIP recursive DEFLATE at level 6, storing symlinks as links on POSIX.
  Encrypted runs use the implementation's standard ZipCrypto mode
  (legacy/weak encryption).
- `7z-zstd`: 7z format with the Zstandard codec at level 3 (only run when the
  installed 7-Zip supports it, e.g. 7-Zip-zstd); otherwise like `7z`.
- `7z`: 7z format with LZMA2 at level 5. Encrypted runs use AES-256 and
  encrypted headers; symlinks are stored as links. The 7-Zip CLI accepts
  passwords only as a command-line switch; this runner generates a temporary
  random password and never saves it. During extraction, 7-Zip rejects
  relative symlink targets containing parent components; the runner
  accepts only the expected warnings for those source links and still
  verifies every regular file.
- `tar`: GNU tar without compression (a pure archiving baseline). The
  encrypted run times tar plus OpenSSL CMS AES-256-GCM encryption and is
  decrypted before extraction, like `tar.gz`.
- `tar.gz`: GNU tar with gzip's default compression level. Since tar.gz has no
  built-in encryption, the encrypted run times tar/gzip plus OpenSSL CMS
  AES-256-GCM encryption. It is decrypted before extraction. A temporary
  self-signed RSA certificate is used to wrap the CMS content key; the
  temporary private key is deleted when the benchmark exits.
- Compression and extraction are measured twice per hot-cache configuration and once per cold-cache configuration. The report shows the minimum and
  maximum runtime across those runs. If an archiver command fails in any
  repetition, its configuration is marked FAILED and its error is shown above;
  other runs continue. The runner waits 3 seconds between
  benchmark runs; this delay is not included in the measured operation times.
  Build time, source download/extraction, and post-extraction verification are
  also excluded from the measured operation times.

## Tool versions

- `zarlib`: `0.20.0`
- `cargo`: `cargo 1.100.1 (3acc79c0c 2026-11-05)`
- `tar`: `tar (GNU tar) 1.35`
- `openssl`: `OpenSSL 3.5.5 27 Jan 2026 (Library: OpenSSL 3.5.5 27 Jan 2026)`
- `7z`: `7-Zip 26.00 (x64) : Copyright (c) 1999-2026 Igor Pavlov : 2026-02-12`
- `gzip`: `gzip 1.14`
- `zip`: `This is Zip 3.0 (July 5th 2008), by Info-ZIP.`
- `unzip`: `UnZip 6.00 of 20 April 2009, by Debian. Original by Info-ZIP.`
- `zarc`: `zarc 0.20.0 (mimalloc)`

The generated archives and temporary key material are removed after the run.
The source ZAR archives remain in `testdata/`; extracted source trees remain in
`testresults/datasets/`.
