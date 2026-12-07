import { Trash2 } from "lucide-react";
import { Modal } from "./Modal";

interface ConfirmModalProps {
  open: boolean;
  onClose: () => void;
  onConfirm: () => void;
  title: string;
  description: string;
  confirmLabel?: string;
  pendingLabel?: string;
  pending?: boolean;
  danger?: boolean;
}

export function ConfirmModal({
  open,
  onClose,
  onConfirm,
  title,
  description,
  confirmLabel = "确认删除",
  pendingLabel = "处理中...",
  pending = false,
  danger = true,
}: ConfirmModalProps) {
  return (
    <Modal
      open={open}
      onClose={() => {
        if (!pending) onClose();
      }}
      title={title}
      maxWidthClass="max-w-md"
      footer={
        <>
          <button
            type="button"
            disabled={pending}
            onClick={onClose}
            className="kine-btn-ghost px-4 py-2"
          >
            取消
          </button>
          <button
            type="button"
            disabled={pending}
            onClick={onConfirm}
            className={
              danger
                ? "inline-flex items-center gap-1.5 rounded bg-kine-crimson px-4 py-2 text-xs font-medium text-white transition hover:opacity-90 disabled:opacity-50"
                : "kine-btn-primary px-4 py-2"
            }
          >
            {danger && <Trash2 className="h-3.5 w-3.5" />}
            {pending ? pendingLabel : confirmLabel}
          </button>
        </>
      }
    >
      <p className="text-xs leading-relaxed text-kine-body">{description}</p>
    </Modal>
  );
}
