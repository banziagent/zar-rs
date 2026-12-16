# Installing ZAR

This page covers releases and package formats. For package build prerequisites
and implementation details, see the [packaging guide](../packaging/README.md).
For usage, see the [user guide](./user-guide.md).

## Install with cargo-binstall

Starting with the first release containing cargo-binstall metadata and assets,
install packages using their Cargo package names:

```sh
cargo binstall zarlib-cli    # zarc
cargo binstall zarlib-gui    # zarg
cargo binstall zarlib-zcopy  # zcopy
cargo binstall zarmcp
cargo binstall zarmount
```

For crates.io publication, publish the matching `zarlib` version first, then
`czarlib` before `zarmcp`; `zarmount` also depends on `zarlib`.

Prebuilt archives target baseline x86-64 or ARM64 on Linux, macOS, and
Windows. `zarmount` is available only on Linux and requires FUSE 3. Linux musl
targets use the static archives. See the [zarmount guide](../zarmount/README.md)
for mount requirements.

## Build from source

Install a Rust toolchain that supports the 2024 edition, then run from the
repository root:

```sh
cargo install --path zarlib-cli
```

This installs `zarc`. To build the workspace binaries instead, see the
[development guide](./development.md).

## Installers and packages

The [packaging](../packaging) directory contains installer definitions for
the `zarc` CLI and `zarg` GUI. The Windows suite installer also includes
`zcopy`.

- **Windows:** an [Inno Setup](https://jrsoftware.org/isinfo.php) script
  (`packaging/windows/zar-rs.iss`) can add `zarc` and `zcopy` to `PATH`.
  Local winget, Chocolatey, and Scoop package definitions are also provided;
  see the [packaging guide](../packaging/README.md) for their installation
  behavior.
- **Linux:** `packaging/linux/build-packages.sh
  [deb|rpm|appimage|flatpak|all]` builds `.deb`, `.rpm`, AppImage, and Flatpak
  packages into `dist/`. An [Arch Linux PKGBUILD](../packaging/linux/arch/PKGBUILD)
  is also provided.
- **macOS:** `packaging/macos/build-packages.sh [dmg|pkg|all]` builds a
  `.dmg` with `Zarg.app` and a `.pkg` that also installs `zarc`.

Examples:

```sh
iscc /DAppVersion=0.22.0 packaging\windows\zar-rs.iss  # Windows
packaging/linux/build-packages.sh deb                  # Linux
```

The Chocolatey package contains all binaries:

```powershell
choco install zar-rs
```

Install the Python binding separately with:

```sh
pip install pyzarlib
```

See [packaging/README.md](../packaging/README.md) for prerequisites, platform
details, and build options.

## x86-64 release compatibility

The default x86-64 build targets the baseline instruction set. Pushing a
stable `x.y.z` tag pointing to a commit on `master` runs CI and publishes a
release. Baseline packaging, v3 CI, and v3 packaging then run in that order
and attach their assets to the same release. The tag must match the workspace
and Python package versions. CI also runs for pull requests and supports
manual dispatch.

The workflows build baseline x86-64 (x86-64-v1) binaries, wheels, and
packages; they do not compile for the CPU running CI. Runtime CPU-feature
detection in optimized dependencies can select accelerated implementations
when the host supports them and use portable implementations otherwise. For
example, XXH3 selects AVX-512 or AVX2 hashing at runtime when available, while
Zstandard can use runtime BMI2 dispatch on supported build configurations.
These optimizations do not raise the baseline CPU requirement.

To explicitly build locally for the baseline:

```sh
RUSTFLAGS="-C target-cpu=x86-64" cargo build --release --bins
```

Alternatively, build for the current machine:

```sh
RUSTFLAGS="-C target-cpu=native" cargo build --release --bins
```

`target-cpu=native` may emit instructions unavailable on older processors.
Use it only when the binary will run on a compatible CPU; baseline release
builds retain broad x86-64 compatibility while using runtime-dispatched
optimizations where available.
