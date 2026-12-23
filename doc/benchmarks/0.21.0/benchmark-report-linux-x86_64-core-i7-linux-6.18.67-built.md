# linux-6.18.67-built Precompiled Kernel Archive Benchmark

Run date: 2026-12-07T14:32:17+01:00
- Operating system: Linux-5.15.0-198-generic-x86_64-with-glibc2.35
- CPU: Intel(R) Core(TM) i7-10700 CPU @ 2.90GHz (x86_64, 16 logical cores)
- Benchmark storage (Source and archives): SSD / non-rotational (may be virtual); model: Samsung SSD 990 PRO 1TB; device: nvme0n1
- Benchmark storage (Extraction output): SSD / non-rotational (may be virtual); model: Samsung SSD 990 PRO 1TB; device: nvme0n1

![Host OS, CPU and storage information, archive size, compression time, full and three-file extraction times, and separate CPU and RAM charts](./benchmark-charts-linux-x86_64-core-i7-linux-6.18.67-built.svg)

## Results

Source: [`linux-6.18.67-built.zar`](../../../testdata/linux-6.18.67-built.zar)
Dataset: precompiled Linux 6.18.67 kernel tree from a ZAR archive
Uncompressed source size: 2360.1 MiB
Regular files verified: 102,432
Symbolic links excluded from path/size verification: 86

