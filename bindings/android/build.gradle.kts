import org.gradle.api.file.DirectoryProperty
import org.gradle.api.tasks.Exec
import org.gradle.api.tasks.OutputDirectory

plugins {
    id("com.android.library")
}

abstract class BuildAndroidNativeTask : Exec() {
    @get:OutputDirectory
    abstract val outputDirectory: DirectoryProperty
}

val repoRoot = projectDir.resolve("../..").canonicalFile
val generatedJniLibs = layout.buildDirectory.dir("generated/jniLibs")
val generatedJniJava = layout.buildDirectory.dir("generated/jniJava")

val buildAndroidNative = tasks.register<BuildAndroidNativeTask>("buildAndroidNative") {
    outputDirectory.set(generatedJniLibs)
    inputs.files(
        fileTree(repoRoot) {
            include(
                "Cargo.toml",
                "Cargo.lock",
                "zarlib/**",
                "bindings/czarlib/**",
                "bindings/jzarlib-jni/src/main/c/**",
                "bindings/android/build-android.sh",
            )
        },
    )
    workingDir(repoRoot)
    commandLine(
        "bash",
        repoRoot.resolve("bindings/android/build-android.sh").absolutePath,
        "--output",
        generatedJniLibs.get().asFile.absolutePath,
    )
}

val copyJniJava = tasks.register<Sync>("copyJniJava") {
    from(repoRoot.resolve("bindings/jzarlib-jni/src/main/java")) {
        include("org/zar/jarlib/jni/ZarException.java")
        include("org/zar/jarlib/jni/ZarLibrary.java")
    }
    into(generatedJniJava)
}

android {
    namespace = "org.zar.jarlib.android"
    compileSdk = 35
    ndkVersion = "30.0.16248370"

    defaultConfig {
        minSdk = 33
        ndk {
            abiFilters += setOf("arm64-v8a", "x86_64")
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

kotlin {
    compilerOptions {
        jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17)
    }
}

androidComponents {
    onVariants { variant ->
        variant.sources.java?.addGeneratedSourceDirectory(copyJniJava) {
            it.destinationDirectory
        }
        variant.sources.jniLibs?.addGeneratedSourceDirectory(buildAndroidNative) {
            it.outputDirectory
        }
    }
}
