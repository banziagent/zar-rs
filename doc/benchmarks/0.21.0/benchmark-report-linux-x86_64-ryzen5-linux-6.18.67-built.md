# linux-6.18.67-built Precompiled Kernel Archive Benchmark

Run date: 2026-12-07T15:31:43+01:00
- Operating system: Linux-7.2.15-070215-generic-x86_64-with-glibc2.43
- CPU: AMD Ryzen 5 2400G with Radeon Vega Graphics (x86_64, 8 logical cores)
- Benchmark storage (Source and archives): SSD / non-rotational (may be virtual); model: Samsung SSD 980 1TB; device: nvme1n1
- Benchmark storage (Extraction output): SSD / non-rotational (may be virtual); model: Samsung SSD 980 1TB; device: nvme1n1

![Host OS, CPU and storage information, archive size, compression time, full and three-file extraction times, and separate CPU and RAM charts](./benchmark-charts-linux-x86_64-ryzen5-linux-6.18.67-built.svg)

## Results

Source: [`linux-6.18.67-built.zar`](../../../testdata/linux-6.18.67-built.zar)
Dataset: precompiled Linux 6.18.67 kernel tree from a ZAR archive
Uncompressed source size: 2360.1 MiB
Regular files verified: 102,432
Symbolic links excluded from path/size verification: 86

