# Archive benchmark overview

> **Historical 0.21.0 documentation:** These reports and instructions are retained
> to explain the archived results. They reference the retired
> `benchmark_extract_create.py` script and its former cache and report names; do
> not use those commands with the current checkout. See the
> [current benchmark guide](../README.md) and
> [interactive current reports](../../../docs/benchmarks.html).

These reports compare `zarlib` with ZIP, 7z, tar, and tar.gz across five
datasets: a small Linux source tree, icons, duplicate icons, the Linux 4.0.1
source tree (about 525 MiB), and a compiled Linux 6.18.67 kernel tree.
Depending on platform and available tools, they cover archive size,
compression, full extraction, extracting three selected files, hot and cold
file-cache runs, and encrypted runs. Each report includes its own methodology,
tool versions, and detailed results; its chart visualizes the measurements
available for that run. Older reports may use different datasets and methods.

## Representative results

The Linux Core i7 report measured the 525.1 MiB Linux 4.0.1 source tree on
2026-11-20 using an Intel Core i7-10700 and SSD storage. These are unencrypted,
hot-cache results; each time range covers two runs.

| Format | Archive size | Compression | Full extraction | Extract 3 files |
| --- | ---: | ---: | ---: | ---: |
| ZAR | 115.3 MiB | 0.98–1.03 s | 0.89–0.91 s | 0.108–0.118 s |
| ZIP | 150.3 MiB | 11.86–11.90 s | 4.23–4.35 s | 0.007–0.008 s |
| 7z | 81.1 MiB | 26.86–27.61 s | 6.11–6.15 s | 3.794–3.806 s |
| tar | 562.7 MiB | 0.63–0.65 s | 0.95–0.98 s | 0.069–0.070 s |
| tar.gz | 122.2 MiB | 12.99–13.14 s | 2.30–2.39 s | 2.251–2.286 s |

Tar is an uncompressed baseline. The ZIP test uses legacy ZipCrypto, while
tar and tar.gz use an OpenSSL encryption wrapper in encrypted runs. Results
depend on hardware, data, settings, and cache state; see the
[full report](./benchmark-report-linux-x86_64-core-i7-linux-4.0.1.md) for
throughput, verification limitations, tool settings, and methodology.

