import React from 'react';
import { Icon } from './Icons';

interface ConfirmModalProps {
  title: string;
  message: string;
  confirmLabel: string;
  danger?: boolean;
  onConfirm: () => void;
  onCancel: () => void;
}

export const ConfirmModal: React.FC<ConfirmModalProps> = ({
  title,
  message,
  confirmLabel,
  danger,
  onConfirm,
  onCancel,
}) => (
  <div className="backdrop" onClick={onCancel}>
    <div className="dialog-card compact-dialog" onClick={(e) => e.stopPropagation()}>
      <div className="row spaced dialog-top">
        <h2>{title}</h2>
        <button type="button" className="ico" aria-label="关闭" onClick={onCancel}>
          <Icon name="close" />
        </button>
      </div>
      <div className="dialog-body">
        <p className="small">{message}</p>
      </div>
      <div className="row dialog-foot">
        <button type="button" className="outline" onClick={onCancel}>
          取消
        </button>
        <button
          type="button"
          className={danger ? 'danger-btn' : 'primary'}
          onClick={onConfirm}
        >
          {confirmLabel}
        </button>
      </div>
    </div>
  </div>
);
