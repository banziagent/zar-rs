# ZAR Archive Manager for Android

A full archive-manager application built with the same AppCompat, Material Components, RecyclerView, ViewModel, SAF, and JNI stack as `apps/zarlib-android-example`. The reference example is unchanged.

## Features

- Open `.zar` documents through Android's Storage Access Framework and reopen up to 20 recent archives.
- Create archives from multiple documents or a folder, with commit details, compression, block size, metadata, special-file, strict-validation, and fnmatch filter options.
- Browse directories with breadcrumbs, filtering, multi-selection, entry details, and commit snapshots.
- Add files or folders, remove entries, rename entries, and save changes in place or with Save As. Modified archives are marked dirty until saved.
- Extract a complete archive or selected entries, optionally as a dry run. Choose the commit, collision and existing-file policies, metadata restoration, validation behavior, top-level stripping, and filters.
- Inspect and edit commit history: join, remove, undo, encrypt, re-encrypt, decrypt, compare commits, edit names/descriptions, and inspect cross-commit references.
- Unlock archives with a default password or individual commit passwords. Credentials are session-only and are never written to preferences or recent-file records.
- Test archives with optional recovery, read/edit typed custom metadata, and export to supported foreign compression methods.
- Inspect one detailed archive-information view from Tools, History, or Alt+I, including sizes, references, metadata, commits, encryption states, and lazily loaded block details.
- Search file contents with context lines in a dedicated results window with grouped matches, progress, cancellation, empty states, and inline errors.
- Run a cancellable creation/extraction benchmark with file counts, sizes, ratio, timings, and throughput.
- Material 3 interface with System, Light, Dark, and Catppuccin Latte/Frappe/Macchiato/Mocha themes; Crystal and Flat icon variants; and 1.0–2.0 text-scale settings.
- Background progress, cooperative cancellation, overwrite confirmation (Yes/No/Yes to all/No to all/Cancel), inline validation, accessible labels, and rotation-safe retained operations.

## Project structure

- `model/`: archive models, JSON parsing, directory logic, and validation.
- `core/`: retained session state, JNI requests, background operations, credentials, settings, and SAF transport.
- `ui/`: activity, screens, adapters, pickers, and validated Material dialogs.
- `app/src/androidTest/`: dependency-free on-device tests and the `ZarTestRunner` instrumentation runner.

Archive operations run synchronously through `org.zar.jarlib.jni.ZarLibrary`, always away from the main thread. SAF documents and folders are staged in app-private temporary storage while native code runs. No broad filesystem permission is requested.

## Build

Install a full JDK 25 (not an embedded JRE), Gradle 9.9.4, Android SDK Platform 35, Build Tools 36.0.0, NDK 30.0.16248370 (r30), and the Rust targets `aarch64-linux-android` and `x86_64-linux-android`. The Gradle daemon is configured for JDK 25; application source and bytecode still target Java 17.

```sh
rustup target add aarch64-linux-android x86_64-linux-android
export JAVA_HOME=/path/to/jdk-25
export PATH="$JAVA_HOME/bin:$PATH"
export ANDROID_HOME=/path/to/Android/Sdk
export ANDROID_NDK_HOME=/path/to/android-ndk-r30
gradle --no-daemon -p apps/zar-archive-manager -Dorg.gradle.java.home="$JAVA_HOME" :app:assembleDebug :app:assembleDebugAndroidTest
```

The app and tests are written to:

- `apps/zar-archive-manager/app/build/outputs/apk/debug/app-debug.apk`
- `apps/zar-archive-manager/app/build/outputs/apk/androidTest/debug/app-debug-androidTest.apk`

The Android binding builds `libczarlib.so` and `libzarlib_jni.so` for `arm64-v8a` and `x86_64` as part of the build.

## Test on a device or emulator

```sh
adb install -r apps/zar-archive-manager/app/build/outputs/apk/debug/app-debug.apk
adb install -r apps/zar-archive-manager/app/build/outputs/apk/androidTest/debug/app-debug-androidTest.apk
adb shell am instrument -w -r org.zar.manager.test/org.zar.manager.test.ZarTestRunner
```

The 17 tests cover directory browsing and summaries, validation, JSON parsing, commit ranges, archive-information parsing and shortcuts, Find result parsing, create/add/extract requests, encryption behavior, filter merging, password lifecycle, staged names, settings, recents, event delivery, and a real encrypted JNI create/list/extract round-trip with wrong-password rejection.

## Platform notes and limitations

- Android API 33 or newer is required. Only `arm64-v8a` and `x86_64` are packaged; 32-bit ARM is not supported.
- SAF providers cannot recreate Unix symbolic links or device entries. Such entries are rejected when copying extracted output to a SAF destination. Private scratch storage used by the benchmark can include them when supported by the host.
- Cancellation is cooperative and does not roll back partial output. Temporary app-private files are removed when the operation finishes.
- Passwords must cross the JNI JSON API as strings. They are held only for the current session, never logged, and cleared on close, but the Android/JVM runtime does not guarantee the same memory zeroization as Rust's `Zeroizing` type.
- Export encryption depends on the selected foreign format and compression method; unsupported combinations report the native error in the UI.
