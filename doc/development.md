# Development guide

ZAR is a Rust workspace containing the archive library, command-line and
desktop applications, language bindings, and network tools. See
[CONTRIBUTING.md](../CONTRIBUTING.md) for contribution setup and checks.
For release package options, see [installing ZAR](./installing.md).

## Build the workspace

Install a Rust toolchain that supports the 2024 edition, then run these
commands from the repository root:

```sh
cargo build --workspace --release
cargo test --workspace
```

## Fuzz zarlib

The `fuzz/` package is intentionally separate from the workspace. Install
`cargo-fuzz` and a nightly Rust toolchain, then run a bounded campaign from the
repository root:

```sh
cargo install cargo-fuzz
rustup toolchain install nightly --component rust-src
python3 scripts/fuzz_zarlib.py --runs 1000
```

The default campaign uses AddressSanitizer, a 10-second per-input timeout, and
4 MiB maximum input size. Use `--time-seconds 300` for a time-bounded campaign,
`--sanitizer none` for an unsanitized smoke run, and `--dry-run` to inspect the
command. Tracked seeds live in `testdata/fuzz/zarlib_archive`; generated corpus
entries and crash artifacts stay in ignored `fuzz/` directories. Minimize and
review any crash before promoting its input into the tracked seed corpus.

Run applications directly from the workspace:

```sh
cargo run --release -p zarlib-cli -- --help
cargo run --release -p zarlib-gui
cargo run --release -p zarlib-zcopy -- --help
```

For MCP clients, build `zarmcp` with `cargo build --release -p zarmcp` and
follow the [server configuration and security guidance](../zarmcp/README.md).

Build the server-side WASI component separately:

```sh
rustup target add wasm32-wasip2
cargo build --release -p wasizarlib --target wasm32-wasip2
```

For component-specific requirements and tests, see the package READMEs linked
from the [bindings overview](./bindings.md) and the application guides.

## Rust API quick start

For a Rust project alongside this checkout's `zarlib` directory, add a path
dependency (adjust the path to your checkout):

```toml
[dependencies]
zarlib = { path = "../zarlib" }
```

For example, create and check an unencrypted archive, propagating errors:

```rust,no_run
use std::path::PathBuf;
use zarlib::operations::{check_archive_with_recovery, create_archive};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    create_archive("backup.zar", &[PathBuf::from("documents")])?;
    let report = check_archive_with_recovery("backup.zar", false, None)?;
    println!("Verified {} commits", report.commits);
    Ok(())
}
```

The input must exist and `backup.zar` must not already exist. See the
[developer guide](./zarlib-developer-guide.md#high-level-api) for listing,
extraction, and [more examples](./zarlib-developer-guide.md#examples-matching-the-zarc-commands),
or use the [language bindings](./bindings.md). For block-by-block regular-file
input and output with seekable archives, see the
[streaming API](./zarlib-developer-guide.md#streaming-regular-files).
Generate Rust API documentation with:

```sh
cargo doc -p zarlib --no-deps --open
```

## TCP streaming examples

The `zarlib` examples can serve a directory of ZAR archives and send selected
regular files to a client. From the workspace root, run these commands in
separate terminals:

```sh
cargo run -p zarlib --example streaming_server -- 127.0.0.1:7878 /path/to/archives
cargo run -p zarlib --example streaming_client -- 127.0.0.1:7878 --list
cargo run -p zarlib --example streaming_client -- 127.0.0.1:7878 \
  --zar example.zar --output output --select 'docs/*.md' --select '*.txt'
```

Archive names and patterns are case-sensitive; matching files are written
under `output`. Case-distinct paths can still collide on a case-insensitive
client filesystem. By default all regular files are selected, the current
directory is the output, and an interactive progress bar is shown; use
`--force` to overwrite files or `--no-progress` to suppress progress. The
server logs requests unless started with `-q` or `--quiet`. The example sends
uncompressed file contents and does not support password-protected archives.
It has no authentication or TLS and is suitable only for trusted networks
and directories. See the [streaming guide](./streaming.md) and the
[TCP streaming example details](./zarlib-developer-guide.md#tcp-streaming-example)
for limitations and a Linux bandwidth test. The
[language-binding TCP examples](./streaming.md#language-binding-tcp-examples)
use a simpler, separate protocol to transfer one selected entry.
