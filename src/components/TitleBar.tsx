import React, { useEffect, useState } from 'react';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { BRAND } from '../constants/brand';
import { Icon, VoiceInkLogo } from './Icons';

interface TitleBarProps {
  onOpenSettings: () => void;
  onMaximizedChange: (maximized: boolean) => void;
}

export const TitleBar: React.FC<TitleBarProps> = ({ onOpenSettings, onMaximizedChange }) => {
  const [maximized, setMaximized] = useState(false);

  useEffect(() => {
    const win = getCurrentWindow();
    let mounted = true;
    win.isMaximized().then((m) => {
      if (mounted) {
        setMaximized(m);
        onMaximizedChange(m);
      }
    }).catch(() => {});

    const unlisten = win.onResized(async () => {
      try {
        const m = await win.isMaximized();
        if (mounted) {
          setMaximized(m);
          onMaximizedChange(m);
        }
      } catch {
        // ignore outside Tauri
      }
    });
    return () => {
      mounted = false;
      unlisten.then((fn) => fn()).catch(() => {});
    };
  }, [onMaximizedChange]);

  const handleToggleMax = async () => {
    const win = getCurrentWindow();
    await win.toggleMaximize();
  };

  return (
    <header className="titlebar row" data-tauri-drag-region onDoubleClick={handleToggleMax}>
      <div className="row brand" data-tauri-drag-region>
        <VoiceInkLogo size={26} />
        <span data-tauri-drag-region>{BRAND.title}</span>
      </div>
      <div className="grow" data-tauri-drag-region />
      <button
        type="button"
        className="ico"
        title="设置"
        aria-label="设置"
        onClick={onOpenSettings}
      >
        <Icon name="gear" />
      </button>
      <span className="divider last" />
      <button
        type="button"
        className="win-btn"
        title="最小化"
        aria-label="最小化"
        onClick={() => getCurrentWindow().minimize()}
      >
        <Icon name="min" />
      </button>
      <button
        type="button"
        className="win-btn"
        title={maximized ? '还原窗口' : '最大化'}
        aria-label={maximized ? '还原窗口' : '最大化'}
        onClick={handleToggleMax}
      >
        <Icon name={maximized ? 'restore' : 'max'} />
      </button>
      <button
        type="button"
        className="win-btn close-btn"
        title="关闭"
        aria-label="关闭"
        onClick={() => getCurrentWindow().close()}
      >
        <Icon name="close" />
      </button>
    </header>
  );
};
