plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    id("org.jetbrains.kotlin.plugin.compose")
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
            // R8 strips the unused parts of Compose and the icon set.
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
            // Sideloaded build; replace with a real key before distributing.
            signingConfig = signingConfigs.getByName("debug")
        }
    }

    buildFeatures {
        compose = true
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
    // Wireless ADB with the existing authorized key. Pairing is deliberately omitted.
    implementation("com.github.MuntashirAkon:libadb-android:3.1.1") {
        exclude(group = "com.github.MuntashirAkon.spake2-java")
    }
    implementation("org.bouncycastle:bcpkix-jdk15to18:1.81")
    testImplementation("junit:junit:4.13.2")

    val composeBom = platform("androidx.compose:compose-bom:2025.10.01")
    implementation(composeBom)
    implementation("androidx.activity:activity-compose:1.11.0")
    implementation("androidx.compose.foundation:foundation")
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.material:material-icons-extended")
    // Material 3 components designed for TV (focus, D-pad, 10-foot sizing).
    implementation("androidx.tv:tv-material:1.0.1")
}