| Format | Encryption | Cache | Archive size | Compression (min-max) | Extraction (min-max) | Extract 3 files (min-max) | Temp space (3 files) | CPU / RAM (compress) | CPU / RAM (extract) |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| zarlib | No | hot | 451.7 MiB | 7.03-7.04 s (335.1-335.6 MiB/s) | 3.69-3.79 s (622.3-640.2 MiB/s) | 0.351-0.353 s | 0 B | 84 % / 0.70 GiB | 55 % / 0.43 GiB |
| zarlib | Yes | hot | 451.4 MiB | 7.23-7.40 s (318.8-326.6 MiB/s) | 4.73-4.78 s (493.5-499.0 MiB/s) | 0.551-0.554 s | 0 B | 83 % / 0.71 GiB | 59 % / 0.42 GiB |
| zip | No | hot | 559.3 MiB | 61.12-62.71 s (37.6-38.6 MiB/s) | 19.20-19.51 s (121.0-122.9 MiB/s) | 0.039-0.039 s | 0 B | 19 % / 0.06 GiB | 19 % / 0.00 GiB |
| zip | Yes | hot | 562.0 MiB | 64.05-66.39 s (35.5-36.8 MiB/s) | 25.23-25.27 s (93.4-93.6 MiB/s) | 0.078-0.080 s | 0 B | 22 % / 0.06 GiB | 22 % / 0.00 GiB |
| 7z | No | hot | 288.3 MiB | 182.52-188.51 s (12.5-12.9 MiB/s) | 8.93-9.31 s (253.5-264.4 MiB/s) | 2.566-2.644 s | 0 B | 72 % / 1.80 GiB | 42 % / 0.99 GiB |
| 7z | Yes | hot | 288.3 MiB | 180.30-181.03 s (13.0-13.1 MiB/s) | 8.93-8.99 s (262.4-264.4 MiB/s) | 2.706-2.714 s | 0 B | 72 % / 1.83 GiB | 32 % / 1.02 GiB |
| tar | No | hot | 2438.2 MiB | 3.53-3.65 s (647.0-668.6 MiB/s) | 5.82-5.85 s (403.2-405.6 MiB/s) | 0.197-0.200 s | 0 B | 33 % / 0.00 GiB | 21 % / 0.00 GiB |
| tar | Yes | hot | FAILED | - | - | - | - | - | - |
| tar.gz | No | hot | 508.4 MiB | 55.73-57.40 s (41.1-42.3 MiB/s) | 7.81-7.82 s (301.9-302.3 MiB/s) | 6.039-6.083 s | 0 B | 16 % / 0.01 GiB | 25 % / 0.01 GiB |
| tar.gz | Yes | hot | 508.4 MiB | 60.35-60.83 s (38.8-39.1 MiB/s) | 10.17-10.71 s (220.3-232.0 MiB/s) | 8.745-8.761 s | 0 B | 16 % / 0.04 GiB | 25 % / 0.11 GiB |
| zarlib | No | cold | 452.2 MiB | 8.12-8.12 s (290.5-290.5 MiB/s) | 4.03-4.03 s (585.6-585.6 MiB/s) | 0.435-0.435 s | 0 B | 83 % / 0.56 GiB | 53 % / 0.41 GiB |
| zarlib | Yes | cold | 451.8 MiB | 8.41-8.41 s (280.5-280.5 MiB/s) | 4.83-4.83 s (488.4-488.4 MiB/s) | 0.649-0.649 s | 0 B | 83 % / 0.62 GiB | 54 % / 0.41 GiB |
| zip | No | cold | 559.3 MiB | 74.11-74.11 s (31.8-31.8 MiB/s) | 19.38-19.38 s (121.8-121.8 MiB/s) | 0.047-0.047 s | 0 B | 14 % / 0.06 GiB | 18 % / 0.00 GiB |
| zip | Yes | cold | 562.0 MiB | 76.69-76.69 s (30.8-30.8 MiB/s) | 24.93-24.93 s (94.7-94.7 MiB/s) | 0.083-0.083 s | 0 B | 15 % / 0.06 GiB | 17 % / 0.00 GiB |
| 7z | No | cold | 288.3 MiB | 183.71-183.71 s (12.8-12.8 MiB/s) | 9.32-9.32 s (253.3-253.3 MiB/s) | 2.773-2.773 s | 0 B | 71 % / 1.81 GiB | 32 % / 0.96 GiB |
| 7z | Yes | cold | 288.3 MiB | 182.98-182.98 s (12.9-12.9 MiB/s) | 9.21-9.21 s (256.4-256.4 MiB/s) | 2.789-2.789 s | 0 B | 71 % / 1.81 GiB | 31 % / 0.94 GiB |
| tar | No | cold | 2438.2 MiB | 19.00-19.00 s (124.2-124.2 MiB/s) | 6.67-6.67 s (353.6-353.6 MiB/s) | 0.842-0.842 s | 0 B | 26 % / 0.00 GiB | 23 % / 0.00 GiB |
| tar | Yes | cold | FAILED | - | - | - | - | - | - |
| tar.gz | No | cold | 508.4 MiB | 57.49-57.49 s (41.1-41.1 MiB/s) | 9.16-9.16 s (257.7-257.7 MiB/s) | 6.264-6.264 s | 0 B | 16 % / 0.01 GiB | 49 % / 0.01 GiB |
| tar.gz | Yes | cold | 508.4 MiB | 61.62-61.62 s (38.3-38.3 MiB/s) | 11.12-11.12 s (212.2-212.2 MiB/s) | 9.202-9.202 s | 0 B | 17 % / 0.03 GiB | 23 % / 0.12 GiB |

