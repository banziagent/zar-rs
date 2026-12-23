# duplicates Archive Benchmark

Run date: 2026-12-07T14:14:43+01:00
- Operating system: Windows-11-10.0.26200-SP0
- CPU: Intel(R) Core(TM) Ultra 7 265HX (AMD64, 20 logical cores)
- Benchmark storage (Source and archives): SSD (NVMe); model: SAMSUNG MZVL21T0HCLR-00BH1; device: disk 0 (NVMe)
- Benchmark storage (Extraction output): SSD (NVMe); model: SAMSUNG MZVL21T0HCLR-00BH1; device: disk 0 (NVMe)

![Host OS, CPU and storage information, archive size, compression time, full and three-file extraction times, and separate CPU and RAM charts](./benchmark-charts-windows-x86_64-core-u7-duplicates.svg)

## Results

Source: [`duplicates.zar`](../../../testdata/duplicates.zar)
Dataset: duplicate icon tree from a ZAR archive
Uncompressed source size: 57.9 MiB
Regular files verified: 15,383
Symbolic links excluded from path/size verification: 0

| Format | Encryption | Cache | Archive size | Compression (min-max) | Extraction (min-max) | Extract 3 files (min-max) | Temp space (3 files) | CPU / RAM (compress) | CPU / RAM (extract) |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| zarlib | No | hot | 23.6 MiB | 1.37-1.39 s (41.5-42.1 MiB/s) | 2.14-2.29 s (25.3-27.0 MiB/s) | 0.066-0.067 s | 0 B | 10 % / 0.04 GiB | 45 % / 0.12 GiB |
| zarlib | Yes | hot | 23.6 MiB | 1.42-1.54 s (37.6-40.7 MiB/s) | 2.25-2.39 s (24.2-25.7 MiB/s) | 0.150-0.158 s | 0 B | 36 % / 0.09 GiB | 42 % / 0.15 GiB |
| zip | No | hot | 62.0 MiB | 5.22-5.30 s (10.9-11.1 MiB/s) | 16.99-16.99 s (3.4-3.4 MiB/s) | 0.061-0.065 s | 0 B | 13 % / 0.04 GiB | 23 % / 0.02 GiB |
| zip | Yes | hot | 62.4 MiB | 5.33-5.58 s (10.4-10.9 MiB/s) | 14.10-15.34 s (3.8-4.1 MiB/s) | 0.060-0.062 s | 0 B | 13 % / 0.04 GiB | 20 % / 0.02 GiB |
| 7z | No | hot | 22.0 MiB | 4.76-4.92 s (11.8-12.2 MiB/s) | 10.42-11.26 s (5.1-5.6 MiB/s) | 0.397-0.402 s | 0 B | 15 % / 0.27 GiB | 19 % / 0.09 GiB |
| 7z | Yes | hot | 22.0 MiB | 4.71-4.77 s (12.1-12.3 MiB/s) | 11.19-12.26 s (4.7-5.2 MiB/s) | 0.415-0.423 s | 0 B | 15 % / 0.27 GiB | 21 % / 0.09 GiB |
| tar | No | hot | 69.2 MiB | 0.92-0.93 s (62.5-63.2 MiB/s) | 5.08-5.10 s (11.4-11.4 MiB/s) | 0.050-0.051 s | 0 B | 0 % / 0.01 GiB | 23 % / 0.01 GiB |
| tar | Yes | hot | 69.2 MiB | 1.22-1.27 s (45.4-47.3 MiB/s) | 5.28-5.38 s (10.7-11.0 MiB/s) | 0.395-0.439 s | 0 B | 12 % / 0.02 GiB | 23 % / 0.01 GiB |
| tar.gz | No | hot | 51.7 MiB | 1.98-2.17 s (26.6-29.2 MiB/s) | 5.53-5.95 s (9.7-10.5 MiB/s) | 0.170-0.173 s | 0 B | 12 % / 0.01 GiB | 25 % / 0.01 GiB |
| tar.gz | Yes | hot | 51.7 MiB | 2.26-2.41 s (24.1-25.6 MiB/s) | 5.35-5.79 s (10.0-10.8 MiB/s) | 0.432-0.442 s | 0 B | 15 % / 0.01 GiB | 23 % / 0.01 GiB |
| zarlib | No | cold | 23.6 MiB | 1.51-1.51 s (38.4-38.4 MiB/s) | 2.21-2.21 s (26.2-26.2 MiB/s) | 0.077-0.077 s | 0 B | 7 % / 0.04 GiB | 44 % / 0.11 GiB |
| zarlib | Yes | cold | 23.6 MiB | 1.70-1.70 s (34.0-34.0 MiB/s) | 2.51-2.51 s (23.1-23.1 MiB/s) | 0.158-0.158 s | 0 B | 11 % / 0.11 GiB | 39 % / 0.14 GiB |
| zip | No | cold | 62.0 MiB | 9.82-9.82 s (5.9-5.9 MiB/s) | 12.84-12.84 s (4.5-4.5 MiB/s) | 0.079-0.079 s | 0 B | 17 % / 0.03 GiB | 19 % / 0.02 GiB |
| zip | Yes | cold | 62.4 MiB | 10.47-10.47 s (5.5-5.5 MiB/s) | 13.72-13.72 s (4.2-4.2 MiB/s) | 0.086-0.086 s | 0 B | 10 % / 0.03 GiB | 23 % / 0.02 GiB |
| 7z | No | cold | 22.0 MiB | 7.46-7.46 s (7.8-7.8 MiB/s) | 12.11-12.11 s (4.8-4.8 MiB/s) | 0.419-0.419 s | 0 B | 18 % / 0.23 GiB | 21 % / 0.09 GiB |
| 7z | Yes | cold | 22.0 MiB | 7.87-7.87 s (7.4-7.4 MiB/s) | 10.76-10.76 s (5.4-5.4 MiB/s) | 0.431-0.431 s | 0 B | 13 % / 0.25 GiB | 21 % / 0.09 GiB |
| tar | No | cold | 69.2 MiB | 5.44-5.44 s (10.6-10.6 MiB/s) | 5.01-5.01 s (11.5-11.5 MiB/s) | 0.056-0.056 s | 0 B | 9 % / 0.01 GiB | 25 % / 0.01 GiB |
| tar | Yes | cold | 69.2 MiB | 6.17-6.17 s (9.4-9.4 MiB/s) | 5.46-5.46 s (10.6-10.6 MiB/s) | 0.400-0.400 s | 0 B | 7 % / 0.01 GiB | 26 % / 0.01 GiB |
| tar.gz | No | cold | 51.7 MiB | 6.61-6.61 s (8.8-8.8 MiB/s) | 5.10-5.10 s (11.3-11.3 MiB/s) | 0.172-0.172 s | 0 B | 9 % / 0.01 GiB | 24 % / 0.01 GiB |
| tar.gz | Yes | cold | 51.7 MiB | 6.60-6.60 s (8.8-8.8 MiB/s) | 5.94-5.94 s (9.7-9.7 MiB/s) | 0.471-0.471 s | 0 B | 8 % / 0.01 GiB | 25 % / 0.01 GiB |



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
