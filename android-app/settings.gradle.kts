pluginManagement { repositories { google(); mavenCentral(); gradlePluginPortal() } }
dependencyResolutionManagement {
    repositoriesMode.set(RepositoriesMode.FAIL_ON_PROJECT_REPOS)
    repositories { google(); mavenCentral() }
}
rootProject.name = "AuraWave"
include(":app", ":core")
if (file("ui/build.gradle.kts").exists() && file("designsystem/build.gradle.kts").exists()) {
    include(":ui", ":designsystem")
}
