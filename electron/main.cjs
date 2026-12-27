const { app, BrowserWindow, dialog, ipcMain, session, shell } = require('electron');
const { spawn, execFileSync } = require('child_process');
const crypto = require('crypto');
const path = require('path');
const net = require('net');
const fs = require('fs');

app.setAppUserModelId('com.aurawave.music');

const isCaptureMode = process.argv.includes('--capture-screenshots');
const isDevMode =
  !app.isPackaged &&
  (process.argv.includes('--dev') || process.env.AURAWAVE_DEV === '1');

function resolveUserDataDir() {
  try {
    const dir = path.join(app.getPath('appData'), 'AuraWave');
    fs.mkdirSync(dir, { recursive: true });
    return dir;
  } catch {
    return path.resolve(__dirname, '..');
  }
}

function appendRotatingLog(fileName, level, message) {
  try {
    const logsDir = path.join(resolveUserDataDir(), 'logs');
    fs.mkdirSync(logsDir, { recursive: true });
    const logFile = path.join(logsDir, fileName);
    try {
      const st = fs.statSync(logFile);
      if (st.size > 2 * 1024 * 1024) {
        const oldFile = `${logFile}.old`;
        try { fs.unlinkSync(oldFile); } catch {}
        fs.renameSync(logFile, oldFile);
      }
    } catch {}
    const clean = String(message || '').replace(/[\r\n]+/g, ' ').slice(0, 800);
    fs.appendFileSync(
      logFile,
      `[${new Date().toISOString()}] [${level}] ${clean}\n`,
      'utf8'
    );
  } catch {
    // ignore logging I/O error
  }
}

// Single-instance lock: launching AuraWave a second time focuses the existing window
// instead of failing with "Port 47831 is already used"
const gotSingleInstanceLock = isCaptureMode ? true : app.requestSingleInstanceLock();
if (!gotSingleInstanceLock) {
  app.quit();
}

// OWASP MASVS-AUTH-1: Cryptographically random 256-bit per-launch session secret
const SESSION_TOKEN = crypto.randomBytes(32).toString('hex');

let mainWindow = null;
let rustServerProc = null;

function isTrustedSender(event) {
  const url = (event.senderFrame && event.senderFrame.url) || '';
  if (url.startsWith('file://')) return true;
  if (isDevMode && url.startsWith('http://127.0.0.1:5173')) return true;
  return false;
}

ipcMain.on('security:get-token', (event) => {
  event.returnValue = isTrustedSender(event) ? SESSION_TOKEN : '';
});

function probeLocalPort(port) {
  return new Promise((resolve) => {
    const sock = net.createConnection({ host: '127.0.0.1', port });
    sock.setTimeout(350);
    sock.once('connect', () => {
      sock.destroy();
      resolve(true);
    });
    sock.once('timeout', () => {
      sock.destroy();
      resolve(false);
    });
    sock.once('error', () => {
      sock.destroy();
      resolve(false);
    });
  });
}

async function probeAuraWaveHealth(port) {
  try {
    const res = await fetch(`http://127.0.0.1:${port}/api/health`, {
      headers: { Accept: 'application/json' },
      signal: AbortSignal.timeout(750),
    });
    if (!res.ok) return null;
    const data = await res.json().catch(() => null);
    const isAuraWaveRust =
      data &&
      data.ok === true &&
      (data.backendLanguage === 'Rust' ||
        String(data.engine || '').startsWith('AuraWave'));
    return isAuraWaveRust ? data : null;
  } catch {
    return null;
  }
}

function resolveNativeBinaryPaths() {
  // Packaged ASAR mode places native binaries in `resources/bin/`
  const packagedBinDir = path.join(process.resourcesPath || '', 'bin');
  const packagedRust = path.join(packagedBinDir, 'aurawave-server.exe');
  const packagedYtdlp = path.join(packagedBinDir, 'yt-dlp.exe');

  if (fs.existsSync(packagedRust)) {
    return {
      rustExe: packagedRust,
      bundledYtdlp: packagedYtdlp,
      workDir: packagedBinDir,
    };
  }

  const devRoot = path.resolve(__dirname, '..');
  return {
    rustExe: path.join(__dirname, 'aurawave-server.exe'),
    bundledYtdlp: path.join(devRoot, 'server', 'bin', 'yt-dlp.exe'),
    workDir: devRoot,
  };
}

/** OWASP MASVS-RESILIENCE-1 & 3: Verify SHA-256 integrity of native Rust engine before spawning */
function verifyRustBinaryIntegrity(rustExePath) {
  const integrityFile = path.join(__dirname, 'rust-integrity.json');
  if (!fs.existsSync(integrityFile)) {
    return !app.isPackaged;
  }
  try {
    const meta = JSON.parse(fs.readFileSync(integrityFile, 'utf8'));
    if (!meta || typeof meta.sha256 !== 'string' || meta.sha256.length !== 64) {
      return false;
    }
    const actual = crypto
      .createHash('sha256')
      .update(fs.readFileSync(rustExePath))
      .digest('hex');
    return crypto.timingSafeEqual(
      Buffer.from(actual, 'hex'),
      Buffer.from(meta.sha256, 'hex')
    );
  } catch {
    return false;
  }
}