| Format | Encryption | Cache | Archive size | Compression (min-max) | Extraction (min-max) | Extract 3 files (min-max) | Temp space (3 files) | CPU / RAM (compress) | CPU / RAM (extract) |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| zarlib | No | hot | 451.3 MiB | 2.73-2.83 s (833.6-865.0 MiB/s) | 1.88-1.89 s (1252.0-1252.6 MiB/s) | 0.198-0.219 s | 0 B | 64 % / 1.10 GiB | 39 % / 0.55 GiB |
| zarlib | Yes | hot | 451.9 MiB | 2.85-2.86 s (825.5-828.0 MiB/s) | 2.32-2.58 s (914.9-1015.8 MiB/s) | 0.288-0.291 s | 0 B | 65 % / 0.97 GiB | 54 % / 0.60 GiB |
| zip | No | hot | 559.3 MiB | 46.10-46.29 s (51.0-51.2 MiB/s) | 13.16-13.57 s (173.9-179.3 MiB/s) | 0.018-0.018 s | 0 B | 9 % / 0.06 GiB | 11 % / 0.00 GiB |
| zip | Yes | hot | 562.0 MiB | 48.13-48.55 s (48.6-49.0 MiB/s) | 17.38-17.42 s (135.5-135.8 MiB/s) | 0.027-0.028 s | 0 B | 9 % / 0.06 GiB | 9 % / 0.00 GiB |
| 7z | No | hot | 291.0 MiB | 89.57-89.80 s (26.3-26.4 MiB/s) | 19.06-19.11 s (123.5-123.8 MiB/s) | 9.479-9.498 s | 0 B | 60 % / 1.76 GiB | 9 % / 0.04 GiB |
| 7z | Yes | hot | 291.0 MiB | 88.73-89.26 s (26.4-26.6 MiB/s) | 19.16-19.37 s (121.8-123.2 MiB/s) | 9.613-9.757 s | 0 B | 59 % / 1.74 GiB | 9 % / 0.04 GiB |
| tar | No | hot | 2438.2 MiB | 1.82-1.84 s (1283.2-1294.9 MiB/s) | 2.74-2.74 s (860.2-862.5 MiB/s) | 0.133-0.134 s | 0 B | 16 % / 0.00 GiB | 9 % / 0.00 GiB |
| tar | Yes | hot | FAILED | - | - | - | - | - | - |
| tar.gz | No | hot | 508.4 MiB | 48.58-48.72 s (48.4-48.6 MiB/s) | 9.13-9.22 s (255.8-258.6 MiB/s) | 9.001-9.051 s | 0 B | 9 % / 0.01 GiB | 10 % / 0.00 GiB |
| tar.gz | Yes | hot | 508.4 MiB | 50.13-50.42 s (46.8-47.1 MiB/s) | 10.49-10.57 s (223.2-225.1 MiB/s) | 10.357-10.385 s | 0 B | 9 % / 0.03 GiB | 12 % / 0.08 GiB |
| zarlib | No | cold | 451.8 MiB | 3.08-3.08 s (766.6-766.6 MiB/s) | 2.12-2.12 s (1114.0-1114.0 MiB/s) | 0.255-0.255 s | 0 B | 67 % / 0.91 GiB | 40 % / 0.62 GiB |
| zarlib | Yes | cold | 452.3 MiB | 3.33-3.33 s (709.7-709.7 MiB/s) | 2.63-2.63 s (898.7-898.7 MiB/s) | 0.348-0.348 s | 0 B | 65 % / 0.88 GiB | 40 % / 0.53 GiB |
| zip | No | cold | 559.3 MiB | 52.90-52.90 s (44.6-44.6 MiB/s) | 13.21-13.21 s (178.7-178.7 MiB/s) | 0.030-0.030 s | 0 B | 8 % / 0.06 GiB | 8 % / 0.00 GiB |
| zip | Yes | cold | 562.0 MiB | 54.40-54.40 s (43.4-43.4 MiB/s) | 17.59-17.59 s (134.1-134.1 MiB/s) | 0.036-0.036 s | 0 B | 8 % / 0.06 GiB | 9 % / 0.00 GiB |
| 7z | No | cold | 291.0 MiB | 91.27-91.27 s (25.9-25.9 MiB/s) | 19.48-19.48 s (121.1-121.1 MiB/s) | 9.544-9.544 s | 0 B | 58 % / 1.75 GiB | 9 % / 0.04 GiB |
| 7z | Yes | cold | 291.0 MiB | 92.37-92.37 s (25.6-25.6 MiB/s) | 19.38-19.38 s (121.8-121.8 MiB/s) | 9.654-9.654 s | 0 B | 58 % / 1.76 GiB | 9 % / 0.04 GiB |
| tar | No | cold | 2438.2 MiB | 9.49-9.49 s (248.8-248.8 MiB/s) | 3.09-3.09 s (764.2-764.2 MiB/s) | 1.294-1.294 s | 0 B | 7 % / 0.00 GiB | 7 % / 0.00 GiB |
| tar | Yes | cold | FAILED | - | - | - | - | - | - |
| tar.gz | No | cold | 508.4 MiB | 49.42-49.42 s (47.8-47.8 MiB/s) | 9.47-9.47 s (249.3-249.3 MiB/s) | 9.268-9.268 s | 0 B | 9 % / 0.01 GiB | 11 % / 0.00 GiB |
| tar.gz | Yes | cold | 508.4 MiB | 50.95-50.95 s (46.3-46.3 MiB/s) | 10.77-10.77 s (219.2-219.2 MiB/s) | 10.655-10.655 s | 0 B | 9 % / 0.02 GiB | 10 % / 0.07 GiB |

