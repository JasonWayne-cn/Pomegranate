/**
 * Archify 框图展示组件：JSON IR → 浏览器侧渲染为内联 SVG。
 *
 * - 渲染核心按需懒加载（~40KB SVG，不携带 viewer 运行时）
 * - 主题跟随应用 themeCategory，切换时自动重渲染
 * - SVG 来自 vendored 渲染器（文本经 esc 转义），只接受结构化 IR，不注入外部 HTML
 * - 点击节点通过 data-node-id 委托给 onNodeClick
 * - interactive：滚轮缩放、拖拽平移、工具条；selectedNodeId 高亮节点并弱化其余；
 *   focusRequest 把目标节点居中（供「定位」按钮使用）
 */
import { useCallback, useEffect, useId, useMemo, useRef, useState } from "react";
import { Spin, Tooltip } from "antd";
import { Maximize, ZoomIn, ZoomOut } from "lucide-react";
import { useAppStore } from "@/store";
import { renderArchitectureSvg, type ArchifyArchitectureIR } from "@/lib/archify";
import "@/lib/archify/vendor/archify-svg.css";
import "./archify.css";

export interface ArchifyFocusRequest {
  nodeId: string;
  /** 每次请求递增，保证重复点击同一节点也能重新触发 */
  nonce: number;
}

interface ArchifySvgProps {
  ir: ArchifyArchitectureIR;
  /** 不传时跟随应用主题 */
  theme?: "light" | "dark";
  className?: string;
  onNodeClick?: (nodeId: string) => void;
  /** 渲染完成回调（供全屏查看复用同一份 SVG） */
  onSvgReady?: (svg: string) => void;
  /** 启用滚轮缩放 + 拖拽平移 + 工具条 */
  interactive?: boolean;
  /** 选中节点：高亮该节点并弱化其余节点 */
  selectedNodeId?: string | null;
  /** 聚焦请求：变化时把对应节点居中并适当放大 */
  focusRequest?: ArchifyFocusRequest | null;
}

interface RenderState {
  key: string;
  svg: string | null;
  error: string | null;
}

interface Viewport {
  scale: number;
  tx: number;
  ty: number;
}

const MIN_SCALE = 0.3;
const MAX_SCALE = 6;
const IDENTITY_VIEW: Viewport = { scale: 1, tx: 0, ty: 0 };

function clampScale(scale: number): number {
  return Math.min(MAX_SCALE, Math.max(MIN_SCALE, scale));
}

