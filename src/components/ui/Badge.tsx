import React from 'react';
import styles from './Badge.module.css';

export interface BadgeProps {
  variant?: 'emerald' | 'violet' | 'neutral';
  children: React.ReactNode;
}

export const Badge: React.FC<BadgeProps> = ({ variant = 'emerald', children }) => {
  return <span className={`${styles.badge} ${styles[variant]}`}>{children}</span>;
};
