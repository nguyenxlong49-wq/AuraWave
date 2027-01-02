#!/usr/bin/env node
/**
 * AuraWave Internal Dev/Admin Tool — Full Library Lyrics Performance & Accuracy Auditor
 *
 * IMPORTANT:
 * - Internal CLI diagnostic script ONLY (zero end-user UI, zero user notifications).
 * - Runs an isolated backend binary on an ephemeral loopback port against a read-only
 *   temp copy of `%APPDATA%\AuraWave\vault` so active music playback on port 47831 is NEVER interrupted.
 */

import { spawn } from 'node:child_process';
import crypto from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { performance } from 'node:perf_hooks';
import { fileURLToPath } from 'node:url';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const PROJECT_ROOT = path.resolve(__dirname, '..');

function parseArgs(argv) {
  const args = {
    port: 47891,
    concurrency: 6,
    out: path.join(os.tmpdir(), 'aurawave-lyrics-audit.json'),
    tracksIn: null,
    tracksOut: null,
    serverBin: path.join(PROJECT_ROOT, 'electron', 'aurawave-server.exe'),
  };
  for (let i = 2; i < argv.length; i++) {
    const a = argv[i];
    if (a === '--port' && argv[i + 1]) args.port = Number(argv[++i]);
    else if (a === '--concurrency' && argv[i + 1]) args.concurrency = Number(argv[++i]);
    else if (a === '--out' && argv[i + 1]) args.out = path.resolve(argv[++i]);
    else if (a === '--tracks-in' && argv[i + 1]) args.tracksIn = path.resolve(argv[++i]);
    else if (a === '--tracks-out' && argv[i + 1]) args.tracksOut = path.resolve(argv[++i]);
    else if (a === '--server-bin' && argv[i + 1]) args.serverBin = path.resolve(argv[++i]);
  }
  return args;
}

function percentile(sortedNums, p) {
  if (!sortedNums.length) return 0;
  const idx = Math.min(
    sortedNums.length - 1,
    Math.max(0, Math.ceil((p / 100) * sortedNums.length) - 1)
  );
  return Number(sortedNums[idx].toFixed(2));
}

function copyVaultSnapshotReadOnly(destDataDir) {
  const appData = process.env.APPDATA;
  if (!appData) return false;
  const srcVault = path.join(appData, 'AuraWave', 'vault');
  if (!fs.existsSync(srcVault)) return false;

  const dstVault = path.join(destDataDir, 'vault');
  fs.mkdirSync(dstVault, { recursive: true });
  for (const name of fs.readdirSync(srcVault)) {
    const s = path.join(srcVault, name);
    const d = path.join(dstVault, name);
    try {
      if (fs.statSync(s).isFile()) {
        fs.copyFileSync(s, d);
      }
    } catch {
      // ignore locked temp journal files
    }
  }
  return true;
}

async function waitForHealth(baseUrl, timeoutMs = 15000) {
  const started = Date.now();
  while (Date.now() - started < timeoutMs) {
    try {
      const res = await fetch(`${baseUrl}/api/health`, {
        signal: AbortSignal.timeout(1500),
      });
      if (res.ok) return true;
    } catch {
      // retry
    }
    await new Promise((r) => setTimeout(r, 200));
  }
  throw new Error(`Isolated audit server at ${baseUrl} did not become healthy within ${timeoutMs}ms`);
}

function startIsolatedServer(serverBin, port, dataDir, token) {
  const child = spawn(serverBin, [], {
    cwd: PROJECT_ROOT,
    env: {
      ...process.env,
      AURAWAVE_PORT: String(port),
      AURAWAVE_DATA_DIR: dataDir,
      AURAWAVE_SESSION_TOKEN: token,
    },
    stdio: 'ignore',
    windowsHide: true,
  });
  return child;
}

async function stopServer(child) {
  if (!child || child.killed) return;
  try {
    child.kill();
  } catch {
    // ignore
  }
  await new Promise((r) => setTimeout(r, 450));
}

