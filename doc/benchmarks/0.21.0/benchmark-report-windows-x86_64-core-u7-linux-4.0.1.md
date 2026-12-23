# linux-4.0.1 Archive Benchmark

Run date: 2026-12-07T14:49:12+01:00
- Operating system: Windows-11-10.0.26200-SP0
- CPU: Intel(R) Core(TM) Ultra 7 265HX (AMD64, 20 logical cores)
- Benchmark storage (Source and archives): SSD (NVMe); model: SAMSUNG MZVL21T0HCLR-00BH1; device: disk 0 (NVMe)
- Benchmark storage (Extraction output): SSD (NVMe); model: SAMSUNG MZVL21T0HCLR-00BH1; device: disk 0 (NVMe)

![Host OS, CPU and storage information, archive size, compression time, full and three-file extraction times, and separate CPU and RAM charts](./benchmark-charts-windows-x86_64-core-u7-linux-4.0.1.svg)

## Results

Source: [`linux-4.0.1.zar`](../../../testdata/linux-4.0.1.zar)
Dataset: Linux 4.0.1 source tree from a ZAR archive
Uncompressed source size: 525.1 MiB
Regular files verified: 48,945
Symbolic links excluded from path/size verification: 0

| Format | Encryption | Cache | Archive size | Compression (min-max) | Extraction (min-max) | Extract 3 files (min-max) | Temp space (3 files) | CPU / RAM (compress) | CPU / RAM (extract) |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| zarlib | No | hot | 115.3 MiB | 4.46-4.59 s (114.4-117.8 MiB/s) | 7.43-7.48 s (70.2-70.7 MiB/s) | 0.165-0.168 s | 0 B | 22 % / 0.17 GiB | 48 % / 0.28 GiB |
| zarlib | Yes | hot | 115.2 MiB | 4.64-4.74 s (110.9-113.2 MiB/s) | 7.33-7.50 s (70.0-71.7 MiB/s) | 0.236-0.238 s | 0 B | 12 % / 0.19 GiB | 44 % / 0.29 GiB |
| zip | No | hot | 154.0 MiB | 21.84-21.91 s (24.0-24.0 MiB/s) | 45.58-47.03 s (11.2-11.5 MiB/s) | 0.076-0.079 s | 0 B | 13 % / 0.06 GiB | 18 % / 0.02 GiB |
| zip | Yes | hot | 155.3 MiB | 21.40-23.12 s (22.7-24.5 MiB/s) | 45.90-46.19 s (11.4-11.4 MiB/s) | 0.071-0.081 s | 0 B | 12 % / 0.06 GiB | 16 % / 0.02 GiB |
| 7z | No | hot | 80.3 MiB | 42.04-42.26 s (12.4-12.5 MiB/s) | 35.18-36.24 s (14.5-14.9 MiB/s) | 0.729-0.754 s | 0 B | 28 % / 1.73 GiB | 18 % / 0.57 GiB |
| 7z | Yes | hot | 80.3 MiB | 44.03-44.74 s (11.7-11.9 MiB/s) | 35.99-36.89 s (14.2-14.6 MiB/s) | 0.761-0.815 s | 0 B | 29 % / 1.75 GiB | 18 % / 0.57 GiB |
| tar | No | hot | 562.7 MiB | 3.29-3.30 s (159.2-159.7 MiB/s) | 16.75-17.59 s (29.8-31.3 MiB/s) | 0.179-0.187 s | 0 B | 11 % / 0.01 GiB | 22 % / 0.01 GiB |
| tar | Yes | hot | 562.7 MiB | 5.19-5.34 s (98.4-101.1 MiB/s) | 18.96-19.57 s (26.8-27.7 MiB/s) | 2.763-2.990 s | 0 B | 10 % / 0.33 GiB | 20 % / 0.12 GiB |
| tar.gz | No | hot | 119.4 MiB | 12.38-14.17 s (37.0-42.4 MiB/s) | 17.18-17.94 s (29.3-30.6 MiB/s) | 0.685-0.701 s | 0 B | 12 % / 0.01 GiB | 21 % / 0.01 GiB |
| tar.gz | Yes | hot | 119.4 MiB | 13.05-15.54 s (33.8-40.2 MiB/s) | 18.69-22.14 s (23.7-28.1 MiB/s) | 1.316-1.324 s | 0 B | 10 % / 0.01 GiB | 22 % / 0.02 GiB |
| zarlib | No | cold | 115.5 MiB | 7.17-7.17 s (73.3-73.3 MiB/s) | 7.82-7.82 s (67.1-67.1 MiB/s) | 0.174-0.174 s | 0 B | 24 % / 0.11 GiB | 44 % / 0.28 GiB |
| zarlib | Yes | cold | 115.3 MiB | 7.62-7.62 s (68.9-68.9 MiB/s) | 8.02-8.02 s (65.5-65.5 MiB/s) | 0.254-0.254 s | 0 B | 27 % / 0.16 GiB | 41 % / 0.31 GiB |
| zip | No | cold | 154.0 MiB | 43.13-43.13 s (12.2-12.2 MiB/s) | 52.44-52.44 s (10.0-10.0 MiB/s) | 0.092-0.092 s | 0 B | 10 % / 0.06 GiB | 15 % / 0.02 GiB |
| zip | Yes | cold | 155.3 MiB | 44.42-44.42 s (11.8-11.8 MiB/s) | 53.93-53.93 s (9.7-9.7 MiB/s) | 0.096-0.096 s | 0 B | 13 % / 0.06 GiB | 15 % / 0.02 GiB |
| 7z | No | cold | 80.3 MiB | 69.81-69.81 s (7.5-7.5 MiB/s) | 39.93-39.93 s (13.2-13.2 MiB/s) | 0.791-0.791 s | 0 B | 24 % / 1.49 GiB | 17 % / 0.57 GiB |
| 7z | Yes | cold | 80.3 MiB | 58.06-58.06 s (9.0-9.0 MiB/s) | 37.86-37.86 s (13.9-13.9 MiB/s) | 0.810-0.810 s | 0 B | 23 % / 1.40 GiB | 19 % / 0.57 GiB |
| tar | No | cold | 562.7 MiB | 20.71-20.71 s (25.4-25.4 MiB/s) | 18.59-18.59 s (28.2-28.2 MiB/s) | 0.888-0.888 s | 0 B | 8 % / 0.01 GiB | 21 % / 0.01 GiB |
| tar | Yes | cold | 562.7 MiB | 21.66-21.66 s (24.2-24.2 MiB/s) | 21.75-21.75 s (24.1-24.1 MiB/s) | 2.942-2.942 s | 0 B | 7 % / 0.08 GiB | 21 % / 0.12 GiB |
| tar.gz | No | cold | 119.4 MiB | 29.63-29.63 s (17.7-17.7 MiB/s) | 19.30-19.30 s (27.2-27.2 MiB/s) | 0.723-0.723 s | 0 B | 8 % / 0.01 GiB | 20 % / 0.01 GiB |
| tar.gz | Yes | cold | 119.4 MiB | 29.99-29.99 s (17.5-17.5 MiB/s) | 19.46-19.46 s (27.0-27.0 MiB/s) | 1.322-1.322 s | 0 B | 8 % / 0.01 GiB | 20 % / 0.02 GiB |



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
- On this platform `zip`/`unzip` receive the password with `-P` instead of an interactive prompt.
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
- `tar`: `bsdtar 3.8.9 - libarchive 3.8.9 zlib/1.2.13.1-motley liblzma/5.8.3 bz2lib/1.0.8 libzstd/1.5.7 cng/2.0 libb2/bundled`
- `openssl`: `OpenSSL 4.1.0 23 Oct 2026 (Library: OpenSSL 4.1.0 23 Oct 2026)`
- `7z`: `7-Zip 26.03 (x64) : Copyright (c) 1999-2026 Igor Pavlov : 2026-09-03`
- `zip`: `This is Zip 3.0 (July 5th 2008), by Info-ZIP.`
- `unzip`: `UnZip 6.00 of 20 April 2009, by Info-ZIP.  Maintained by C. Spieler.  Send`
- `zarc`: `zarc 0.20.0 (mimalloc)`

The generated archives and temporary key material are removed after the run.
The source ZAR archives remain in `testdata/`; extracted source trees remain in
`testresults/datasets/`.
