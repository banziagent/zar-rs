# duplicates Archive Benchmark

Run date: 2026-12-07T13:49:34+01:00
- Operating system: Linux-5.15.0-198-generic-x86_64-with-glibc2.35
- CPU: Intel(R) Core(TM) i7-10700 CPU @ 2.90GHz (x86_64, 16 logical cores)
- Benchmark storage (Source and archives): SSD / non-rotational (may be virtual); model: Samsung SSD 990 PRO 1TB; device: nvme0n1
- Benchmark storage (Extraction output): SSD / non-rotational (may be virtual); model: Samsung SSD 990 PRO 1TB; device: nvme0n1

![Host OS, CPU and storage information, archive size, compression time, full and three-file extraction times, and separate CPU and RAM charts](./benchmark-charts-linux-x86_64-core-i7-duplicates.svg)

## Results

Source: [`duplicates.zar`](../../../testdata/duplicates.zar)
Dataset: duplicate icon tree from a ZAR archive
Uncompressed source size: 57.9 MiB
Regular files verified: 15,383
Symbolic links excluded from path/size verification: 0

| Format | Encryption | Cache | Archive size | Compression (min-max) | Extraction (min-max) | Extract 3 files (min-max) | Temp space (3 files) | CPU / RAM (compress) | CPU / RAM (extract) |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| zarlib | No | hot | 23.6 MiB | 0.15-0.16 s (356.2-393.1 MiB/s) | 0.21-0.21 s (270.9-277.7 MiB/s) | 0.030-0.043 s | 0 B | N/A | N/A |
| zarlib | Yes | hot | 23.6 MiB | 0.22-0.22 s (258.9-259.9 MiB/s) | 0.30-0.34 s (168.0-192.8 MiB/s) | 0.118-0.142 s | 0 B | N/A | N/A |
| zip | No | hot | 60.9 MiB | 1.38-1.45 s (40.0-41.8 MiB/s) | 0.58-0.60 s (96.3-100.5 MiB/s) | 0.003-0.004 s | 0 B | 14 % / 0.01 GiB | 18 % / 0.00 GiB |
| zip | Yes | hot | 61.3 MiB | 1.49-1.54 s (37.5-38.8 MiB/s) | 1.05-1.07 s (54.1-55.3 MiB/s) | 0.008-0.008 s | 0 B | 14 % / 0.01 GiB | 14 % / 0.00 GiB |
| 7z | No | hot | 43.1 MiB | 5.21-5.36 s (10.8-11.1 MiB/s) | 2.89-2.90 s (20.0-20.1 MiB/s) | 0.837-0.876 s | 0 B | 13 % / 0.14 GiB | 9 % / 0.02 GiB |
| 7z | Yes | hot | 43.1 MiB | 5.35-5.36 s (10.8-10.8 MiB/s) | 2.99-3.00 s (19.3-19.4 MiB/s) | 0.965-0.992 s | 0 B | 14 % / 0.14 GiB | 9 % / 0.02 GiB |
| tar | No | hot | 69.2 MiB | 0.11-0.14 s (421.2-515.4 MiB/s) | 0.23-0.24 s (245.0-249.9 MiB/s) | 0.018-0.018 s | 0 B | N/A | N/A |
| tar | Yes | hot | 69.2 MiB | 0.31-0.35 s (166.2-184.3 MiB/s) | 0.40-0.42 s (136.6-144.3 MiB/s) | 0.209-0.218 s | 0 B | N/A | N/A |
| tar.gz | No | hot | 55.0 MiB | 1.47-1.48 s (39.1-39.3 MiB/s) | 0.37-0.37 s (156.1-156.3 MiB/s) | 0.333-0.335 s | 0 B | 8 % / 0.01 GiB | N/A |
| tar.gz | Yes | hot | 55.0 MiB | 1.65-1.65 s (35.0-35.1 MiB/s) | 0.51-0.55 s (105.3-112.7 MiB/s) | 0.493-0.495 s | 0 B | 9 % / 0.02 GiB | 13 % / 0.00 GiB |
| zarlib | No | cold | 23.6 MiB | 0.20-0.20 s (288.7-288.7 MiB/s) | 0.22-0.22 s (263.2-263.2 MiB/s) | 0.049-0.049 s | 0 B | N/A | N/A |
| zarlib | Yes | cold | 23.6 MiB | 0.28-0.28 s (204.4-204.4 MiB/s) | 0.36-0.36 s (159.5-159.5 MiB/s) | 0.135-0.135 s | 0 B | N/A | N/A |
| zip | No | cold | 60.9 MiB | 2.17-2.17 s (26.6-26.6 MiB/s) | 0.62-0.62 s (93.7-93.7 MiB/s) | 0.009-0.009 s | 0 B | 9 % / 0.01 GiB | 8 % / 0.00 GiB |
| zip | Yes | cold | 61.3 MiB | 2.36-2.36 s (24.5-24.5 MiB/s) | 1.06-1.06 s (54.5-54.5 MiB/s) | 0.015-0.015 s | 0 B | 7 % / 0.01 GiB | 8 % / 0.00 GiB |
| 7z | No | cold | 43.1 MiB | 5.44-5.44 s (10.6-10.6 MiB/s) | 2.92-2.92 s (19.8-19.8 MiB/s) | 0.886-0.886 s | 0 B | 14 % / 0.14 GiB | 8 % / 0.02 GiB |
| 7z | Yes | cold | 43.1 MiB | 6.00-6.00 s (9.6-9.6 MiB/s) | 3.17-3.17 s (18.3-18.3 MiB/s) | 0.998-0.998 s | 0 B | 19 % / 0.15 GiB | 15 % / 0.02 GiB |
| tar | No | cold | 69.2 MiB | 0.99-0.99 s (58.7-58.7 MiB/s) | 0.27-0.27 s (211.0-211.0 MiB/s) | 0.056-0.056 s | 0 B | 6 % / 0.00 GiB | N/A |
| tar | Yes | cold | 69.2 MiB | 1.23-1.23 s (46.9-46.9 MiB/s) | 0.46-0.46 s (125.6-125.6 MiB/s) | 0.231-0.231 s | 0 B | 5 % / 0.01 GiB | N/A |
| tar.gz | No | cold | 55.0 MiB | 1.71-1.71 s (33.8-33.8 MiB/s) | 0.41-0.41 s (142.2-142.2 MiB/s) | 0.365-0.365 s | 0 B | 7 % / 0.01 GiB | N/A |
| tar.gz | Yes | cold | 55.0 MiB | 1.87-1.87 s (31.0-31.0 MiB/s) | 0.56-0.56 s (103.4-103.4 MiB/s) | 0.521-0.521 s | 0 B | 8 % / 0.01 GiB | 9 % / 0.00 GiB |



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
- `tar`: `tar (GNU tar) 1.34`
- `openssl`: `OpenSSL 3.0.2 15 Mar 2022 (Library: OpenSSL 3.0.2 15 Mar 2022)`
- `7z`: `7-Zip [64] 16.02 : Copyright (c) 1999-2016 Igor Pavlov : 2016-05-21`
- `gzip`: `gzip 1.10`
- `zip`: `This is Zip 3.0 (July 5th 2008), by Info-ZIP.`
- `unzip`: `UnZip 6.00 of 20 April 2009, by Debian. Original by Info-ZIP.`
- `zarc`: `zarc 0.20.0 (mimalloc)`

The generated archives and temporary key material are removed after the run.
The source ZAR archives remain in `testdata/`; extracted source trees remain in
`testresults/datasets/`.
