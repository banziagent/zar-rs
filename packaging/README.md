# Packaging

Installers for `zarc` (CLI) and `zarg` (GUI). The Windows suite installer
also includes `zcopy` and `zarmount`. Output goes to `dist/`.
For end-user install options and release compatibility, see
[Installing ZAR](../doc/installing.md).

The installed `zarc` CLI and `zarg` GUI support custom archive-level key/value
metadata. For example, use `zarc meta backup.zar --set project=example` to
write a value and `zarc meta backup.zar` to list values; updates append a
metadata-only commit. See the [CLI guide](../zarlib-cli/README.md#append-remove-and-compact-commits).

Pushing a stable `x.y.z` tag on a `master` commit runs
[CI](../.github/workflows/ci.yml), followed by
[packaging](../.github/workflows/packaging.yml), which attaches its assets to
the `x.y.z` release. CI also runs on
pull requests and supports manual dispatch; selecting a branch builds workflow
artifacts without attaching them to a release.
The desktop packages include third-party font license notices under
`licenses/third-party/egui-default-fonts-0.38.0` (or the platform's standard
license directory). The notice index is
[third-party-licenses/README.md](./third-party-licenses/README.md).

The release packaging workflow reuses binaries from its calling CI run.
Standalone packaging attempts to reuse binaries from the latest successful CI
run on `master` for the exact commit when those artifacts are still retained.
If no matching artifact is available, it builds from source. Flatpak
continues to build inside its Freedesktop SDK. Normal x86-64 builds explicitly
use the baseline CPU target for Rust and native C/C++ code where applicable;
static builds retain that target. Windows archives contain all four installer
executables. If a reused Windows archive lacks `zarmount`, packaging builds it
from the same source. Baseline and ARM package filenames retain their usual names.

## Local packaging runners

Run `python3 scripts/run_packaging.py` for all baseline packages, or pass one or
more package formats to build only those outputs. Linux accepts `deb`, `rpm`,
`appimage`, and `flatpak`; macOS accepts `dmg` and `pkg`; Windows accepts
`exe`. For example, `python3 scripts/run_packaging.py deb appimage` builds only
those Linux formats. The Linux runner installs prerequisites only for the
selected formats. The runner builds from the current checkout rather than
reusing release assets; Windows may install Rust and Inno Setup.

## Updating package versions

From the repository root, use Python 3.11 or newer:

```sh
python3 scripts/update_version.py 0.22.0 --dry-run
python3 scripts/update_version.py 0.22.0
```

The script updates the Rust workspace and local dependency versions, Cargo and
Node.js lockfiles, Python, Java, NuGet, Scoop, Chocolatey, Inno Setup and Arch
package versions, Snapcraft and Flatpak manifest versions, AppStream release
metadata, and current release examples in the READMEs and installation guide.
It preserves file line endings, third-party dependency versions, and changelog
history, and updates the current `Brmmm3.ZarRs` winget manifests and version
directory. It updates Flatpak manifest tags but preserves their source commit
pins, and updates the AppStream version without changing its release date; set
those values when the release commit and date are known. It does not create Git
tags or publish.
Scoop, Chocolatey and winget checksums are deliberately left unchanged. After the
release assets are published, update them before using the repository package
definitions:

```sh
python3 scripts/update_checksums.py 0.22.0 --dry-run
python3 scripts/update_checksums.py 0.22.0
```

The checksum updater fetches SHA-256 digests from GitHub for Scoop, Chocolatey
and winget, and defaults to the Scoop manifest version when no version is
provided. It also resolves that release tag to its commit and refreshes the
Arch PKGBUILD source archive checksum. Both scripts prepare and validate all
manifest edits before writing files. It reads asset digests through the
authenticated `gh` CLI when available, so it can update a draft release; run
`gh auth login` first. For published releases, it can also read the public
release page without authentication.
The Chocolatey publishing workflow checks out the release tag and replaces
its installer checksums in the runner with hashes of the downloaded release
assets, verified against GitHub's release digests, before packing.

## Windows (Inno Setup)

```powershell
cargo build --release --bins
iscc /DAppVersion=0.22.0 packaging\windows\zar-rs.iss
```

Use `/DSourceDir=target\<triple>\release` when building with `--target`, and
`/DArch=arm64` for Windows on ARM. The installer can add `zarc` to the system
`PATH` along with `zcopy`, create Start menu and desktop shortcuts, and register Explorer verbs
for files, folders and `.zar` archives. Explorer passes multiple selections to
the create actions. Verbs for opening and extracting archives appear only for supported archive formats
(`.zar`, `.zip`, `.7z`, `.rar`, `.iso`, `.tar`, `.tgz`, `.gz`, `.tbz2`, `.bz2`, `.txz`, `.xz`, `.tzst`, `.zst`), **Mount Archive** appears only for `.zar` archives,
and **Convert to ZAR** converts selected archives into `.zar` archives beside the originals (appearing only for convertible archive formats: `.zip`, `.7z`, `.rar`, `.iso`, `.tar`, `.tgz`, `.gz`, `.tbz2`, `.bz2`, `.txz`, `.xz`, `.tzst`, `.zst`, and hidden for folders, `.zar`, and unsupported files).
**Extract to archive folder** extracts `foo.zar` into a sibling folder named `foo`.
The `.zar` file icon is generated from the PNG MIME icon.

### Windows Package Manager

Versioned winget manifests are in `packaging/windows/winget`. Install one
locally with, for example:

```powershell
winget install --manifest packaging\windows\winget\Brmmm3.ZarRs\0.22.0
```

Validate all manifest sets with `./packaging/windows/winget/validate.ps1`.

The manifest installs the portable `zarc`, `zarg`, `zcopy`, and `zarmcp`
executables from the release ZIPs. Portable `zarg` does not register Explorer
actions or create a Start menu shortcut. The manifest is a local file and is not
available through the winget community source until submitted and accepted.
Update the version, URLs, and hashes for each release.

### Chocolatey

The `zar-rs` package installs portable copies of `zarc`, `zarg`, and `zcopy`
with Chocolatey shims. Build and install it locally, for example:

```powershell
Push-Location packaging\windows\chocolatey\zar-rs
choco pack zarg.nuspec --output-directory "$env:TEMP"
Pop-Location
choco install zar-rs --version 0.22.0 --source "$env:TEMP" -y
```

The portable package does not register Explorer integration.

### Scoop

Install a local manifest, for example:

```powershell
scoop install .\packaging\windows\scoop\zar-rs.json
```

The Scoop manifest exposes `zarc`, `zarg`, and `zcopy` and creates a `zarg`
Start menu shortcut. It does not register Explorer integration.

The Scoop and Chocolatey packages have not been published to their community
repositories. Update versions, URLs, and checksums for each release.

## Linux

The deb, RPM, and Arch post-install hooks raise soft and hard `nofile` limits to
65536 when either value is lower, while preserving higher or `unlimited` values.
They write `/etc/security/limits.d/zar-rs.conf`; sign out and back in to apply the
new limits to your session. AppImage, Flatpak, Nix, and portable archives do not
change host limits.

### Snap

Use the wrapper to stage only tracked files and untracked files not excluded by
Git ignore rules before invoking Snapcraft:

```sh
packaging/linux/pack-snap.sh pack --build-for=amd64
```

The filtered source and Snapcraft build cache are kept under `target/snapcraft-project`;
the resulting `.snap` is copied to the repository root. Run
`packaging/linux/pack-snap.sh clean` to clear the Snapcraft build state. Running
`snapcraft pack` directly bypasses the Git-based source filter.

### NixOS

The local Nix expression builds `zarc`, `zarg`, `zcopy`, `zarmcp`, and
`zarmount` from this checkout using its Cargo lockfile. It also installs
the `zarg` desktop entries, icons, and MIME definition. Use a recent Nixpkgs
with a Rust compiler capable of building the workspace. From the repository
root, build and inspect the package:

```sh
nix-build -E 'with import <nixpkgs> {}; callPackage ./packaging/linux/zar-rs.nix {}'
./result/bin/zarc --version
```

In a NixOS configuration, import the expression from a local checkout:

```nix
environment.systemPackages = [
  (pkgs.callPackage /path/to/zar-rs/packaging/linux/zar-rs.nix {})
];
```

The GUI needs a working X11 or Wayland desktop and an XDG desktop portal for
native file dialogs. `zarmount` needs access to `/dev/fuse` and the system
`fusermount3` helper; see the [mount guide](../zarmount/README.md). The package
also installs Dolphin menus, a Thunar action template and Nautilus scripts.
Run `zarg-install-thunar-actions` for Thunar; Nautilus users can link the
scripts from the package's `share/nautilus/scripts` directory into their own
scripts directory. The package is not published to Nixpkgs.

### Arch Linux

The local PKGBUILD builds `zarc`, `zarg`, `zcopy`, `zarmcp`, and `zarmount`
from the pinned 0.17.1 release commit. On Arch Linux or Arch Linux ARM,
install `base-devel` and run:

```sh
cd packaging/linux/arch
makepkg -si
```

The package is not published to the AUR. `makepkg` downloads Rust dependencies
during `prepare()`; subsequent build steps use Cargo's frozen lockfile. The
source archive is downloaded in full, but its root `testdata` directory is
excluded when unpacking the build sources. `check()` runs the tests for the
packaged programs and `zarlib`. For new releases, update `_commit` to the
release's commit and run `updpkgsums`; the version updater sets `pkgver`.

Thunar users should run `zarg-install-thunar-actions` after installation or
upgrade. It updates unchanged packaged actions and preserves customized commands.
Nautilus uses per-user scripts, so each user can enable the packaged actions
without overwriting existing scripts:

```sh
scripts_dir="${XDG_DATA_HOME:-$HOME/.local/share}/nautilus/scripts"
mkdir -p "$scripts_dir"
for script in /usr/share/nautilus/scripts/"ZAR - "*; do
  ln -s "$script" "$scripts_dir/"
done
```

Resolve any reported name conflicts manually. Remove these user-created links
when uninstalling the package. Mounting also requires the optional `xdg-utils`
package for opening the file manager, a D-Bus session, a compatible tray and
access to FUSE; foreground mounts do not require the desktop integration.

### Other Linux packages

```sh
packaging/linux/build-packages.sh [deb|rpm|appimage|flatpak|all]
```

| Format   | Tool needed                         | Result                          |
|----------|-------------------------------------|---------------------------------|
| deb      | `dpkg-deb`                          | `zar-rs_<version>_<arch>.deb`   |
| rpm      | `rpmbuild`                          | `zar-rs-<version>-1.<arch>.rpm` |
| appimage | `appimagetool` (or `APPIMAGETOOL`)  | `ZAR-<version>-<arch>.AppImage` |
| flatpak  | `flatpak-builder`, `flatpak`        | `zar-rs-<version>-<arch>.flatpak` |

deb, rpm and AppImage are assembled from the release binaries
(`SKIP_BUILD=1` reuses existing ones; `BIN_DIR` selects another directory).
The AppImage starts `zarg`; invoked through a symlink named `zarc` (or with
`ZAR_CLI=1`) it starts the CLI.

The deb and rpm packages install Nautilus scripts and Dolphin service menus.
They also install a Thunar action template and the
`zarg-install-thunar-actions` helper. Thunar keeps actions in each user's
configuration, so run that helper once as the user to merge the ZAR actions
without replacing existing ones. Nautilus actions apply to local selections;
its script interface cannot represent filenames containing newlines.
The menus provide Open Archive, Extract here, Extract to, Create Archive,
Convert to ZAR, Extract to archive folder, Test Archive and Mount Archive.
Create uses the complete selection in one window; the other actions run once per
selected item. Dolphin filters actions by MIME type and Thunar by filename.
Nautilus uses a Python menu extension for Convert to ZAR, which is shown only
for supported archive files (install `python3-nautilus` to enable it); its
other script actions remain visible for all selections.
The packages declare `application/x-zar` and install the supplied MIME icon.
AppImage and Flatpak include the MIME metadata and icon but do not register
host file-manager actions.

The Flatpak is built from source inside the Freedesktop SDK and downloads
crates during the build, so it is suitable for local bundles but not Flathub.
Its desktop file is named after the app ID, while `zarg` sets the window app ID
`zarg`, so some Wayland shells may not show the icon for the Flatpak window.

## macOS

```sh
packaging/macos/build-packages.sh [dmg|pkg|all]
```

Must run on macOS. Builds `Zarg.app` (with `zarc`, `zarmcp`, and `zarmount`
bundled in `Contents/Resources`) and produces `zar-rs-<version>-macos-<arch>.dmg`
and `.pkg`; the pkg also installs `zarc`, `zarmcp`, and `zarmount` to
`/usr/local/bin` and Finder Quick Actions under `/Library/Services`. When the
soft file limit is below 65536, the pkg postinstall script writes
`/Library/LaunchDaemons/limit.maxfiles.plist` as `root:wheel` with mode 0644 and
bootstraps it. The daemon sets `maxfiles` to 65536/200000 and runs at load;
restart applications to use the new limit. The DMG does not change host limits.
The DMG includes the same workflows in a `Finder Quick Actions` folder; copy them to
`~/Library/Services` to install them for only the current user. The workflows
invoke the app in `/Applications`. Mount Archive is offered only for `.zar`
files, prompts for an empty mountpoint folder, and opens that folder in Finder
once macFUSE has mounted the archive, without opening the Zarg window. Create
opens one window for the complete selection; the other actions
run once per selected item. Finder's Convert to ZAR Quick Action is offered
only for archive files, not folders; its other workflows remain offered for
filesystem items regardless of extension.
The app registers `.zar` as an alternate
archive viewer without changing the default handler, using the icon derived
from `application-x-zar.png`. A small AppKit launcher handles Finder's
document-open event and forwards the archive path to the bundled `zarg` GUI.
Packages are ad-hoc signed unless
`CODESIGN_IDENTITY` (Developer ID Application) and
`INSTALLER_IDENTITY` (Developer ID Installer) are set. Notarization is not
included.
