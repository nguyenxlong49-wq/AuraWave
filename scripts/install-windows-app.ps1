$ErrorActionPreference = "Stop"

$projectRoot = Split-Path -Parent $PSScriptRoot
$installDir  = Join-Path $env:LOCALAPPDATA "Programs\AuraWave"
$appResDir   = Join-Path $installDir "resources\app"
$electronSrc = Join-Path $projectRoot "node_modules\electron\dist"

Write-Host "[1/5] Preparing standalone AuraWave installation at $installDir ..."
# Close running installed AuraWave.exe & embedded Rust server if updating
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
$enPakPath = Join-Path $installDir "locales\en-US.pak"
$needRuntimeCopy = -not (Test-Path $exePath)

if ($needRuntimeCopy) {
  if (Test-Path $installDir) {
    Remove-Item -Recurse -Force $installDir
  }
  New-Item -ItemType Directory -Force -Path $installDir | Out-Null

  Write-Host "[2/5] Copying Electron Windows runtime ..."
  Copy-Item -Path "$electronSrc\*" -Destination $installDir -Recurse -Force
  if (Test-Path (Join-Path $installDir "resources\default_app.asar")) {
    Remove-Item -Force (Join-Path $installDir "resources\default_app.asar")
  }
  Rename-Item -Path (Join-Path $installDir "electron.exe") -NewName "AuraWave.exe" -Force
} else {
  Write-Host "[2/5] Reusing existing AuraWave Electron runtime & refreshing locales + app bundle ..."
  New-Item -ItemType Directory -Force -Path (Join-Path $installDir "locales") | Out-Null
  Copy-Item -Path (Join-Path $electronSrc "locales\*") -Destination (Join-Path $installDir "locales") -Force
  if (Test-Path $appResDir) {
    Remove-Item -Recurse -Force $appResDir
  }
}

Write-Host "[3/5] Installing self-contained AuraWave app bundle ..."
New-Item -ItemType Directory -Force -Path $appResDir | Out-Null
New-Item -ItemType Directory -Force -Path (Join-Path $appResDir "electron") | Out-Null
New-Item -ItemType Directory -Force -Path (Join-Path $appResDir "server\bin") | Out-Null

# Minimal clean production package.json
$prodPkg = @{
  name        = "aurawave-music"
  productName = "AuraWave"
  version     = "2.1.0"
  description = "AuraWave Music Player for Windows (Rust Backend)"
  main        = "electron/main.cjs"
} | ConvertTo-Json -Depth 4
[System.IO.File]::WriteAllText((Join-Path $appResDir "package.json"), $prodPkg, (New-Object System.Text.UTF8Encoding($false)))

Copy-Item -Path (Join-Path $projectRoot "dist") -Destination (Join-Path $appResDir "dist") -Recurse -Force
Copy-Item -Path (Join-Path $projectRoot "electron\main.cjs") -Destination (Join-Path $appResDir "electron\main.cjs") -Force
Copy-Item -Path (Join-Path $projectRoot "electron\preload.cjs") -Destination (Join-Path $appResDir "electron\preload.cjs") -Force
Copy-Item -Path (Join-Path $projectRoot "electron\aurawave-server.exe") -Destination (Join-Path $appResDir "electron\aurawave-server.exe") -Force
Copy-Item -Path (Join-Path $projectRoot "electron\icon.ico") -Destination (Join-Path $appResDir "electron\icon.ico") -Force
Copy-Item -Path (Join-Path $projectRoot "electron\icon.ico") -Destination (Join-Path $installDir "AuraWave.ico") -Force

$ytdlpSrc = Join-Path $projectRoot "server\bin\yt-dlp.exe"
if (-not (Test-Path $ytdlpSrc)) {
  Write-Host "Downloading official yt-dlp.exe extractor ..."
  New-Item -ItemType Directory -Force -Path (Split-Path $ytdlpSrc) | Out-Null
  Invoke-WebRequest -UseBasicParsing -Uri "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp.exe" -OutFile $ytdlpSrc
}
if (Test-Path $ytdlpSrc) {
  Copy-Item -Path $ytdlpSrc -Destination (Join-Path $appResDir "server\bin\yt-dlp.exe") -Force
}

# Stamp custom icon & metadata onto AuraWave.exe when newly created
$rceditExe = Join-Path $projectRoot "node_modules\rcedit\bin\rcedit-x64.exe"
if ($needRuntimeCopy -and (Test-Path $rceditExe)) {
  Write-Host "[4/5] Embedding custom icon & product metadata into AuraWave.exe ..."
  & $rceditExe $exePath `
    --set-icon (Join-Path $installDir "AuraWave.ico") `
    --set-version-string "ProductName" "AuraWave" `
    --set-version-string "FileDescription" "AuraWave Music Player" `
    --set-version-string "CompanyName" "AuraWave" `
    --set-file-version "2.1.0" `
    --set-product-version "2.1.0"
}

Write-Host "[5/5] Creating Windows Desktop & Start Menu shortcuts ..."
$wsh = New-Object -ComObject WScript.Shell
$iconFile = Join-Path $installDir "AuraWave.ico"

$desktopLnk = Join-Path ([Environment]::GetFolderPath("Desktop")) "AuraWave.lnk"
$sc1 = $wsh.CreateShortcut($desktopLnk)
$sc1.TargetPath = $exePath
$sc1.WorkingDirectory = $installDir
$sc1.IconLocation = "$iconFile,0"
$sc1.Description = "AuraWave — Nghe nhạc Full-Track & Apple Lyrics"
$sc1.Save()

$startMenuLnk = Join-Path ([Environment]::GetFolderPath("Programs")) "AuraWave.lnk"
$sc2 = $wsh.CreateShortcut($startMenuLnk)
$sc2.TargetPath = $exePath
$sc2.WorkingDirectory = $installDir
$sc2.IconLocation = "$iconFile,0"
$sc2.Description = "AuraWave — Nghe nhạc Full-Track & Apple Lyrics"
$sc2.Save()

Write-Host "INSTALL_DONE"
Write-Host "EXE: $exePath"
Write-Host "DESKTOP_SHORTCUT: $desktopLnk"
Write-Host "START_MENU_SHORTCUT: $startMenuLnk"
