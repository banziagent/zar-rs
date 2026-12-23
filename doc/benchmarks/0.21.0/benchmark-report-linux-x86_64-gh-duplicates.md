# duplicates Archive Benchmark

Run date: 2026-12-07T18:16:40+00:00
- Operating system: Linux-7.0.0-1020-azure-x86_64-with-glibc2.43
- CPU: AMD EPYC 9V74 80-Core Processor (x86_64, 4 logical cores)
- Benchmark storage (Source and archives): SSD / non-rotational (may be virtual); model: MSFT NVMe Accelerator v1.0; device: nvme0n1
- Benchmark storage (Extraction output): SSD / non-rotational (may be virtual); model: MSFT NVMe Accelerator v1.0; device: nvme0n1

![Host OS, CPU and storage information, archive size, compression time, full and three-file extraction times, and separate CPU and RAM charts](./benchmark-charts-linux-x86_64-gh-duplicates.svg)

## Results

Source: [`duplicates.zar`](../../../testdata/duplicates.zar)
Dataset: duplicate icon tree from a ZAR archive
Uncompressed source size: 57.9 MiB
Regular files verified: 15,383
Symbolic links excluded from path/size verification: 0

| Format | Encryption | Cache | Archive size | Compression (min-max) | Extraction (min-max) | Extract 3 files (min-max) | Temp space (3 files) | CPU / RAM (compress) | CPU / RAM (extract) |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| zarlib | No | hot | 23.6 MiB | 0.17-0.20 s (295.4-331.9 MiB/s) | 0.38-0.66 s (88.3-151.6 MiB/s) | 0.034-0.035 s | 0 B | N/A | 0 % / 0.14 GiB |
| zarlib | Yes | hot | 23.6 MiB | 0.26-0.27 s (214.5-223.1 MiB/s) | 0.54-0.61 s (94.2-107.8 MiB/s) | 0.118-0.162 s | 0 B | N/A | 16 % / 0.14 GiB |
| zip | No | hot | 60.9 MiB | 1.56-1.56 s (37.0-37.1 MiB/s) | 0.91-0.93 s (62.1-63.8 MiB/s) | 0.005-0.005 s | 0 B | 20 % / 0.01 GiB | 25 % / 0.00 GiB |
| zip | Yes | hot | 61.3 MiB | 1.76-1.77 s (32.6-32.9 MiB/s) | 1.52-1.53 s (37.9-38.1 MiB/s) | 0.011-0.012 s | 0 B | 13 % / 0.01 GiB | 27 % / 0.00 GiB |
| 7z | No | hot | 22.0 MiB | 6.83-7.00 s (8.3-8.5 MiB/s) | 1.17-1.17 s (49.5-49.6 MiB/s) | 0.508-0.510 s | 0 B | 30 % / 0.29 GiB | 26 % / 0.08 GiB |
| 7z | Yes | hot | 22.0 MiB | 6.84-6.90 s (8.4-8.5 MiB/s) | 1.19-1.21 s (47.9-48.6 MiB/s) | 0.529-0.533 s | 0 B | 32 % / 0.29 GiB | 26 % / 0.07 GiB |
| tar | No | hot | 69.2 MiB | 0.17-0.17 s (337.5-338.9 MiB/s) | 0.40-0.40 s (143.9-145.4 MiB/s) | 0.019-0.020 s | 0 B | N/A | N/A |
| tar | Yes | hot | 69.2 MiB | 0.45-0.71 s (81.3-128.4 MiB/s) | 0.61-0.86 s (67.2-94.3 MiB/s) | 0.541-0.577 s | 0 B | 0 % / 0.03 GiB | 22 % / 0.00 GiB |
| tar.gz | No | hot | 55.0 MiB | 1.40-1.40 s (41.3-41.5 MiB/s) | 0.43-0.43 s (133.5-133.5 MiB/s) | 0.208-0.213 s | 0 B | 29 % / 0.01 GiB | N/A |
| tar.gz | Yes | hot | 55.0 MiB | 1.61-1.84 s (31.5-35.9 MiB/s) | 0.62-0.82 s (70.4-92.7 MiB/s) | 0.591-0.600 s | 0 B | 28 % / 0.01 GiB | 27 % / 0.00 GiB |



"Extract 3 files" is the time to extract only `duplicates/128x128/actions/address-book-new.png`, `duplicates/128x128/places/folder.png`, `icons/128x128/actions/address-book-new.png`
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
