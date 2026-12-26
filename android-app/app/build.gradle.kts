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
        versionCode = 23
        versionName = "2.3"
    }
    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro"
            )
        }
    }
    buildFeatures { compose = true }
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
    implementation("androidx.lifecycle:lifecycle-runtime-compose:2.8.7")
}
