# icons Archive Benchmark

Run date: 2026-12-07T14:17:04+01:00
- Operating system: Linux-7.2.15-070215-generic-x86_64-with-glibc2.43
- CPU: AMD Ryzen 5 2400G with Radeon Vega Graphics (x86_64, 8 logical cores)
- Benchmark storage (Source and archives): SSD / non-rotational (may be virtual); model: Samsung SSD 980 1TB; device: nvme1n1
- Benchmark storage (Extraction output): SSD / non-rotational (may be virtual); model: Samsung SSD 980 1TB; device: nvme1n1

![Host OS, CPU and storage information, archive size, compression time, full and three-file extraction times, and separate CPU and RAM charts](./benchmark-charts-linux-x86_64-ryzen5-icons.svg)

## Results

Source: [`icons.zar`](../../../testdata/icons.zar)
Dataset: icon collection from a ZAR archive
Uncompressed source size: 29.5 MiB
Regular files verified: 7,958
Symbolic links excluded from path/size verification: 0

| Format | Encryption | Cache | Archive size | Compression (min-max) | Extraction (min-max) | Extract 3 files (min-max) | Temp space (3 files) | CPU / RAM (compress) | CPU / RAM (extract) |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| zarlib | No | hot | 23.5 MiB | 0.14-0.15 s (196.9-204.3 MiB/s) | 0.22-0.24 s (122.7-133.5 MiB/s) | 0.038-0.038 s | 0 B | N/A | N/A |
| zarlib | Yes | hot | 23.5 MiB | 0.31-0.32 s (91.1-95.3 MiB/s) | 0.42-0.43 s (68.6-69.4 MiB/s) | 0.206-0.210 s | 0 B | N/A | N/A |
| zip | No | hot | 30.9 MiB | 1.03-1.04 s (28.5-28.7 MiB/s) | 0.63-0.65 s (45.1-46.6 MiB/s) | 0.005-0.006 s | 0 B | 11 % / 0.01 GiB | 20 % / 0.00 GiB |
| zip | Yes | hot | 31.1 MiB | 1.21-1.21 s (24.4-24.5 MiB/s) | 0.94-0.95 s (31.0-31.3 MiB/s) | 0.017-0.020 s | 0 B | 20 % / 0.01 GiB | 20 % / 0.00 GiB |
| 7z | No | hot | 21.9 MiB | 2.67-2.82 s (10.5-11.1 MiB/s) | 1.02-1.03 s (28.6-29.0 MiB/s) | 0.218-0.220 s | 0 B | 31 % / 0.20 GiB | 22 % / 0.06 GiB |
| 7z | Yes | hot | 21.9 MiB | 2.66-2.83 s (10.4-11.1 MiB/s) | 1.06-1.07 s (27.6-27.9 MiB/s) | 0.247-0.253 s | 0 B | 31 % / 0.20 GiB | 23 % / 0.06 GiB |
| tar | No | hot | 35.4 MiB | 0.11-0.11 s (276.0-278.4 MiB/s) | 0.32-0.32 s (92.7-92.9 MiB/s) | 0.019-0.020 s | 0 B | N/A | N/A |
| tar | Yes | hot | 35.4 MiB | 0.34-0.39 s (75.0-86.4 MiB/s) | 0.51-0.53 s (55.9-58.1 MiB/s) | 0.234-0.247 s | 0 B | N/A | N/A |
| tar.gz | No | hot | 28.1 MiB | 0.90-0.92 s (32.1-32.8 MiB/s) | 0.33-0.35 s (84.4-90.6 MiB/s) | 0.132-0.132 s | 0 B | 21 % / 0.01 GiB | N/A |
| tar.gz | Yes | hot | 28.1 MiB | 1.10-1.11 s (26.7-26.9 MiB/s) | 0.48-0.51 s (57.7-61.8 MiB/s) | 0.308-0.333 s | 0 B | 16 % / 0.03 GiB | N/A |
| zarlib | No | cold | 23.5 MiB | 0.22-0.22 s (136.5-136.5 MiB/s) | 0.24-0.24 s (124.4-124.4 MiB/s) | 0.051-0.051 s | 0 B | N/A | N/A |
| zarlib | Yes | cold | 23.5 MiB | 0.38-0.38 s (78.1-78.1 MiB/s) | 0.41-0.41 s (71.3-71.3 MiB/s) | 0.223-0.223 s | 0 B | N/A | N/A |
| zip | No | cold | 30.9 MiB | 1.70-1.70 s (17.3-17.3 MiB/s) | 0.65-0.65 s (45.7-45.7 MiB/s) | 0.013-0.013 s | 0 B | 10 % / 0.01 GiB | 15 % / 0.00 GiB |
| zip | Yes | cold | 31.1 MiB | 1.89-1.89 s (15.6-15.6 MiB/s) | 1.04-1.04 s (28.3-28.3 MiB/s) | 0.023-0.023 s | 0 B | 17 % / 0.01 GiB | 24 % / 0.00 GiB |
| 7z | No | cold | 21.9 MiB | 2.65-2.65 s (11.1-11.1 MiB/s) | 1.02-1.02 s (28.9-28.9 MiB/s) | 0.223-0.223 s | 0 B | 25 % / 0.23 GiB | 14 % / 0.06 GiB |
| 7z | Yes | cold | 21.9 MiB | 2.81-2.81 s (10.5-10.5 MiB/s) | 1.19-1.19 s (24.7-24.7 MiB/s) | 0.293-0.293 s | 0 B | 24 % / 0.18 GiB | 28 % / 0.05 GiB |
| tar | No | cold | 35.4 MiB | 0.82-0.82 s (36.0-36.0 MiB/s) | 0.34-0.34 s (85.8-85.8 MiB/s) | 0.032-0.032 s | 0 B | 13 % / 0.00 GiB | N/A |
| tar | Yes | cold | 35.4 MiB | 1.06-1.06 s (27.9-27.9 MiB/s) | 0.53-0.53 s (55.2-55.2 MiB/s) | 0.234-0.234 s | 0 B | 10 % / 0.00 GiB | N/A |
| tar.gz | No | cold | 28.1 MiB | 1.15-1.15 s (25.6-25.6 MiB/s) | 0.36-0.36 s (82.1-82.1 MiB/s) | 0.149-0.149 s | 0 B | 12 % / 0.01 GiB | N/A |
| tar.gz | Yes | cold | 28.1 MiB | 1.33-1.33 s (22.1-22.1 MiB/s) | 0.53-0.53 s (55.7-55.7 MiB/s) | 0.318-0.318 s | 0 B | 14 % / 0.01 GiB | N/A |



"Extract 3 files" is the time to extract only `128x128/actions/address-book-new.png`, `128x128/places/folder.png`, `16x16/actions/address-book-new.png`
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
