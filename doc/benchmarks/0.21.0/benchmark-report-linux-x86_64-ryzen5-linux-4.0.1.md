# linux-4.0.1 Archive Benchmark

Run date: 2026-12-07T14:40:23+01:00
- Operating system: Linux-7.2.15-070215-generic-x86_64-with-glibc2.43
- CPU: AMD Ryzen 5 2400G with Radeon Vega Graphics (x86_64, 8 logical cores)
- Benchmark storage (Source and archives): SSD / non-rotational (may be virtual); model: Samsung SSD 980 1TB; device: nvme1n1
- Benchmark storage (Extraction output): SSD / non-rotational (may be virtual); model: Samsung SSD 980 1TB; device: nvme1n1

![Host OS, CPU and storage information, archive size, compression time, full and three-file extraction times, and separate CPU and RAM charts](./benchmark-charts-linux-x86_64-ryzen5-linux-4.0.1.svg)

## Results

Source: [`linux-4.0.1.zar`](../../../testdata/linux-4.0.1.zar)
Dataset: Linux 4.0.1 source tree from a ZAR archive
Uncompressed source size: 525.1 MiB
Regular files verified: 48,945
Symbolic links excluded from path/size verification: 0

| Format | Encryption | Cache | Archive size | Compression (min-max) | Extraction (min-max) | Extract 3 files (min-max) | Temp space (3 files) | CPU / RAM (compress) | CPU / RAM (extract) |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| zarlib | No | hot | 115.0 MiB | 2.33-2.33 s (225.0-225.7 MiB/s) | 1.49-1.50 s (351.1-352.8 MiB/s) | 0.171-0.189 s | 0 B | 67 % / 0.39 GiB | 38 % / 0.20 GiB |
| zarlib | Yes | hot | 114.9 MiB | 2.50-2.54 s (206.5-210.2 MiB/s) | 1.83-1.87 s (280.6-287.6 MiB/s) | 0.376-0.381 s | 0 B | 71 % / 0.38 GiB | 45 % / 0.21 GiB |
| zip | No | hot | 150.3 MiB | 15.38-15.39 s (34.1-34.1 MiB/s) | 6.15-6.22 s (84.4-85.4 MiB/s) | 0.022-0.022 s | 0 B | 16 % / 0.03 GiB | 14 % / 0.00 GiB |
| zip | Yes | hot | 151.6 MiB | 16.08-16.09 s (32.6-32.7 MiB/s) | 7.78-7.83 s (67.1-67.5 MiB/s) | 0.042-0.044 s | 0 B | 16 % / 0.03 GiB | 22 % / 0.00 GiB |
| 7z | No | hot | 80.3 MiB | 62.35-62.61 s (8.4-8.4 MiB/s) | 4.10-4.12 s (127.5-128.2 MiB/s) | 1.231-1.241 s | 0 B | 70 % / 1.64 GiB | 24 % / 0.52 GiB |
| 7z | Yes | hot | 80.3 MiB | 62.45-63.56 s (8.3-8.4 MiB/s) | 4.14-4.16 s (126.2-126.9 MiB/s) | 1.339-1.444 s | 0 B | 70 % / 1.64 GiB | 24 % / 0.50 GiB |
| tar | No | hot | 562.7 MiB | 1.05-1.05 s (500.3-501.4 MiB/s) | 2.12-2.12 s (247.3-247.4 MiB/s) | 0.096-0.106 s | 0 B | 32 % / 0.00 GiB | 15 % / 0.00 GiB |
| tar | Yes | hot | 562.7 MiB | 4.34-4.75 s (110.6-120.9 MiB/s) | 4.82-5.13 s (102.4-108.9 MiB/s) | 3.100-3.197 s | 0 B | 18 % / 0.34 GiB | 19 % / 0.29 GiB |
| tar.gz | No | hot | 122.1 MiB | 15.19-15.20 s (34.5-34.6 MiB/s) | 2.37-2.45 s (214.7-221.8 MiB/s) | 1.585-1.593 s | 0 B | 17 % / 0.01 GiB | 23 % / 0.01 GiB |
| tar.gz | Yes | hot | 122.1 MiB | 15.64-15.89 s (33.1-33.6 MiB/s) | 2.95-3.03 s (173.5-177.8 MiB/s) | 2.286-2.317 s | 0 B | 17 % / 0.02 GiB | 20 % / 0.05 GiB |
| zarlib | No | cold | 115.0 MiB | 2.65-2.65 s (197.8-197.8 MiB/s) | 1.50-1.50 s (349.4-349.4 MiB/s) | 0.249-0.249 s | 0 B | 69 % / 0.34 GiB | 35 % / 0.20 GiB |
| zarlib | Yes | cold | 115.1 MiB | 3.03-3.03 s (173.5-173.5 MiB/s) | 2.18-2.18 s (241.2-241.2 MiB/s) | 0.423-0.423 s | 0 B | 68 % / 0.31 GiB | 58 % / 0.20 GiB |
| zip | No | cold | 150.3 MiB | 21.19-21.19 s (24.8-24.8 MiB/s) | 6.32-6.32 s (83.0-83.0 MiB/s) | 0.020-0.020 s | 0 B | 22 % / 0.03 GiB | 17 % / 0.00 GiB |
| zip | Yes | cold | 151.6 MiB | 21.00-21.00 s (25.0-25.0 MiB/s) | 7.79-7.79 s (67.4-67.4 MiB/s) | 0.044-0.044 s | 0 B | 14 % / 0.03 GiB | 15 % / 0.00 GiB |
| 7z | No | cold | 80.3 MiB | 66.23-66.23 s (7.9-7.9 MiB/s) | 4.28-4.28 s (122.8-122.8 MiB/s) | 1.407-1.407 s | 0 B | 67 % / 1.60 GiB | 30 % / 0.50 GiB |
| 7z | Yes | cold | 80.3 MiB | 65.78-65.78 s (8.0-8.0 MiB/s) | 4.28-4.28 s (122.6-122.6 MiB/s) | 1.437-1.437 s | 0 B | 67 % / 1.58 GiB | 22 % / 0.49 GiB |
| tar | No | cold | 562.7 MiB | 6.19-6.19 s (84.8-84.8 MiB/s) | 2.29-2.29 s (228.9-228.9 MiB/s) | 0.356-0.356 s | 0 B | 10 % / 0.00 GiB | 14 % / 0.00 GiB |
| tar | Yes | cold | 562.7 MiB | 9.85-9.85 s (53.3-53.3 MiB/s) | 5.31-5.31 s (98.9-98.9 MiB/s) | 3.149-3.149 s | 0 B | 15 % / 0.16 GiB | 17 % / 0.30 GiB |
| tar.gz | No | cold | 122.1 MiB | 15.46-15.46 s (34.0-34.0 MiB/s) | 2.50-2.50 s (210.2-210.2 MiB/s) | 1.628-1.628 s | 0 B | 17 % / 0.01 GiB | 20 % / 0.01 GiB |
| tar.gz | Yes | cold | 122.1 MiB | 15.97-15.97 s (32.9-32.9 MiB/s) | 3.34-3.34 s (157.3-157.3 MiB/s) | 2.328-2.328 s | 0 B | 17 % / 0.01 GiB | 26 % / 0.04 GiB |



"Extract 3 files" is the time to extract only `fs/btrfs/check-integrity.c`, `lib/xz/xz_dec_test.c`, `tools/perf/util/build-id.h`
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
