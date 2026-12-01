plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    id("org.jetbrains.kotlin.plugin.compose")
}

// Signing comes from the environment (GitHub secrets); without it the
// release build falls back to the debug key so local builds still work.
val ks = System.getenv("BRAMBLE_KEYSTORE")

android {
    namespace = "dev.bramble.app"
    compileSdk = 35
    defaultConfig {
        applicationId = "dev.bramble.app"
        minSdk = 29
        targetSdk = 35
        versionCode = (System.getenv("BRAMBLE_VERSION_CODE") ?: "1").toInt()
        versionName = System.getenv("BRAMBLE_VERSION_NAME") ?: "0.1.0"
        ndk { abiFilters += "arm64-v8a" }
    }
    signingConfigs {
        if (ks != null) create("release") {
            storeFile = file(ks)
            storePassword = System.getenv("BRAMBLE_KEYSTORE_PASS")
            keyAlias = "bramble"
            keyPassword = System.getenv("BRAMBLE_KEYSTORE_PASS")
        }
    }
    buildTypes {
        release {
            isMinifyEnabled = false
            signingConfig = if (ks != null) signingConfigs.getByName("release") else signingConfigs.getByName("debug")
        }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    kotlinOptions { jvmTarget = "17" }
    buildFeatures { compose = true; buildConfig = true }
}

dependencies {
    val bom = platform("androidx.compose:compose-bom:2024.12.01")
    implementation(bom)
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.foundation:foundation")
    implementation("androidx.compose.material3:material3")
    implementation("androidx.activity:activity-compose:1.9.3")
    implementation("androidx.core:core-ktx:1.15.0")
}