The following recent dataset reports have charts linked in the
[complete report index](#reports):

| Dataset | Linux, Core i7-10700 | Windows, Core Ultra 7 265HX |
| --- | --- | --- |
| Linux 4.0.1 source | [Report](./benchmark-report-linux-x86_64-core-i7-linux-4.0.1.md) | [Report](./benchmark-report-windows-x86_64-core-u7-linux-4.0.1.md) |
| Historical Linux 6.18.67 | [Report](./benchmark-report-linux-x86_64-core-i7-linux-6.18.67-built.md) | [Report](./benchmark-report-windows-x86_64-core-u7-linux-6.18.67-built.md) |
| Duplicate icon tree | [Report](./benchmark-report-linux-x86_64-core-i7-duplicates.md) | [Report](./benchmark-report-windows-x86_64-core-u7-duplicates.md) |
| Icons | [Report](./benchmark-report-linux-x86_64-core-i7-icons.md) | [Report](./benchmark-report-windows-x86_64-core-u7-icons.md) |
| Small archive | [Report](./benchmark-report-linux-x86_64-core-i7-small_archive.md) | [Report](./benchmark-report-windows-x86_64-core-u7-small_archive.md) |

On the duplicate icon tree, the Linux report measures a 23.6 MiB ZAR versus a
43.1 MiB 7z archive, with unencrypted hot-cache creation taking 0.15–0.17 s
and 5.38–5.48 s respectively. Windows results are affected by system
configuration, including antivirus scanning.

## Important note to Windows benchmarks

All the Windows benchmarks are run with Windows Defender enabled. Especially
when an archive is extracted the Defender is massively slowing down the
extraction process! For comparison see Linux benchmarks.

## Running benchmarks

Use the **zarg GUI** to try compression settings on an existing archive, the
**comparison script** to compare archive formats, or the **streaming test** to
measure transfers over a rate-limited Linux loopback.

### Quick native-tool extraction and creation benchmark

For a smaller comparison focused on the bundled precompiled kernel archive,
run:

```sh
python scripts/benchmark_extract_create.py
```

The script uses `testdata/linux-6.18.67-built.zar` by default and writes
`doc/benchmarks/benchmark-extract-create-linux-6.18.67-built.md`. When ZAR is
selected, it first measures extraction of that testdata archive and creation of a
new ZAR, then deletes the new archive. Otherwise, source extraction is untimed
setup. For each foreign format in ZIP, 7z, TAR, TAR.GZ, TAR.XZ, RAR order, it runs
native creation and direct `zarc create`, deletes the direct-create output, then
extracts the native output with the native tool and `zarc`, cleaning the extracted
tree after each run before deleting the native archive. All remaining source trees
are removed before the final export phase. Each `zarc export` output is deleted
immediately and is never an extraction input. Export uses `--existing overwrite`
for repeated iterations and `--collision rename` on Windows. TGZ and TXZ aliases
are not benchmarked separately. Compression levels match the native-tool cases
where comparable: ZIP 6, 7z 5, RAR `-m3` (`zarc` level 6), and gzip/xz TAR variants
6; TAR is uncompressed. The script validates regular-file paths and sizes after
each extraction, supports
`--iterations`, `--archive`, `--zarc`, `--report`, `--timeout SECONDS`,
`--format FORMAT`, `--zarc-only`, `--keep-cache`, `--cache-base PATH`,
`--extract-base PATH`, and `--export-base PATH`, and marks unavailable format/tool
combinations as skipped in the report. It also writes an SVG and the fixed-name
standalone page `benchmark-extract-create.html` in the report directory. The HTML
page provides **Machine type**, **Used testdata**, and **Archive type** comboboxes
in that order.
Archive type includes **All** (the default) as well as each measured format. Bar
graphs cover archive sizes and creation/extraction times; timelines cover CPU load
and RAM usage; and an exact resource-totals table is included. System panels show
detailed CPU model, topology, frequency and virtualization information, OS name and
version, Linux kernel and build details,
filesystems, and every used tool's executable and version. Modern responsive cards,
sticky filters, animated transitions, container-aware compact layouts, and
reduced-motion support are included. Filter renders are coalesced and URL state is
synchronized. The page works offline without external JavaScript libraries and
supports light/dark themes and keyboard navigation. Bar hover/focus highlights
the same operation and archive format across archivers. Hovering over or focusing
a failed bar or table row opens a themed popup with its failure reason and command
line; Escape dismisses the popup. Timeline hover/focus highlights only that series
and shows maximum y, linear-average y, and time to finish. The mouse wheel zooms,
dragging pans, and double-click or `0` resets a timeline. URL queries such as
`?machine=MACHINE_ID&testdata=DATA_ID&format=zip` link directly to a selection;
`format=all` selects every archive type.

The HTML embeds a hidden SHA-256 hash of `benchmark_extract_create.py`. When an
existing page has the same hash, only its embedded JSON data is replaced: the
current machine/testdata entry is updated, new machines or datasets are appended,
and all other data and the HTML template are preserved. Machine identity uses CPU,
OS/kernel, and filesystem types (not changing free-space values); testdata identity
uses the source archive's content hash. A missing page, a different script hash, or
invalid embedded data causes the page to be recreated.

This quick benchmark requires `psutil` (`python -m pip install psutil`) to sample
process-tree RSS and user/system CPU time where supported. Tables show maximum RSS
and bold the best native/`zarc` result within each archive format for archive size,
timing columns, and maximum RSS. The resource-totals table records summed CPU
seconds, average CPU percentage, and maximum RSS. Extraction winners are grouped by
input format and producer. All ties are highlighted, while failed, skipped, and
missing measurements are excluded. RAM charts average samples into 100 ms buckets
across repetitions, while table maxima use the unaveraged peak. Short operations
may not produce a sample.

CPU totals include user and system time across each process tree and all
repetitions. Average CPU percentage is CPU seconds divided by summed wall-clock
seconds times 100, so multicore results can exceed 100%. CPU and RAM counters are
best-effort samples: unavailable counters show —, and short-lived processes or
updates between samples can be missed. Device I/O read/write speeds are not
measured because those counters do not reliably represent logical or cache-served
I/O.

Open the interactive SVG chart directly from the report link, or through the
embedded SVG object where supported. Hovering over or keyboard-focusing a bar
highlights the same operation and archive format across archivers and dims
unrelated results; leaving or blurring the bar clears the highlight. Failed bars
include their reason and command in the SVG tooltip. RAM lines have wrapped,
keyboard-focusable legends; hovering or focusing either a line or its legend entry
highlights that series in both places. A static Markdown image does not execute the SVG's
JavaScript. The separate HTML report additionally lets you change archive types
and show or hide timeline series with its legend buttons.

Before preparing the source tree or running any benchmark, it checks the tools
required by the selected formats: `zarc`, `zip`, `unzip`, `7z`, `tar`, and `rar`.
If any are missing, it prints the complete missing-tool list for that selection
and exits with an error. `unrar` is optional for RAR selections; when absent, the
installed `rar` binary's `x` command is used for extraction.
Archiver commands receive closed stdin and the configured timeout; RAR extraction
also uses `-y -o+` to prevent interactive prompts. Before each extraction, the
script checks that the destination has enough free space for the expected tree
plus a 64 MiB margin. Extraction directories are removed immediately after each
successful or failed iteration. Temporary files use a `tmp` directory below the
current working directory by default; pass `--extract-base PATH` (alias
`--extract-dir`) to place them directly under a different parent. Each case result
is stored as readable JSON under `.benchmark_extract_create` below the current
working directory by default, including its failure reason, archiver command line,
and working directory. The cache's `run.json` records the full benchmark
invocation, run status, and run-level failure reason. Pass `--cache-base PATH`
(alias `--cache-dir`) to use a different parent. Generated archives use the cache's
`archives` directory by default; pass `--export-base PATH` (alias `--export-dir`)
to place them directly under a different parent. Direct-create archives are
deleted before extraction, native archives after both extractors finish, and
export archives immediately after creation. The extracted source tree is deleted
before the export phase. Cleanup removes only generated files and preserves
unrelated files in a custom export directory. Cached creation/export results are
reused without their deleted outputs when no later consumer needs an archive; an
archive required by a pending extraction is recreated if missing. Result JSON is
retained after case failures, interruptions, and report failures, while generated
archives are always removed. A fully successful run removes its JSON cache by default. Pass
`--keep-cache` to retain only the result JSON for inspection. Allow enough
working-directory space for the source tree, archives awaiting extraction, and one
extraction at a time.

For example, use `python scripts/benchmark_extract_create.py --iterations 3`
to collect three wall-clock samples per case. To benchmark only selected formats,
use `--format zip,tar.gz --format 7z` (the alias `--formats` is also accepted).
Options may be repeated or comma-separated and accept `zip`, `7z`, `tar`,
`tar.gz`, `tar.xz`, `rar`, and `zar`. Only the selected formats and their required
tools are benchmarked, and each selection uses a distinct resumable result cache.
Add `--zarc-only` to restrict export/create and import/extraction to `zarc`
across the selected formats. Both `zarc export` and direct `zarc create` creation
paths are included for every selected foreign format. Native tools are excluded,
so preflight requires only `zarc`; because no native extraction input exists, the
direct `zarc create` output is retained until its `zarc` extraction finishes. This
filter has its own cache identity; normal cache rules still apply, so use a fresh
`--cache-base` to force new measurements.
Add `--keep-cache` to preserve result JSON after success; generated archives are
still deleted after their final use.
Use `--cache-base /fast/cache --extract-base /fast/work --export-base /fast/export`
to relocate resumable results, temporary extraction data, and generated archives
independently.

### Test streaming bandwidth on Linux

From the repository root, run:

```sh
python scripts/test_streaming_bandwidth.py
```

The test builds the release examples and transfers `testdata/linux-4.0.1.zar`
twice: once to a ZAR file and once to an extracted file tree. It verifies the
archive hash and compares the extracted tree with a reference, samples server
and client CPU and RSS every 0.5 seconds, and reports elapsed time and
effective compressed and uncompressed throughput. Tree extraction stages the
complete archive and uses the existing rename collision policy.

The test requires Linux, `cargo`, `unshare`, `ip`, `tc`, permission to create
unprivileged user and network namespaces, and several GiB of temporary disk
space. The 100 Mbit/s limit applies only to loopback in the temporary namespace.
Use `--archive PATH` for another existing ZAR dataset and `--timeout SECONDS`
to change the default one-hour timeout per transfer. See the
[streaming guide](../../streaming.md) for details, limitations, and an example
run.

### Benchmark an archive in zarg

1. Run `cargo run --release -p zarlib-gui` from the repository root, or start an
   installed `zarg`.
2. Open a saved ZAR archive and unlock it if needed. The Benchmark action is
   unavailable for imported non-ZAR archives and while another operation runs.
3. Choose **Tools → Benchmark**. Select a block size and compression level;
   optionally enable owner/permissions and modification times or change
   whether to include symbolic links and special files. Defaults are 8 MiB,
   level 3, metadata off, and special files on.
4. Click **Start**. The result shows regular-file count and original size,
   resulting archive size and ratio, and create/extract time and throughput.
   The ratio is archive size divided by original size; throughput uses the
   original regular-file bytes divided by elapsed time.

The GUI extracts the current archive to the system temporary directory, then
times creation and extraction of a **new, unencrypted** ZAR archive; the
initial extraction is not timed. Allow space for both extracted copies and the
new archive. Scratch files are cleaned up afterward and the original archive
is not changed. Each Start performs one measurement, not an average;
repeat it under comparable conditions. **Cancel** takes effect after the
current step finishes. This is not a comparison with other archive formats.

### Compare archive formats with the script

From the repository root, use Python 3.12 or later and a Rust toolchain.
Install the runner's Python dependencies in your chosen environment:

```sh
python -m pip install psutil scandir-rs
```

The runner always needs `cargo` to build `zarc`. A full comparison also needs
`tar` and 7-Zip (`7z`, `7zz`, or `7za`), and `zip` and `unzip` outside Windows.
RAR is optional by default; select `--archiver rar` to require `rar` and `unrar`.
`openssl` enables the encrypted tar and tar.gz cases; tar.gz also needs `gzip`.
When archivers are selected, only their tools are required. The script attempts
to install missing tools for the selected archivers using a supported system
package manager, potentially requesting elevated privileges. Install the tools
yourself and pass `--no-install` to avoid that behavior.

```sh
# Hot-cache comparison; no administrator privileges or automatic installs.
python scripts/benchmark_archivers.py --mode hot --no-install

# Run just one packaged dataset.
python scripts/benchmark_archivers.py --dataset icons --mode hot --no-install

# Compare selected archivers and datasets with three repetitions each.
python scripts/benchmark_archivers.py --archivers zarlib tar.gz --dataset icons duplicates --iterations 3 --mode hot --no-install

# Write reports and charts to a chosen directory.
python scripts/benchmark_archivers.py --output "benchmark results" --mode hot --no-install

# Available cache modes and other options.
python scripts/benchmark_archivers.py --help
```

By default, the script builds the release `zarc` binary, then validates and
extracts all five packaged ZAR datasets under `testresults/datasets/`. Use
`--dataset` (or `--testdata`) to select one or more datasets: `linux-4.0.1`,
`linux-6.18.67-built`, `duplicates`, `icons`, or `small_archive`. Only selected
datasets are prepared and benchmarked. Missing archives or Git LFS pointer files are downloaded into
`testdata/`; existing extracted trees are reused when their source archive
hash matches.
It measures ZAR, ZIP, 7z/LZMA2, RAR, tar, and tar.gz, plus 7z/Zstandard when
supported; unavailable optional cases are skipped. `--archiver` (or
`--archivers`) selects from `zarlib`, `zip`, `7z`, `7z-zstd`, `rar`, `tar`, and
`tar.gz`. Both selectors accept multiple names or can be repeated. Explicitly
selecting `7z-zstd` requires a 7-Zip build with Zstandard support. RAR is
optional in default runs, and is skipped for trees containing symlinks because
the RAR extractor does not preserve their semantics. It runs both unencrypted
and encrypted configurations where supported. The script does not accept a
custom input path. The linux-6.18.67-built dataset includes build outputs
and does not require a local kernel build. The runner produces a separate
report and chart for each selected dataset. 7-Zip receives a temporary random
password on its command line.

Use `--output DIR` to write the Markdown reports and SVG charts to a different
directory, which is created if needed. The default is `doc/benchmarks/`.
This does not relocate datasets, temporary archives, or the benchmark cache;
the output directory cannot be inside those scratch directories.

Report tables bold the best result within each archive format for archive size,
timing minima and maxima (evaluated independently), and displayed average RAM in
each phase across cache and encryption variants. All ties are highlighted; failed
and unavailable measurements are excluded.
The SVG charts are interactive when opened directly or embedded as an object:
hovering over or keyboard-focusing a bar highlights other results for the same
archiver across the bar and resource panels and dims unrelated results. RAM
panels also have wrapped, keyboard-focusable legends; hovering or focusing a
line or its legend entry highlights that series in both places. Use the report's
direct chart link if your Markdown viewer blocks SVG JavaScript.

Console progress includes the current benchmark run and total, compression,
full and selected-file extraction, verification, and the completed percentage.
Long-running steps print elapsed-time updates every five seconds, including
source preparation and the release build. Progress setup and teardown are outside
the timed operations; benchmark result timings remain separate from step elapsed time.
If an archiver command fails, the runner records the error and continues with
the other runs. A configuration with any failed repetition is marked `FAILED`
in the report and chart, with error details in the report. Failure to create the
temporary certificate marks encrypted tar cases as failed; other setup, cache,
and verification errors still stop the runner. After completing the selected
datasets and writing their reports, the script exits nonzero if any
configuration failed.

Each verified or failed benchmark run is saved atomically in the repository's
`.benchmark_cache/` directory, including individual hot-cache repetitions and
separate entries for each dataset.
Filenames start with the overall progress number, for example
`001-zarlib-plain-hot-run-1.json`. Restarting the script reuses completed runs,
including resource samples, and only measures missing runs. Cached runs are found
by test name even if their progress number changes. Source preparation and the
release build still run on restart.

The script hashes source file contents and records paths, metadata, and symlink
targets before each dataset. It rejects malformed cache files or results with a
mismatched platform, source fingerprint, or tool versions; remove those files to
measure the affected tests again. Existing cache entries from older versions of
the runner must also be removed. Delete all cached files to start an entirely
fresh benchmark.
Cache writes are outside timed operations. If execution stops before all reports
are generated, completed results remain available. Once all reports and charts
for the invocation are written, its cache entries are cleared, including when a
report records failed cases. A default full run clears the whole cache.
When datasets, archivers, cache modes, or iteration counts are selected, only
the selected run entries are cleared; other cached results are preserved.

**Before running:** save anything important elsewhere. The runner empties
the extraction output in `testresults/` repeatedly, deletes and recreates
`testdata/benchmark-archives/`, and overwrites the report and chart for the
detected OS, architecture, CPU, and dataset in the output directory. The source
archives remain in `testdata/` and extracted datasets in `testresults/datasets/`;
generated archives and temporary key material are removed at the end. Allow
enough disk space for both source trees, kernel build outputs, archives,
extraction output, and temporary files.

`--mode hot` warms the source and archive cache before measurement. The
default `--mode both` also attempts cold-cache runs; `--mode cold` requests
only those runs. Cold cache clearing is supported on Linux with root access
to `/proc/sys/vm/drop_caches`, and on elevated Windows using Sysinternals
RAMMap. Windows may download RAMMap and requires prior acceptance of its
license or the explicit `--accept-sysinternals-eula` option. Cold runs are
skipped with a warning if privileges or support are unavailable; cold-only
mode fails if no cache mode is available. Clearing caches affects the whole
machine, not just this benchmark.

By default, hot configurations are measured twice and cold configurations
once. `--iterations N` overrides both with a positive number of repetitions per
configuration; the
report gives minimum and maximum times, not statistical averages. It includes
archive size, compression and full extraction time and throughput, extraction
of three selected files, temporary space, sampled system-wide CPU utilisation,
and the summed resident memory (RSS) of the archiver and its child processes.
Shared memory can be counted more than once, and operations shorter than the
sampling interval may have no resource samples. Older reports used system-wide
RAM rather than process RSS and should not be compared directly. Download,
build, verification and the three-second pauses between runs are not timed.
Regular-file paths and sizes are checked after extraction, not file contents.
On Windows, one missing regular file is tolerated; unexpected files, multiple
missing files, and size mismatches still fail verification.
The report explains format-specific settings, encryption, skipped cases and
verification limitations. Compare like-for-like runs on the same hardware,
storage, cache mode and tool versions; encryption modes differ by format.

The [archive benchmark workflow](../../../.github/workflows/benchmark-archives.yml)
can also be launched through GitHub Actions. Its matrix runs each of the five
datasets separately on every enabled runner (Linux x64, Linux ARM64, and
Windows x64), with platform/dataset jobs running in parallel. Each job runs
hot-cache comparisons and uploads a uniquely named report-and-chart artifact.
Use the **Dataset** and **Operating system** workflow inputs to limit the run;
both default to **all** when left unselected. Choosing Linux selects both Linux
runners.

## Reports

Report and chart filenames include the operating system and architecture,
followed by a recognized CPU suffix (`-ryzen5`, `-core-i7`, or `-core-u7` for
Core U7 and Core Ultra 7 CPUs), the optional `-gh` marker, and the dataset.
For example, Linux 4.0.1 results on an Intel Core i7 are named
`benchmark-report-linux-x86_64-core-i7-linux-4.0.1.md` and
`benchmark-charts-linux-x86_64-core-i7-linux-4.0.1.svg`.

| Dataset | Platform / system (run date) | Report | Chart |
| --- | --- | --- | --- |
| Linux 4.0.1 | Linux ARM64, GitHub-hosted, CPU not reported (2026-11-20) | [Report](./benchmark-report-linux-arm64-gh-linux-4.0.1.md) | [Chart](./benchmark-charts-linux-arm64-gh-linux-4.0.1.svg) |
| Linux 4.0.1 | Linux x86_64, Core i7-10700 (2026-11-20) | [Report](./benchmark-report-linux-x86_64-core-i7-linux-4.0.1.md) | [Chart](./benchmark-charts-linux-x86_64-core-i7-linux-4.0.1.svg) |
| Linux 4.0.1 | Linux x86_64, GitHub-hosted, AMD EPYC 9V45 (2026-11-20) | [Report](./benchmark-report-linux-x86_64-gh-linux-4.0.1.md) | [Chart](./benchmark-charts-linux-x86_64-gh-linux-4.0.1.svg) |
| Linux 4.0.1 | Linux x86_64, Ryzen 5 2400G (2026-11-18) | [Report](./benchmark-report-linux-x86_64-ryzen5-linux-4.0.1.md) | [Chart](./benchmark-charts-linux-x86_64-ryzen5-linux-4.0.1.svg) |
| Linux 4.0.1 | Windows x86_64, Core Ultra 7 265HX (2026-11-20) | [Report](./benchmark-report-windows-x86_64-core-u7-linux-4.0.1.md) | [Chart](./benchmark-charts-windows-x86_64-core-u7-linux-4.0.1.svg) |
| Linux 4.0.1 | Windows x86_64, GitHub-hosted, AMD EPYC 9V45 (2026-11-20) | [Report](./benchmark-report-windows-x86_64-gh-linux-4.0.1.md) | [Chart](./benchmark-charts-windows-x86_64-gh-linux-4.0.1.svg) |
| Linux 6.1.1 precompiled | Linux ARM64, GitHub-hosted, CPU not reported (2026-11-20) | [Report](./benchmark-report-linux-arm64-gh-linux-6.1.1.md) | [Chart](./benchmark-charts-linux-arm64-gh-linux-6.1.1.svg) |
| Linux 6.1.1 precompiled | Linux x86_64, Core i7-10700 (2026-11-20) | [Report](./benchmark-report-linux-x86_64-core-i7-linux-6.1.1.md) | [Chart](./benchmark-charts-linux-x86_64-core-i7-linux-6.1.1.svg) |
| Linux 6.1.1 precompiled | Linux x86_64, GitHub-hosted, Intel Xeon Platinum 8573C (2026-11-20) | [Report](./benchmark-report-linux-x86_64-gh-linux-6.1.1.md) | [Chart](./benchmark-charts-linux-x86_64-gh-linux-6.1.1.svg) |
| Linux 6.1.1 precompiled | Linux x86_64, Ryzen 5 2400G (2026-11-20) | [Report](./benchmark-report-linux-x86_64-ryzen5-linux-6.1.1.md) | [Chart](./benchmark-charts-linux-x86_64-ryzen5-linux-6.1.1.svg) |
| Linux 6.1.1 precompiled | Windows x86_64, Core Ultra 7 265HX (2026-11-20) | [Report](./benchmark-report-windows-x86_64-core-u7-linux-6.1.1.md) | [Chart](./benchmark-charts-windows-x86_64-core-u7-linux-6.1.1.svg) |
| Linux 6.1.1 precompiled | Windows x86_64, GitHub-hosted, AMD EPYC 9V45 (2026-11-20) | [Report](./benchmark-report-windows-x86_64-gh-linux-6.1.1.md) | [Chart](./benchmark-charts-windows-x86_64-gh-linux-6.1.1.svg) |
| Linux 6.6.1 compiled kernel | Linux x86_64, Core i7-10700 (2026-11-19) | [Report](./benchmark-report-linux-x86_64-core-i7-compiled.md) | [Chart](./benchmark-charts-linux-x86_64-core-i7-compiled.svg) |
| Duplicate icons | Linux ARM64, GitHub-hosted, CPU not reported (2026-11-20) | [Report](./benchmark-report-linux-arm64-gh-duplicates.md) | [Chart](./benchmark-charts-linux-arm64-gh-duplicates.svg) |
| Duplicate icons | Linux x86_64, Core i7-10700 (2026-11-20) | [Report](./benchmark-report-linux-x86_64-core-i7-duplicates.md) | [Chart](./benchmark-charts-linux-x86_64-core-i7-duplicates.svg) |
| Duplicate icons | Linux x86_64, GitHub-hosted, AMD EPYC 9V74 (2026-11-20) | [Report](./benchmark-report-linux-x86_64-gh-duplicates.md) | [Chart](./benchmark-charts-linux-x86_64-gh-duplicates.svg) |
| Duplicate icons | Linux x86_64, Ryzen 5 2400G (2026-11-20) | [Report](./benchmark-report-linux-x86_64-ryzen5-duplicates.md) | [Chart](./benchmark-charts-linux-x86_64-ryzen5-duplicates.svg) |
| Duplicate icons | Windows x86_64, Core Ultra 7 265HX (2026-11-20) | [Report](./benchmark-report-windows-x86_64-core-u7-duplicates.md) | [Chart](./benchmark-charts-windows-x86_64-core-u7-duplicates.svg) |
| Icons | Linux ARM64, GitHub-hosted, CPU not reported (2026-11-20) | [Report](./benchmark-report-linux-arm64-gh-icons.md) | [Chart](./benchmark-charts-linux-arm64-gh-icons.svg) |
| Icons | Linux x86_64, Core i7-10700 (2026-11-20) | [Report](./benchmark-report-linux-x86_64-core-i7-icons.md) | [Chart](./benchmark-charts-linux-x86_64-core-i7-icons.svg) |
| Icons | Linux x86_64, GitHub-hosted, AMD EPYC 7763 (2026-11-20) | [Report](./benchmark-report-linux-x86_64-gh-icons.md) | [Chart](./benchmark-charts-linux-x86_64-gh-icons.svg) |
| Icons | Linux x86_64, Ryzen 5 2400G (2026-11-20) | [Report](./benchmark-report-linux-x86_64-ryzen5-icons.md) | [Chart](./benchmark-charts-linux-x86_64-ryzen5-icons.svg) |
| Icons | Windows x86_64, Core Ultra 7 265HX (2026-11-20) | [Report](./benchmark-report-windows-x86_64-core-u7-icons.md) | [Chart](./benchmark-charts-windows-x86_64-core-u7-icons.svg) |
| Icons | Windows x86_64, GitHub-hosted, AMD EPYC 9V74 (2026-11-20) | [Report](./benchmark-report-windows-x86_64-gh-icons.md) | [Chart](./benchmark-charts-windows-x86_64-gh-icons.svg) |
| Small archive | Linux ARM64, GitHub-hosted, CPU not reported (2026-11-20) | [Report](./benchmark-report-linux-arm64-gh-small_archive.md) | [Chart](./benchmark-charts-linux-arm64-gh-small_archive.svg) |
| Small archive | Linux x86_64, Core i7-10700 (2026-11-20) | [Report](./benchmark-report-linux-x86_64-core-i7-small_archive.md) | [Chart](./benchmark-charts-linux-x86_64-core-i7-small_archive.svg) |
| Small archive | Linux x86_64, GitHub-hosted, Intel Xeon Platinum 8573C (2026-11-20) | [Report](./benchmark-report-linux-x86_64-gh-small_archive.md) | [Chart](./benchmark-charts-linux-x86_64-gh-small_archive.svg) |
| Small archive | Linux x86_64, Ryzen 5 2400G (2026-11-20) | [Report](./benchmark-report-linux-x86_64-ryzen5-small_archive.md) | [Chart](./benchmark-charts-linux-x86_64-ryzen5-small_archive.svg) |
| Small archive | Windows x86_64, Core Ultra 7 265HX (2026-11-20) | [Report](./benchmark-report-windows-x86_64-core-u7-small_archive.md) | [Chart](./benchmark-charts-windows-x86_64-core-u7-small_archive.svg) |
| Small archive | Windows x86_64, GitHub-hosted, AMD EPYC 9V74 (2026-11-20) | [Report](./benchmark-report-windows-x86_64-gh-small_archive.md) | [Chart](./benchmark-charts-windows-x86_64-gh-small_archive.svg) |

Run dates are shown in each report's local time zone. Linux ARM64 reports do not
identify the CPU model. For the representative cross-platform results, see
[Representative results](#representative-results).

## How to read the results

- Compare results from the same machine and platform. CPU, storage, operating
  system, and available benchmark tools differ between runs.
- The reports show ranges for repeated hot-cache measurements; cold-cache
  configurations have a single measurement, not an average.
- Windows antivirus scanning may affect extraction timings; account for system
  configuration when comparing results.
- Cold-cache runs require elevated permissions and may be absent when cache
  clearing is unavailable. Encrypted runs are also skipped on platforms where
  the required tool or interaction mode is unavailable.
- Extraction checks compare regular-file paths and sizes. Symlink behavior and
  other verification details are documented in each report.
- 7-Zip may reject source symlinks whose relative targets contain parent
  components. The runner accepts only these link errors, up to the number of
  source symlinks; all regular files are still checked after extraction.