async function apiJson(baseUrl, token, routePath, timeoutMs = 20000) {
  const res = await fetch(`${baseUrl}${routePath}`, {
    headers: { 'X-AuraWave-Token': token },
    signal: AbortSignal.timeout(timeoutMs),
  });
  if (!res.ok) {
    throw new Error(`HTTP ${res.status} on ${routePath}`);
  }
  return res.json();
}

async function collectFullLibraryTracks(baseUrl, token) {
  const byId = new Map();
  const addTrack = (t, origin) => {
    const vid = t?.videoId || t?.providerTrackId || t?.id;
    if (!vid || typeof vid !== 'string' || vid.length !== 11) return;
    const title = String(t.title || '').trim();
    if (!title) return;
    const existing = byId.get(vid);
    const dur = Number(t.durationSec || 0);
    if (!existing || (existing.durationSec === 0 && dur > 0)) {
      byId.set(vid, {
        videoId: vid,
        title,
        artist: String(t.artist || 'Unknown Artist').trim(),
        album: String(t.album || '').trim(),
        durationSec: dur,
        origin: existing ? existing.origin : origin,
      });
    }
  };

  // 1. Vault state (user favorites & recent tracks)
  try {
    const vault = await apiJson(baseUrl, token, '/api/vault/state', 8000);
    for (const t of vault.favorites || []) addTrack(t, 'vault:favorites');
    for (const t of vault.recentTracks || []) addTrack(t, 'vault:recent');
  } catch {}

  // 2. Offline cache
  try {
    const cache = await apiJson(baseUrl, token, '/api/cache', 8000);
    for (const t of cache.tracks || []) addTrack(t, 'vault:offline');
  } catch {}

  // 3. Discover & Home sections
  try {
    const disc = await apiJson(baseUrl, token, '/api/discover', 10000);
    for (const t of disc.tracks || []) addTrack(t, 'discover');
  } catch {}

  try {
    const home = await apiJson(baseUrl, token, '/api/home', 15000);
    for (const sec of home.sections || []) {
      for (const t of sec.tracks || []) addTrack(t, `home:${sec.id}`);
    }
  } catch {}

  // 4. ARE SQLite Catalog (via /v1/recommendations/for-you?limit=100)
  try {
    const areFy = await apiJson(baseUrl, token, '/v1/recommendations/for-you?limit=100', 15000);
    for (const t of areFy.tracks || []) addTrack(t, 'are:catalog');
  } catch {}

  // 5. Recommendations (~100 tracks)
  try {
    const recs = await apiJson(baseUrl, token, '/api/recommendations?hour=20', 18000);
    for (const t of recs.tracks || []) addTrack(t, 'recommendations');
  } catch {}

  // 6. Domestic & Global Charts (up to 100 each)
  for (const region of ['vn', 'global']) {
    try {
      const ch = await apiJson(baseUrl, token, `/api/charts?region=${region}`, 20000);
      for (const t of ch.tracks || []) addTrack(t, `chart:${region}`);
    } catch {}
  }

  // 7. Regression edge-case tracks previously reported by users
  const regressionSeeds = [
    { videoId: '-ez5YpQQ5ro', title: 'Váy Cưới', artist: 'Erik và Kai Đinh', durationSec: 224, origin: 'regression' },
    { videoId: 'gGnWFYAS0U4', title: 'KẺ SAY TÌNH - SKYNote 2025', artist: 'Quốc Thiên', durationSec: 376, origin: 'regression' },
    { videoId: 'RKfyuIBM37w', title: 'Kẻ Say Tình 2', artist: 'Quốc Thiên', durationSec: 255, origin: 'regression' },
    { videoId: 'B45PFGE9xKE', title: 'Kẻ Say Tình 3 (Ngày Gió Giông) (SKYNOTE)', artist: 'Quốc Thiên', durationSec: 274, origin: 'regression' },
  ];
  for (const s of regressionSeeds) addTrack(s, s.origin);

  return Array.from(byId.values());
}

