plugins {
    id("com.android.library") version "8.13.2"
    id("org.jetbrains.kotlin.android") version "2.2.21"
}

val repoRoot = projectDir.resolve("../..").canonicalFile
val generatedJniLibs = layout.buildDirectory.dir("generated/jniLibs")
val generatedJniJava = layout.buildDirectory.dir("generated/jniJava")

val buildAndroidNative by tasks.registering(Exec::class) {
    val output = generatedJniLibs.get().asFile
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
    outputs.dir(output)
    workingDir(repoRoot)
    commandLine(
        "bash",
        repoRoot.resolve("bindings/android/build-android.sh").absolutePath,
        "--output",
        output.absolutePath,
    )
}

val copyJniJava by tasks.registering(Sync::class) {
    from(repoRoot.resolve("bindings/jzarlib-jni/src/main/java")) {
        include("org/zar/jarlib/jni/ZarException.java")
        include("org/zar/jarlib/jni/ZarLibrary.java")
    }
    into(generatedJniJava)
}

android {
    namespace = "org.zar.jarlib.android"
    compileSdk = 35

    defaultConfig {
        minSdk = 33
        ndk {
            abiFilters += setOf("arm64-v8a", "x86_64")
        }
    }

    sourceSets {
        getByName("main") {
            java.srcDir(generatedJniJava)
            jniLibs.srcDir(generatedJniLibs)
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

tasks.named("preBuild").configure {
    dependsOn(buildAndroidNative, copyJniJava)
}
