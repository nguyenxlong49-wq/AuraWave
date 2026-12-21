const { contextBridge, ipcRenderer } = require('electron');

// Fetch 256-bit ephemeral session secret over Mojo IPC into private closure (MASVS-AUTH-1 & MASVS-STORAGE-1)
const sessionSecret = ipcRenderer.sendSync('security:get-token') || '';

contextBridge.exposeInMainWorld(
  'aurawaveDesktop',
  Object.freeze({
    isElectron: true,
    platform: 'win32',
    getAuthToken: () => sessionSecret,
    minimize: () => ipcRenderer.invoke('window:minimize'),
    toggleMaximize: () => ipcRenderer.invoke('window:toggle-maximize'),
    close: () => ipcRenderer.invoke('window:close'),
    isMaximized: () => ipcRenderer.invoke('window:is-maximized'),
    onMaximizedChange: (callback) => {
      if (typeof callback !== 'function') return () => {};
      const handler = (_event, state) => callback(Boolean(state));
      ipcRenderer.on('window:maximized', handler);
      return () => ipcRenderer.removeListener('window:maximized', handler);
    },
  })
);
