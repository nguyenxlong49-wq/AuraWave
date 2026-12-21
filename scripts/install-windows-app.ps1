$ErrorActionPreference = "Stop"

$projectRoot = Split-Path -Parent $PSScriptRoot
$installDir  = Join-Path $env:LOCALAPPDATA "Programs\AuraWave"
$resDir      = Join-Path $installDir "resources"
$legacyApp   = Join-Path $resDir "app"
$binDir      = Join-Path $resDir "bin"
$electronSrc = Join-Path $projectRoot "node_modules\electron\dist"
$asarSrc     = Join-Path $projectRoot "release\app.asar"

Write-Host "[1/5] Preparing OWASP MASVS hardened AuraWave installation at $installDir ..."
$runningProcs = @(
  Get-Process -Name "AuraWave" -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$installDir*" }
  Get-Process -Name "aurawave-server" -ErrorAction SilentlyContinue
)
if ($runningProcs.Count -gt 0) {
  $runningProcs | Stop-Process -Force -ErrorAction SilentlyContinue
  $runningProcs | Wait-Process -Timeout 5 -ErrorAction SilentlyContinue
  Start-Sleep -Milliseconds 900
}

$exePath = Join-Path $installDir "AuraWave.exe"
$needRuntimeCopy = -not (Test-Path $exePath)

if ($needRuntimeCopy) {
  if (Test-Path $installDir) {
    Remove-Item -Recurse -Force $installDir
  }
  New-Item -ItemType Directory -Force -Path $installDir | Out-Null

  Write-Host "[2/5] Copying Electron Windows runtime ..."
  Copy-Item -Path "$electronSrc\*" -Destination $installDir -Recurse -Force
  if (Test-Path (Join-Path $resDir "default_app.asar")) {
    Remove-Item -Force (Join-Path $resDir "default_app.asar")
  }
  Rename-Item -Path (Join-Path $installDir "electron.exe") -NewName "AuraWave.exe" -Force
} else {
  Write-Host "[2/5] Refreshing Electron locales & removing unpacked plaintext app folder ..."
  New-Item -ItemType Directory -Force -Path (Join-Path $installDir "locales") | Out-Null
  Copy-Item -Path (Join-Path $electronSrc "locales\*") -Destination (Join-Path $installDir "locales") -Force
  if (Test-Path $legacyApp) {
    Remove-Item -Recurse -Force $legacyApp
  }
}

Write-Host "[3/5] Installing obfuscated app.asar & stripped native Rust binaries ..."
if (-not (Test-Path $asarSrc)) {
  throw "Protected release\app.asar not found. Run 'node scripts/build-protected-asar.mjs' first."
}
New-Item -ItemType Directory -Force -Path $binDir | Out-Null
Copy-Item -Path $asarSrc -Destination (Join-Path $resDir "app.asar") -Force
Copy-Item -Path (Join-Path $projectRoot "electron\aurawave-server.exe") -Destination (Join-Path $binDir "aurawave-server.exe") -Force
Copy-Item -Path (Join-Path $projectRoot "electron\icon.ico") -Destination (Join-Path $installDir "AuraWave.ico") -Force

$ytdlpSrc = Join-Path $projectRoot "server\bin\yt-dlp.exe"
if (-not (Test-Path $ytdlpSrc)) {
  Write-Host "Downloading official yt-dlp.exe extractor ..."
  New-Item -ItemType Directory -Force -Path (Split-Path $ytdlpSrc) | Out-Null
  Invoke-WebRequest -UseBasicParsing -Uri "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp.exe" -OutFile $ytdlpSrc
}
if (Test-Path $ytdlpSrc) {
  Copy-Item -Path $ytdlpSrc -Destination (Join-Path $binDir "yt-dlp.exe") -Force
}

$rceditExe = Join-Path $projectRoot "node_modules\rcedit\bin\rcedit-x64.exe"
if ($needRuntimeCopy -and (Test-Path $rceditExe)) {
  Write-Host "[4/5] Embedding custom icon & product metadata into AuraWave.exe ..."
  & $rceditExe $exePath `
    --set-icon (Join-Path $installDir "AuraWave.ico") `
    --set-version-string "ProductName" "AuraWave" `
    --set-version-string "FileDescription" "AuraWave Music Player (MASVS Secured)" `
    --set-version-string "CompanyName" "AuraWave" `
    --set-file-version "2.2.0" `
    --set-product-version "2.2.0"
}

Write-Host "[5/5] Refreshing Windows Desktop & Start Menu shortcuts ..."
$wsh = New-Object -ComObject WScript.Shell
$iconFile = Join-Path $installDir "AuraWave.ico"

$desktopLnk = Join-Path ([Environment]::GetFolderPath("Desktop")) "AuraWave.lnk"
$sc1 = $wsh.CreateShortcut($desktopLnk)
$sc1.TargetPath = $exePath
$sc1.WorkingDirectory = $installDir
$sc1.IconLocation = "$iconFile,0"
$sc1.Description = "AuraWave — Nghe nhạc Full-Track & Apple Lyrics (MASVS Encrypted)"
$sc1.Save()

$startMenuLnk = Join-Path ([Environment]::GetFolderPath("Programs")) "AuraWave.lnk"
$sc2 = $wsh.CreateShortcut($startMenuLnk)
$sc2.TargetPath = $exePath
$sc2.WorkingDirectory = $installDir
$sc2.IconLocation = "$iconFile,0"
$sc2.Description = "AuraWave — Nghe nhạc Full-Track & Apple Lyrics (MASVS Encrypted)"
$sc2.Save()

Write-Host "INSTALL_DONE"
Write-Host "EXE: $exePath"
