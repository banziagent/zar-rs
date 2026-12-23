# linux-4.0.1 Archive Benchmark

Run date: 2026-12-07T14:00:16+01:00
- Operating system: Linux-5.15.0-198-generic-x86_64-with-glibc2.35
- CPU: Intel(R) Core(TM) i7-10700 CPU @ 2.90GHz (x86_64, 16 logical cores)
- Benchmark storage (Source and archives): SSD / non-rotational (may be virtual); model: Samsung SSD 990 PRO 1TB; device: nvme0n1
- Benchmark storage (Extraction output): SSD / non-rotational (may be virtual); model: Samsung SSD 990 PRO 1TB; device: nvme0n1

![Host OS, CPU and storage information, archive size, compression time, full and three-file extraction times, and separate CPU and RAM charts](./benchmark-charts-linux-x86_64-core-i7-linux-4.0.1.svg)

## Results

Source: [`linux-4.0.1.zar`](../../../testdata/linux-4.0.1.zar)
Dataset: Linux 4.0.1 source tree from a ZAR archive
Uncompressed source size: 525.1 MiB
Regular files verified: 48,945
Symbolic links excluded from path/size verification: 0

| Format | Encryption | Cache | Archive size | Compression (min-max) | Extraction (min-max) | Extract 3 files (min-max) | Temp space (3 files) | CPU / RAM (compress) | CPU / RAM (extract) |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| zarlib | No | hot | 115.2 MiB | 0.96-1.03 s (511.7-545.1 MiB/s) | 0.73-0.80 s (656.1-716.6 MiB/s) | 0.099-0.113 s | 0 B | 5 % / 0.71 GiB | 50 % / 0.35 GiB |
| zarlib | Yes | hot | 115.3 MiB | 1.03-1.05 s (501.7-511.1 MiB/s) | 0.91-0.93 s (564.5-575.7 MiB/s) | 0.192-0.193 s | 0 B | 0 % / 0.65 GiB | 54 % / 0.30 GiB |
| zip | No | hot | 150.3 MiB | 11.19-11.28 s (46.5-46.9 MiB/s) | 3.93-4.25 s (123.6-133.8 MiB/s) | 0.007-0.007 s | 0 B | 9 % / 0.03 GiB | 17 % / 0.00 GiB |
| zip | Yes | hot | 151.6 MiB | 11.65-11.84 s (44.4-45.1 MiB/s) | 5.04-5.17 s (101.5-104.1 MiB/s) | 0.013-0.015 s | 0 B | 9 % / 0.03 GiB | 10 % / 0.00 GiB |
| 7z | No | hot | 81.1 MiB | 25.26-25.38 s (20.7-20.8 MiB/s) | 5.83-5.90 s (89.0-90.1 MiB/s) | 3.499-3.500 s | 0 B | 64 % / 1.52 GiB | 8 % / 0.03 GiB |
| 7z | Yes | hot | 81.1 MiB | 25.42-25.46 s (20.6-20.7 MiB/s) | 5.95-6.05 s (86.8-88.3 MiB/s) | 3.659-3.673 s | 0 B | 65 % / 1.52 GiB | 9 % / 0.03 GiB |
| tar | No | hot | 562.7 MiB | 0.55-0.60 s (876.4-952.7 MiB/s) | 0.93-0.96 s (547.5-566.0 MiB/s) | 0.066-0.067 s | 0 B | 37 % / 0.00 GiB | 13 % / 0.00 GiB |
| tar | Yes | hot | 562.7 MiB | 2.22-2.49 s (210.7-236.0 MiB/s) | 2.20-2.52 s (208.5-238.3 MiB/s) | 1.593-1.598 s | 0 B | 9 % / 0.45 GiB | 9 % / 0.30 GiB |
| tar.gz | No | hot | 122.2 MiB | 12.99-13.05 s (40.2-40.4 MiB/s) | 2.26-2.28 s (230.7-232.3 MiB/s) | 2.230-2.237 s | 0 B | 9 % / 0.01 GiB | 11 % / 0.00 GiB |
| tar.gz | Yes | hot | 122.2 MiB | 13.97-13.98 s (37.5-37.6 MiB/s) | 2.57-2.73 s (192.1-204.3 MiB/s) | 2.592-2.608 s | 0 B | 9 % / 0.01 GiB | 13 % / 0.00 GiB |
| zarlib | No | cold | 115.4 MiB | 1.05-1.05 s (499.0-499.0 MiB/s) | 0.79-0.79 s (667.2-667.2 MiB/s) | 0.129-0.129 s | 0 B | 11 % / 0.66 GiB | 36 % / 0.34 GiB |
| zarlib | Yes | cold | 115.3 MiB | 1.12-1.12 s (466.9-466.9 MiB/s) | 1.00-1.00 s (526.5-526.5 MiB/s) | 0.223-0.223 s | 0 B | 51 % / 0.38 GiB | 18 % / 0.29 GiB |
| zip | No | cold | 150.3 MiB | 15.20-15.20 s (34.5-34.5 MiB/s) | 3.96-3.96 s (132.5-132.5 MiB/s) | 0.014-0.014 s | 0 B | 17 % / 0.03 GiB | 9 % / 0.00 GiB |
| zip | Yes | cold | 151.6 MiB | 14.94-14.94 s (35.2-35.2 MiB/s) | 5.20-5.20 s (101.0-101.0 MiB/s) | 0.020-0.020 s | 0 B | 9 % / 0.03 GiB | 13 % / 0.00 GiB |
| 7z | No | cold | 81.1 MiB | 28.06-28.06 s (18.7-18.7 MiB/s) | 5.94-5.94 s (88.5-88.5 MiB/s) | 3.562-3.562 s | 0 B | 59 % / 1.49 GiB | 8 % / 0.03 GiB |
| 7z | Yes | cold | 81.1 MiB | 28.09-28.09 s (18.7-18.7 MiB/s) | 6.00-6.00 s (87.6-87.6 MiB/s) | 3.625-3.625 s | 0 B | 60 % / 1.49 GiB | 8 % / 0.03 GiB |
| tar | No | cold | 562.7 MiB | 4.07-4.07 s (129.1-129.1 MiB/s) | 1.05-1.05 s (499.1-499.1 MiB/s) | 0.376-0.376 s | 0 B | 10 % / 0.00 GiB | 8 % / 0.00 GiB |
| tar | Yes | cold | 562.7 MiB | 5.86-5.86 s (89.7-89.7 MiB/s) | 2.60-2.60 s (202.0-202.0 MiB/s) | 1.692-1.692 s | 0 B | 5 % / 0.18 GiB | 9 % / 0.25 GiB |
| tar.gz | No | cold | 122.2 MiB | 13.21-13.21 s (39.7-39.7 MiB/s) | 2.34-2.34 s (224.1-224.1 MiB/s) | 2.346-2.346 s | 0 B | 10 % / 0.01 GiB | 10 % / 0.00 GiB |
| tar.gz | Yes | cold | 122.2 MiB | 13.33-13.33 s (39.4-39.4 MiB/s) | 2.81-2.81 s (186.9-186.9 MiB/s) | 2.666-2.666 s | 0 B | 9 % / 0.01 GiB | 18 % / 0.00 GiB |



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
