import React from 'react';
import { Heart, Download, Clock3, AudioLines } from 'lucide-react';
import { CollectionMeta } from '../../types/music';

interface CoverTileProps {
  meta: Pick<CollectionMeta, 'gradient' | 'icon' | 'title'>;
  size?: number | string;
  radius?: number;
  iconSize?: number;
  style?: React.CSSProperties;
}

/** Generated playlist artwork (e.g. Spotify's "Liked Songs" gradient tile). */
export const CoverTile: React.FC<CoverTileProps> = ({ meta, size = 48, radius = 4, iconSize, style }) => {
  const px = typeof size === 'number' ? size : undefined;
  const ic = iconSize ?? (px ? Math.round(px * 0.42) : 64);
  const Icon =
    meta.icon === 'heart' ? Heart : meta.icon === 'download' ? Download : meta.icon === 'clock' ? Clock3 : AudioLines;
  return (
    <div
      aria-label={meta.title}
      style={{
        width: size,
        height: size,
        aspectRatio: '1 / 1',
        borderRadius: radius,
        flexShrink: 0,
        display: 'flex',
        alignItems: 'center',
        justifyContent: 'center',
        background: `linear-gradient(135deg, ${meta.gradient[0]} 0%, ${meta.gradient[1]} 100%)`,
        color: '#fff',
        boxShadow: 'inset 0 0 0 1px rgba(255,255,255,0.06)',
        ...style,
      }}
    >
      <Icon size={ic} fill={meta.icon === 'heart' ? '#fff' : 'none'} strokeWidth={meta.icon === 'heart' ? 0 : 2.2} />
    </div>
  );
};