export function ArchifySvg({
  ir,
  theme,
  className,
  onNodeClick,
  onSvgReady,
  interactive = false,
  selectedNodeId = null,
  focusRequest = null,
}: ArchifySvgProps) {
  const themeCategory = useAppStore((s) => s.themeCategory);
  const resolvedTheme = theme ?? (themeCategory === "dark" ? "dark" : "light");
  const reactId = useId();
  const namespace = useMemo(
    () => `archify-${reactId.replace(/[^a-zA-Z0-9_-]/g, "")}`,
    [reactId],
  );

  // 通过序列化值做依赖，避免调用方每次渲染新建对象导致重复渲染
  const irKey = useMemo(() => JSON.stringify(ir), [ir]);
  const renderKey = `${namespace}|${resolvedTheme}|${irKey}`;
  const [state, setState] = useState<RenderState>({ key: "", svg: null, error: null });

  const stageRef = useRef<HTMLDivElement | null>(null);
  const contentRef = useRef<HTMLDivElement | null>(null);
  const hostRef = useRef<HTMLDivElement | null>(null);
  const dragRef = useRef<{ x: number; y: number; moved: boolean } | null>(null);
  const suppressClickRef = useRef(false);
  const [view, setView] = useState<Viewport>(IDENTITY_VIEW);

  useEffect(() => {
    let cancelled = false;
    renderArchitectureSvg(JSON.parse(irKey) as ArchifyArchitectureIR, {
      theme: resolvedTheme,
      namespace,
    })
      .then((svg) => {
        if (cancelled) return;
        setState({ key: renderKey, svg, error: null });
        onSvgReady?.(svg);
      })
      .catch((error: unknown) => {
        if (cancelled) return;
        setState({
          key: renderKey,
          svg: null,
          error: error instanceof Error ? error.message : String(error),
        });
      });
    return () => {
      cancelled = true;
    };
    // onSvgReady 故意不进依赖：回调身份变化不应触发重渲染
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [irKey, renderKey, resolvedTheme, namespace]);

  const fresh = state.key === renderKey;
  const svg = fresh ? state.svg : null;
  const error = fresh ? state.error : null;
  const hasSvg = Boolean(svg);

  // 图内容/主题变化时复位视口
  useEffect(() => {
    setView(IDENTITY_VIEW);
    suppressClickRef.current = false;
  }, [irKey, resolvedTheme]);

  // 选中态：给对应节点加 class（CSS 据此高亮并弱化其他节点）
  useEffect(() => {
    const host = hostRef.current;
    if (!host) return;
    const nodes = host.querySelectorAll("[data-node-id]");
    for (const node of nodes) {
      node.classList.toggle(
        "archify-node-selected",
        selectedNodeId != null && node.getAttribute("data-node-id") === selectedNodeId,
      );
    }
  }, [svg, selectedNodeId]);

  // 滚轮缩放（围绕鼠标位置）；需要 non-passive 监听才能 preventDefault
  useEffect(() => {
    if (!interactive || !hasSvg) return;
    const stage = stageRef.current;
    if (!stage) return;
    const onWheel = (e: WheelEvent) => {
      e.preventDefault();
      const rect = stage.getBoundingClientRect();
      const mx = e.clientX - rect.left - rect.width / 2;
      const my = e.clientY - rect.top - rect.height / 2;
      const factor = e.deltaY < 0 ? 1.12 : 1 / 1.12;
      setView((v) => {
        const next = clampScale(v.scale * factor);
        if (next === v.scale) return v;
        const k = next / v.scale;
        return { scale: next, tx: mx - (mx - v.tx) * k, ty: my - (my - v.ty) * k };
      });
    };
    stage.addEventListener("wheel", onWheel, { passive: false });
    return () => stage.removeEventListener("wheel", onWheel);
  }, [interactive, hasSvg]);

  // 拖拽平移：move/up 挂 window，拖出舞台也能继续
  useEffect(() => {
    if (!interactive) return;
    const onMove = (e: MouseEvent) => {
      const drag = dragRef.current;
      if (!drag) return;
      const dx = e.clientX - drag.x;
      const dy = e.clientY - drag.y;
      if (!drag.moved) {
        if (Math.abs(dx) + Math.abs(dy) <= 3) return;
        drag.moved = true;
      }
      drag.x = e.clientX;
      drag.y = e.clientY;
      setView((v) => ({ ...v, tx: v.tx + dx, ty: v.ty + dy }));
    };
    const onUp = () => {
      if (dragRef.current?.moved) suppressClickRef.current = true;
      dragRef.current = null;
    };
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
    return () => {
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
    };
  }, [interactive]);

  // 聚焦请求：把目标节点移到舞台中心并放大到至少 1.4x
  useEffect(() => {
    if (!focusRequest || !hasSvg) return;
    const host = hostRef.current;
    const content = contentRef.current;
    if (!host || !content) return;
    const nodes = Array.from(host.querySelectorAll<SVGGraphicsElement>("[data-node-id]"));
    const node = nodes.find((el) => el.getAttribute("data-node-id") === focusRequest.nodeId);
    const svgEl = host.querySelector("svg");
    if (!node || !svgEl) return;
    const vb = svgEl.viewBox?.baseVal;
    if (!vb || vb.width <= 0 || vb.height <= 0) return;
    let box: DOMRect;
    try {
      box = node.getBBox();
    } catch {
      return;
    }
    const contentW = content.clientWidth || 1;
    const contentH = content.clientHeight || 1;
    const unit = contentW / vb.width;
    const qx = (box.x + box.width / 2 - vb.x) * unit;
    const qy = (box.y + box.height / 2 - vb.y) * unit;
    setView((v) => {
      const s = Math.min(2.5, Math.max(1.4, v.scale));
      return { scale: s, tx: -(qx - contentW / 2) * s, ty: -(qy - contentH / 2) * s };
    });
  }, [focusRequest, hasSvg]);

  const zoomBy = useCallback((factor: number) => {
    setView((v) => {
      const next = clampScale(v.scale * factor);
      const k = next / v.scale;
      return { scale: next, tx: v.tx * k, ty: v.ty * k };
    });
  }, []);

  const resetView = useCallback(() => setView(IDENTITY_VIEW), []);

  function handleStageMouseDown(e: React.MouseEvent<HTMLDivElement>) {
    if (!interactive || e.button !== 0) return;
    e.preventDefault();
    suppressClickRef.current = false;
    dragRef.current = { x: e.clientX, y: e.clientY, moved: false };
  }

  function handleClick(e: React.MouseEvent<HTMLDivElement>) {
    if (suppressClickRef.current) {
      suppressClickRef.current = false;
      return;
    }
    if (!onNodeClick) return;
    const target = e.target as Element | null;
    const node = target?.closest?.("[data-node-id]");
    const id = node?.getAttribute("data-node-id");
    if (id) onNodeClick(id);
  }

  if (error) {
    return (
      <div
        className={className}
        style={{
          padding: "10px 12px",
          border: "1px solid #ff7875",
          borderRadius: 6,
          background: "rgba(255,77,79,0.05)",
          fontSize: 12,
          color: "#cf1322",
          whiteSpace: "pre-wrap",
          wordBreak: "break-word",
        }}
      >
        <div style={{ fontWeight: 600, marginBottom: 4 }}>Archify 框图渲染失败</div>
        <div>{error}</div>
      </div>
    );
  }

  return (
    <div
      className={`${className ?? ""} ${interactive ? "archify-svg archify-svg--interactive" : ""}`.trim()}
    >
      {!svg ? (
        <div style={{ padding: 20, textAlign: "center" }}>
          <Spin size="small" tip="渲染框图中..." />
        </div>
      ) : interactive ? (
        <div className="archify-viewport" ref={stageRef} onMouseDown={handleStageMouseDown}>
          <div
            className="archify-viewport__content"
            ref={contentRef}
            style={{
              transform: `translate(${view.tx}px, ${view.ty}px) scale(${view.scale})`,
              transition: dragRef.current?.moved ? "none" : "transform 80ms ease-out",
            }}
            onClick={handleClick}
          >
            <div
              ref={hostRef}
              className="archify-diagram-host"
              data-theme={resolvedTheme}
              data-has-selection={selectedNodeId ? "true" : undefined}
              // SVG 来自 vendored 渲染器对结构化 IR 的转义输出；不接受外部 SVG 字符串
              dangerouslySetInnerHTML={{ __html: svg }}
            />
          </div>
          <div
            className="archify-viewport__controls"
            onMouseDown={(e) => e.stopPropagation()}
            onClick={(e) => e.stopPropagation()}
          >
            <Tooltip title="放大">
              <button type="button" aria-label="放大" onClick={() => zoomBy(1.2)}>
                <ZoomIn size={14} />
              </button>
            </Tooltip>
            <Tooltip title="缩小">
              <button type="button" aria-label="缩小" onClick={() => zoomBy(1 / 1.2)}>
                <ZoomOut size={14} />
              </button>
            </Tooltip>
            <Tooltip title="适应窗口">
              <button type="button" aria-label="适应窗口" onClick={resetView}>
                <Maximize size={14} />
              </button>
            </Tooltip>
          </div>
          <div className="archify-viewport__hint">滚轮缩放 · 拖拽平移 · 点击节点查看详情</div>
        </div>
      ) : (
        <div
          ref={hostRef}
          className="archify-diagram-host"
          data-theme={resolvedTheme}
          data-has-selection={selectedNodeId ? "true" : undefined}
          onClick={handleClick}
          dangerouslySetInnerHTML={{ __html: svg }}
        />
      )}
    </div>
  );
}
