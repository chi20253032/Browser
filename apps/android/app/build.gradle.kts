plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.plugin.compose")
}

android {
    namespace = "app.shizuku"
    compileSdk { version = release(37) { minorApiLevel = 1 } }
    buildFeatures { compose = true }
    defaultConfig {
        applicationId = "app.shizuku"
        minSdk = 30
        targetSdk = 36
        // Minutes, not a run's number: releases and ordinary builds count their runs apart, and Android refuses a lower number.
        versionCode = if (System.getenv("CI") != null) (System.currentTimeMillis() / 60_000).toInt() else 1
        versionName = "0.1.0"
    }
    // Android only updates an app in place when the new one has the same key. The owner chose to keep it here in the
    // open: every build works without any setup, but it does not prove who made an APK.
    signingConfigs.getByName("debug") {
        storeFile = rootProject.file("shizuku.p12")
        storeType = "PKCS12"
        storePassword = "shizuku"
        keyAlias = "shizuku"
        keyPassword = "shizuku"
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}
kotlin { jvmToolchain(17) }

dependencies {
    // Reads the computer's QR code without the camera permission.
    implementation("com.google.android.gms:play-services-code-scanner:16.1.0")
    implementation("androidx.webkit:webkit:1.14.0")
    // Google's own Material 3 Expressive.
    implementation(platform("androidx.compose:compose-bom:2026.12.00"))
    implementation("androidx.compose.material3:material3")
    implementation("androidx.compose.material:material-icons-core")
    implementation("androidx.activity:activity-compose:1.13.1")
}
