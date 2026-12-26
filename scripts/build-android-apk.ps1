param([switch]$Release)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$gradle = Get-Command gradle -ErrorAction SilentlyContinue
if (-not $gradle) { throw 'Install Gradle 8.11.1 and JDK 17, then set ANDROID_HOME to Android SDK 35.' }
Push-Location (Join-Path $root 'android-app')
try {
    & $gradle.Source testDebugUnitTest
    if ($LASTEXITCODE -ne 0) { throw 'Android unit tests failed.' }
    if ($Release) { & $gradle.Source assembleRelease }
    else { & $gradle.Source assembleDebug }
    if ($LASTEXITCODE -ne 0) { throw 'APK build failed.' }
} finally { Pop-Location }
