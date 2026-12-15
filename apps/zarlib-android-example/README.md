# ZAR Android example app

This minimal Android app demonstrates the Kotlin AAR in
[`bindings/android`](../../bindings/android/README.md). It can:

- Open and browse a `.zar` archive through Android's document picker.
- Create an archive from multiple selected files or a folder. Choose the output folder and archive filename through the document picker.
- Extract the whole archive or multiple selected files and folders to a chosen destination folder.
- Open password-protected archives by entering the archive password before opening.

The app and binding require Android API 33 or newer and support `arm64-v8a`
and `x86_64`.

## Build and run

Install JDK 17, Gradle 9.9.4, Android SDK Platform 35, Android SDK Build Tools
36.0.0, Android NDK 30.0.16248370 (r30), and the Rust targets
`aarch64-linux-android` and `x86_64-linux-android`. Set `ANDROID_NDK_HOME`,
then build from the repository root:

```sh
export ANDROID_NDK_HOME=/path/to/android-ndk-r30
gradle --no-daemon -p apps/zarlib-android-example :app:assembleDebug
```

Install the debug APK on a supported device or emulator. The Android Gradle
project includes the local AAR project and builds its JNI libraries as part of
the app build.

The example uses Android's Storage Access Framework to select files and folders
and to choose output destinations. Those user-granted URI permissions provide
the required read/write access; the app does not request broad filesystem
permissions. Selected content and extracted entries are staged in app-private
temporary storage while the native archive API runs.
