# linux-4.0.1 Archive Benchmark

Run date: 2026-12-07T18:19:12+00:00
- Operating system: Linux-7.0.0-1020-azure-aarch64-with-glibc2.39
- CPU: Not reported by operating system (aarch64, 4 logical cores)
- Benchmark storage (Source and archives): SSD / non-rotational (may be virtual); model: MSFT NVMe Accelerator v1.0; device: nvme0n1
- Benchmark storage (Extraction output): SSD / non-rotational (may be virtual); model: MSFT NVMe Accelerator v1.0; device: nvme0n1

![Host OS, CPU and storage information, archive size, compression time, full and three-file extraction times, and separate CPU and RAM charts](./benchmark-charts-linux-arm64-gh-linux-4.0.1.svg)

## Results

Source: [`linux-4.0.1.zar`](../../../testdata/linux-4.0.1.zar)
Dataset: Linux 4.0.1 source tree from a ZAR archive
Uncompressed source size: 525.1 MiB
Regular files verified: 48,945
Symbolic links excluded from path/size verification: 0

| Format | Encryption | Cache | Archive size | Compression (min-max) | Extraction (min-max) | Extract 3 files (min-max) | Temp space (3 files) | CPU / RAM (compress) | CPU / RAM (extract) |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| zarlib | No | hot | 114.6 MiB | 0.72-0.78 s (675.4-729.4 MiB/s) | 0.96-1.30 s (404.8-545.2 MiB/s) | 0.075-0.076 s | 0 B | 0 % / 0.42 GiB | 51 % / 0.21 GiB |
| zarlib | Yes | hot | 114.6 MiB | 0.81-0.84 s (624.5-646.5 MiB/s) | 1.12-1.13 s (465.0-470.7 MiB/s) | 0.170-0.170 s | 0 B | 0 % / 0.38 GiB | 67 % / 0.19 GiB |
| zip | No | hot | 150.3 MiB | 10.78-10.78 s (48.7-48.7 MiB/s) | 3.90-3.92 s (133.8-134.7 MiB/s) | 0.007-0.008 s | 0 B | 25 % / 0.02 GiB | 25 % / 0.00 GiB |
| zip | Yes | hot | 151.6 MiB | 11.71-11.72 s (44.8-44.9 MiB/s) | 5.34-5.35 s (98.2-98.3 MiB/s) | 0.013-0.014 s | 0 B | 29 % / 0.02 GiB | 25 % / 0.00 GiB |
| 7z | No | hot | 81.2 MiB | 59.72-60.98 s (8.6-8.8 MiB/s) | 1.67-1.72 s (306.0-314.8 MiB/s) | 0.867-0.867 s | 0 B | 61 % / 0.48 GiB | 60 % / 0.30 GiB |
| 7z | Yes | hot | 81.2 MiB | 56.63-56.91 s (9.2-9.3 MiB/s) | 1.67-1.68 s (312.7-313.7 MiB/s) | 0.896-0.913 s | 0 B | 63 % / 0.48 GiB | 61 % / 0.30 GiB |
| tar | No | hot | 562.7 MiB | 0.43-0.44 s (1192.6-1207.9 MiB/s) | 0.68-0.73 s (714.7-774.3 MiB/s) | 0.057-0.060 s | 0 B | N/A | 54 % / 0.00 GiB |
| tar | Yes | hot | 562.7 MiB | 1.82-4.42 s (118.7-288.8 MiB/s) | 1.86-3.95 s (132.9-282.6 MiB/s) | 3.220-3.438 s | 0 B | 20 % / 0.21 GiB | 14 % / 0.31 GiB |
| tar.gz | No | hot | 122.2 MiB | 12.15-12.15 s (43.2-43.2 MiB/s) | 2.50-2.52 s (208.3-210.2 MiB/s) | 2.456-2.461 s | 0 B | 26 % / 0.01 GiB | 32 % / 0.00 GiB |
| tar.gz | Yes | hot | 122.2 MiB | 12.50-12.62 s (41.6-42.0 MiB/s) | 2.72-3.09 s (170.0-192.7 MiB/s) | 3.026-3.046 s | 0 B | 27 % / 0.01 GiB | 30 % / 0.00 GiB |



"Extract 3 files" is the time to extract only `fs/btrfs/check-integrity.c`, `lib/xz/xz_dec_test.c`, `tools/perf/util/build-id.h`
from the archive (for encrypted tar/tar.gz this includes decrypting the archive). "Temp space"
is the peak disk usage of the extraction output and the runner's temporary
directory during that extraction minus the size of the extracted files, sampled
every 5 ms (the maximum over all runs). Temporary files outside these
directories (e.g. in the system temp directory) are not captured.

Throughput uses the uncompressed regular-file size. Each extraction was run into
a freshly emptied `testresults/extracted/` directory, then checked against the source tree
for matching regular-file paths and sizes. During its 2 extraction run(s), `zarlib` renamed 0 path(s) total (0 per run) due to case-folded collisions; generated suffixes are normalized only for comparison. The results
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
- `openssl`: `OpenSSL 3.0.13 30 Jan 2024 (Library: OpenSSL 3.0.13 30 Jan 2024)`
- `7z`: `7-Zip 23.01 (arm64) : Copyright (c) 1999-2023 Igor Pavlov : 2023-06-20`
- `gzip`: `gzip 1.12`
- `zip`: `This is Zip 3.0 (July 5th 2008), by Info-ZIP.`
- `unzip`: `UnZip 6.00 of 20 April 2009, by Debian. Original by Info-ZIP.`
- `zarc`: `zarc 0.20.0 (mimalloc)`

The generated archives and temporary key material are removed after the run.
The source ZAR archives remain in `testdata/`; extracted source trees remain in
`testresults/datasets/`.
