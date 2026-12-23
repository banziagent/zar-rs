# linux-6.18.67-built Precompiled Kernel Archive Benchmark

Run date: 2026-12-07T15:59:05+01:00
- Operating system: Windows-11-10.0.26200-SP0
- CPU: Intel(R) Core(TM) Ultra 7 265HX (AMD64, 20 logical cores)
- Benchmark storage (Source and archives): SSD (NVMe); model: SAMSUNG MZVL21T0HCLR-00BH1; device: disk 0 (NVMe)
- Benchmark storage (Extraction output): SSD (NVMe); model: SAMSUNG MZVL21T0HCLR-00BH1; device: disk 0 (NVMe)

![Host OS, CPU and storage information, archive size, compression time, full and three-file extraction times, and separate CPU and RAM charts](./benchmark-charts-windows-x86_64-core-u7-linux-6.18.67-built.svg)

## Results

Source: [`linux-6.18.67-built.zar`](../../../testdata/linux-6.18.67-built.zar)
Dataset: precompiled Linux 6.18.67 kernel tree from a ZAR archive
Uncompressed source size: 2360.1 MiB
Regular files verified: 102,432
Symbolic links excluded from path/size verification: 0

| Format | Encryption | Cache | Archive size | Compression (min-max) | Extraction (min-max) | Extract 3 files (min-max) | Temp space (3 files) | CPU / RAM (compress) | CPU / RAM (extract) |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| zarlib | No | hot | 452.3 MiB | 9.17-9.34 s (252.6-257.4 MiB/s) | 16.10-16.12 s (146.4-146.6 MiB/s) | 0.311-0.328 s | 0 B | 18 % / 0.24 GiB | 44 % / 0.54 GiB |
| zarlib | Yes | hot | 452.2 MiB | 9.28-9.38 s (251.6-254.2 MiB/s) | 16.21-16.38 s (144.1-145.6 MiB/s) | 0.383-0.394 s | 0 B | 25 % / 0.35 GiB | 44 % / 0.67 GiB |
| zip | No | hot | 567.2 MiB | 58.96-59.30 s (39.8-40.0 MiB/s) | 99.97-104.20 s (22.7-23.6 MiB/s) | 0.102-0.112 s | 0 B | 10 % / 0.12 GiB | 16 % / 0.02 GiB |
| zip | Yes | hot | 570.0 MiB | 61.03-61.12 s (38.6-38.7 MiB/s) | 103.63-104.27 s (22.6-22.8 MiB/s) | 0.103-0.115 s | 0 B | 9 % / 0.12 GiB | 15 % / 0.02 GiB |
| 7z | No | hot | 288.3 MiB | 77.16-78.44 s (30.1-30.6 MiB/s) | 80.89-81.39 s (29.0-29.2 MiB/s) | 1.292-1.343 s | 0 B | 51 % / 4.12 GiB | 17 % / 2.41 GiB |
| 7z | Yes | hot | 288.3 MiB | 77.81-78.18 s (30.2-30.3 MiB/s) | 79.45-80.85 s (29.2-29.7 MiB/s) | 1.329-1.364 s | 0 B | 51 % / 4.16 GiB | 17 % / 2.42 GiB |
| tar | No | hot | 2437.9 MiB | 8.07-8.59 s (274.9-292.4 MiB/s) | 40.02-40.22 s (58.7-59.0 MiB/s) | 0.368-0.371 s | 0 B | 14 % / 0.01 GiB | 24 % / 0.01 GiB |
| tar | Yes | hot | FAILED | - | - | - | - | - | - |
| tar.gz | No | hot | 500.8 MiB | 40.46-41.47 s (56.9-58.3 MiB/s) | 40.39-40.54 s (58.2-58.4 MiB/s) | 2.453-2.688 s | 0 B | 11 % / 0.01 GiB | 21 % / 0.01 GiB |
| tar.gz | Yes | hot | 500.8 MiB | 43.14-44.51 s (53.0-54.7 MiB/s) | 45.24-46.11 s (51.2-52.2 MiB/s) | 4.794-4.815 s | 0 B | 13 % / 0.05 GiB | 22 % / 0.05 GiB |
| zarlib | No | cold | 452.3 MiB | 13.22-13.22 s (178.6-178.6 MiB/s) | 16.47-16.47 s (143.3-143.3 MiB/s) | 0.383-0.383 s | 0 B | 27 % / 0.21 GiB | 49 % / 0.55 GiB |
| zarlib | Yes | cold | 452.2 MiB | 14.14-14.14 s (166.9-166.9 MiB/s) | 16.67-16.67 s (141.6-141.6 MiB/s) | 0.444-0.444 s | 0 B | 28 % / 0.27 GiB | 44 % / 0.65 GiB |
| zip | No | cold | 567.2 MiB | 96.61-96.61 s (24.4-24.4 MiB/s) | 103.41-103.41 s (22.8-22.8 MiB/s) | 0.129-0.129 s | 0 B | 9 % / 0.12 GiB | 14 % / 0.02 GiB |
| zip | Yes | cold | 570.0 MiB | 99.33-99.33 s (23.8-23.8 MiB/s) | 109.54-109.54 s (21.5-21.5 MiB/s) | 0.131-0.131 s | 0 B | 8 % / 0.12 GiB | 15 % / 0.02 GiB |
| 7z | No | cold | 288.3 MiB | 89.84-89.84 s (26.3-26.3 MiB/s) | 82.18-82.18 s (28.7-28.7 MiB/s) | 1.389-1.389 s | 0 B | 44 % / 3.68 GiB | 17 % / 2.37 GiB |
| 7z | Yes | cold | 288.3 MiB | 90.66-90.66 s (26.0-26.0 MiB/s) | 81.23-81.23 s (29.1-29.1 MiB/s) | 1.368-1.368 s | 0 B | 44 % / 3.65 GiB | 17 % / 2.39 GiB |
| tar | No | cold | 2437.9 MiB | 42.85-42.85 s (55.1-55.1 MiB/s) | 40.52-40.52 s (58.2-58.2 MiB/s) | 2.195-2.195 s | 0 B | 8 % / 0.01 GiB | 21 % / 0.01 GiB |
| tar | Yes | cold | FAILED | - | - | - | - | - | - |
| tar.gz | No | cold | 500.8 MiB | 72.50-72.50 s (32.6-32.6 MiB/s) | 43.62-43.62 s (54.1-54.1 MiB/s) | 2.421-2.421 s | 0 B | 9 % / 0.01 GiB | 21 % / 0.01 GiB |
| tar.gz | Yes | cold | 500.8 MiB | 77.75-77.75 s (30.4-30.4 MiB/s) | 43.66-43.66 s (54.1-54.1 MiB/s) | 4.898-4.898 s | 0 B | 8 % / 0.02 GiB | 20 % / 0.05 GiB |

