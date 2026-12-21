import fs from 'node:fs';
import path from 'node:path';
import crypto from 'node:crypto';
import { fileURLToPath } from 'node:url';
import JavaScriptObfuscator from 'javascript-obfuscator';
import { createPackage } from '@electron/asar';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const projectRoot = path.resolve(__dirname, '..');
const releaseDir = path.join(projectRoot, 'release');
const stageDir = path.join(releaseDir, '.asar-stage');
const asarOut = path.join(releaseDir, 'app.asar');

const rustExePath = path.join(projectRoot, 'electron', 'aurawave-server.exe');
if (!fs.existsSync(rustExePath)) {
  throw new Error(`Missing compiled Rust binary at ${rustExePath}`);
}

const rustSha256 = crypto
  .createHash('sha256')
  .update(fs.readFileSync(rustExePath))
  .digest('hex');

fs.rmSync(stageDir, { recursive: true, force: true });
fs.mkdirSync(path.join(stageDir, 'electron'), { recursive: true });
fs.cpSync(path.join(projectRoot, 'dist'), path.join(stageDir, 'dist'), {
  recursive: true,
});
fs.copyFileSync(
  path.join(projectRoot, 'electron', 'icon.ico'),
  path.join(stageDir, 'electron', 'icon.ico')
);

// Write SHA-256 integrity manifest inside sealed ASAR (MASVS-RESILIENCE-1 & 3)
fs.writeFileSync(
  path.join(stageDir, 'electron', 'rust-integrity.json'),
  JSON.stringify({ sha256: rustSha256, alg: 'SHA-256' }),
  'utf8'
);

// Obfuscate & encrypt string literals in Electron main.cjs and preload.cjs
const nodeObfOpts = {
  target: 'node',
  compact: true,
  controlFlowFlattening: true,
  controlFlowFlatteningThreshold: 0.45,
  identifierNamesGenerator: 'hexadecimal',
  numbersToExpressions: true,
  renameGlobals: false,
  simplify: true,
  splitStrings: true,
  splitStringsChunkLength: 10,
  stringArray: true,
  stringArrayEncoding: ['base64'],
  stringArrayRotate: true,
  stringArrayShuffle: true,
  stringArrayThreshold: 0.85,
  transformObjectKeys: false,
  unicodeEscapeSequence: false,
};

for (const file of ['main.cjs', 'preload.cjs']) {
  const srcPath = path.join(projectRoot, 'electron', file);
  const dstPath = path.join(stageDir, 'electron', file);
  const code = fs.readFileSync(srcPath, 'utf8');
  const obf = JavaScriptObfuscator.obfuscate(code, nodeObfOpts).getObfuscatedCode();
  fs.writeFileSync(dstPath, obf, 'utf8');
}

// Obfuscate & encrypt string literals in frontend dist/assets/*.js (CSP-safe browser-no-eval!)
const browserObfOpts = {
  target: 'browser-no-eval',
  compact: true,
  identifierNamesGenerator: 'hexadecimal',
  numbersToExpressions: true,
  renameGlobals: false,
  simplify: true,
  splitStrings: true,
  splitStringsChunkLength: 12,
  stringArray: true,
  stringArrayEncoding: ['base64'],
  stringArrayRotate: true,
  stringArrayShuffle: true,
  stringArrayThreshold: 0.75,
  transformObjectKeys: false,
  unicodeEscapeSequence: false,
};

const assetsDir = path.join(stageDir, 'dist', 'assets');
for (const entry of fs.readdirSync(assetsDir)) {
  if (entry.endsWith('.map')) {
    fs.rmSync(path.join(assetsDir, entry), { force: true });
    continue;
  }
  if (entry.endsWith('.js')) {
    const jsPath = path.join(assetsDir, entry);
    const rawJs = fs.readFileSync(jsPath, 'utf8');
    const obfJs = JavaScriptObfuscator.obfuscate(rawJs, browserObfOpts).getObfuscatedCode();
    fs.writeFileSync(jsPath, obfJs, 'utf8');
  }
}

const prodPkg = {
  name: 'aurawave-music',
  productName: 'AuraWave',
  version: '2.2.0',
  description: 'AuraWave Music Player for Windows (OWASP MASVS Hardened Rust Edition)',
  main: 'electron/main.cjs',
};
fs.writeFileSync(
  path.join(stageDir, 'package.json'),
  JSON.stringify(prodPkg, null, 2),
  'utf8'
);

fs.mkdirSync(releaseDir, { recursive: true });
if (fs.existsSync(asarOut)) {
  fs.rmSync(asarOut, { force: true });
}
await createPackage(stageDir, asarOut);
fs.rmSync(stageDir, { recursive: true, force: true });

console.log(`[MASVS-PROTECT] Sealed obfuscated ASAR archive: ${asarOut}`);
console.log(`[MASVS-PROTECT] Embedded Rust binary SHA-256:   ${rustSha256}`);
