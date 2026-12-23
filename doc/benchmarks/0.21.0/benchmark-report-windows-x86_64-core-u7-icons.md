# icons Archive Benchmark

Run date: 2026-12-07T14:05:07+01:00
- Operating system: Windows-11-10.0.26200-SP0
- CPU: Intel(R) Core(TM) Ultra 7 265HX (AMD64, 20 logical cores)
- Benchmark storage (Source and archives): SSD (NVMe); model: SAMSUNG MZVL21T0HCLR-00BH1; device: disk 0 (NVMe)
- Benchmark storage (Extraction output): SSD (NVMe); model: SAMSUNG MZVL21T0HCLR-00BH1; device: disk 0 (NVMe)

![Host OS, CPU and storage information, archive size, compression time, full and three-file extraction times, and separate CPU and RAM charts](./benchmark-charts-windows-x86_64-core-u7-icons.svg)

## Results

Source: [`icons.zar`](../../../testdata/icons.zar)
Dataset: icon collection from a ZAR archive
Uncompressed source size: 29.5 MiB
Regular files verified: 7,958
Symbolic links excluded from path/size verification: 0

| Format | Encryption | Cache | Archive size | Compression (min-max) | Extraction (min-max) | Extract 3 files (min-max) | Temp space (3 files) | CPU / RAM (compress) | CPU / RAM (extract) |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| zarlib | No | hot | 23.5 MiB | 0.71-0.72 s (41.1-41.8 MiB/s) | 1.11-1.18 s (25.0-26.5 MiB/s) | 0.062-0.062 s | 0 B | 0 % / 0.03 GiB | 29 % / 0.11 GiB |
| zarlib | Yes | hot | 23.5 MiB | 0.77-0.81 s (36.6-38.5 MiB/s) | 1.18-1.47 s (20.0-25.0 MiB/s) | 0.129-0.135 s | 0 B | 0 % / 0.08 GiB | 36 % / 0.16 GiB |
| zip | No | hot | 31.4 MiB | 2.45-2.64 s (11.2-12.1 MiB/s) | 6.93-7.13 s (4.1-4.3 MiB/s) | 0.058-0.058 s | 0 B | 11 % / 0.03 GiB | 22 % / 0.02 GiB |
| zip | Yes | hot | 31.6 MiB | 2.55-2.66 s (11.1-11.6 MiB/s) | 6.93-7.12 s (4.1-4.3 MiB/s) | 0.058-0.059 s | 0 B | 9 % / 0.03 GiB | 22 % / 0.02 GiB |
| 7z | No | hot | 21.9 MiB | 1.27-1.31 s (22.6-23.2 MiB/s) | 5.60-5.61 s (5.3-5.3 MiB/s) | 0.155-0.169 s | 0 B | 13 % / 0.24 GiB | 21 % / 0.06 GiB |
| 7z | Yes | hot | 21.9 MiB | 1.32-1.32 s (22.3-22.3 MiB/s) | 5.70-5.83 s (5.1-5.2 MiB/s) | 0.167-0.172 s | 0 B | 10 % / 0.27 GiB | 25 % / 0.06 GiB |
| tar | No | hot | 35.4 MiB | 0.49-0.49 s (60.2-60.4 MiB/s) | 3.27-3.30 s (8.9-9.0 MiB/s) | 0.032-0.035 s | 0 B | N/A | 26 % / 0.01 GiB |
| tar | Yes | hot | 35.4 MiB | 0.62-0.72 s (41.2-47.7 MiB/s) | 3.46-3.62 s (8.1-8.5 MiB/s) | 0.221-0.222 s | 0 B | 0 % / 0.02 GiB | 30 % / 0.01 GiB |
| tar.gz | No | hot | 26.3 MiB | 1.04-1.06 s (27.8-28.3 MiB/s) | 3.24-3.31 s (8.9-9.1 MiB/s) | 0.093-0.094 s | 0 B | 8 % / 0.01 GiB | 23 % / 0.01 GiB |
| tar.gz | Yes | hot | 26.3 MiB | 1.09-1.13 s (26.1-27.0 MiB/s) | 3.40-3.45 s (8.6-8.7 MiB/s) | 0.246-0.254 s | 0 B | 8 % / 0.02 GiB | 24 % / 0.01 GiB |
| zarlib | No | cold | 23.5 MiB | 0.80-0.80 s (37.0-37.0 MiB/s) | 1.41-1.41 s (21.0-21.0 MiB/s) | 0.063-0.063 s | 0 B | 0 % / 0.03 GiB | 24 % / 0.11 GiB |
| zarlib | Yes | cold | 23.5 MiB | 0.87-0.87 s (34.1-34.1 MiB/s) | 1.22-1.22 s (24.1-24.1 MiB/s) | 0.129-0.129 s | 0 B | 0 % / 0.08 GiB | 38 % / 0.15 GiB |
| zip | No | cold | 31.4 MiB | 3.68-3.68 s (8.0-8.0 MiB/s) | 6.83-6.83 s (4.3-4.3 MiB/s) | 0.076-0.076 s | 0 B | 8 % / 0.03 GiB | 20 % / 0.02 GiB |
| zip | Yes | cold | 31.6 MiB | 4.36-4.36 s (6.8-6.8 MiB/s) | 8.26-8.26 s (3.6-3.6 MiB/s) | 0.096-0.096 s | 0 B | 9 % / 0.03 GiB | 19 % / 0.02 GiB |
| 7z | No | cold | 21.9 MiB | 1.99-1.99 s (14.8-14.8 MiB/s) | 5.90-5.90 s (5.0-5.0 MiB/s) | 0.174-0.174 s | 0 B | 6 % / 0.22 GiB | 25 % / 0.06 GiB |
| 7z | Yes | cold | 21.9 MiB | 2.05-2.05 s (14.4-14.4 MiB/s) | 5.69-5.69 s (5.2-5.2 MiB/s) | 0.166-0.166 s | 0 B | 10 % / 0.22 GiB | 21 % / 0.06 GiB |
| tar | No | cold | 35.4 MiB | 1.53-1.53 s (19.2-19.2 MiB/s) | 3.24-3.24 s (9.1-9.1 MiB/s) | 0.043-0.043 s | 0 B | 6 % / 0.01 GiB | 23 % / 0.01 GiB |
| tar | Yes | cold | 35.4 MiB | 1.91-1.91 s (15.5-15.5 MiB/s) | 3.54-3.54 s (8.3-8.3 MiB/s) | 0.238-0.238 s | 0 B | 6 % / 0.01 GiB | 25 % / 0.01 GiB |
| tar.gz | No | cold | 26.3 MiB | 2.20-2.20 s (13.4-13.4 MiB/s) | 3.27-3.27 s (9.0-9.0 MiB/s) | 0.094-0.094 s | 0 B | 6 % / 0.01 GiB | 27 % / 0.01 GiB |
| tar.gz | Yes | cold | 26.3 MiB | 2.33-2.33 s (12.7-12.7 MiB/s) | 3.49-3.49 s (8.5-8.5 MiB/s) | 0.272-0.272 s | 0 B | 5 % / 0.01 GiB | 36 % / 0.01 GiB |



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
