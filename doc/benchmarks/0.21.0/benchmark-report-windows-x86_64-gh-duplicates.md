# duplicates Archive Benchmark

Run date: 2026-12-07T18:20:03+00:00
- Operating system: Windows-2025Server-10.0.26100-SP0
- CPU: AMD EPYC 7763 64-Core Processor (AMD64, 4 logical cores)
- Benchmark storage (Source and archives): Unknown (Windows reported no media type); model: Msft Virtual Disk; device: disk 1 (SAS)
- Benchmark storage (Extraction output): Unknown (Windows reported no media type); model: Msft Virtual Disk; device: disk 1 (SAS)

![Host OS, CPU and storage information, archive size, compression time, full and three-file extraction times, and separate CPU and RAM charts](./benchmark-charts-windows-x86_64-gh-duplicates.svg)

## Results

Source: [`duplicates.zar`](../../../testdata/duplicates.zar)
Dataset: duplicate icon tree from a ZAR archive
Uncompressed source size: 57.9 MiB
Regular files verified: 15,383
Symbolic links excluded from path/size verification: 0

| Format | Encryption | Cache | Archive size | Compression (min-max) | Extraction (min-max) | Extract 3 files (min-max) | Temp space (3 files) | CPU / RAM (compress) | CPU / RAM (extract) |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| zarlib | No | hot | 23.6 MiB | 1.81-1.83 s (31.7-31.9 MiB/s) | 2.90-3.23 s (17.9-19.9 MiB/s) | 0.081-0.084 s | 0 B | 14 % / 0.03 GiB | 41 % / 0.09 GiB |
| zarlib | Yes | hot | 23.6 MiB | 1.88-2.01 s (28.8-30.8 MiB/s) | 3.06-3.27 s (17.7-18.9 MiB/s) | 0.198-0.345 s | 0 B | 16 % / 0.08 GiB | 36 % / 0.11 GiB |
| 7z | No | hot | 22.0 MiB | 7.15-7.40 s (7.8-8.1 MiB/s) | 6.75-7.00 s (8.3-8.6 MiB/s) | 0.640-0.780 s | 0 B | 35 % / 0.26 GiB | 28 % / 0.10 GiB |
| 7z | Yes | hot | 22.0 MiB | 7.44-8.11 s (7.1-7.8 MiB/s) | 7.08-7.49 s (7.7-8.2 MiB/s) | 0.724-0.744 s | 0 B | 51 % / 0.28 GiB | 45 % / 0.10 GiB |
| tar | No | hot | 69.2 MiB | 1.01-1.09 s (52.9-57.4 MiB/s) | 3.88-4.03 s (14.4-14.9 MiB/s) | 0.063-0.063 s | 0 B | 27 % / 0.00 GiB | 30 % / 0.01 GiB |
| tar | Yes | hot | 69.2 MiB | 1.32-1.36 s (42.5-43.7 MiB/s) | 4.16-4.35 s (13.3-13.9 MiB/s) | 0.403-0.563 s | 0 B | 15 % / 0.01 GiB | 24 % / 0.01 GiB |
| tar.gz | No | hot | 51.7 MiB | 2.80-2.85 s (20.3-20.6 MiB/s) | 4.01-4.03 s (14.4-14.4 MiB/s) | 0.227-0.373 s | 0 B | 20 % / 0.01 GiB | 22 % / 0.01 GiB |
| tar.gz | Yes | hot | 51.7 MiB | 3.04-3.08 s (18.8-19.1 MiB/s) | 4.26-4.29 s (13.5-13.6 MiB/s) | 0.518-0.520 s | 0 B | 22 % / 0.03 GiB | 30 % / 0.01 GiB |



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
- `tar`: `bsdtar 3.8.9 - libarchive 3.8.9 zlib/1.2.13.1-motley liblzma/5.8.1 bz2lib/1.0.8 libzstd/1.5.7 cng/2.0 libb2/bundled`
- `openssl`: `OpenSSL 3.6.5 29 Sep 2026 (Library: OpenSSL 3.6.5 29 Sep 2026)`
- `7z`: `7-Zip 26.06 (x64) : Copyright (c) 1999-2026 Igor Pavlov : 2026-11-06`
- `gzip`: `gzip 1.15`
- `unzip`: `UnZip 6.00 of 20 April 2009, by Info-ZIP.  Maintained by C. Spieler.  Send`
- `zarc`: `zarc 0.20.0 (mimalloc)`

The generated archives and temporary key material are removed after the run.
The source ZAR archives remain in `testdata/`; extracted source trees remain in
`testresults/datasets/`.