const HTML_ENTITY_RE = /&(?:#\d+|#x[0-9a-fA-F]+|amp|quot|apos|lt|gt|nbsp);/;
const CREDIT_LINE_RE = /^(?:作词|作曲|编曲|制作人|混音|母带|录音|监制|出品|Lyrics\s*by|Composed\s*by|Produced\s*by)\s*[:：]/i;

function inspectLyricsResult(track, data, latencyMs, httpStatus, fetchError) {
  const issues = [];
  const provider = data?.source || (fetchError ? 'network_error' : 'none');

  if (fetchError || httpStatus !== 200) {
    issues.push({
      category: 'PROVIDER_FAILURE_OR_TIMEOUT',
      priority: 'P0-Critical',
      detail: fetchError || `HTTP ${httpStatus}`,
    });
    return { provider, issues };
  }

  if (latencyMs > 4000) {
    issues.push({
      category: 'SEVERE_FETCH_DELAY_OVER_4S',
      priority: 'P0-Critical',
      detail: `Cold fetch took ${latencyMs.toFixed(1)}ms (>4000ms head-of-line provider stall)`,
    });
  } else if (latencyMs > 1800) {
    issues.push({
      category: 'HIGH_API_LATENCY_OVER_1800MS',
      priority: 'P1-High',
      detail: `Cold fetch took ${latencyMs.toFixed(1)}ms (>1800ms due to un-hedged join waiting on slow providers)`,
    });
  }

  const lines = Array.isArray(data.lines) ? data.lines : [];
  const plain = typeof data.plainText === 'string' ? data.plainText.trim() : '';

  if (data.source === 'instrumental') {
    return { provider: 'instrumental', issues };
  }

  if (!data.synced && !plain && lines.length === 0) {
    issues.push({
      category: 'MISSING_LYRICS',
      priority: 'P1-High',
      detail: 'No synced or plain lyrics returned by any provider',
    });
    return { provider, issues };
  }

  if (!data.synced && plain) {
    issues.push({
      category: 'UNSYNCED_PLAIN_ONLY',
      priority: 'P2-Medium',
      detail: `Plain text only (${plain.length} chars), no karaoke timestamps`,
    });
  }

  if (data.synced) {
    if (lines.length < 4) {
      issues.push({
        category: 'CORRUPTED_OR_SPARSE_LYRICS',
        priority: 'P1-High',
        detail: `Marked synced=true but only ${lines.length} lines present`,
      });
    }

    let nonMonotonic = false;
    let hasEntityOrMojibake = false;
    let hasCreditLeak = false;
    let maxTs = 0;

    for (let i = 0; i < lines.length; i++) {
      const ts = Number(lines[i]?.timeSec);
      const txt = String(lines[i]?.text ?? '');
      if (!Number.isFinite(ts) || ts < 0 || (i > 0 && ts < Number(lines[i - 1]?.timeSec) - 0.01)) {
        nonMonotonic = true;
      }
      if (Number.isFinite(ts) && ts > maxTs) maxTs = ts;
      if (HTML_ENTITY_RE.test(txt) || txt.includes('\uFFFD')) {
        hasEntityOrMojibake = true;
      }
      if (CREDIT_LINE_RE.test(txt.trim())) {
        hasCreditLeak = true;
      }
    }

    if (nonMonotonic) {
      issues.push({
        category: 'NON_MONOTONIC_TIMESTAMPS',
        priority: 'P0-Critical',
        detail: 'Out-of-order or negative timestamps break binary search active line lookup',
      });
    }
    if (hasEntityOrMojibake) {
      issues.push({
        category: 'CORRUPTED_HTML_ENTITIES_OR_ENCODING',
        priority: 'P2-Medium',
        detail: 'Undecoded HTML entities or replacement characters found in lyric lines',
      });
    }
    if (hasCreditLeak) {
      issues.push({
        category: 'UNSTRIPPED_METADATA_CREDITS',
        priority: 'P2-Medium',
        detail: 'Publisher/composer credit header leaked into synced karaoke lines',
      });
    }

    if (lines.length > 0) {
      const firstTs = Number(lines[0].timeSec);
      const firstTxt = String(lines[0].text || '').trim();
      if (firstTs >= 5.0 && firstTxt !== '♪' && firstTxt !== '•••') {
        issues.push({
          category: 'PREMATURE_INTRO_SYNC_DRIFT',
          priority: 'P1-High',
          detail: `First vocal line starts at ${firstTs.toFixed(2)}s without intro sentinel — UI highlights line 1 ${firstTs.toFixed(1)}s early during intro`,
        });
      }
    }

    if (track.durationSec > 35 && maxTs > track.durationSec + 10) {
      issues.push({
        category: 'TIMESTAMP_OVERFLOW_DRIFT',
        priority: 'P0-Critical',
        detail: `Max lyric timestamp (${maxTs.toFixed(1)}s) exceeds track duration (${track.durationSec}s) by +${(maxTs - track.durationSec).toFixed(1)}s`,
      });
    } else if (track.durationSec > 100 && lines.length >= 6 && maxTs < track.durationSec * 0.40) {
      issues.push({
        category: 'TIMESTAMP_TRUNCATION_DRIFT',
        priority: 'P1-High',
        detail: `Last lyric timestamp (${maxTs.toFixed(1)}s) ends below 40% of track duration (${track.durationSec}s)`,
      });
    }
  }

  return { provider, issues };
}

async function queryLyricsMeasured(baseUrl, token, track, overrideDur = null) {
  const dur = overrideDur !== null ? overrideDur : (track.durationSec || 0);
  const qs = new URLSearchParams({
    videoId: track.videoId,
    title: track.title,
    artist: track.artist,
    duration: String(Math.round(dur)),
  });
  const t0 = performance.now();
  try {
    const res = await fetch(`${baseUrl}/api/lyrics?${qs.toString()}`, {
      headers: { 'X-AuraWave-Token': token },
      signal: AbortSignal.timeout(16000),
    });
    const latencyMs = performance.now() - t0;
    const data = res.ok ? await res.json() : null;
    return { latencyMs, httpStatus: res.status, data, fetchError: null };
  } catch (err) {
    const latencyMs = performance.now() - t0;
    return { latencyMs, httpStatus: 0, data: null, fetchError: String(err?.message || err) };
  }
}

async function runPool(items, concurrency, worker) {
  const results = new Array(items.length);
  let cursor = 0;
  const runners = Array.from({ length: Math.min(concurrency, items.length) }, async () => {
    while (true) {
      const idx = cursor++;
      if (idx >= items.length) break;
      results[idx] = await worker(items[idx], idx);
    }
  });
  await Promise.all(runners);
  return results;
}

async function main() {
  const args = parseArgs(process.argv);
  const sandboxDir = fs.mkdtempSync(path.join(os.tmpdir(), 'aw_lyrics_audit_'));
  const token = `audit_tok_${crypto.randomBytes(12).toString('hex')}`;
  const baseUrl = `http://127.0.0.1:${args.port}`;

  copyVaultSnapshotReadOnly(sandboxDir);

  let server = startIsolatedServer(args.serverBin, args.port, sandboxDir, token);
  try {
    await waitForHealth(baseUrl);

    let tracks;
    if (args.tracksIn && fs.existsSync(args.tracksIn)) {
      tracks = JSON.parse(fs.readFileSync(args.tracksIn, 'utf8'));
    } else {
      tracks = await collectFullLibraryTracks(baseUrl, token);
      if (args.tracksOut) {
        fs.mkdirSync(path.dirname(args.tracksOut), { recursive: true });
        fs.writeFileSync(args.tracksOut, JSON.stringify(tracks, null, 2));
      }
    }

    console.log(`[LyricsAudit] Collected ${tracks.length} unique library tracks on isolated port ${args.port}`);

    // Suite A: Full Cold Library Scan
    const scanStarted = performance.now();
    const perTrackResults = await runPool(tracks, args.concurrency, async (track) => {
      const { latencyMs, httpStatus, data, fetchError } = await queryLyricsMeasured(baseUrl, token, track);
      const { provider, issues } = inspectLyricsResult(track, data, latencyMs, httpStatus, fetchError);
      return {
        videoId: track.videoId,
        title: track.title,
        artist: track.artist,
        durationSec: track.durationSec,
        origin: track.origin,
        provider,
        synced: Boolean(data?.synced),
        lineCount: Array.isArray(data?.lines) ? data.lines.length : 0,
        hasPlain: Boolean(data?.plainText),
        latencyMs: Number(latencyMs.toFixed(2)),
        issues,
      };
    });
    const totalWallMs = Number((performance.now() - scanStarted).toFixed(2));

    // Suite B1: Duration-Jitter Cache Miss Test (same videoId queried with duration=0 vs real duration)
    const syncedSample = perTrackResults.filter((r) => r.synced && r.durationSec > 60 && !r.videoId.startsWith('sp_')).slice(0, 10);
    let durationJitterMisses = 0;
    const durationJitterLatencies = [];
    for (const s of syncedSample) {
      const probe = await queryLyricsMeasured(baseUrl, token, s, 0);
      durationJitterLatencies.push(Number(probe.latencyMs.toFixed(2)));
      if (probe.latencyMs > 35) durationJitterMisses++;
    }

    // Suite B2: Warm In-Memory Cache Hit Latency
    const warmLatencies = [];
    for (const s of syncedSample) {
      const probe = await queryLyricsMeasured(baseUrl, token, s, s.durationSec);
      warmLatencies.push(Number(probe.latencyMs.toFixed(2)));
    }

    // Suite B3: Playback Non-Interruption & Audio Stream Range Verification
    let streamProbeOk = false;
    let streamProbeStatus = 0;
    let streamProbeLatencyMs = 0;
    const playableSample = tracks.find((t) => !t.videoId.startsWith('sp_')) || tracks[0];
    if (playableSample) {
      const st0 = performance.now();
      try {
        const sr = await fetch(
          `${baseUrl}/api/stream/${encodeURIComponent(playableSample.videoId)}?title=${encodeURIComponent(playableSample.title)}&artist=${encodeURIComponent(playableSample.artist)}`,
          {
            headers: {
              'X-AuraWave-Token': token,
              Range: 'bytes=0-32767',
            },
            signal: AbortSignal.timeout(12000),
          }
        );
        streamProbeStatus = sr.status;
        const buf = await sr.arrayBuffer();
        streamProbeLatencyMs = Number((performance.now() - st0).toFixed(2));
        streamProbeOk = (sr.status === 206 || sr.status === 200) && buf.byteLength > 1024;
      } catch {}
    }

    // Suite C: Restart Server Against Same Data Dir -> Measure Persistent DB Cache Hit Rate & Concurrent Singleflight
    await stopServer(server);
    server = startIsolatedServer(args.serverBin, args.port, sandboxDir, token);
    await waitForHealth(baseUrl);

    // Suite C1: Persistent DB Cache Check across 15 previously resolved tracks
    const persistenceSample = perTrackResults.filter((r) => r.synced).slice(0, 15);
    let persistentHitsUnder25ms = 0;
    const postRestartLatencies = [];
    for (const s of persistenceSample) {
      const probe = await queryLyricsMeasured(baseUrl, token, s, s.durationSec);
      postRestartLatencies.push(Number(probe.latencyMs.toFixed(2)));
      if (probe.latencyMs <= 25) persistentHitsUnder25ms++;
    }

    // Suite C2: Concurrent Identical Burst (Singleflight Deduplication Check) on a cold uncached track
    const burstTrack = {
      videoId: 'dQw4w9WgXcQ',
      title: 'Never Gonna Give You Up',
      artist: 'Rick Astley',
      durationSec: 213,
    };
    const burstT0 = performance.now();
    const burstResponses = await Promise.all(
      Array.from({ length: 6 }, () => queryLyricsMeasured(baseUrl, token, burstTrack, 213))
    );
    const burstWallMs = Number((performance.now() - burstT0).toFixed(2));

    const latenciesSorted = perTrackResults.map((r) => r.latencyMs).sort((a, b) => a - b);
    const syncedCount = perTrackResults.filter((r) => r.synced).length;
    const plainOnlyCount = perTrackResults.filter((r) => !r.synced && r.hasPlain).length;
    const instrumentalCount = perTrackResults.filter((r) => r.provider === 'instrumental').length;
    const missingCount = perTrackResults.filter(
      (r) => !r.synced && !r.hasPlain && r.provider !== 'instrumental'
    ).length;

    const providerBreakdown = {};
    const issueCounts = {};
    const affectedTracks = [];

    for (const r of perTrackResults) {
      providerBreakdown[r.provider] = (providerBreakdown[r.provider] || 0) + 1;
      if (r.issues.length > 0) {
        affectedTracks.push(r);
        for (const iss of r.issues) {
          issueCounts[iss.category] = (issueCounts[iss.category] || 0) + 1;
        }
      }
    }

    const summary = {
      timestamp: new Date().toISOString(),
      totalTracksScanned: perTrackResults.length,
      totalScanWallMs: totalWallMs,
      coverage: {
        syncedCount,
        syncedPct: Number(((syncedCount / Math.max(1, perTrackResults.length)) * 100).toFixed(2)),
        plainOnlyCount,
        instrumentalCount,
        missingCount,
      },
      coldLatencyMs: {
        min: latenciesSorted[0] || 0,
        p50: percentile(latenciesSorted, 50),
        p90: percentile(latenciesSorted, 90),
        p95: percentile(latenciesSorted, 95),
        p99: percentile(latenciesSorted, 99),
        max: latenciesSorted[latenciesSorted.length - 1] || 0,
        mean: Number(
          (
            latenciesSorted.reduce((acc, v) => acc + v, 0) /
            Math.max(1, latenciesSorted.length)
          ).toFixed(2)
        ),
      },
      warmRamCacheLatencyMs: {
        p50: percentile([...warmLatencies].sort((a, b) => a - b), 50),
        p95: percentile([...warmLatencies].sort((a, b) => a - b), 95),
      },
      durationJitterCacheProbe: {
        tested: syncedSample.length,
        cacheMisses: durationJitterMisses,
        p50Ms: percentile([...durationJitterLatencies].sort((a, b) => a - b), 50),
      },
      postRestartPersistenceProbe: {
        tested: persistenceSample.length,
        persistentHitsUnder25ms,
        missCount: persistenceSample.length - persistentHitsUnder25ms,
        p50Ms: percentile([...postRestartLatencies].sort((a, b) => a - b), 50),
      },
      concurrentBurstSingleflightProbe: {
        parallelRequests: 6,
        wallMs: burstWallMs,
        allSucceeded: burstResponses.every((b) => b.httpStatus === 200 && b.data?.synced),
      },
      playbackStreamProbe: {
        ok: streamProbeOk,
        httpStatus: streamProbeStatus,
        firstChunkLatencyMs: streamProbeLatencyMs,
      },
      providerBreakdown,
      totalTrackIssueInstances: Object.values(issueCounts).reduce((a, b) => a + b, 0),
      tracksWithAtLeastOneIssue: affectedTracks.length,
      issueCounts,
      perTrackResults,
    };

    fs.mkdirSync(path.dirname(args.out), { recursive: true });
    fs.writeFileSync(args.out, JSON.stringify(summary, null, 2));

    console.log('[LyricsAudit] Summary:');
    console.log(
      JSON.stringify(
        {
          totalTracksScanned: summary.totalTracksScanned,
          coverage: summary.coverage,
          coldLatencyMs: summary.coldLatencyMs,
          warmRamCacheLatencyMs: summary.warmRamCacheLatencyMs,
          durationJitterCacheProbe: summary.durationJitterCacheProbe,
          postRestartPersistenceProbe: summary.postRestartPersistenceProbe,
          concurrentBurstSingleflightProbe: summary.concurrentBurstSingleflightProbe,
          playbackStreamProbe: summary.playbackStreamProbe,
          providerBreakdown: summary.providerBreakdown,
          tracksWithAtLeastOneIssue: summary.tracksWithAtLeastOneIssue,
          totalTrackIssueInstances: summary.totalTrackIssueInstances,
          issueCounts: summary.issueCounts,
        },
        null,
        2
      )
    );
  } finally {
    await stopServer(server);
    try {
      fs.rmSync(sandboxDir, { recursive: true, force: true });
    } catch {}
  }
}

main().catch((err) => {
  console.error('[LyricsAudit] Fatal error:', err);
  process.exit(1);
});
