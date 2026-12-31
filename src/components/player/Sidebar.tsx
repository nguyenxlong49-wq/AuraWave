import React, { useState } from 'react';
import { Library, Pin } from 'lucide-react';
import { CollectionMeta, View } from '../../types/music';
import { CoverTile } from '../ui/CoverTile';
import styles from './Sidebar.module.css';

interface SidebarProps {
  collections: CollectionMeta[];
  counts: Record<string, number>;
  activeView: View;
  playingCollectionId: string | null;
  isPlaying: boolean;
  onOpenCollection: (id: string) => void;
}

type FilterTab = 'all' | 'pinned' | 'playlists';

const SidebarComponent: React.FC<SidebarProps> = ({
  collections,
  counts,
  activeView,
  playingCollectionId,
  isPlaying,
  onOpenCollection,
}) => {
  const [filter, setFilter] = useState<FilterTab>('all');

  const filtered = collections.filter((c) => {
    if (filter === 'pinned') return !c.query;
    if (filter === 'playlists') return Boolean(c.query);
    return true;
  });

  return (
    <aside className={styles.sidebar}>
      <div className={styles.header}>
        <div className={styles.titleRow}>
          <div className={styles.libTitle}>
            <Library size={22} />
            <span>Thư viện</span>
          </div>
        </div>

        <div className={styles.chips}>
          <button
            type="button"
            className={`${styles.chip} ${filter === 'all' ? styles.chipActive : ''}`}
            onClick={() => setFilter('all')}
          >
            Tất cả
          </button>
          <button
            type="button"
            className={`${styles.chip} ${filter === 'pinned' ? styles.chipActive : ''}`}
            onClick={() => setFilter('pinned')}
          >
            Đã ghim
          </button>
          <button
            type="button"
            className={`${styles.chip} ${
              filter === 'playlists' ? styles.chipActive : ''
            }`}
            onClick={() => setFilter('playlists')}
          >
            Tuyển tập
          </button>
        </div>
      </div>

      <div className={styles.list}>
        {filtered.map((col) => {
          const isSelected =
            activeView.kind === 'collection' && activeView.id === col.id;
          const isPlayingThis = playingCollectionId === col.id;
          const count = counts[col.id];
          const isPinned = !col.query;

          return (
            <button
              key={col.id}
              type="button"
              className={`${styles.item} ${
                isSelected ? styles.itemSelected : ''
              }`}
              onClick={() => onOpenCollection(col.id)}
              title={col.title}
            >
              <CoverTile meta={col} size={48} radius={6} />
              <div className={styles.meta}>
                <span
                  className={`${styles.itemTitle} ${
                    isPlayingThis ? styles.itemTitlePlaying : ''
                  }`}
                >
                  {col.title}
                </span>
                <span className={styles.itemSub}>
                  {isPinned && (
                    <Pin size={12} className={styles.pinIcon} fill="currentColor" />
                  )}
                  <span>
                    {col.kindLabel}
                    {typeof count === 'number' ? ` • ${count} bài hát` : ''}
                  </span>
                </span>
              </div>
              {isPlayingThis && isPlaying && (
                <span className="aw-eq" aria-label="Đang phát">
                  <span />
                  <span />
                  <span />
                </span>
              )}
            </button>
          );
        })}
      </div>
    </aside>
  );
};

export const Sidebar = React.memo(SidebarComponent);
