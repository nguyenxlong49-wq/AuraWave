param([switch]$Release)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$androidDir = Join-Path $root 'android-app'
$gradlew = Join-Path $androidDir 'gradlew.bat'
$gradleCmd = if (Test-Path $gradlew) { $gradlew } else { (Get-Command gradle -ErrorAction SilentlyContinue)?.Source }
if (-not $gradleCmd) {
    throw 'Install JDK 17 + Gradle 8.11.1 (or add gradlew.bat) and set ANDROID_HOME to Android SDK 35.'
}
Push-Location $androidDir
try {
    & $gradleCmd testDebugUnitTest
    if ($LASTEXITCODE -ne 0) { throw 'Android unit tests failed.' }
    $task = if ($Release) { 'assembleRelease' } else { 'assembleDebug' }
    & $gradleCmd $task
    if ($LASTEXITCODE -ne 0) { throw 'APK build failed.' }
    $apkDir = Join-Path $androidDir (if ($Release) { 'app\build\outputs\apk\release' } else { 'app\build\outputs\apk\debug' })
    $apk = Get-ChildItem -Path $apkDir -Filter '*.apk' -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($apk) {
        $releaseDir = Join-Path $root 'release'
        New-Item -ItemType Directory -Force -Path $releaseDir | Out-Null
        $dest = Join-Path $releaseDir 'AuraWave-MinimalGlass-Android.apk'
        Copy-Item -Force $apk.FullName $dest
        Write-Output "APK_READY: $dest"
    }
} finally { Pop-Location }
