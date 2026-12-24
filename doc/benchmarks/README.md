# Archive benchmarks

The current cross-archiver benchmark is
[`scripts/benchmark_archivers2.py`](../../scripts/benchmark_archivers2.py). It
replaced `benchmark_extract_create.py` and compares native tools with `zarc`
for ZAR, ZIP, 7z, TAR, TAR.GZ, TAR.XZ, and RAR workflows. Plain and encrypted
cases are measured separately, including creation, extraction, export, archive
size, wall-clock time, process-tree CPU time, and peak RSS where supported.

The default interactive report is [`docs/benchmarks.html`](../../docs/benchmarks.html).
It provides machine, testdata, and archive-format filters, system and tool
details, resource timelines, and direct links to filtered views. The default
inputs are the five archives in [`testdata/`](../../testdata/).

## Run a benchmark

Install Python 3.11 or newer and `psutil`, build `zarc`, then check the tools
required by the selected formats:

```sh
python3 -m pip install psutil
cargo build --release -p zarlib-cli
python3 scripts/benchmark_archivers2.py --check-tools
```

Run all default cases, or select specific archives and formats:

```sh
python3 scripts/benchmark_archivers2.py --iterations 3

python3 scripts/benchmark_archivers2.py \
  --archives testdata/small_archive.zar \
  --format zip,tar.gz \
  --iterations 3 \
  --keep-cache
```

Use `--zarc-only` to exclude native tools, `--report PATH` to select another
HTML output, and `--timeout SECONDS` to bound each archiver command. Allow
substantial temporary disk space. `--extract-base` and `--export-base` control
where source trees and generated archives are placed; cleanup preserves
unrelated files in custom output directories.

Result JSON uses resumable caches below `.benchmark_archivers2` by default.
Successful cached cases can be reused, while failed cases are rerun.
`--keep-cache` retains result JSON after a successful run. Generated benchmark
archives and extraction trees are removed after their final use. After the
selected runs, staged result JSON is packed into a descriptively named `.zar`
file in `doc/benchmarks/` for later merging.

## Merge packaged results

Every top-level result archive in `doc/benchmarks/` can be merged into the
interactive report:

```sh
python3 scripts/merge_benchmark_results.py --dry-run
python3 scripts/merge_benchmark_results.py --backup /tmp/benchmarks.before.html
```

The merge uses `zarc` to read each archive. Matching machine, dataset, and result
identities are combined with the newest run winning. Only the embedded benchmark
data is replaced; the HTML template and other files are preserved. Writes are
atomic, and `--backup` optionally preserves the previous report.

## Benchmark an archive in zarg

For a single saved ZAR, use **Tools > Benchmark** in
[`zarg`](../../zarlib-gui/README.md#benchmark). It extracts to temporary storage
and times creation and extraction of a new unencrypted archive without changing
the original. Use `benchmark_archivers2.py` above for native-versus-`zarc` and
cross-format comparisons.

## Historical reports

The [0.21.0 reports and methodology](./0.21.0/README.md) are retained for
historical reference. Their commands describe the retired
`benchmark_extract_create.py` workflow and are not instructions for the current
checkout.