<details><summary>tar (encrypted=True, hot cache), run 1, compression: FAILED</summary>
<pre>Command failed with exit code 3: /usr/bin/openssl cms -encrypt -binary -aes-256-gcm -in /home/martin/Rust/zar-rs/testresults/zar-benchmark-1k_3k_ao/encrypted-source.tar -out /home/martin/Rust/zar-rs/testresults/benchmark-archives/linux-6.18.67-built-tar-encrypted.tar.cms -outform DER /home/martin/Rust/zar-rs/testresults/zar-benchmark-1k_3k_ao/benchmark-cert.pem
4017E99A33710000:error:03880106:memory buffer routines:BUF_MEM_grow_clean:passed invalid argument:../crypto/buffer/buffer.c:125:
4017E99A33710000:error:03880106:memory buffer routines:BUF_MEM_grow_clean:passed invalid argument:../crypto/buffer/buffer.c:125:
4017E99A33710000:error:03880106:memory buffer routines:BUF_MEM_grow_clean:passed invalid argument:../crypto/buffer/buffer.c:125:
4017E99A33710000:error:03880106:memory buffer routines:BUF_MEM_grow_clean:passed invalid argument:../crypto/buffer/buffer.c:125:
4017E99A33710000:error:03880106:memory buffer routines:BUF_MEM_grow_clean:passed invalid argument:../crypto/buffer/buffer.c:125:
4017E99A33710000:error:03880106:memory buffer routines:BUF_MEM_grow_clean:passed invalid argument:../crypto/buffer/buffer.c:125:
4017E99A33710000:error:03880106:memory buffer routines:BUF_MEM_grow_clean:passed invalid argument:../crypto/buffer/buffer.c:125:
4017E99A33710000:error:03880106:memory buffer routines:BUF_MEM_grow_clean:passed invalid argument:../crypto/buffer/buffer.c:125:
4017E99A33710000:error:03880106:memory buffer routines:BUF_MEM_grow_clean:passed invalid argument:../crypto/buffer/buffer.c:125:
4017E99A33710000:error:03880106:memory buffer routines:BUF_MEM_grow_clean:passed invalid argument:../crypto/buffer/buffer.c:125:
4017E99A33710000:error:03880106:memory buffer routines:BUF_MEM_grow_clean:passed invalid argument:../crypto/buffer/buffer.c:125:
4017E99A33710000:error:03880106:memory buffer routines:BUF_MEM_grow_clean:passed invalid argument:../crypto/buffer/buffer.c:125:
4017E99A33710000:error:03880106:memory buffer routines:BUF_MEM_grow_clean:passed invalid argument:../crypto/buffer/buffer.c:125:
4017E99A33710000:error:03880106:memory buffer routines:BUF_MEM_grow_clean:passed invalid argument:../crypto/buffer/buffer.c:125:
4017E99A33710000:error:03880106:memory buffer routines:BUF_MEM_grow_clean:passed invalid argument:../crypto/buffer/buffer.c:125:
</pre>
</details>
<details><summary>tar (encrypted=True, hot cache), run 2, compression: FAILED</summary>
<pre>Command failed with exit code 3: /usr/bin/openssl cms -encrypt -binary -aes-256-gcm -in /home/martin/Rust/zar-rs/testresults/zar-benchmark-1k_3k_ao/encrypted-source.tar -out /home/martin/Rust/zar-rs/testresults/benchmark-archives/linux-6.18.67-built-tar-encrypted.tar.cms -outform DER /home/martin/Rust/zar-rs/testresults/zar-benchmark-1k_3k_ao/benchmark-cert.pem
4017ECDB107A0000:error:03880106:memory buffer routines:BUF_MEM_grow_clean:passed invalid argument:../crypto/buffer/buffer.c:125:
4017ECDB107A0000:error:03880106:memory buffer routines:BUF_MEM_grow_clean:passed invalid argument:../crypto/buffer/buffer.c:125:
4017ECDB107A0000:error:03880106:memory buffer routines:BUF_MEM_grow_clean:passed invalid argument:../crypto/buffer/buffer.c:125:
4017ECDB107A0000:error:03880106:memory buffer routines:BUF_MEM_grow_clean:passed invalid argument:../crypto/buffer/buffer.c:125:
4017ECDB107A0000:error:03880106:memory buffer routines:BUF_MEM_grow_clean:passed invalid argument:../crypto/buffer/buffer.c:125:
4017ECDB107A0000:error:03880106:memory buffer routines:BUF_MEM_grow_clean:passed invalid argument:../crypto/buffer/buffer.c:125:
4017ECDB107A0000:error:03880106:memory buffer routines:BUF_MEM_grow_clean:passed invalid argument:../crypto/buffer/buffer.c:125:
4017ECDB107A0000:error:03880106:memory buffer routines:BUF_MEM_grow_clean:passed invalid argument:../crypto/buffer/buffer.c:125:
4017ECDB107A0000:error:03880106:memory buffer routines:BUF_MEM_grow_clean:passed invalid argument:../crypto/buffer/buffer.c:125:
4017ECDB107A0000:error:03880106:memory buffer routines:BUF_MEM_grow_clean:passed invalid argument:../crypto/buffer/buffer.c:125:
4017ECDB107A0000:error:03880106:memory buffer routines:BUF_MEM_grow_clean:passed invalid argument:../crypto/buffer/buffer.c:125:
4017ECDB107A0000:error:03880106:memory buffer routines:BUF_MEM_grow_clean:passed invalid argument:../crypto/buffer/buffer.c:125:
4017ECDB107A0000:error:03880106:memory buffer routines:BUF_MEM_grow_clean:passed invalid argument:../crypto/buffer/buffer.c:125:
4017ECDB107A0000:error:03880106:memory buffer routines:BUF_MEM_grow_clean:passed invalid argument:../crypto/buffer/buffer.c:125:
4017ECDB107A0000:error:03880106:memory buffer routines:BUF_MEM_grow_clean:passed invalid argument:../crypto/buffer/buffer.c:125:
</pre>
</details>
<details><summary>tar (encrypted=True, cold cache), run 1, compression: FAILED</summary>
<pre>Command failed with exit code 3: /usr/bin/openssl cms -encrypt -binary -aes-256-gcm -in /home/martin/Rust/zar-rs/testresults/zar-benchmark-1k_3k_ao/encrypted-source.tar -out /home/martin/Rust/zar-rs/testresults/benchmark-archives/linux-6.18.67-built-tar-encrypted.tar.cms -outform DER /home/martin/Rust/zar-rs/testresults/zar-benchmark-1k_3k_ao/benchmark-cert.pem
40F7E95E887B0000:error:03880106:memory buffer routines:BUF_MEM_grow_clean:passed invalid argument:../crypto/buffer/buffer.c:125:
40F7E95E887B0000:error:03880106:memory buffer routines:BUF_MEM_grow_clean:passed invalid argument:../crypto/buffer/buffer.c:125:
40F7E95E887B0000:error:03880106:memory buffer routines:BUF_MEM_grow_clean:passed invalid argument:../crypto/buffer/buffer.c:125:
40F7E95E887B0000:error:03880106:memory buffer routines:BUF_MEM_grow_clean:passed invalid argument:../crypto/buffer/buffer.c:125:
40F7E95E887B0000:error:03880106:memory buffer routines:BUF_MEM_grow_clean:passed invalid argument:../crypto/buffer/buffer.c:125:
40F7E95E887B0000:error:03880106:memory buffer routines:BUF_MEM_grow_clean:passed invalid argument:../crypto/buffer/buffer.c:125:
40F7E95E887B0000:error:03880106:memory buffer routines:BUF_MEM_grow_clean:passed invalid argument:../crypto/buffer/buffer.c:125:
40F7E95E887B0000:error:03880106:memory buffer routines:BUF_MEM_grow_clean:passed invalid argument:../crypto/buffer/buffer.c:125:
40F7E95E887B0000:error:03880106:memory buffer routines:BUF_MEM_grow_clean:passed invalid argument:../crypto/buffer/buffer.c:125:
40F7E95E887B0000:error:03880106:memory buffer routines:BUF_MEM_grow_clean:passed invalid argument:../crypto/buffer/buffer.c:125:
40F7E95E887B0000:error:03880106:memory buffer routines:BUF_MEM_grow_clean:passed invalid argument:../crypto/buffer/buffer.c:125:
40F7E95E887B0000:error:03880106:memory buffer routines:BUF_MEM_grow_clean:passed invalid argument:../crypto/buffer/buffer.c:125:
40F7E95E887B0000:error:03880106:memory buffer routines:BUF_MEM_grow_clean:passed invalid argument:../crypto/buffer/buffer.c:125:
40F7E95E887B0000:error:03880106:memory buffer routines:BUF_MEM_grow_clean:passed invalid argument:../crypto/buffer/buffer.c:125:
40F7E95E887B0000:error:03880106:memory buffer routines:BUF_MEM_grow_clean:passed invalid argument:../crypto/buffer/buffer.c:125:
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
