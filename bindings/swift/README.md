# CoreZAR

For shared runtime and portability notes across bindings, see the
[bindings overview](../../doc/bindings.md).

`CoreZAR` is the Swift package for the Rust `zarlib` archive library. It wraps
the C ABI of [`czarlib`](../czarlib/README.md) in Swift types: archive
operations are methods on `ZARArchive`, options and results are structs and
enums, commit IDs are `CommitID` values, errors are thrown as `ZARError`, and
streaming uses Swift reader/writer protocols.

For the API overview, type reference, and method examples, see the
[CoreZAR Swift API reference](./API.md).

The manifest is [`Package.swift`](../Package.swift) in the `bindings/` package
root; all Swift sources, tests, and build scripts are in this directory.

Unless stated otherwise, run SwiftPM commands from `bindings/`, the package
root.

No binaries are distributed. The native library is always compiled from the
Rust sources in this repository on the machine that builds the Swift package.

## Requirements

- Swift 6.0 or later (the package uses the Swift 6 language mode).
- A Rust toolchain supporting the 2024 edition, installed with `rustup`.
- A C compiler for the Rust build (zstd and mimalloc contain C code).

| Platform | Architectures | Native build | Notes |
| --- | --- | --- | --- |
| macOS 11+ | arm64, x86_64 | `build-czarlib.sh` (`--universal` for both) or `build-xcframework.sh` | |
| Linux (glibc) | x86_64, arm64 | `build-czarlib.sh` | Verified with Swift 6.2 on Ubuntu |
| Linux (musl, static executables) | x86_64, arm64 | `build-czarlib.sh --target …-unknown-linux-musl` | Needs the Swift Static Linux SDK and `musl-tools`; select the library with `COREZAR_LIB_DIR` |
| Windows 10+ | x86_64, arm64 | `build-czarlib.ps1` | MSVC targets only |
| Android | arm64, x86_64 | `build-czarlib.sh --target …-linux-android` | Needs Swift 6.3+, the Swift SDK for Android and NDK r27+; armv7 is not available yet |
| WASI | wasm32 | `build-czarlib.sh --target wasm32-wasip1` | Needs a WASI C compiler and a Swift SDK for WebAssembly |
| iOS / iPadOS 14+ | arm64 (device), arm64 + x86_64 (simulator) | `build-xcframework.sh` | |
| Mac Catalyst 14+ | arm64, x86_64 | `build-xcframework.sh --platforms …,maccatalyst` | |
| tvOS 14+ | arm64 (device and simulator), x86_64 simulator | `build-xcframework.sh --platforms …,tvos,tvos-simulator` | x86_64 simulator needs `--tier3` |
| watchOS 7+ | arm64 (device and simulator), x86_64 simulator | `build-xcframework.sh --platforms …,watchos,watchos-simulator` | x86_64 simulator needs `--tier3`; arm64_32 is not available yet (see below) |
| visionOS 1+ | arm64 (device and simulator) | `build-xcframework.sh --platforms …,visionos,visionos-simulator` | Rust has no x86_64 visionOS simulator target |

## Build

From the repository root, build the native library and package:

```sh
cd bindings
swift/Scripts/build-czarlib.sh
swift build
swift test
```

`build-czarlib.sh` runs `cargo rustc -p czarlib --crate-type staticlib` and
copies the static library to `bindings/target/swift/<platform>/` together with
`native-static-libs.txt`, the system libraries reported by `rustc`.
`Package.swift` links from that directory, so applications are self-contained:
there is no `czarlib` shared library to deploy.

Useful options:

```sh
swift/Scripts/build-czarlib.sh --universal                    # macOS arm64 + x86_64
swift/Scripts/build-czarlib.sh --debug                        # faster Rust build
swift/Scripts/build-czarlib.sh --target aarch64-unknown-linux-gnu --output target/swift/linux-arm64
swift/Scripts/build-czarlib.sh -- --no-default-features       # minimal build
```

`--no-default-features` disables mimalloc as well as the default foreign-archive
and encryption support. To retain those capabilities without mimalloc, pass
`-- --no-default-features --features foreign-archives,encryption`. The build
scripts also select `--no-default-features` automatically for WASI and musl
targets, so those targets need explicit features when the additional
functionality is required.