<details><summary>tar (encrypted=True, hot cache), run 1, compression: FAILED</summary>
<pre>Command failed with exit code 3: /usr/bin/openssl cms -encrypt -binary -aes-256-gcm -in /media/bam5wi/data/workspace/zar-rs/testresults/zar-benchmark-2lucr_fs/encrypted-source.tar -out /media/bam5wi/data/workspace/zar-rs/testresults/benchmark-archives/linux-6.18.67-built-tar-encrypted.tar.cms -outform DER /media/bam5wi/data/workspace/zar-rs/testresults/zar-benchmark-2lucr_fs/benchmark-cert.pem
40778F1C877F0000:error:038C0100:memory buffer routines:BUF_MEM_grow_clean:malloc failure:../crypto/buffer/buffer.c:128:
40778F1C877F0000:error:038C0100:memory buffer routines:BUF_MEM_grow_clean:malloc failure:../crypto/buffer/buffer.c:128:
40778F1C877F0000:error:038C0100:memory buffer routines:BUF_MEM_grow_clean:malloc failure:../crypto/buffer/buffer.c:128:
40778F1C877F0000:error:038C0100:memory buffer routines:BUF_MEM_grow_clean:malloc failure:../crypto/buffer/buffer.c:128:
40778F1C877F0000:error:038C0100:memory buffer routines:BUF_MEM_grow_clean:malloc failure:../crypto/buffer/buffer.c:128:
40778F1C877F0000:error:038C0100:memory buffer routines:BUF_MEM_grow_clean:malloc failure:../crypto/buffer/buffer.c:128:
40778F1C877F0000:error:038C0100:memory buffer routines:BUF_MEM_grow_clean:malloc failure:../crypto/buffer/buffer.c:128:
40778F1C877F0000:error:038C0100:memory buffer routines:BUF_MEM_grow_clean:malloc failure:../crypto/buffer/buffer.c:128:
40778F1C877F0000:error:038C0100:memory buffer routines:BUF_MEM_grow_clean:malloc failure:../crypto/buffer/buffer.c:128:
40778F1C877F0000:error:038C0100:memory buffer routines:BUF_MEM_grow_clean:malloc failure:../crypto/buffer/buffer.c:128:
40778F1C877F0000:error:038C0100:memory buffer routines:BUF_MEM_grow_clean:malloc failure:../crypto/buffer/buffer.c:128:
40778F1C877F0000:error:038C0100:memory buffer routines:BUF_MEM_grow_clean:malloc failure:../crypto/buffer/buffer.c:128:
40778F1C877F0000:error:1C80006E:Provider routines:ossl_gcm_get_ctx_params:invalid tag:../providers/implementations/ciphers/ciphercommon_gcm.c:204:
40778F1C877F0000:error:170000B9:CMS routines:ossl_cms_AuthEnvelopedData_final:cipher get tag:../crypto/cms/cms_env.c:1280:
40778F1C877F0000:error:17000067:CMS routines:CMS_final:cms datafinal error:../crypto/cms/cms_smime.c:890:
</pre>
</details>
<details><summary>tar (encrypted=True, hot cache), run 2, compression: FAILED</summary>
<pre>Command failed with exit code 3: /usr/bin/openssl cms -encrypt -binary -aes-256-gcm -in /media/bam5wi/data/workspace/zar-rs/testresults/zar-benchmark-2lucr_fs/encrypted-source.tar -out /media/bam5wi/data/workspace/zar-rs/testresults/benchmark-archives/linux-6.18.67-built-tar-encrypted.tar.cms -outform DER /media/bam5wi/data/workspace/zar-rs/testresults/zar-benchmark-2lucr_fs/benchmark-cert.pem
4097B8DD657F0000:error:038C0100:memory buffer routines:BUF_MEM_grow_clean:malloc failure:../crypto/buffer/buffer.c:128:
4097B8DD657F0000:error:038C0100:memory buffer routines:BUF_MEM_grow_clean:malloc failure:../crypto/buffer/buffer.c:128:
4097B8DD657F0000:error:038C0100:memory buffer routines:BUF_MEM_grow_clean:malloc failure:../crypto/buffer/buffer.c:128:
4097B8DD657F0000:error:038C0100:memory buffer routines:BUF_MEM_grow_clean:malloc failure:../crypto/buffer/buffer.c:128:
4097B8DD657F0000:error:038C0100:memory buffer routines:BUF_MEM_grow_clean:malloc failure:../crypto/buffer/buffer.c:128:
4097B8DD657F0000:error:038C0100:memory buffer routines:BUF_MEM_grow_clean:malloc failure:../crypto/buffer/buffer.c:128:
4097B8DD657F0000:error:038C0100:memory buffer routines:BUF_MEM_grow_clean:malloc failure:../crypto/buffer/buffer.c:128:
4097B8DD657F0000:error:038C0100:memory buffer routines:BUF_MEM_grow_clean:malloc failure:../crypto/buffer/buffer.c:128:
4097B8DD657F0000:error:038C0100:memory buffer routines:BUF_MEM_grow_clean:malloc failure:../crypto/buffer/buffer.c:128:
4097B8DD657F0000:error:038C0100:memory buffer routines:BUF_MEM_grow_clean:malloc failure:../crypto/buffer/buffer.c:128:
4097B8DD657F0000:error:038C0100:memory buffer routines:BUF_MEM_grow_clean:malloc failure:../crypto/buffer/buffer.c:128:
4097B8DD657F0000:error:038C0100:memory buffer routines:BUF_MEM_grow_clean:malloc failure:../crypto/buffer/buffer.c:128:
4097B8DD657F0000:error:1C80006E:Provider routines:ossl_gcm_get_ctx_params:invalid tag:../providers/implementations/ciphers/ciphercommon_gcm.c:204:
4097B8DD657F0000:error:170000B9:CMS routines:ossl_cms_AuthEnvelopedData_final:cipher get tag:../crypto/cms/cms_env.c:1280:
4097B8DD657F0000:error:17000067:CMS routines:CMS_final:cms datafinal error:../crypto/cms/cms_smime.c:890:
</pre>
</details>
<details><summary>tar (encrypted=True, cold cache), run 1, compression: FAILED</summary>
<pre>Command failed with exit code 3: /usr/bin/openssl cms -encrypt -binary -aes-256-gcm -in /media/bam5wi/data/workspace/zar-rs/testresults/zar-benchmark-2lucr_fs/encrypted-source.tar -out /media/bam5wi/data/workspace/zar-rs/testresults/benchmark-archives/linux-6.18.67-built-tar-encrypted.tar.cms -outform DER /media/bam5wi/data/workspace/zar-rs/testresults/zar-benchmark-2lucr_fs/benchmark-cert.pem
40874E84847F0000:error:038C0100:memory buffer routines:BUF_MEM_grow_clean:malloc failure:../crypto/buffer/buffer.c:128:
40874E84847F0000:error:038C0100:memory buffer routines:BUF_MEM_grow_clean:malloc failure:../crypto/buffer/buffer.c:128:
40874E84847F0000:error:038C0100:memory buffer routines:BUF_MEM_grow_clean:malloc failure:../crypto/buffer/buffer.c:128:
40874E84847F0000:error:038C0100:memory buffer routines:BUF_MEM_grow_clean:malloc failure:../crypto/buffer/buffer.c:128:
40874E84847F0000:error:038C0100:memory buffer routines:BUF_MEM_grow_clean:malloc failure:../crypto/buffer/buffer.c:128:
40874E84847F0000:error:038C0100:memory buffer routines:BUF_MEM_grow_clean:malloc failure:../crypto/buffer/buffer.c:128:
40874E84847F0000:error:038C0100:memory buffer routines:BUF_MEM_grow_clean:malloc failure:../crypto/buffer/buffer.c:128:
40874E84847F0000:error:038C0100:memory buffer routines:BUF_MEM_grow_clean:malloc failure:../crypto/buffer/buffer.c:128:
40874E84847F0000:error:038C0100:memory buffer routines:BUF_MEM_grow_clean:malloc failure:../crypto/buffer/buffer.c:128:
40874E84847F0000:error:038C0100:memory buffer routines:BUF_MEM_grow_clean:malloc failure:../crypto/buffer/buffer.c:128:
40874E84847F0000:error:038C0100:memory buffer routines:BUF_MEM_grow_clean:malloc failure:../crypto/buffer/buffer.c:128:
40874E84847F0000:error:038C0100:memory buffer routines:BUF_MEM_grow_clean:malloc failure:../crypto/buffer/buffer.c:128:
40874E84847F0000:error:1C80006E:Provider routines:ossl_gcm_get_ctx_params:invalid tag:../providers/implementations/ciphers/ciphercommon_gcm.c:204:
40874E84847F0000:error:170000B9:CMS routines:ossl_cms_AuthEnvelopedData_final:cipher get tag:../crypto/cms/cms_env.c:1280:
40874E84847F0000:error:17000067:CMS routines:CMS_final:cms datafinal error:../crypto/cms/cms_smime.c:890:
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
