plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

// The agent is the Rust `hyperion-capture` binary built by `just android-build`.
// It is copied into generated assets at build time and never committed.
val agentBinary = rootProject.file("../../target/armv7-linux-androideabi/release/hyperion-capture")
val agentAssetsDir = layout.buildDirectory.dir("generated/agentAssets")

val copyAgent by tasks.registering(Copy::class) {
    description = "Copies the Android build of hyperion-capture into the app's assets."
    val source = agentBinary
    doFirst {
        require(source.isFile) {
            "Missing ${source.path}. Build the agent first with `just android-build`."
        }
    }
    from(source)
    into(agentAssetsDir)
}

android {
    namespace = "io.github.patrikthedev.hyperioncapture"
    compileSdk = 36

    defaultConfig {
        applicationId = "io.github.patrikthedev.hyperioncapture"
        minSdk = 30
        targetSdk = 34
        versionCode = 1
        versionName = "0.0.7"
    }

    buildTypes {
        release {
            isMinifyEnabled = false
            // Sideloaded build; replace with a real key before distributing.
            signingConfig = signingConfigs.getByName("debug")
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    sourceSets["main"].assets.srcDir(agentAssetsDir)

    androidResources {
        // Keep the executable byte-identical so its SHA-256 matches the pushed copy.
        noCompress += ""
    }
}

kotlin {
    compilerOptions {
        jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17)
    }
}

tasks.named("preBuild") { dependsOn(copyAgent) }

dependencies {
    implementation("dev.mobile:dadb:2.0.0")
}
