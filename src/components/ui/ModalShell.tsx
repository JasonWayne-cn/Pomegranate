import type { ReactNode } from "react";
import { Modal, type ModalProps } from "antd";

type ShellProps = {
  bare?: boolean;
  children?: ReactNode;
} & Record<string, unknown>;

/**
 * Modal 外壳：默认渲染 antd Modal；bare 模式下只渲染内容 + 底部按钮区，
 * 供统一弹窗（TaskModal）把详情/编辑两种内容装进同一个 Modal 实例。
 */
export function ModalShell({ bare, children, ...rest }: ShellProps) {
  if (bare) {
    return (
      <div className="flex flex-col gap-4">
        <div>{children}</div>
        {rest.footer != null && (
          <div
            style={{
              borderTop:
                "1px solid var(--kb-border-secondary, rgba(0, 0, 0, 0.08))",
              paddingTop: 12,
            }}
          >
            {rest.footer as ReactNode}
          </div>
        )}
      </div>
    );
  }
  return <Modal {...(rest as unknown as ModalProps)}>{children}</Modal>;
}
