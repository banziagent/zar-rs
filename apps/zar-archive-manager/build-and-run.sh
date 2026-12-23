#!/usr/bin/sh

# Use a full JDK, not the VS Code embedded JRE.
export JAVA_HOME=/usr/lib/jvm/jdk-25
export PATH="$JAVA_HOME/bin:$PATH"

export ANDROID_HOME=/home/martin/Android/Sdk
export ANDROID_NDK_HOME=/media/intenso/android-ndk-r30

# Required for the native Rust libraries; already installed on this machine.
rustup target add aarch64-linux-android x86_64-linux-android

GRADLE=/home/martin/.gradle/wrapper/dists/gradle-9.9.4-bin/cz5288b31tb0e8cpplasp7z5l/gradle-9.9.4/bin/gradle

"$GRADLE" --no-daemon -p apps/zar-archive-manager -Dorg.gradle.java.home="$JAVA_HOME" :app:assembleDebug

adb install -r /home/martin/Rust/zar-rs/apps/zar-archive-manager/app/build/outputs/apk/debug/app-debug.apk
adb shell am start -n org.zar.manager/org.zar.manager.ui.MainActivity
