import { useEffect } from 'react';

export interface ConfirmRequest {
  title: string;
  message: string;
  confirmText: string;
  cancelText?: string;
  danger?: boolean;
  onConfirm: () => void;
}

/** 通用二次确认弹窗：Esc 关闭，Enter 不默认确认防误触。 */
export function ConfirmModal({
  request,
  onClose,
}: {
  request: ConfirmRequest | null;
  onClose: () => void;
}): JSX.Element | null {
  useEffect(() => {
    if (!request) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault();
        onClose();
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [request, onClose]);

  if (!request) return null;

  return (
    <div className="modal-overlay" onClick={onClose}>
      <div
        className="modal"
        role="dialog"
        aria-modal="true"
        aria-label={request.title}
        onClick={(e) => e.stopPropagation()}
      >
        <div className="modal-title">{request.title}</div>
        <div className="modal-desc" style={{ whiteSpace: 'pre-line' }}>
          {request.message}
        </div>
        <div className="modal-actions">
          <button
            type="button"
            className="btn btn-secondary btn-sm"
            autoFocus
            onClick={onClose}
          >
            {request.cancelText ?? '取消'}
          </button>
          <button
            type="button"
            className={`btn btn-sm ${request.danger ? 'btn-danger' : 'btn-primary'}`}
            onClick={() => {
              const fn = request.onConfirm;
              onClose();
              fn();
            }}
          >
            {request.confirmText}
          </button>
        </div>
      </div>
    </div>
  );
}
