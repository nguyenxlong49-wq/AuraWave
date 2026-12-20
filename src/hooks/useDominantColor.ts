import { useEffect, useState } from 'react';
import { proxiedImage } from '../lib/api';

const colorCache = new Map<string, string>();
export const DEFAULT_DYN_RGB = '83, 83, 83';

function rgbToHsl(r: number, g: number, b: number): [number, number, number] {
  r /= 255;
  g /= 255;
  b /= 255;
  const max = Math.max(r, g, b);
  const min = Math.min(r, g, b);
  const l = (max + min) / 2;
  if (max === min) return [0, 0, l];
  const d = max - min;
  const s = l > 0.5 ? d / (2 - max - min) : d / (max + min);
  let h = 0;
  if (max === r) h = (g - b) / d + (g < b ? 6 : 0);
  else if (max === g) h = (b - r) / d + 2;
  else h = (r - g) / d + 4;
  return [h / 6, s, l];
}

function hslToRgb(h: number, s: number, l: number): [number, number, number] {
  if (s === 0) {
    const v = Math.round(l * 255);
    return [v, v, v];
  }
  const hue2rgb = (p: number, q: number, t: number) => {
    if (t < 0) t += 1;
    if (t > 1) t -= 1;
    if (t < 1 / 6) return p + (q - p) * 6 * t;
    if (t < 1 / 2) return q;
    if (t < 2 / 3) return p + (q - p) * (2 / 3 - t) * 6;
    return p;
  };
  const q = l < 0.5 ? l * (1 + s) : l + s - l * s;
  const p = 2 * l - q;
  return [
    Math.round(hue2rgb(p, q, h + 1 / 3) * 255),
    Math.round(hue2rgb(p, q, h) * 255),
    Math.round(hue2rgb(p, q, h - 1 / 3) * 255),
  ];
}

/** Extracts a vibrant-but-dark artwork colour, like Spotify's playlist headers. */
export function useDominantColor(url?: string | null, fallback = DEFAULT_DYN_RGB): string {
  const [rgb, setRgb] = useState<string>(() => (url && colorCache.get(url)) || fallback);

  useEffect(() => {
    if (!url) {
      setRgb(fallback);
      return;
    }
    const hit = colorCache.get(url);
    if (hit) {
      setRgb(hit);
      return;
    }
    let cancelled = false;
    const img = new Image();
    img.crossOrigin = 'anonymous';
    img.onload = () => {
      if (cancelled) return;
      try {
        const size = 24;
        const canvas = document.createElement('canvas');
        canvas.width = size;
        canvas.height = size;
        const ctx = canvas.getContext('2d', { willReadFrequently: true });
        if (!ctx) return;
        ctx.drawImage(img, 0, 0, size, size);
        const data = ctx.getImageData(0, 0, size, size).data;
        let r = 0;
        let g = 0;
        let b = 0;
        let w = 0;
        for (let i = 0; i < data.length; i += 4) {
          const R = data[i];
          const G = data[i + 1];
          const B = data[i + 2];
          const [, s, l] = rgbToHsl(R, G, B);
          const usable = l > 0.1 && l < 0.9 ? 1 : 0.08;
          const weight = (0.08 + s * s * 4) * usable;
          r += R * weight;
          g += G * weight;
          b += B * weight;
          w += weight;
        }
        if (w <= 0) return;
        const [h, s, l] = rgbToHsl(r / w, g / w, b / w);
        const [fr, fg, fb] = hslToRgb(h, Math.min(0.85, Math.max(s, 0.38)), Math.min(0.46, Math.max(l, 0.3)));
        const out = `${fr}, ${fg}, ${fb}`;
        colorCache.set(url, out);
        setRgb(out);
      } catch {
        // tainted canvas or decode issue — keep previous colour
      }
    };
    img.src = proxiedImage(url);
    return () => {
      cancelled = true;
    };
  }, [url, fallback]);

  return rgb;
}
