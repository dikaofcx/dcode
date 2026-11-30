import org.gradle.api.file.DirectoryProperty
import org.gradle.api.tasks.Exec
import org.gradle.api.tasks.OutputDirectory

plugins {
    id("com.android.application")
}

abstract class BuildRustTask : Exec() {
    @get:OutputDirectory
    abstract val outputDirectory: DirectoryProperty
}

val repositoryRoot = rootProject.projectDir.parentFile
val rustOutput = layout.buildDirectory.dir("generated/rustJniLibs")
val buildRust = tasks.register<BuildRustTask>("buildRust") {
    workingDir = repositoryRoot
    inputs.files(
        repositoryRoot.resolve("Cargo.toml"),
        repositoryRoot.resolve("Cargo.lock"),
        repositoryRoot.resolve("rust-toolchain.toml"),
        repositoryRoot.resolve("crates"),
        repositoryRoot.resolve("android/rust-bridge"),
        repositoryRoot.resolve("android/build-rust.sh"),
    )
    outputDirectory.set(rustOutput)
    commandLine(
        "bash",
        "android/build-rust.sh",
        outputDirectory.get().asFile.absolutePath,
    )
}

android {
    namespace = "com.dikaofcx.dcode"
    compileSdk {
        version = release(37) {
            minorApiLevel = 0
        }
    }
    buildToolsVersion = "37.0.0"
    ndkVersion = "28.2.13676358"

    defaultConfig {
        applicationId = "com.dikaofcx.dcode"
        minSdk = 26
        targetSdk = 36
        versionCode = 26
        versionName = "0.4.0-beta.23"
        ndk {
            abiFilters += listOf("arm64-v8a", "armeabi-v7a", "x86_64", "x86")
        }
    }

    buildTypes {
        debug {
            isMinifyEnabled = false
        }
        release {
            isMinifyEnabled = false
        }
    }
}

androidComponents {
    onVariants { variant ->
        variant.sources.jniLibs?.addGeneratedSourceDirectory(
            buildRust,
            BuildRustTask::outputDirectory,
        )
    }
}
