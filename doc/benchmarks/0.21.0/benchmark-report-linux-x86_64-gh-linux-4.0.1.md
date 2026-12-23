# linux-4.0.1 Archive Benchmark

Run date: 2026-12-07T18:22:41+00:00
- Operating system: Linux-7.0.0-1020-azure-x86_64-with-glibc2.43
- CPU: AMD EPYC 9V45 96-Core Processor (x86_64, 4 logical cores)
- Benchmark storage (Source and archives): SSD / non-rotational (may be virtual); model: MSFT NVMe Accelerator v1.0; device: nvme0n1
- Benchmark storage (Extraction output): SSD / non-rotational (may be virtual); model: MSFT NVMe Accelerator v1.0; device: nvme0n1

![Host OS, CPU and storage information, archive size, compression time, full and three-file extraction times, and separate CPU and RAM charts](./benchmark-charts-linux-x86_64-gh-linux-4.0.1.svg)

## Results

Source: [`linux-4.0.1.zar`](../../../testdata/linux-4.0.1.zar)
Dataset: Linux 4.0.1 source tree from a ZAR archive
Uncompressed source size: 525.1 MiB
Regular files verified: 48,945
Symbolic links excluded from path/size verification: 0

| Format | Encryption | Cache | Archive size | Compression (min-max) | Extraction (min-max) | Extract 3 files (min-max) | Temp space (3 files) | CPU / RAM (compress) | CPU / RAM (extract) |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| zarlib | No | hot | 114.6 MiB | 1.01-1.04 s (506.0-520.3 MiB/s) | 1.41-2.05 s (256.7-372.9 MiB/s) | 0.073-0.073 s | 0 B | 46 % / 0.23 GiB | 49 % / 0.19 GiB |
| zarlib | Yes | hot | 114.7 MiB | 1.13-1.13 s (464.2-466.6 MiB/s) | 1.60-1.61 s (325.5-329.1 MiB/s) | 0.161-0.168 s | 0 B | 50 % / 0.34 GiB | 61 % / 0.18 GiB |
| zip | No | hot | 150.3 MiB | 10.85-11.11 s (47.2-48.4 MiB/s) | 4.65-5.01 s (104.8-112.9 MiB/s) | 0.006-0.006 s | 0 B | 25 % / 0.02 GiB | 26 % / 0.00 GiB |
| zip | Yes | hot | 151.6 MiB | 11.30-11.34 s (46.3-46.5 MiB/s) | 5.90-6.07 s (86.5-89.0 MiB/s) | 0.015-0.015 s | 0 B | 25 % / 0.03 GiB | 25 % / 0.00 GiB |
| 7z | No | hot | 80.3 MiB | 75.12-83.85 s (6.3-7.0 MiB/s) | 2.99-3.08 s (170.3-175.8 MiB/s) | 0.956-1.059 s | 0 B | 64 % / 0.90 GiB | 45 % / 0.50 GiB |
| 7z | Yes | hot | 80.3 MiB | 80.68-81.19 s (6.5-6.5 MiB/s) | 2.93-3.00 s (174.8-179.1 MiB/s) | 1.037-1.050 s | 0 B | 64 % / 0.90 GiB | 45 % / 0.50 GiB |
| tar | No | hot | 562.7 MiB | 0.73-0.79 s (667.5-719.6 MiB/s) | 1.34-1.42 s (370.3-390.9 MiB/s) | 0.050-0.054 s | 0 B | 48 % / 0.00 GiB | 24 % / 0.00 GiB |
| tar | Yes | hot | 562.7 MiB | 2.52-5.52 s (95.2-208.4 MiB/s) | 3.05-5.49 s (95.6-172.1 MiB/s) | 4.157-4.789 s | 0 B | 20 % / 0.19 GiB | 19 % / 0.12 GiB |
| tar.gz | No | hot | 122.2 MiB | 10.88-11.06 s (47.5-48.2 MiB/s) | 1.64-1.68 s (313.1-320.1 MiB/s) | 1.258-1.302 s | 0 B | 27 % / 0.01 GiB | 38 % / 0.00 GiB |
| tar.gz | Yes | hot | 122.2 MiB | 11.14-11.59 s (45.3-47.1 MiB/s) | 2.03-2.37 s (221.2-258.6 MiB/s) | 2.033-2.054 s | 0 B | 28 % / 0.01 GiB | 34 % / 0.01 GiB |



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
- `openssl`: `OpenSSL 3.5.5 27 Jan 2026 (Library: OpenSSL 3.5.5 27 Jan 2026)`
- `7z`: `7-Zip 26.00 (x64) : Copyright (c) 1999-2026 Igor Pavlov : 2026-02-12`
- `gzip`: `gzip 1.14`
- `zip`: `This is Zip 3.0 (July 5th 2008), by Info-ZIP.`
- `unzip`: `UnZip 6.00 of 20 April 2009, by Debian. Original by Info-ZIP.`
- `zarc`: `zarc 0.20.0 (mimalloc)`

The generated archives and temporary key material are removed after the run.
The source ZAR archives remain in `testdata/`; extracted source trees remain in
`testresults/datasets/`.
