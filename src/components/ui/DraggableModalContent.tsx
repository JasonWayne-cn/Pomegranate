import {
  useEffect,
  useRef,
  useState,
  type MouseEvent as ReactMouseEvent,
  type ReactNode,
} from "react";

interface Props {
  children: ReactNode;
  /** 变化时把拖拽偏移重置回初始位置（如详情弹窗切换查看的任务） */
  resetKey?: unknown;
  /** 共享拖拽位置的键：详情/编辑等多个弹窗传同一个键时位置保持一致 */
  positionKey?: string;
  /** 允许作为拖拽手柄的选择器（默认弹窗标题栏） */
  dragHandleSelector?: string;
  /** 是否允许拖拽边框 / 四角调整弹窗大小 */
  resizable?: boolean;
  /** resizable 时的初始宽度（对应 Modal 的 width） */
  initialWidth?: number;
}

type ResizeDir = "n" | "s" | "e" | "w" | "ne" | "nw" | "se" | "sw";

/** 渲染顺序：先四边后四角，让角的热区盖在边之上 */
const RESIZE_DIRS: ResizeDir[] = ["n", "s", "e", "w", "ne", "nw", "se", "sw"];

/** 最小尺寸：详情/编辑里的"紧急度"一行（4 列）约需 440px，再窄会横向溢出 */
const MIN_W = 480;
const MIN_H = 240;

/** 跨弹窗实例共享的拖拽偏移（例如待办详情 → 待办编辑保持同一位置） */
const positionStore = new Map<string, { x: number; y: number }>();

/**
 * 可拖拽的 Modal 内容包装（配合 antd Modal 的 `modalRender` 使用）。
 *
 * antd v6 的 Modal 不再提供 `draggable` 属性，这里在 `modalRender` 外层套一个容器：
 * 按住标题栏拖动即可整体平移弹窗；不影响遮罩层与关闭按钮。
 * 不引入额外依赖，直接监听 mousemove / mouseup 更新 transform。
 *
 * `resizable` 时在四周渲染 8 个透明热区（四边 + 四角）：拖拽即可缩放弹窗；
 * 见 global.css 的 `.kb-resizable` / `.kb-resize-handle` 规则——
 * 让 .ant-modal 跟随容器尺寸、内容区独立滚动。
 */
export function DraggableModalContent({
  children,
  resetKey,
  positionKey,
  dragHandleSelector = ".ant-modal-header",
  resizable = false,
  initialWidth,
}: Props) {
  const wrapperRef = useRef<HTMLDivElement>(null);
  const posRef = useRef({ x: 0, y: 0 });
  const positionKeyRef = useRef(positionKey);
  positionKeyRef.current = positionKey;
  const dragRef = useRef<{
    startX: number;
    startY: number;
    originX: number;
    originY: number;
  } | null>(null);
  const resizeRef = useRef<{
    dir: ResizeDir;
    startX: number;
    startY: number;
    startW: number;
    startH: number;
    startPosX: number;
    startPosY: number;
  } | null>(null);
  // resize 后的尺寸（响应式）；初始宽度用 initialWidth（否则 .ant-modal width:100% 会塌陷）
  const [size, setSize] = useState<{ w?: number; h?: number }>(() =>
    resizable && initialWidth ? { w: initialWidth } : {},
  );

  // 切换目标（如详情切任务）时恢复该目标上次的拖拽位置；没有则回到居中初始位置
  useEffect(() => {
    const saved = positionKey ? positionStore.get(positionKey) : undefined;
    posRef.current = saved ? { ...saved } : { x: 0, y: 0 };
    if (wrapperRef.current) {
      wrapperRef.current.style.transform = `translate(${posRef.current.x}px, ${posRef.current.y}px)`;
    }
  }, [resetKey, positionKey]);

  useEffect(() => {
    const onMove = (e: MouseEvent) => {
      if (dragRef.current) {
        const d = dragRef.current;
        const nx = d.originX + (e.clientX - d.startX);
        const ny = d.originY + (e.clientY - d.startY);
        posRef.current = { x: nx, y: ny };
        const key = positionKeyRef.current;
        if (key) positionStore.set(key, { x: nx, y: ny });
        if (wrapperRef.current) {
          wrapperRef.current.style.transform = `translate(${nx}px, ${ny}px)`;
        }
        return;
      }
      if (resizeRef.current) {
        const r = resizeRef.current;
        let dx = e.clientX - r.startX;
        let dy = e.clientY - r.startY;
        const hasW = r.dir.includes("w");
        const hasE = r.dir.includes("e");
        const hasN = r.dir.includes("n");
        const hasS = r.dir.includes("s");
        // 夹住位移量，保证不会缩到最小尺寸以下
        if (hasW) dx = Math.min(dx, r.startW - MIN_W);
        if (hasE) dx = Math.max(dx, MIN_W - r.startW);
        if (hasN) dy = Math.min(dy, r.startH - MIN_H);
        if (hasS) dy = Math.max(dy, MIN_H - r.startH);
        const w = hasE ? r.startW + dx : hasW ? r.startW - dx : r.startW;
        const h = hasS ? r.startH + dy : hasN ? r.startH - dy : r.startH;
        // 从左边 / 上边缩放时对边保持不动 → 同步平移容器
        const nx = r.startPosX + (hasW ? dx : 0);
        const ny = r.startPosY + (hasN ? dy : 0);
        if (hasW || hasN) {
          posRef.current = { x: nx, y: ny };
          const key = positionKeyRef.current;
          if (key) positionStore.set(key, { x: nx, y: ny });
          if (wrapperRef.current) {
            wrapperRef.current.style.transform = `translate(${nx}px, ${ny}px)`;
          }
        }
        setSize({ w, h });
      }
    };
    const onUp = () => {
      if (dragRef.current || resizeRef.current) {
        dragRef.current = null;
        resizeRef.current = null;
        document.body.style.userSelect = "";
      }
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

  function onResizeMouseDown(
    e: ReactMouseEvent<HTMLDivElement>,
    dir: ResizeDir,
  ) {
    if (e.button !== 0) return;
    e.preventDefault();
    e.stopPropagation();
    const el = wrapperRef.current;
    if (!el) return;
    const rect = el.getBoundingClientRect();
    resizeRef.current = {
      dir,
      startX: e.clientX,
      startY: e.clientY,
      startW: rect.width,
      startH: rect.height,
      startPosX: posRef.current.x,
      startPosY: posRef.current.y,
    };
    document.body.style.userSelect = "none";
  }

  return (
    <div
      ref={wrapperRef}
      className={`kb-drag-modal${resizable ? " kb-resizable" : ""}`}
      onMouseDown={onMouseDown}
      style={{
        transform: "translate(0px, 0px)",
        ...(resizable && size.w != null ? { width: size.w } : {}),
        ...(resizable && size.h != null ? { height: size.h } : {}),
      }}
    >
      {children}
      {resizable &&
        RESIZE_DIRS.map((dir) => (
          <div
            key={dir}
            className={`kb-resize-handle kb-resize-${dir}${
              dir === "se" ? " kb-modal-resize-handle" : ""
            }`}
            title={dir === "se" ? "拖拽调整窗体大小" : undefined}
            onMouseDown={(e) => onResizeMouseDown(e, dir)}
          />
        ))}
    </div>
  );
}
