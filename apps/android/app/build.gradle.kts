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
        versionCode = 1
        versionName = "0.1.0"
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
