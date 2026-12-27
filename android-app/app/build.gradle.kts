plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    id("org.jetbrains.kotlin.plugin.compose")
}
val hasGlassUi = rootProject.file("ui/build.gradle.kts").exists() &&
    rootProject.file("designsystem/build.gradle.kts").exists()
android {
    namespace = "dev.aurawave.app"
    compileSdk = 35
    defaultConfig {
        applicationId = "dev.aurawave.app"
        minSdk = 29
        targetSdk = 35
        versionCode = 35
        versionName = "3.10"
    }
    signingConfigs {
        create("release") {
            val ksPath = System.getenv("AURAWAVE_KEYSTORE_PATH")
            if (!ksPath.isNullOrBlank() && file(ksPath).exists()) {
                storeFile = file(ksPath)
                storePassword = System.getenv("AURAWAVE_KEYSTORE_PASS") ?: ""
                keyAlias = System.getenv("AURAWAVE_KEY_ALIAS") ?: "aurawave"
                keyPassword = System.getenv("AURAWAVE_KEY_PASS") ?: ""
                enableV2Signing = true
                enableV3Signing = true
            }
        }
    }
    buildTypes {
        release {
            isDebuggable = false
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro"
            )
            val ksPath = System.getenv("AURAWAVE_KEYSTORE_PATH")
            if (!ksPath.isNullOrBlank() && file(ksPath).exists()) {
                signingConfig = signingConfigs.getByName("release")
            }
        }
    }
    buildFeatures {
        compose = true
        buildConfig = true
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    kotlinOptions { jvmTarget = "17" }
    sourceSets["main"].java.srcDir(if (hasGlassUi) "src/withUi/kotlin" else "src/withoutUi/kotlin")
}
dependencies {
    implementation(project(":core"))
    if (hasGlassUi) implementation(project(":ui"))
    implementation(platform("androidx.compose:compose-bom:2025.04.01"))
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.foundation:foundation")
    implementation("androidx.compose.material3:material3")
    implementation("androidx.activity:activity-compose:1.10.1")
    implementation("androidx.core:core-ktx:1.15.0")
    implementation("androidx.lifecycle:lifecycle-runtime-compose:2.8.7")
}
