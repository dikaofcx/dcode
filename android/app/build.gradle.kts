import org.gradle.api.tasks.Exec

plugins {
    id("com.android.application")
}

val repositoryRoot = rootProject.projectDir.parentFile
val rustOutput = layout.buildDirectory.dir("generated/rustJniLibs")
val buildRust by tasks.registering(Exec::class) {
    workingDir = repositoryRoot
    inputs.files(
        repositoryRoot.resolve("Cargo.toml"),
        repositoryRoot.resolve("Cargo.lock"),
        repositoryRoot.resolve("rust-toolchain.toml"),
        repositoryRoot.resolve("crates"),
        repositoryRoot.resolve("android/rust-bridge"),
        repositoryRoot.resolve("android/build-rust.sh"),
    )
    outputs.dir(rustOutput)
    commandLine(
        "bash",
        "android/build-rust.sh",
        rustOutput.get().asFile.absolutePath,
    )
}

android {
    namespace = "com.dikaofcx.dcode"
    compileSdk = 36
    buildToolsVersion = "36.0.0"
    ndkVersion = "28.2.13676358"

    defaultConfig {
        applicationId = "com.dikaofcx.dcode"
        minSdk = 26
        targetSdk = 36
        versionCode = 4
        versionName = "0.4.0-beta.1"
        ndk {
            abiFilters += listOf("arm64-v8a")
        }
    }

    sourceSets.getByName("main").jniLibs.srcDir(rustOutput)

    buildTypes {
        debug {
            isMinifyEnabled = false
        }
        release {
            isMinifyEnabled = false
        }
    }
}

tasks.named("preBuild").configure {
    dependsOn(buildRust)
}
