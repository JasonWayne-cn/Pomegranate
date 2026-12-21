import { useEffect, useRef, type MouseEvent as ReactMouseEvent, type ReactNode } from "react";

interface Props {
  children: ReactNode;
  /** 变化时把拖拽偏移重置回初始位置（如详情弹窗切换查看的任务） */
  resetKey?: unknown;
  /** 允许作为拖拽手柄的选择器（默认弹窗标题栏） */
  dragHandleSelector?: string;
}

/**
 * 可拖拽的 Modal 内容包装（配合 antd Modal 的 `modalRender` 使用）。
 *
 * antd v6 的 Modal 不再提供 `draggable` 属性，这里在 `modalRender` 外层套一个容器：
 * 按住标题栏拖动即可整体平移弹窗；不影响遮罩层与关闭按钮。
 * 不引入额外依赖，直接监听 mousemove / mouseup 更新 transform。
 */
export function DraggableModalContent({
  children,
  resetKey,
  dragHandleSelector = ".ant-modal-header",
}: Props) {
  const wrapperRef = useRef<HTMLDivElement>(null);
  const posRef = useRef({ x: 0, y: 0 });
  const dragRef = useRef<{
    startX: number;
    startY: number;
    originX: number;
    originY: number;
  } | null>(null);

  // 切换目标（如详情切任务）时回到居中初始位置
  useEffect(() => {
    posRef.current = { x: 0, y: 0 };
    if (wrapperRef.current) {
      wrapperRef.current.style.transform = "translate(0px, 0px)";
    }
  }, [resetKey]);

  useEffect(() => {
    const onMove = (e: MouseEvent) => {
      const d = dragRef.current;
      if (!d) return;
      const nx = d.originX + (e.clientX - d.startX);
      const ny = d.originY + (e.clientY - d.startY);
      posRef.current = { x: nx, y: ny };
      if (wrapperRef.current) {
        wrapperRef.current.style.transform = `translate(${nx}px, ${ny}px)`;
      }
    };
    const onUp = () => {
      if (!dragRef.current) return;
      dragRef.current = null;
      document.body.style.userSelect = "";
    };
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
    return () => {
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
    };
  }, []);

  function onMouseDown(e: ReactMouseEvent<HTMLDivElement>) {
    if (e.button !== 0) return;
    const target = e.target as HTMLElement;
    if (!target.closest(dragHandleSelector)) return;
    // 标题栏里的按钮/链接/输入框不触发拖拽
    if (target.closest("button, a, input, textarea, select, [contenteditable='true']")) {
      return;
    }
    e.preventDefault();
    dragRef.current = {
      startX: e.clientX,
      startY: e.clientY,
      originX: posRef.current.x,
      originY: posRef.current.y,
    };
    document.body.style.userSelect = "none";
  }

  return (
    <div
      ref={wrapperRef}
      className="kb-drag-modal"
      onMouseDown={onMouseDown}
      style={{ transform: "translate(0px, 0px)" }}
    >
      {children}
    </div>
  );
}
