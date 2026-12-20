import React from 'react';
import styles from './NavItem.module.css';

export interface NavItemProps {
  icon: React.ReactNode;
  label: string;
  active?: boolean;
  badgeCount?: number;
  onClick?: () => void;
}

export const NavItem: React.FC<NavItemProps> = ({
  icon,
  label,
  active = false,
  badgeCount,
  onClick,
}) => {
  return (
    <button
      type="button"
      className={`${styles.navItem} ${active ? styles.active : ''}`.trim()}
      onClick={onClick}
    >
      <span className={styles.left}>
        <span className={styles.iconWrap}>{icon}</span>
        <span>{label}</span>
      </span>
      {typeof badgeCount === 'number' && badgeCount > 0 && (
        <span className={styles.count}>{badgeCount}</span>
      )}
    </button>
  );
};
