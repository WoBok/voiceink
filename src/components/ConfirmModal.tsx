import React from 'react';
import { Icon } from './Icons';

export interface ConfirmChoice {
  label: string;
  desc?: string;
  primary?: boolean;
  onClick: () => void | Promise<void>;
}

interface ConfirmModalProps {
  title: string;
  message: string;
  confirmLabel?: string;
  danger?: boolean;
  choices?: ConfirmChoice[];
  onConfirm?: () => void;
  onCancel: () => void;
}

export const ConfirmModal: React.FC<ConfirmModalProps> = ({
  title,
  message,
  confirmLabel = '确认',
  danger,
  choices,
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
        {choices && choices.length > 0 && (
          <div className="choice-list">
            {choices.map((c, idx) => (
              <button
                key={idx}
                type="button"
                className={`choice-btn${c.primary ? ' primary-choice' : ''}`}
                onClick={() => void c.onClick()}
              >
                <b>{c.label}</b>
                {c.desc && <small>{c.desc}</small>}
              </button>
            ))}
          </div>
        )}
      </div>
      <div className="row dialog-foot">
        <button type="button" className="outline" onClick={onCancel}>
          取消
        </button>
        {!choices && onConfirm && (
          <button
            type="button"
            className={danger ? 'danger-btn' : 'primary'}
            onClick={onConfirm}
          >
            {confirmLabel}
          </button>
        )}
      </div>
    </div>
  </div>
);
