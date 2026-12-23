# small_archive Archive Benchmark

Run date: 2026-12-07T18:11:56+00:00
- Operating system: Linux-7.0.0-1020-azure-x86_64-with-glibc2.43
- CPU: AMD EPYC 7763 64-Core Processor (x86_64, 4 logical cores)
- Benchmark storage (Source and archives): HDD / rotational; model: Virtual Disk; device: sda
- Benchmark storage (Extraction output): HDD / rotational; model: Virtual Disk; device: sda

![Host OS, CPU and storage information, archive size, compression time, full and three-file extraction times, and separate CPU and RAM charts](./benchmark-charts-linux-x86_64-gh-small_archive.svg)

## Results

Source: [`small_archive.zar`](../../../testdata/small_archive.zar)
Dataset: small Linux source tree from a ZAR archive
Uncompressed source size: 7.7 MiB
Regular files verified: 1,368
Symbolic links excluded from path/size verification: 0

| Format | Encryption | Cache | Archive size | Compression (min-max) | Extraction (min-max) | Extract 3 files (min-max) | Temp space (3 files) | CPU / RAM (compress) | CPU / RAM (extract) |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| zarlib | No | hot | 1.9 MiB | 0.07-0.07 s (111.5-114.3 MiB/s) | 0.11-0.12 s (67.0-68.0 MiB/s) | 0.019-0.020 s | 0 B | N/A | N/A |
| zarlib | Yes | hot | 1.9 MiB | 0.16-0.16 s (46.9-47.1 MiB/s) | 0.22-0.22 s (35.0-35.5 MiB/s) | 0.123-0.124 s | 0 B | N/A | N/A |
| zip | No | hot | 2.6 MiB | 0.25-0.26 s (30.2-30.2 MiB/s) | 0.13-0.13 s (57.6-58.0 MiB/s) | 0.003-0.003 s | 0 B | N/A | N/A |
| zip | Yes | hot | 2.7 MiB | 0.27-0.27 s (28.6-28.6 MiB/s) | 0.17-0.17 s (46.5-46.7 MiB/s) | 0.007-0.007 s | 0 B | N/A | N/A |
| 7z | No | hot | 1.5 MiB | 1.25-1.33 s (5.8-6.2 MiB/s) | 0.14-0.15 s (50.0-55.8 MiB/s) | 0.013-0.013 s | 0 B | 20 % / 0.08 GiB | N/A |
| 7z | Yes | hot | 1.5 MiB | 1.25-1.26 s (6.1-6.2 MiB/s) | 0.16-0.16 s (47.2-47.4 MiB/s) | 0.038-0.038 s | 0 B | 20 % / 0.08 GiB | N/A |
| tar | No | hot | 8.8 MiB | 0.02-0.02 s (336.3-342.4 MiB/s) | 0.05-0.05 s (156.0-158.5 MiB/s) | 0.004-0.004 s | 0 B | N/A | N/A |
| tar | Yes | hot | 8.8 MiB | 0.06-0.07 s (115.9-121.4 MiB/s) | 0.09-0.09 s (86.4-88.3 MiB/s) | 0.046-0.047 s | 0 B | N/A | N/A |
| tar.gz | No | hot | 2.0 MiB | 0.25-0.25 s (30.6-30.6 MiB/s) | 0.05-0.05 s (141.2-141.3 MiB/s) | 0.030-0.030 s | 0 B | N/A | N/A |
| tar.gz | Yes | hot | 2.0 MiB | 0.26-0.27 s (29.1-29.4 MiB/s) | 0.07-0.07 s (107.9-115.8 MiB/s) | 0.044-0.046 s | 0 B | N/A | N/A |



"Extract 3 files" is the time to extract only `COPYING`, `Makefile`, `init/main.c`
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
- `openssl`: `OpenSSL 3.5.5 27 Jan 2026 (Library: OpenSSL 3.5.5 27 Jan 2026)`
- `7z`: `7-Zip 26.00 (x64) : Copyright (c) 1999-2026 Igor Pavlov : 2026-02-12`
- `gzip`: `gzip 1.14`
- `zip`: `This is Zip 3.0 (July 5th 2008), by Info-ZIP.`
- `unzip`: `UnZip 6.00 of 20 April 2009, by Debian. Original by Info-ZIP.`
- `zarc`: `zarc 0.20.0 (mimalloc)`

The generated archives and temporary key material are removed after the run.
The source ZAR archives remain in `testdata/`; extracted source trees remain in
`testresults/datasets/`.
