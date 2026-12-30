import React from 'react';

const PATHS: Record<string, string> = {
  gear: 'M10 2h4l.6 2.4 2.4 1.4 2.4-.6 2 3.5L19.6 11v2l1.8 2.3-2 3.5-2.4-.6-2.4 1.4L14 22h-4l-.6-2.4L7 18.2l-2.4.6-2-3.5L4.4 13v-2L2.6 8.7l2-3.5 2.4.6 2.4-1.4z M15.5 12a3.5 3.5 0 1 1-7 0 3.5 3.5 0 1 1 7 0',
  min: 'M4 12h16',
  max: 'M4 4h16v16H4z',
  restore: 'M8 7V4h12v12h-3 M4 8h12v12H4z',
  close: 'M5 5l14 14M5 19L19 5',
  up: 'M6 15l6-6 6 6',
  down: 'M6 9l6 6 6-6',
  upload: 'M7 19H5a3 3 0 0 1-3-3V6a2 2 0 0 1 2-2h5l2 2h9a2 2 0 0 1 2 2v8a3 3 0 0 1-3 3h-2 M12 21V10m-4 4 4-4 4 4',
  folder: 'M2 9V6a2 2 0 0 1 2-2h5l2 2h8a2 2 0 0 1 2 2v1 M2 9h20l-2 11H4z',
  start: 'M7 4l12 8-12 8z',
  pause: 'M8 5v14 M16 5v14',
  search: 'M17 10a7 7 0 1 1-14 0 7 7 0 1 1 14 0 M15 15l6 6',
  text: 'M4 5h16M4 10h12M4 15h16M4 20h10',
  list: 'M8 5h13M8 12h13M8 19h13M3 5h1M3 12h1M3 19h1',
  copy: 'M8 10a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2h-9a2 2 0 0 1-2-2z M16 5V4a2 2 0 0 0-2-2H5a2 2 0 0 0-2 2v10a2 2 0 0 0 2 2h.5',
  download: 'M12 3v12m-5-5 5 5 5-5M3 15v4a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2v-4',
  fire: 'M13 2c1 6-5 6-4 11-2-1-3-3-3-4-5 6-1 13 6 13s11-8 6-14c.2 3-1 4-2 4 1-4 0-7-3-10z',
  filter: 'M4 5h16l-6.2 7.2V19l-3.6-1.8v-5z',
  clock: 'M22 12a10 10 0 1 1-20 0 10 10 0 1 1 20 0 M12 6v6l4 2',
  timer: 'M20 13a8 8 0 1 1-16 0 8 8 0 1 1 16 0 M10 2h4m-2 0v3m6 2 2-2m-8 8 3-3',
  lang: 'M2 5h12M8 3v2m3 0c-1 6-4 9-9 12 M5 9c1 2 3 5 6 6m1 6 5-13 5 13m-8-5h6',
  type: 'M3 6V4h18v2M12 4v16m-4 0h8',
  audio: 'M4 10v4m4-9v14m4-17v20m4-16v12m4-8v4',
  check: 'M4 12l5 5L20 6',
  ok: 'M22 12a10 10 0 1 1-20 0 10 10 0 1 1 20 0 M7.5 12l3 3 6-6',
  chip: 'M5 5h14v14H5z M9 9h6v6H9z M9 2v3m6-3v3M9 19v3m6-3v3M2 9h3m-3 6h3M19 9h3m-3 6h3',
  save: 'M4 3h12l5 5v13H3V3z M8 3v6h8V3 M7 21v-8h10v8',
  more: 'M4 12h.2m7.7 0h.2m7.7 0h.2',
  grip: 'M9 6h.01M15 6h.01M9 12h.01M15 12h.01M9 18h.01M15 18h.01',
  top: 'M4 4h16M12 21V8m-6 6 6-6 6 6',
  redo: 'M20 11a8 8 0 1 0-1 6 M20 4v7h-7',
  plus: 'M12 5v14M5 12h14',
  spin: 'M21 12a9 9 0 1 1-9-9',
  error: 'M22 12a10 10 0 1 1-20 0 10 10 0 1 1 20 0 M12 7v6m0 3v.5',
  bin: 'M4 6h16M6 6l1 15h10l1-15M9 6V3h6v3m-6 4v7m4-7v7',
  bolt: 'M13 2L4 14h7l-1 8 9-12h-7z',
  eject: 'M5 18h14 M12 6l7 8H5z',
};