async function ensureEmbeddedAudioServer() {
  const userDataDir = resolveUserDataDir();

  const existingHealth = await probeAuraWaveHealth(47831);
  if (existingHealth) {
    if (existingHealth.sessionAuthEnforced && !isDevMode) {
      throw new Error(
        'Port 47831 is already used by another AuraWave backend session. Close the existing AuraWave process and try again.'
      );
    }
    return;
  }

  if (await probeLocalPort(47831)) {
    throw new Error(
      'Port 47831 is already in use by another local service. Close it before launching AuraWave.'
    );
  }

  const { rustExe, bundledYtdlp, workDir } = resolveNativeBinaryPaths();
  if (!fs.existsSync(rustExe)) {
    throw new Error(`AuraWave backend binary not found at ${rustExe}`);
  }
  if (!verifyRustBinaryIntegrity(rustExe)) {
    throw new Error('Native binary integrity check failed. Refusing to launch backend.');
  }

  try {
    appendRotatingLog('electron.log', 'INFO', `Spawning Rust backend: ${rustExe}`);
    rustServerProc = spawn(rustExe, [], {
      cwd: workDir,
      windowsHide: true,
      stdio: ['ignore', 'pipe', 'pipe'],
      env: {
        SystemRoot: process.env.SystemRoot || 'C:\\Windows',
        WINDIR: process.env.WINDIR || 'C:\\Windows',
        PATH: 'C:\\Windows\\System32;C:\\Windows',
        USERPROFILE: process.env.USERPROFILE || '',
        APPDATA: process.env.APPDATA || '',
        LOCALAPPDATA: process.env.LOCALAPPDATA || '',
        TEMP: process.env.TEMP || '',
        TMP: process.env.TMP || '',
        AURAWAVE_PORT: '47831',
        AURAWAVE_SESSION_TOKEN: SESSION_TOKEN,
        AURAWAVE_ROOT_DIR: workDir,
        AURAWAVE_DATA_DIR: userDataDir,
        AURAWAVE_BUNDLED_YTDLP: bundledYtdlp,
      },
    });
    if (rustServerProc.stdout) {
      rustServerProc.stdout.on('data', (chunk) => {
        appendRotatingLog('backend.log', 'STDOUT', chunk.toString('utf8'));
      });
    }
    if (rustServerProc.stderr) {
      rustServerProc.stderr.on('data', (chunk) => {
        appendRotatingLog('backend.log', 'STDERR', chunk.toString('utf8'));
      });
    }
    rustServerProc.on('exit', (code, signal) => {
      appendRotatingLog('electron.log', 'WARN', `Rust backend exited (code=${code}, signal=${signal})`);
    });
    rustServerProc.on('error', (err) => {
      appendRotatingLog('electron.log', 'ERROR', `Rust backend process error: ${err?.message || err}`);
    });
  } catch (err) {
    appendRotatingLog('electron.log', 'ERROR', `Spawn failed: ${err?.message || err}`);
    throw new Error(`Failed to start AuraWave backend: ${err?.message || String(err)}`);
  }

  for (let i = 0; i < 65; i++) {
    const health = await probeAuraWaveHealth(47831);
    if (health) return;
    await new Promise((r) => setTimeout(r, 80));
  }

  throw new Error('AuraWave backend did not become healthy on 127.0.0.1:47831.');
}

function stopEmbeddedAudioServer() {
  if (!rustServerProc) return;
  const pid = rustServerProc.pid;
  rustServerProc = null;
  if (!pid) return;
  appendRotatingLog('electron.log', 'INFO', `Stopping backend process tree (PID=${pid})`);
  if (process.platform === 'win32') {
    try {
      // Kill the entire process tree (/T) so child yt-dlp.exe workers never stay orphaned
      execFileSync('taskkill', ['/PID', String(pid), '/T', '/F'], {
        windowsHide: true,
        stdio: 'ignore',
      });
      return;
    } catch {
      // fall through
    }
  }
  try {
    process.kill(pid, 'SIGTERM');
  } catch {
    // ignore
  }
}

async function runScreenshotCapture(win, outDir) {
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  fs.mkdirSync(outDir, { recursive: true });

  await sleep(5500);
  await win.webContents.executeJavaScript(`
    document.querySelectorAll('*').forEach(el => { if (el.scrollTop) el.scrollTop = 0; });
    true;
  `);
  await sleep(300);
  const shot1 = await win.webContents.capturePage();
  fs.writeFileSync(path.join(outDir, '01-home-spotify.png'), shot1.toPNG());

  await win.webContents.executeJavaScript(`
    window.__awDebug?.setImmersive(true);
    true;
  `);
  await sleep(1600);
  const shot4 = await win.webContents.capturePage();
  fs.writeFileSync(path.join(outDir, '04-apple-music-lyrics.png'), shot4.toPNG());
}

function hardenElectronSession() {
  // OWASP MASVS-PLATFORM-1: Deny all hardware/privacy permissions (camera, mic, geolocation, notifications)
  const ses = session.defaultSession;
  if (!ses) return;
  ses.setPermissionRequestHandler((_webContents, _permission, callback) => {
    callback(false);
  });
  ses.setPermissionCheckHandler(() => false);
}

