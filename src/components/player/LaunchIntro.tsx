import React, { useCallback, useEffect, useRef, useState } from 'react';
import styles from './LaunchIntro.module.css';

export interface LaunchIntroProps {
  /** True once encrypted Vault state and initial Home shelves have responded */
  isReady: boolean;
}

type IntroPhase = 'entering' | 'exiting' | 'done';

export const LaunchIntro: React.FC<LaunchIntroProps> = ({ isReady }) => {
  const [phase, setPhase] = useState<IntroPhase>(() => {
    if (
      typeof window !== 'undefined' &&
      window.location.search.includes('skipIntro=1')
    ) {
      document.documentElement.setAttribute('data-aw-launched', 'true');
      return 'done';
    }
    return 'entering';
  });

  const minBeatPassedRef = useRef(false);
  const readyRef = useRef(isReady);
  readyRef.current = isReady;

  const beginExit = useCallback(() => {
    setPhase((cur) => {
      if (cur !== 'entering') return cur;
      document.documentElement.setAttribute('data-aw-launched', 'true');
      return 'exiting';
    });
  }, []);

  useEffect(() => {
    if (phase === 'done') return;

    const prefersReduced =
      typeof window !== 'undefined' &&
      window.matchMedia?.('(prefers-reduced-motion: reduce)').matches;

    const minMs = prefersReduced ? 240 : 1120;
    const maxMs = prefersReduced ? 450 : 1750;

    const minTimer = window.setTimeout(() => {
      minBeatPassedRef.current = true;
      if (readyRef.current) {
        beginExit();
      }
    }, minMs);

    const maxTimer = window.setTimeout(() => {
      minBeatPassedRef.current = true;
      beginExit();
    }, maxMs);

    return () => {
      window.clearTimeout(minTimer);
      window.clearTimeout(maxTimer);
    };
  }, [beginExit, phase]);

  useEffect(() => {
    if (isReady && minBeatPassedRef.current && phase === 'entering') {
      beginExit();
    }
  }, [isReady, phase, beginExit]);

  useEffect(() => {
    if (phase !== 'exiting') return;
    const unmountTimer = window.setTimeout(() => {
      setPhase('done');
    }, 560);
    return () => window.clearTimeout(unmountTimer);
  }, [phase]);

  if (phase === 'done') return null;

  return (
    <div
      className={`${styles.veil} ${
        phase === 'exiting' ? styles.veilExiting : ''
      }`.trim()}
      onClick={beginExit}
      role="status"
      aria-live="polite"
      aria-label="Đang mở AuraWave"
    >
      <div className={styles.dragStrip} />

      <div className={styles.centerStage}>
        <div className={styles.orbAnchor} aria-hidden="true">
          <span className={styles.rippleRing} />
          <span className={styles.rippleRingDelayed} />
          <div className={styles.glassOrb}>
            <div className={styles.waveBars}>
              <span className={`${styles.bar} ${styles.bar1}`} />
              <span className={`${styles.bar} ${styles.bar2}`} />
              <span className={`${styles.bar} ${styles.barCenter}`} />
              <span className={`${styles.bar} ${styles.bar4}`} />
              <span className={`${styles.bar} ${styles.bar5}`} />
            </div>
          </div>
        </div>

        <div className={styles.brandBlock}>
          <div className={styles.wordmark}>AURAWAVE</div>
          <div className={styles.hairlineTrack} aria-hidden="true">
            <div className={styles.hairlineSweep} />
          </div>
          <div className={styles.statusCapsule}>
            <span className={styles.statusDot} aria-hidden="true" />
            <span>AES-256 Vault · Rust Audio Engine</span>
          </div>
        </div>
      </div>
    </div>
  );
};
