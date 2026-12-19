/**
 * 笔记内 ```archify 代码块预览：解析 JSON → 渲染框图，交互对齐 MermaidPreview。
 *
 * - 光标不在块内显示预览，点击预览聚焦回源码
 * - 全屏查看复用 MermaidFullscreenModal（只认 svgHtml 字符串，与 mermaid 无耦合）
 */
import { useEffect, useMemo, useState } from "react";
import { Tooltip } from "antd";
import { Maximize2 } from "lucide-react";
import { useAppStore } from "@/store";
import { parseArchifySource, type ArchifyArchitectureIR } from "@/lib/archify";
import { MermaidFullscreenModal } from "@/components/editor/MermaidFullscreenModal";
import { ArchifySvg } from "./ArchifySvg";

export function ArchifyPreview({
  code,
  onClick,
}: {
  code: string;
  onClick?: () => void;
}) {
  const themeCategory = useAppStore((s) => s.themeCategory);
  const resolvedTheme = themeCategory === "dark" ? "dark" : "light";
  const [fullscreenOpen, setFullscreenOpen] = useState(false);
  const [svgHtml, setSvgHtml] = useState<string>("");

  const parsed = useMemo(() => {
    try {
      return { ir: parseArchifySource(code) as ArchifyArchitectureIR, error: null as string | null };
    } catch (error) {
      return {
        ir: null,
        error: error instanceof Error ? error.message : String(error),
      };
    }
  }, [code]);

  // JSON 变短/变空时清掉旧的全屏内容，避免打开残留上一版
  useEffect(() => {
    setSvgHtml("");
  }, [code]);

  if (parsed.error || !parsed.ir) {
    return (
      <div
        className="mermaid-preview mermaid-preview-error"
        onClick={onClick}
        style={{
          padding: "12px 16px",
          border: "1px solid #ff7875",
          borderRadius: 6,
          background: "rgba(255,77,79,0.05)",
          cursor: onClick ? "pointer" : "default",
        }}
      >
        <div style={{ fontWeight: 600, color: "#cf1322", marginBottom: 4 }}>
          Archify 框图解析失败（点击编辑源码）
        </div>
        <pre
          style={{
            fontSize: 12,
            opacity: 0.75,
            margin: 0,
            whiteSpace: "pre-wrap",
            fontFamily: "ui-monospace, monospace",
          }}
        >
          {parsed.error}
        </pre>
      </div>
    );
  }

  return (
    <div
      className="mermaid-preview archify-preview"
      style={{ position: "relative", padding: "12px 16px", overflow: "auto" }}
    >
      <div onClick={onClick} style={{ cursor: onClick ? "pointer" : "default" }}>
        <ArchifySvg ir={parsed.ir} theme={resolvedTheme} onSvgReady={setSvgHtml} />
      </div>
      <Tooltip title="全屏查看（滚轮缩放 / 拖拽平移）">
        <button
          type="button"
          aria-label="全屏查看"
          className="mermaid-preview__fullscreen-btn"
          contentEditable={false}
          onMouseDown={(e) => e.stopPropagation()}
          onClick={(e) => {
            e.stopPropagation();
            setFullscreenOpen(true);
          }}
        >
          <Maximize2 size={14} />
        </button>
      </Tooltip>
      <MermaidFullscreenModal
        open={fullscreenOpen}
        onClose={() => setFullscreenOpen(false)}
        svgHtml={
          svgHtml
            ? `<div class="archify-diagram-host" data-theme="${resolvedTheme}">${svgHtml}</div>`
            : svgHtml
        }
      />
    </div>
  );
}
