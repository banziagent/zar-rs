# ZAR Android AAR

For Kotlin entry points and the Java API relationship, see the
[Android API reference](./API.md).

The `zarlib-android` Kotlin library packages the JNI API and Rust archive
engine as an Android AAR. It reuses the Java API documented in
[`jzarlib-jni`](../jzarlib-jni/README.md), with `org.zar.jarlib.android.Zar`
as a Kotlin entry point. For a complete application built on this AAR, see
[ZAR Archive Manager for Android](../../apps/zar-archive-manager/README.md).

The AAR supports Android API 33 and newer, with native libraries for
`arm64-v8a` and `x86_64`. It does not include 32-bit ARM (`armeabi-v7a`).

## Build

Install JDK 17, Gradle 9.9.4, Android SDK Platform 35, Android SDK Build Tools
36.0.0, Android NDK 30.0.16248370 (r30), and the Rust targets:

```sh
rustup target add aarch64-linux-android x86_64-linux-android
export ANDROID_NDK_HOME=/path/to/android-ndk-r30
gradle -p bindings/android assembleRelease
```

The AAR is written to
`bindings/android/build/outputs/aar/zarlib-android-release.aar`. The Gradle
build compiles `czarlib` and the JNI shim for both ABIs and packages
`libczarlib.so` and `libzarlib_jni.so` together.

## Use

Add the AAR to an Android app's dependencies, then call the Kotlin dispatcher:

```kotlin
import org.zar.jarlib.android.Zar

val result = Zar.execute(
    "info_archive",
    """{"archive":"backup.zar"}""",
)
```

The complete Java API is also available as
`org.zar.jarlib.jni.ZarLibrary`. It provides operation-specific methods,
streaming APIs, callbacks, and the same JSON request schema as `czarlib`.
The JNI library loader uses Android's native library search path on ART.
