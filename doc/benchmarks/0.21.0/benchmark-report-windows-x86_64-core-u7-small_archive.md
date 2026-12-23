# small_archive Archive Benchmark

Run date: 2026-12-07T14:00:03+01:00
- Operating system: Windows-11-10.0.26200-SP0
- CPU: Intel(R) Core(TM) Ultra 7 265HX (AMD64, 20 logical cores)
- Benchmark storage (Source and archives): SSD (NVMe); model: SAMSUNG MZVL21T0HCLR-00BH1; device: disk 0 (NVMe)
- Benchmark storage (Extraction output): SSD (NVMe); model: SAMSUNG MZVL21T0HCLR-00BH1; device: disk 0 (NVMe)

![Host OS, CPU and storage information, archive size, compression time, full and three-file extraction times, and separate CPU and RAM charts](./benchmark-charts-windows-x86_64-core-u7-small_archive.svg)

## Results

Source: [`small_archive.zar`](../../../testdata/small_archive.zar)
Dataset: small Linux source tree from a ZAR archive
Uncompressed source size: 7.7 MiB
Regular files verified: 1,368
Symbolic links excluded from path/size verification: 0

| Format | Encryption | Cache | Archive size | Compression (min-max) | Extraction (min-max) | Extract 3 files (min-max) | Temp space (3 files) | CPU / RAM (compress) | CPU / RAM (extract) |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| zarlib | No | hot | 1.9 MiB | 0.17-0.19 s (41.3-44.8 MiB/s) | 0.54-0.54 s (14.3-14.4 MiB/s) | 0.067-0.068 s | 0 B | N/A | 0 % / 0.03 GiB |
| zarlib | Yes | hot | 1.9 MiB | 0.25-0.28 s (28.0-30.6 MiB/s) | 0.64-0.66 s (11.7-12.0 MiB/s) | 0.137-0.139 s | 0 B | N/A | 0 % / 0.09 GiB |
| zip | No | hot | 2.7 MiB | 0.57-0.61 s (12.7-13.6 MiB/s) | 1.59-1.62 s (4.8-4.8 MiB/s) | 0.056-0.063 s | 0 B | 0 % / 0.02 GiB | 20 % / 0.02 GiB |
| zip | Yes | hot | 2.8 MiB | 0.60-0.60 s (12.8-12.8 MiB/s) | 1.59-1.69 s (4.5-4.8 MiB/s) | 0.056-0.059 s | 0 B | 0 % / 0.02 GiB | 16 % / 0.02 GiB |
| 7z | No | hot | 1.5 MiB | 1.12-1.20 s (6.4-6.9 MiB/s) | 1.33-1.36 s (5.7-5.8 MiB/s) | 0.026-0.028 s | 0 B | 8 % / 0.08 GiB | 16 % / 0.02 GiB |
| 7z | Yes | hot | 1.5 MiB | 1.06-1.07 s (7.2-7.3 MiB/s) | 1.28-1.31 s (5.9-6.0 MiB/s) | 0.033-0.039 s | 0 B | 8 % / 0.04 GiB | 15 % / 0.02 GiB |
| tar | No | hot | 8.8 MiB | 0.11-0.13 s (61.2-70.7 MiB/s) | 0.63-0.64 s (12.0-12.2 MiB/s) | 0.020-0.028 s | 0 B | N/A | 0 % / 0.01 GiB |
| tar | Yes | hot | 8.8 MiB | 0.14-0.16 s (47.3-53.3 MiB/s) | 0.69-0.74 s (10.4-11.1 MiB/s) | 0.078-0.078 s | 0 B | N/A | 0 % / 0.01 GiB |
| tar.gz | No | hot | 2.0 MiB | 0.27-0.28 s (27.6-28.8 MiB/s) | 0.64-0.67 s (11.5-12.1 MiB/s) | 0.030-0.030 s | 0 B | N/A | 0 % / 0.01 GiB |
| tar.gz | Yes | hot | 2.0 MiB | 0.28-0.30 s (26.0-27.2 MiB/s) | 0.66-0.69 s (11.1-11.7 MiB/s) | 0.052-0.059 s | 0 B | N/A | 0 % / 0.01 GiB |
| zarlib | No | cold | 1.9 MiB | 0.22-0.22 s (35.1-35.1 MiB/s) | 0.60-0.60 s (12.8-12.8 MiB/s) | 0.063-0.063 s | 0 B | N/A | 0 % / 0.03 GiB |
| zarlib | Yes | cold | 1.9 MiB | 0.28-0.28 s (27.4-27.4 MiB/s) | 0.63-0.63 s (12.3-12.3 MiB/s) | 0.139-0.139 s | 0 B | N/A | 0 % / 0.08 GiB |
| zip | No | cold | 2.7 MiB | 0.65-0.65 s (11.9-11.9 MiB/s) | 1.59-1.59 s (4.9-4.9 MiB/s) | 0.072-0.072 s | 0 B | 0 % / 0.02 GiB | 14 % / 0.02 GiB |
| zip | Yes | cold | 2.8 MiB | 0.63-0.63 s (12.3-12.3 MiB/s) | 1.59-1.59 s (4.9-4.9 MiB/s) | 0.062-0.062 s | 0 B | 0 % / 0.02 GiB | 14 % / 0.02 GiB |
| 7z | No | cold | 1.5 MiB | 1.10-1.10 s (7.0-7.0 MiB/s) | 1.27-1.27 s (6.1-6.1 MiB/s) | 0.057-0.057 s | 0 B | 9 % / 0.08 GiB | 16 % / 0.02 GiB |
| 7z | Yes | cold | 1.5 MiB | 1.19-1.19 s (6.5-6.5 MiB/s) | 1.35-1.35 s (5.7-5.7 MiB/s) | 0.065-0.065 s | 0 B | 14 % / 0.08 GiB | 16 % / 0.02 GiB |
| tar | No | cold | 8.8 MiB | 0.24-0.24 s (32.0-32.0 MiB/s) | 0.61-0.61 s (12.6-12.6 MiB/s) | 0.021-0.021 s | 0 B | N/A | 0 % / 0.01 GiB |
| tar | Yes | cold | 8.8 MiB | 0.31-0.31 s (24.6-24.6 MiB/s) | 0.70-0.70 s (10.9-10.9 MiB/s) | 0.083-0.083 s | 0 B | N/A | 0 % / 0.01 GiB |
| tar.gz | No | cold | 2.0 MiB | 0.44-0.44 s (17.4-17.4 MiB/s) | 0.66-0.66 s (11.8-11.8 MiB/s) | 0.031-0.031 s | 0 B | N/A | 0 % / 0.01 GiB |
| tar.gz | Yes | cold | 2.0 MiB | 0.47-0.47 s (16.3-16.3 MiB/s) | 0.68-0.68 s (11.3-11.3 MiB/s) | 0.064-0.064 s | 0 B | N/A | 0 % / 0.01 GiB |



"Extract 3 files" is the time to extract only `COPYING`, `Makefile`, `init/main.c`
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
