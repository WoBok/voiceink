import React from 'react';
import { open } from '@tauri-apps/plugin-dialog';
import { MEDIA_EXTENSIONS } from '../constants/brand';
import { Icon } from './Icons';

interface DropZoneProps {
  onPathsSelected: (paths: string[]) => void;
}

export const DropZone: React.FC<DropZoneProps> = ({ onPathsSelected }) => {
  const handlePickFiles = async () => {
    const selected = await open({
      multiple: true,
      directory: false,
      title: '选择音视频文件',
      filters: [{ name: '音视频文件', extensions: [...MEDIA_EXTENSIONS] }],
    });
    if (!selected) return;
    const list = Array.isArray(selected) ? selected : [selected];
    if (list.length) onPathsSelected(list);
  };

  const handlePickFolder = async () => {
    const selected = await open({
      multiple: false,
      directory: true,
      title: '选择包含音视频的文件夹',
    });
    if (typeof selected === 'string' && selected) {
      onPathsSelected([selected]);
    }
  };

  return (
    <section className="dropzone">
      <div className="drop-emblem" aria-hidden="true">
        <Icon name="upload" />
      </div>
      <h2>拖入视频或音频，松手即识别</h2>
      <small>支持 MP4 / MKV / MOV / MP3 / WAV 等及文件夹</small>
      <div className="row">
        <button type="button" className="outline" onClick={handlePickFiles}>
          <Icon name="folder" />
          选择文件
        </button>
        <button type="button" className="blue-link" onClick={handlePickFolder}>
          选择文件夹
        </button>
      </div>
    </section>
  );
};
