import React from 'react';

interface ErrorBoundaryState {
  hasError: boolean;
  errorMessage: string;
}

/**
 * Frameless-window safe React Error Boundary:
 * Always keeps a draggable top window bar with Minimize & Close buttons so a render crash
 * never traps the user on a black frameless window without window controls.
 */
export class ErrorBoundary extends React.Component<
  { children: React.ReactNode },
  ErrorBoundaryState
> {
  constructor(props: { children: React.ReactNode }) {
    super(props);
    this.state = { hasError: false, errorMessage: '' };
  }

  static getDerivedStateFromError(error: unknown): ErrorBoundaryState {
    const msg =
      error instanceof Error ? error.message : String(error || 'Unknown UI error');
    return { hasError: true, errorMessage: msg };
  }

  componentDidCatch(error: unknown, info: React.ErrorInfo) {
    console.error('[AuraWave ErrorBoundary]', error, info?.componentStack);
  }

  private handleReload = () => {
    this.setState({ hasError: false, errorMessage: '' });
    window.location.reload();
  };

  render() {
    if (!this.state.hasError) {
      return this.props.children;
    }

    return (
      <div
        style={{
          height: '100vh',
          width: '100vw',
          display: 'flex',
          flexDirection: 'column',
          background: '#090b10',
          color: '#f5f7fa',
          fontFamily: 'Inter, system-ui, sans-serif',
          userSelect: 'none',
        }}
      >
        <div
          style={
            {
              height: 42,
              display: 'flex',
              alignItems: 'center',
              justifyContent: 'space-between',
              padding: '0 14px',
              borderBottom: '1px solid rgba(255,255,255,0.08)',
              WebkitAppRegion: 'drag',
            } as React.CSSProperties
          }
        >
          <span style={{ fontSize: 12, fontWeight: 700, letterSpacing: '0.08em' }}>
            AURAWAVE RECOVERY
          </span>
          <div
            style={
              {
                display: 'flex',
                gap: 8,
                WebkitAppRegion: 'no-drag',
              } as React.CSSProperties
            }
          >
            <button
              type="button"
              onClick={() => window.aurawaveDesktop?.minimize?.()}
              style={{
                width: 30,
                height: 26,
                borderRadius: 6,
                border: '1px solid rgba(255,255,255,0.12)',
                background: 'rgba(255,255,255,0.06)',
                color: '#f5f7fa',
                cursor: 'pointer',
              }}
              title="Thu nhỏ"
            >
              —
            </button>
            <button
              type="button"
              onClick={() => window.aurawaveDesktop?.close?.()}
              style={{
                width: 30,
                height: 26,
                borderRadius: 6,
                border: '1px solid rgba(244,63,94,0.4)',
                background: 'rgba(244,63,94,0.22)',
                color: '#fff',
                cursor: 'pointer',
              }}
              title="Đóng ứng dụng"
            >
              ✕
            </button>
          </div>
        </div>

        <div
          style={{
            flex: 1,
            display: 'flex',
            alignItems: 'center',
            justifyContent: 'center',
            padding: 24,
          }}
        >
          <div
            style={{
              maxWidth: 460,
              width: '100%',
              padding: 24,
              borderRadius: 20,
              background: 'rgba(255,255,255,0.05)',
              border: '1px solid rgba(255,255,255,0.12)',
              backdropFilter: 'blur(20px)',
              display: 'flex',
              flexDirection: 'column',
              gap: 14,
            }}
          >
            <div style={{ fontSize: 18, fontWeight: 700 }}>
              Giao diện gặp sự cố hiển thị
            </div>
            <div style={{ fontSize: 13, color: 'rgba(255,255,255,0.72)', lineHeight: 1.5 }}>
              AuraWave đã chặn lỗi giao diện để tránh màn hình đen. Bạn có thể tải lại giao diện ngay mà không làm mất dữ liệu trong Vault.
            </div>
            {this.state.errorMessage && (
              <code
                style={{
                  padding: '8px 10px',
                  borderRadius: 10,
                  background: 'rgba(0,0,0,0.4)',
                  fontSize: 12,
                  color: '#fda4af',
                  wordBreak: 'break-word',
                  userSelect: 'text',
                }}
              >
                {this.state.errorMessage}
              </code>
            )}
            <div style={{ display: 'flex', gap: 10, marginTop: 4 }}>
              <button
                type="button"
                onClick={this.handleReload}
                style={{
                  padding: '9px 18px',
                  borderRadius: 999,
                  border: 'none',
                  background: '#f5f7fa',
                  color: '#090b10',
                  fontWeight: 600,
                  fontSize: 13,
                  cursor: 'pointer',
                }}
              >
                Tải lại giao diện
              </button>
              <button
                type="button"
                onClick={() => window.aurawaveDesktop?.close?.()}
                style={{
                  padding: '9px 16px',
                  borderRadius: 999,
                  border: '1px solid rgba(255,255,255,0.15)',
                  background: 'transparent',
                  color: '#f5f7fa',
                  fontWeight: 500,
                  fontSize: 13,
                  cursor: 'pointer',
                }}
              >
                Đóng ứng dụng
              </button>
            </div>
          </div>
        </div>
      </div>
    );
  }
}
