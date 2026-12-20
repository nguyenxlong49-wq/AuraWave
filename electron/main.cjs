const { app, BrowserWindow, ipcMain, shell } = require('electron');
const { spawn } = require('child_process');
const path = require('path');
const net = require('net');
const fs = require('fs');

app.setAppUserModelId('com.aurawave.music');

const isCaptureMode = process.argv.includes('--capture-screenshots');

let mainWindow = null;
let rustServerProc = null;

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

async function ensureEmbeddedAudioServer() {
  let userDataDir = path.resolve(__dirname, '..');
  try {
    userDataDir = path.join(app.getPath('appData'), 'AuraWave');
    fs.mkdirSync(userDataDir, { recursive: true });
    process.env.AURAWAVE_DATA_DIR = userDataDir;
  } catch {
    // ignore
  }

  if (await probeLocalPort(47831)) {
    return;
  }

  const rootDir = path.resolve(__dirname, '..');
  const staticDir = path.join(rootDir, 'dist');
  const rustExe = path.join(__dirname, 'aurawave-server.exe');

  if (fs.existsSync(rustExe)) {
    try {
      rustServerProc = spawn(rustExe, [], {
        cwd: rootDir,
        windowsHide: true,
        stdio: 'ignore',
        env: {
          ...process.env,
          AURAWAVE_PORT: '47831',
          AURAWAVE_ROOT_DIR: rootDir,
          AURAWAVE_DATA_DIR: userDataDir,
          AURAWAVE_STATIC_DIR: staticDir,
        },
      });
      rustServerProc.on('error', (err) => {
        console.error('[AuraWave] Rust backend spawn error:', err);
      });
    } catch (err) {
      console.error('[AuraWave] Failed to start Rust audio backend:', err);
    }
  }

  for (let i = 0; i < 40; i++) {
    if (await probeLocalPort(47831)) return;
    await new Promise((r) => setTimeout(r, 60));
  }
}

function stopEmbeddedAudioServer() {
  if (rustServerProc && !rustServerProc.killed) {
    try {
      rustServerProc.kill();
    } catch {
      // ignore
    }
    rustServerProc = null;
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

  // Trigger Search view + 1-character / artist dropdown
  await win.webContents.executeJavaScript(`
    (async () => {
      window.__awDebug?.openSearch('Sơn Tùng M-TP');
      const input = document.querySelector('input[type="text"]');
      if (input) {
        input.focus();
        const nativeSetter = Object.getOwnPropertyDescriptor(window.HTMLInputElement.prototype, 'value').set;
        nativeSetter.call(input, 's');
        input.dispatchEvent(new Event('input', { bubbles: true }));
      }
    })();
  `);
  await sleep(3200);
  const shot2 = await win.webContents.capturePage();
  fs.writeFileSync(path.join(outDir, '02-search-omnibox.png'), shot2.toPNG());

  // Close dropdown & open curated Collection view (V-Pop Hits Tuyển Chọn)
  await win.webContents.executeJavaScript(`
    document.body.dispatchEvent(new MouseEvent('mousedown', { bubbles: true }));
    window.__awDebug?.openCollection('vpop-select');
  `);
  await sleep(3200);
  const shot3 = await win.webContents.capturePage();
  fs.writeFileSync(path.join(outDir, '03-playlist-collection.png'), shot3.toPNG());

  // Open Apple Music Fullscreen Karaoke Lyrics view
  await win.webContents.executeJavaScript(`
    window.__awDebug?.setImmersive(true);
    true;
  `);
  await sleep(1600);
  const shot4 = await win.webContents.capturePage();
  fs.writeFileSync(path.join(outDir, '04-apple-music-lyrics.png'), shot4.toPNG());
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
      contextIsolation: true,
      nodeIntegration: false,
    },
  });

  const devUrl = process.env.VITE_DEV_SERVER_URL || 'http://127.0.0.1:5173';
  const distIndex = path.join(__dirname, '..', 'dist', 'index.html');

  const isDevMode =
    process.argv.includes('--dev') || process.env.AURAWAVE_DEV === '1';
  if (!app.isPackaged && isDevMode) {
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
      } catch (err) {
        console.error('[AuraWave] Capture error:', err);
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

  mainWindow.webContents.setWindowOpenHandler(({ url }) => {
    shell.openExternal(url);
    return { action: 'deny' };
  });
}

ipcMain.handle('window:minimize', () => {
  if (mainWindow) mainWindow.minimize();
});

ipcMain.handle('window:toggle-maximize', () => {
  if (!mainWindow) return false;
  if (mainWindow.isMaximized()) {
    mainWindow.unmaximize();
    return false;
  }
  mainWindow.maximize();
  return true;
});

ipcMain.handle('window:close', () => {
  if (mainWindow) mainWindow.close();
});

ipcMain.handle('window:is-maximized', () => {
  return mainWindow ? mainWindow.isMaximized() : false;
});

app.whenReady().then(async () => {
  await ensureEmbeddedAudioServer();
  createWindow();

  app.on('activate', () => {
    if (BrowserWindow.getAllWindows().length === 0) createWindow();
  });
});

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
