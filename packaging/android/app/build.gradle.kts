// The Android app: a thin host (QuietActivity, vendor/gpui_android's GpuiActivity) around the Rust
// library packaging/android/build-rust.sh puts in jniLibs. Version from the root Cargo.toml.
// Release signing comes from the environment (packaging/android/apk.sh reads the keystore out of
// the keychain); without it the release APK is left unsigned.
plugins { id("com.android.application") }

val cargoVersion: String = rootDir.resolve("../../Cargo.toml").readLines()
    .first { it.startsWith("version = ") }.substringAfter('"').substringBefore('"')
// 0.2.3 -> 2003; a release candidate's suffix ignored.
val versionNumber = cargoVersion.substringBefore('-').split('.').map { it.toInt() }.let { (a, b, c) -> a * 1_000_000 + b * 1_000 + c }

android {
    namespace = "com.s1dashu.quietmd"
    compileSdk = 36
    ndkVersion = "27.1.12297006"
    defaultConfig {
        applicationId = "com.s1dashu.quietmd"
        minSdk = 29
        targetSdk = 36
        versionCode = versionNumber
        versionName = cargoVersion
        // Sign in with Google: the web client, the audience the service accepts (cloud/api wrangler.jsonc).
        buildConfigField("String", "GOOGLE_SERVER_CLIENT_ID", "\"314653000605-98hl6bdas5pa6t4ad6molvkcujpq9set.apps.googleusercontent.com\"")
    }
    buildFeatures { buildConfig = true }
    signingConfigs {
        create("release") {
            System.getenv("QUIET_ANDROID_KEYSTORE")?.let { storeFile = file(it) }
            storePassword = System.getenv("QUIET_ANDROID_KEYSTORE_PASSWORD")
            keyAlias = System.getenv("QUIET_ANDROID_KEY_ALIAS") ?: "quiet"
            keyPassword = System.getenv("QUIET_ANDROID_KEYSTORE_PASSWORD")
        }
    }
    buildTypes {
        release {
            isMinifyEnabled = false
            if (System.getenv("QUIET_ANDROID_KEYSTORE") != null) signingConfig = signingConfigs.getByName("release")
        }
    }
    sourceSets["main"].kotlin.srcDir("../../../vendor/gpui_android/android/src/main/kotlin")
    compileOptions { sourceCompatibility = JavaVersion.VERSION_17; targetCompatibility = JavaVersion.VERSION_17 }
    packaging { jniLibs.useLegacyPackaging = false }
    lint { abortOnError = false; checkReleaseBuilds = false }
}

dependencies {
    // FileProvider: a document handed to another app through the share sheet.
    implementation("androidx.core:core:1.17.0")
    // Sign in with Google through the system's account sheet (Credential Manager).
    implementation("androidx.credentials:credentials:1.6.0")
    implementation("androidx.credentials:credentials-play-services-auth:1.6.0")
    implementation("com.google.android.libraries.identity.googleid:googleid:1.2.0")
    // End-to-end encryption's recovery key, brought back on a new phone on the same Google account (BlockStore.kt).
    implementation("com.google.android.gms:play-services-auth-blockstore:16.4.0")
    // 扫码 when pairing a device: Google's code scanner, no camera permission (QuietActivity.scanQr).
    implementation("com.google.android.gms:play-services-code-scanner:16.1.0")
}