On Windows, use PowerShell (or run the shell script from Git Bash):

```powershell
pwsh swift\Scripts\build-czarlib.ps1
swift build
```

### Apple devices and simulators

For iOS, tvOS, watchOS, visionOS, and Mac Catalyst, build an XCFramework. It
contains a static library per platform with both architectures merged:

```sh
swift/Scripts/build-xcframework.sh                     # macOS, iOS, iOS Simulator
swift/Scripts/build-xcframework.sh --platforms all     # every Apple platform
```

The result is `swift/XCFrameworks/CZarLib.xcframework` (the folder's `.gitignore`
keeps it out of Git). When it exists,
`Package.swift` links it on every Apple platform (including macOS), so the
package can be added to an Xcode project or built with `xcodebuild`:

```sh
xcodebuild build -scheme CoreZAR -destination 'generic/platform=iOS'
```

The script reports missing Rust targets with the `rustup target add` command
that installs them.

The x86_64 tvOS and watchOS simulators use Rust targets without a prebuilt
standard library (tier 3). Without them, apps build for devices and for
simulators on Apple silicon, but Xcode's generic "all architectures" simulator
builds fail to link. Add them with `--tier3`, which uses nightly Rust and
`-Zbuild-std`:

```sh
rustup toolchain install nightly --component rust-src
swift/Scripts/build-xcframework.sh --platforms all --tier3
```

Rust has no x86_64 visionOS simulator target, so visionOS simulator builds
must use `ARCHS=arm64` (the default on Apple silicon).

`arm64_32` (Apple Watch Series 4-8) is tier 3 as well. `--arm64_32` tries to
build it, but it currently fails in the `constant_time_eq` 0.4.2 dependency
(pulled in by `rars` through `blake2s_simd`), whose NEON code assumes 64-bit
pointers. Until that is fixed upstream, watchOS archives must be limited to
`ARCHS=arm64` (Apple Watch Series 9, Ultra 2 and later).

Xcode and SwiftPM cache the evaluated manifest: after
creating or deleting the XCFramework, use **File > Packages > Reset Package
Caches** in Xcode or `swift package reset` on the command line.

### Linux musl (fully static executables)