export const Icon: React.FC<{ name: string; className?: string }> = ({ name, className }) => {
  if (name === 'video') {
    return (
      <svg
        aria-hidden="true"
        className={`od-icon${className ? ` ${className}` : ''}`}
        viewBox="0 0 24 24"
        fill="none"
      >
        <rect x="2.75" y="4.5" width="18.5" height="15" rx="4.5" stroke="currentColor" strokeWidth="1.8" />
        <path
          d="M10.2 9.45c0-.66.72-1.06 1.28-.72l4.2 2.55c.54.33.54 1.11 0 1.44l-4.2 2.55c-.56.34-1.28-.06-1.28-.72v-5.1z"
          fill="currentColor"
        />
      </svg>
    );
  }
  if (name === 'file') {
    return (
      <svg
        aria-hidden="true"
        className={`od-icon${className ? ` ${className}` : ''}`}
        viewBox="0 0 24 24"
        fill="none"
      >
        <rect x="4.5" y="3" width="15" height="18" rx="3.5" stroke="currentColor" strokeWidth="1.75" />
        <path d="M8.5 9h7M8.5 13h7M8.5 17h4.5" stroke="currentColor" strokeWidth="1.75" strokeLinecap="round" />
      </svg>
    );
  }
  const strokeWidth = name === 'more' || name === 'pause' || name === 'grip' ? 3 : name === 'upload' ? 1.5 : 1.7;
  return (
    <svg
      aria-hidden="true"
      className={`od-icon${name === 'spin' ? ' spinner' : ''}${className ? ` ${className}` : ''}`}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={strokeWidth}
      strokeLinecap="round"
      strokeLinejoin="round"
    >
      <path d={PATHS[name] ?? ''} />
    </svg>
  );
};

export const Equalizer: React.FC = () => (
  <span className="equalizer" aria-hidden="true">
    <i />
    <i />
    <i />
    <i />
  </span>
);

export const VoiceInkLogo: React.FC<{ size?: number }> = ({ size = 28 }) => (
  <svg width={size} height={size} viewBox="0 0 256 256" aria-hidden="true" style={{ flex: 'none' }}>
    <defs>
      <linearGradient id="vi-wave" x1="0" y1="0" x2=".3" y2="1">
        <stop offset="0.00" stopColor="#53C5FF" />
        <stop offset="0.50" stopColor="#2589F5" />
        <stop offset="1.00" stopColor="#0F6CBD" />
      </linearGradient>
      <linearGradient id="vi-ink" x1="0" y1="0" x2=".85" y2=".6">
        <stop offset="0.00" stopColor="#167BEB" />
        <stop offset="1.00" stopColor="#064FB2" />
      </linearGradient>
      <linearGradient id="vi-type" x1="0" y1="0" x2="1" y2=".4">
        <stop offset="0.00" stopColor="#0969D4" />
        <stop offset="1.00" stopColor="#2589F5" />
      </linearGradient>
      <clipPath id="vi-levels">
        <rect x="8" y="88" width="32" height="80" rx="16" />
        <rect x="56" y="32" width="32" height="192" rx="16" />
        <rect x="104" y="64" width="32" height="128" rx="16" />
      </clipPath>
    </defs>
    <g clipPath="url(#vi-levels)">
      <rect x="8" y="32" width="128" height="192" fill="url(#vi-wave)" />
      <path d="M0 164C40 124 88 160 144 96V232H0Z" fill="url(#vi-ink)" opacity=".74" />
    </g>
    <rect x="152" y="64" width="96" height="32" rx="16" fill="url(#vi-type)" />
    <rect x="152" y="112" width="96" height="32" rx="16" fill="url(#vi-type)" />
    <rect x="152" y="160" width="68" height="32" rx="16" fill="url(#vi-ink)" />
  </svg>
);