function createWindow() {
  const iconPath = path.join(__dirname, 'icon.ico');
  mainWindow = new BrowserWindow({
    width: 1420,
    height: 880,
    x: isCaptureMode ? -2200 : undefined,
    y: isCaptureMode ? 40 : undefined,
    minWidth: 1024,
    minHeight: 680,
    frame: false,
    titleBarStyle: 'hidden',
    backgroundColor: '#000000',
    icon: fs.existsSync(iconPath) ? iconPath : undefined,
    show: false,
    webPreferences: {
      preload: path.join(__dirname, 'preload.cjs'),
      // OWASP MASVS-PLATFORM & MASVS-RESILIENCE Electron Hardening:
      sandbox: true,
      contextIsolation: true,
      nodeIntegration: false,
      nodeIntegrationInWorker: false,
      webSecurity: true,
      allowRunningInsecureContent: false,
      webviewTag: false,
      devTools: isDevMode,
    },
  });

  // Block arbitrary top-level navigation / phishing redirects (MASVS-PLATFORM-2)
  mainWindow.webContents.on('will-navigate', (event) => {
    event.preventDefault();
  });

  // Block DevTools keyboard shortcuts in packaged production build (MASVS-RESILIENCE-4)
  if (!isDevMode) {
    mainWindow.webContents.on('before-input-event', (event, input) => {
      const key = (input.key || '').toUpperCase();
      if (
        key === 'F12' ||
        (input.control && input.shift && (key === 'I' || key === 'J' || key === 'C'))
      ) {
        event.preventDefault();
      }
    });
  }

  const devUrl = process.env.VITE_DEV_SERVER_URL || 'http://127.0.0.1:5173';
  const distIndex = path.join(__dirname, '..', 'dist', 'index.html');

  if (isDevMode) {
    mainWindow.loadURL(devUrl);
  } else if (fs.existsSync(distIndex)) {
    mainWindow.loadFile(distIndex);
  } else {
    mainWindow.loadURL(devUrl);
  }

  mainWindow.once('ready-to-show', async () => {
    mainWindow.show();
    if (isCaptureMode) {
      const flagIdx = process.argv.indexOf('--capture-screenshots');
      const outDir =
        process.argv[flagIdx + 1] || path.join(__dirname, '..', 'screenshots');
      try {
        await runScreenshotCapture(mainWindow, outDir);
      } catch {
        // ignore
      } finally {
        app.quit();
      }
    }
  });

  mainWindow.on('maximize', () => {
    mainWindow.webContents.send('window:maximized', true);
  });

  mainWindow.on('unmaximize', () => {
    mainWindow.webContents.send('window:maximized', false);
  });

  // Strict HTTPS-only external link validation (prevents file:// or javascript: RCE!)
  mainWindow.webContents.setWindowOpenHandler(({ url }) => {
    try {
      const parsed = new URL(url);
      if (parsed.protocol === 'https:') {
        shell.openExternal(parsed.toString());
      }
    } catch {
      // ignore invalid URL
    }
    return { action: 'deny' };
  });
}

ipcMain.handle('window:minimize', (event) => {
  if (isTrustedSender(event) && mainWindow) mainWindow.minimize();
});

ipcMain.handle('window:toggle-maximize', (event) => {
  if (!isTrustedSender(event) || !mainWindow) return false;
  if (mainWindow.isMaximized()) {
    mainWindow.unmaximize();
    return false;
  }
  mainWindow.maximize();
  return true;
});

ipcMain.handle('window:close', (event) => {
  if (isTrustedSender(event) && mainWindow) mainWindow.close();
});

ipcMain.handle('window:is-maximized', (event) => {
  if (!isTrustedSender(event)) return false;
  return mainWindow ? mainWindow.isMaximized() : false;
});

app.on('second-instance', () => {
  if (mainWindow) {
    if (mainWindow.isMinimized()) mainWindow.restore();
    mainWindow.show();
    mainWindow.focus();
  }
});

if (gotSingleInstanceLock) {
  app.whenReady().then(async () => {
    hardenElectronSession();
    try {
      await ensureEmbeddedAudioServer();
    } catch (err) {
      const msg = err?.message || String(err);
      appendRotatingLog('electron.log', 'ERROR', `Startup aborted: ${msg}`);
      console.error('[AuraWave] Startup aborted:', msg);
      if (!isCaptureMode) {
        dialog.showErrorBox('AuraWave — Cảnh báo khởi động', msg);
      }
      stopEmbeddedAudioServer();
      app.quit();
      return;
    }
    createWindow();

    app.on('activate', () => {
      if (BrowserWindow.getAllWindows().length === 0) createWindow();
    });
  });
}

app.on('before-quit', () => {
  stopEmbeddedAudioServer();
});

app.on('will-quit', () => {
  stopEmbeddedAudioServer();
});

app.on('window-all-closed', () => {
  stopEmbeddedAudioServer();
  if (process.platform !== 'darwin') {
    app.quit();
  }
});