The [Swift Static Linux SDK](https://www.swift.org/documentation/articles/static-linux-getting-started.html)
builds statically linked Linux executables against musl. Build `czarlib` for
the matching Rust musl target and select it with `COREZAR_LIB_DIR`: SwiftPM
reports both glibc and musl as Linux, so the manifest cannot choose the library
on its own. The script writes musl builds to `target/swift/<triple>/` and
prints the build command:

```sh
sudo apt-get install musl-tools                     # musl-gcc for zstd's C code
rustup target add x86_64-unknown-linux-musl
swift sdk install <Static Linux SDK URL> --checksum <checksum>
swift/Scripts/build-czarlib.sh --target x86_64-unknown-linux-musl
COREZAR_LIB_DIR=$PWD/target/swift/x86_64-unknown-linux-musl \
    swift build --swift-sdk x86_64-swift-linux-musl
```

Use `aarch64-unknown-linux-musl` and `aarch64-swift-linux-musl` for arm64.
`musl-gcc` from `musl-tools` targets the host architecture; to build the other
architecture, set `CC_<triple>` to a musl cross compiler (for example
`CC_aarch64_unknown_linux_musl=aarch64-linux-musl-gcc`).

For musl the script disables `czarlib`'s `mimalloc` feature, because the Static
Linux SDK already links mimalloc as the process allocator and a second copy
would clash. The SDK does not include XCTest, so `swift test` cannot run
against it; the package's tests run on glibc Linux instead.

### Cross-compiling and other library locations

The manifest reads three environment variables:

| Variable | Effect |
| --- | --- |
| `COREZAR_LIB_DIR` | Link the static library in this directory instead of `target/swift/<platform>/`. Use it when cross-compiling with `swift build --swift-sdk …`, including Linux musl. |
| `COREZAR_USE_SYSTEM_LIB=1` | Add no search paths: `czarlib` must be on the linker's default search path (for example `/usr/local/lib`). The manifest then uses no unsafe flags, so the package can be consumed as a versioned dependency. |
| `COREZAR_NO_XCFRAMEWORK=1` | Ignore `swift/XCFrameworks/CZarLib.xcframework`. |

Without `COREZAR_USE_SYSTEM_LIB`, the manifest passes `-L` linker flags, which
SwiftPM only accepts for root packages and for dependencies referenced by path,
branch, or revision.

The system libraries to link come from the `native-static-libs.txt` file the
scripts write next to the library (the list `rustc` reports for that target).
Built-in per-platform defaults are used only when that file is missing.

Android needs Swift 6.3 or later, the matching Swift SDK for Android, and
Android NDK r27 or later. Link the SDK to the NDK once with the script shipped
in the SDK, point Cargo at the NDK's clang for zstd's C code, and give each
architecture its own library directory:

```sh
swift sdk install <Swift SDK for Android URL> --checksum <checksum>
export ANDROID_NDK_HOME=/path/to/android-ndk-r28c
bash ~/.swiftpm/swift-sdks/<android bundle>/swift-android/scripts/setup-android-sdk.sh

ndk_bin=$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/bin   # darwin-x86_64 on macOS
export CC_aarch64_linux_android=$ndk_bin/aarch64-linux-android28-clang
export AR_aarch64_linux_android=$ndk_bin/llvm-ar
swift/Scripts/build-czarlib.sh --target aarch64-linux-android --output "$PWD/target/swift/aarch64-linux-android"
COREZAR_LIB_DIR=$PWD/target/swift/aarch64-linux-android \
    swift build --swift-sdk aarch64-unknown-linux-android28
```

Use `x86_64-linux-android` and `x86_64-unknown-linux-android28` for the
emulator. armv7 does not build yet: the `pwd` crate, pulled in by `scandir`
through `expanduser`, does not compile for `armv7-linux-androideabi`.

WASI example with the Swift SDK for WebAssembly. zstd is C code, so point the
Rust build at the WASI sysroot shipped in the Swift SDK (`swift sdk configure
--show-configuration` or `~/.swiftpm/swift-sdks` shows its location). The script
disables the `mimalloc` feature for `wasm32` targets automatically:

```sh
export CC_wasm32_wasip1=clang AR_wasm32_wasip1=llvm-ar
export CFLAGS_wasm32_wasip1="--target=wasm32-wasip1 --sysroot=/path/to/wasm32-unknown-wasip1/WASI.sdk"
swift/Scripts/build-czarlib.sh --target wasm32-wasip1
swift build --swift-sdk swift-6.2.4-RELEASE_wasm
```

The Rust standard library for `wasm32-wasip1` needs a few pthread functions that
the Swift SDK's non-threaded wasi-libc lacks; the `CZarLibWASISupport` target
supplies weak single-threaded fallbacks on WASI only. WASI programs can only
access directories preopened by the runtime, and zarlib runs without threads.
Archive updates replace the archive with a rename over the existing file;
runtimes without that operation (such as `wasmkit` in Swift 6.2) report
"Not supported" for create, add and the other writing operations, while
reading, extraction, grep and streaming work.

## Using the package

Add this repository to your app's repository as a Git submodule, for example
in `Vendored/zar-rs`:

```sh
GIT_LFS_SKIP_SMUDGE=1 git submodule add https://github.com/brmmm3/zar-rs.git Vendored/zar-rs
```

`GIT_LFS_SKIP_SMUDGE=1` skips the Git LFS test data (about 400 MB), which the
Swift package does not need. Whoever clones the app later runs
`git clone --recurse-submodules` (or `git submodule update --init`).

Build the native library inside the submodule. Run these commands from the
app's repository root. The results stay under `Vendored/zar-rs/bindings/`
(`target/swift/` and `swift/XCFrameworks/`), which Git ignores:

```sh
Vendored/zar-rs/bindings/swift/Scripts/build-czarlib.sh
Vendored/zar-rs/bindings/swift/Scripts/build-xcframework.sh
```

Then depend on the package directory in the app's `Package.swift`. Its identity
is `bindings` (the package directory name). The app's deployment targets must
be at least those of CoreZAR (macOS 11, iOS 14, tvOS 14, watchOS 7, visionOS 1):

```swift
// swift-tools-version:6.0
import PackageDescription

let package = Package(
    name: "MyApp",
    platforms: [.macOS(.v11), .iOS(.v14)],
    dependencies: [
        .package(path: "Vendored/zar-rs/bindings"),
    ],
    targets: [
        .executableTarget(
            name: "MyApp",
            dependencies: [.product(name: "CoreZAR", package: "bindings")]
        ),
    ]
)
```

In an Xcode app project, use **File > Add Package Dependencies… > Add Local…**
and select `Vendored/zar-rs/bindings` instead.

To update, move the submodule to a newer commit and rebuild the native
library:

```sh
git submodule update --remote Vendored/zar-rs
Vendored/zar-rs/bindings/swift/Scripts/build-czarlib.sh
```

### Creating, reading and extracting

```swift
import CoreZAR

let archive = ZARArchive(path: "backup.zar")
try archive.create(
    from: ["Sources", "README.md"],
    options: CreateOptions(commitName: "initial", savedMetadata: [.attributes, .modificationTime]))
try archive.add(["Package.swift"], options: AddOptions(commitDescription: "Add manifest"))

for entry in try archive.list() {
    switch entry.kind {
    case .file(let size, _, _): print(entry.path, size)
    case .directory: print(entry.path + "/")
    case .symlink(let target): print(entry.path, "->", target)
    default: break
    }
}

for commit in try archive.info(verbose: true) {
    print(commit.id, commit.name ?? "-", commit.size)
}

let report = try archive.check()
try archive.extract(to: "restored", options: ExtractOptions(existing: .overwrite))
let readme: [UInt8] = try archive.contents(of: "README.md")
```

`ZARArchive` also accepts `URL`s (`ZARArchive(url:)`, `create(from: [URL])`,
`extract(to: URL)`) and returns `Data` from `data(of:)`.

Source paths may also be `.zip`, `.7z`, `.rar`, `.iso`, `.tar`, `.tar.gz`,
`.tgz`, or `.gz` files; their contents are imported with their internal paths.
The [C guide](../czarlib/README.md) documents the limits of these imports.

### Commits

```swift
let diff = try archive.diff(from: 1, to: 2)          // CommitID literals
print(diff.added.keys, diff.removed.keys, diff.changed.keys)

let old = try archive.list(.upTo(1))                 // state at commit 00000001
let releases = try archive.list(.names(["release.*"]))
try archive.updateCommitDetails(2, name: "release.2", description: .remove)
try archive.join(from: 1, to: 2)
try archive.undo(commits: 1)
let references = try archive.crossCommitReferences()
```

`CommitID("0000000a")` parses the hexadecimal form and returns `nil` for
invalid text; `description` formats it as eight digits.

### Encryption

```swift
let secret = ZARArchive(path: "secret.zar")
try secret.create(
    from: ["secrets"],
    options: CreateOptions(encryption: Encryption(password: password, algorithm: .chaCha20Poly1305)))

// A string literal is a default password; per-commit passwords take precedence.
let passwords = PasswordSet(default: newPassword, commits: [1: oldPassword])
try secret.extract(to: "restored", options: ExtractOptions(passwords: passwords))

try secret.encryptCommits(from: 2, to: 3, newPassword: newPassword, scope: .data, passwords: passwords)
try secret.decryptCommits(from: 1, to: 3, passwords: passwords, output: "plain.zar")
```

`EncryptionScope.data` leaves the file list readable without a password.
Listing skips commits whose headers cannot be unlocked; wrong passwords fail
authentication. With `AddOptions.encryption`, the new commit's password is also
the default password for existing commits, so supply other passwords in
`PasswordSet.commitPasswords`.

Passwords are passed to zarlib as UTF-8 JSON. CoreZAR clears its serialized
request buffers after every call, but Swift `String` values cannot be wiped:
read passwords from a secure prompt and never log them.

### Searching and in-memory extraction

```swift
for file in try archive.grep("(?i)TODO|FIXME", files: "*.swift", before: 1, after: 1) {
    for line in file.lines where line.isMatch {
        print("\(file.path):\(line.lineNumber): \(line.text)")
    }
}

let small = try archive.extractToMemory(
    options: MemoryExtractOptions(filters: PathFilters(includeFiles: ["*.json"]), sizeLimit: 4096))
```

`grep` uses `fancy_regex` byte regexes (lookaround and backreferences are
supported) and returns the raw line bytes; `text` decodes them as UTF-8.
`extractToMemory` transfers content as JSON and is meant for small files; use
`extractFile` to stream large ones.

### Custom metadata

```swift
try archive.updateCustomMetadata(set: ["project": "example", "revision": 3, "ratio": 0.5])
let metadata: [String: MetadataValue] = try archive.customMetadata()
try archive.updateCustomMetadata(remove: ["ratio"])
```

Values are strings, signed 64-bit integers, or finite doubles. Updates append a
commit without file changes and require an unencrypted archive.

### Streaming

`ZARReadable`, `ZARWritable` and `ZARSeekable` are class protocols with
synchronous `read(into:)`, `write(_:)` and `seek(offset:from:)` methods.
`ZARMemoryStream` (an in-memory buffer) and `ZARFileStream` (a `FileHandle`)
implement all three.

```swift
let buffer = ZARMemoryStream()
try ZARArchive.create(
    writingTo: buffer,
    inputs: [ZARStreamInput(path: "hello.txt", reader: ZARMemoryStream(Array("hello".utf8)))],
    encoding: EncodingOptions(blockSize: 1 << 20),
    encryption: Encryption(password: password))

buffer.position = 0
let output = try ZARFileStream(creatingAt: "hello.txt")
let written = try ZARArchive.extractFile("hello.txt", from: buffer, to: output, passwords: PasswordSet(default: password))
try output.close()
```

The archive stream must start empty (creation) or at offset zero (extraction)
and be seekable. Streaming creation does not deduplicate content or record
filesystem metadata, and automatic block sizing (`blockSize: 0`) is not
supported. If a stream throws, the operation throws a `ZARStreamError` holding
the stream's error and zarlib's message. A failed operation can leave partial
output; callers own and close their streams.

### Errors and the JSON dispatcher

Operations throw `ZARError` with a `code` (`operationFailed`,
`invalidArgument`, `internalPanic`, `invalidRequest`, `invalidResponse`) and the
message produced by zarlib. `ZARLibrary.executeJSON(_:request:)` exposes the raw
JSON dispatcher for any request documented in the [C guide](../czarlib/README.md):

```swift
let json = try ZARLibrary.executeJSON("info_archive", request: #"{"archive":"backup.zar"}"#)
```

All calls are synchronous and may be made concurrently from multiple threads;
run them off the main thread (for example in a `Task.detached`) in UI apps. Do
not modify an archive while another operation reads it.

## Tests

`swift test` runs [`Tests/CoreZARTests`](./Tests/CoreZARTests/CoreZARTests.swift)
against the native library: creation, add/remove/join/undo, listing, info,
check, diff, commit selection and details, filesystem and in-memory extraction,
grep, custom metadata, AES-GCM and ChaCha20-Poly1305 encryption with per-commit
passwords, cross-commit references, streaming with memory and file streams,
callback error propagation, and the JSON encoder and parser. They pass on
macOS, glibc Linux (x86_64 and arm64), and the iOS Simulator.

## Layout

| Path | Contents |
| --- | --- |
| `Sources/CZarLib` | Clang module map over `czarlib/include/czarlib.h` |
| `Sources/CZarLibWASISupport` | WASI-only pthread fallbacks needed by the Rust standard library |
| `Sources/CoreZAR` | Swift API |
| `Tests/CoreZARTests` | XCTest suite |
| `Scripts/` | Native build scripts |
| `XCFrameworks/` | Output of `build-xcframework.sh` (ignored by Git) |
