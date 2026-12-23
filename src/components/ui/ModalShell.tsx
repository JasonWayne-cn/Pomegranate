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
    // bare 模式下由外层（统一 TaskModal）提供 Modal 外壳；这里把内容区和底部按钮区
    // 拆成上下两块：内容区独立滚动，底部按钮固定为 bottom 行，不随内容滚动。
    return (
      <div className="flex flex-col min-h-0 flex-1">
        <div className="flex-1 min-h-0 overflow-y-auto">{children}</div>
        {rest.footer != null && (
          <div
            style={{
              flexShrink: 0,
              borderTop:
                "1px solid var(--kb-border-secondary, rgba(0, 0, 0, 0.08))",
              paddingTop: 12,
              marginTop: 16,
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