<details><summary>tar (encrypted=True, hot cache), run 1, compression: FAILED</summary>
<pre>Command failed with exit code 3: C:\Program Files\OpenSSL-Win64\bin\openssl.EXE cms -encrypt -binary -aes-256-gcm -in C:\Workspace\Rust\zar-rs\testresults\zar-benchmark-ipo49gqw\encrypted-source.tar -out C:\Workspace\Rust\zar-rs\testresults\benchmark-archives\linux-6.18.67-built-tar-encrypted.tar.cms -outform DER C:\Workspace\Rust\zar-rs\testresults\zar-benchmark-ipo49gqw\benchmark-cert.pem
EC9B0000:error:03880106:memory buffer routines:BUF_MEM_grow_clean:passed invalid argument:crypto\buffer\buffer.c:125:
EC9B0000:error:03880106:memory buffer routines:BUF_MEM_grow_clean:passed invalid argument:crypto\buffer\buffer.c:125:
EC9B0000:error:03880106:memory buffer routines:BUF_MEM_grow_clean:passed invalid argument:crypto\buffer\buffer.c:125:
</pre>
</details>
<details><summary>tar (encrypted=True, hot cache), run 2, compression: FAILED</summary>
<pre>Command failed with exit code 3: C:\Program Files\OpenSSL-Win64\bin\openssl.EXE cms -encrypt -binary -aes-256-gcm -in C:\Workspace\Rust\zar-rs\testresults\zar-benchmark-ipo49gqw\encrypted-source.tar -out C:\Workspace\Rust\zar-rs\testresults\benchmark-archives\linux-6.18.67-built-tar-encrypted.tar.cms -outform DER C:\Workspace\Rust\zar-rs\testresults\zar-benchmark-ipo49gqw\benchmark-cert.pem
38130000:error:03880106:memory buffer routines:BUF_MEM_grow_clean:passed invalid argument:crypto\buffer\buffer.c:125:
38130000:error:03880106:memory buffer routines:BUF_MEM_grow_clean:passed invalid argument:crypto\buffer\buffer.c:125:
38130000:error:03880106:memory buffer routines:BUF_MEM_grow_clean:passed invalid argument:crypto\buffer\buffer.c:125:
</pre>
</details>
<details><summary>tar (encrypted=True, cold cache), run 1, compression: FAILED</summary>
<pre>Command failed with exit code 3: C:\Program Files\OpenSSL-Win64\bin\openssl.EXE cms -encrypt -binary -aes-256-gcm -in C:\Workspace\Rust\zar-rs\testresults\zar-benchmark-ipo49gqw\encrypted-source.tar -out C:\Workspace\Rust\zar-rs\testresults\benchmark-archives\linux-6.18.67-built-tar-encrypted.tar.cms -outform DER C:\Workspace\Rust\zar-rs\testresults\zar-benchmark-ipo49gqw\benchmark-cert.pem
58760000:error:03880106:memory buffer routines:BUF_MEM_grow_clean:passed invalid argument:crypto\buffer\buffer.c:125:
58760000:error:03880106:memory buffer routines:BUF_MEM_grow_clean:passed invalid argument:crypto\buffer\buffer.c:125:
58760000:error:03880106:memory buffer routines:BUF_MEM_grow_clean:passed invalid argument:crypto\buffer\buffer.c:125:
</pre>
</details>

"Extract 3 files" is the time to extract only `Makefile`, `COPYING`, `kernel/sched/core.c`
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
