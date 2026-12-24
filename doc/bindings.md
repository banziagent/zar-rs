# Language bindings and runtime packages

`zarlib` is available through language bindings and as a WASI component. The
bindings expose archive operations through their language-specific interfaces.
This page covers shared runtime and portability notes. Each package README
contains setup instructions and examples; package-specific API references
document the public interfaces.

| Package | Language/runtime | Mechanism | Guide |
| --------- | ---------- | ----------- | ------- |
| **pyzarlib** | Python | PyO3 extension module | [README](../bindings/pyzarlib/README.md), [API reference](../bindings/pyzarlib/API.md) |
| **czarlib** | C | JSON and streaming C ABI (shared/static library and header) | [README](../bindings/czarlib/README.md), [API reference](../bindings/czarlib/API.md) |
| **cxxzarlib** | C++ | CXX bridge | [README](../bindings/cxxzarlib/README.md), [API reference](../bindings/cxxzarlib/API.md) |
| **gozarlib** | Go | cgo over `czarlib` | [README](../bindings/gozarlib/README.md), [API reference](../bindings/gozarlib/API.md) |
| **luazarlib** | Lua 5.4 | Lua C module over `czarlib` | [README](../bindings/luazarlib/README.md), [API reference](../bindings/luazarlib/API.md) |
| **jzarlib-ffm** | Java 25+ | Foreign Function & Memory API over `czarlib` | [README](../bindings/jzarlib-ffm/README.md), [API reference](../bindings/jzarlib-ffm/API.md) |
| **jzarlib-jni** | Java | JNI shim over `czarlib` | [README](../bindings/jzarlib-jni/README.md), [API reference](../bindings/jzarlib-jni/API.md) |
| **zarlib-android** | Kotlin / Android | AAR with JNI libraries for arm64 and x86_64 | [README](../bindings/android/README.md), [API reference](../bindings/android/API.md) |
| **csharpzarlib** | C# (.NET 10) | P/Invoke over `czarlib` | [README](../bindings/csharpzarlib/README.md), [API reference](../bindings/csharpzarlib/API.md) |
| **CoreZAR** | Swift 6 | Swift package over the `czarlib` C ABI | [README](../bindings/swift/README.md), [API reference](../bindings/swift/API.md) |
| **wasizarlib** | WebAssembly / Node.js | WASI Preview 2 component with a WIT interface; Node support via Jco and the Preview 2 shim | [WASI README](../bindings/wasizarlib/README.md), [WASI API reference](../bindings/wasizarlib/API.md), [Node.js README](../bindings/wasizarlib/nodejs/README.md), [Node.js API reference](../bindings/wasizarlib/nodejs/API.md) |

## Shared runtime notes

The Go, Java, C#, and Lua wrappers load the `czarlib` shared library, which is
built with `cargo build -p czarlib`. The Swift package links a static
`czarlib` built by `bindings/swift/Scripts/BuildCZarLib.sh` (or
`BuildXCFramework.sh` for Apple devices). The C++ package uses a CXX bridge;
Python uses a PyO3 extension module.
The Android AAR packages the JNI shim and `czarlib` for `arm64-v8a` and
`x86_64`; it reuses the Java JNI API from `jzarlib-jni`.
The [Android example app](../apps/zarlib-android-example/README.md) demonstrates
opening, browsing, creating, and extracting archives through the AAR. The
full-featured [ZAR Archive Manager for Android](../apps/zar-archive-manager/README.md)
builds on the same binding with history, encryption, metadata, export, and
benchmark workflows.

For regular-file streaming, archive input or output must still be seekable.
A failed operation can leave a partial archive or extracted output. Streaming
APIs and their integrity/recovery behavior vary by binding; consult the
package-specific README and the
[streaming guide](./streaming.md).

The WASI component is built for `wasm32-wasip2`; its filesystem access is
limited to directories preopened by the server-side WASI runtime. Node.js
applications can run it through Jco and the Preview 2 shim. Node's built-in
`node:wasi` API is Preview 1 and does not directly run this component.

Custom metadata operations are exposed through the language operation APIs.
They read the effective key/value map and append a metadata-only commit when
values are updated. The operations currently require an unencrypted archive;
see the binding-specific API guide for request shapes and language types.
