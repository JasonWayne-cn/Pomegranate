/**
 * 文档内 ```archify 代码块预览：解析 JSON → 渲染框图，交互对齐 MermaidPreview。
 *
 * - 单击预览只做选中，不切回源码；双击 / Enter / F2 才进入源码编辑
 * - 右上角：全屏查看（复用 MermaidFullscreenModal）与删除框图
 */
import { useEffect, useMemo, useState } from "react";
import type { KeyboardEvent } from "react";
import { Tooltip } from "antd";
import { Maximize2, Trash2 } from "lucide-react";
import { useAppStore } from "@/store";
import { parseArchifySource, type ArchifyArchitectureIR } from "@/lib/archify";
import { MermaidFullscreenModal } from "@/components/editor/MermaidFullscreenModal";
import { ArchifySvg } from "./ArchifySvg";

export function ArchifyPreview({
  code,
  onEdit,
  onDelete,
}: {
  code: string;
  /** 进入源码编辑（双击 / Enter / F2；解析失败时单击也可进入） */
  onEdit?: () => void;
  /** 删除整个 archify 代码块 */
  onDelete?: () => void;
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

  const handleKeyDown = (e: KeyboardEvent) => {
    if (e.key === "Enter" || e.key === "F2") {
      e.preventDefault();
      onEdit?.();
    }
  };

  if (parsed.error || !parsed.ir) {
    return (
      <div
        className="mermaid-preview mermaid-preview-error archify-preview"
        onClick={onEdit}
        style={{
          padding: "12px 16px",
          border: "1px solid #ff7875",
          borderRadius: 6,
          background: "rgba(255,77,79,0.05)",
          cursor: onEdit ? "pointer" : "default",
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
      contentEditable={false}
      tabIndex={0}
      title="单击选中，双击编辑源码"
      onKeyDown={handleKeyDown}
      onDoubleClick={() => {
        window.getSelection()?.removeAllRanges();
        onEdit?.();
      }}
      style={{ position: "relative", padding: "12px 16px", overflow: "auto", outline: "none" }}
    >
      <div>
        <ArchifySvg ir={parsed.ir} theme={resolvedTheme} onSvgReady={setSvgHtml} />
      </div>
      {onDelete && (
        <Tooltip title="删除该框图">
          <button
            type="button"
            aria-label="删除框图"
            className="mermaid-preview__fullscreen-btn"
            style={{ right: 44 }}
            contentEditable={false}
            onMouseDown={(e) => e.stopPropagation()}
            onClick={(e) => {
              e.stopPropagation();
              onDelete();
            }}
          >
            <Trash2 size={14} />
          </button>
        </Tooltip>
      )}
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
