/**
 * 图谱「框图」模式容器：把现有图谱数据映射为 Archify architecture IR 后渲染。
 * 仅补充展示，不改变 G6 力导向模式与原始数据。
 */
import { useMemo } from "react";
import { Empty } from "antd";
import type { GraphData, LlmGraphData } from "@/types";
import { ArchifySvg, type ArchifyFocusRequest } from "@/components/archify/ArchifySvg";
import { llmGraphToArchify } from "@/lib/archify/mappers/llmGraphToArchify";
import { noteGraphToArchify } from "@/lib/archify/mappers/noteGraphToArchify";

interface GraphArchifyViewProps {
  mode: "rule" | "llm";
  graphData?: GraphData | null;
  llmData?: LlmGraphData | null;
  title?: string;
  maxNodes?: number;
  /** 参数为框图组件 id（llm: e<id>；rule: n<id> / f<id>） */
  onNodeClick?: (componentId: string) => void;
  /** 启用滚轮缩放 / 拖拽平移 / 工具条 */
  interactive?: boolean;
  selectedNodeId?: string | null;
  focusRequest?: ArchifyFocusRequest | null;
}

export function GraphArchifyView({
  mode,
  graphData,
  llmData,
  title,
  maxNodes = 40,
  onNodeClick,
  interactive = false,
  selectedNodeId = null,
  focusRequest = null,
}: GraphArchifyViewProps) {
  const mapped = useMemo(
    () =>
      mode === "llm"
        ? llmGraphToArchify(llmData, { maxNodes, title })
        : noteGraphToArchify(graphData, { maxNodes, title }),
    [mode, graphData, llmData, maxNodes, title],
  );

  if (!mapped.ir) {
    return (
      <div style={{ padding: 24, textAlign: "center" }}>
        <Empty image={Empty.PRESENTED_IMAGE_SIMPLE} description="暂无可展示的框图数据" />
      </div>
    );
  }

  return (
    <div
      style={{
        width: "100%",
        height: "100%",
        display: "flex",
        flexDirection: "column",
        minHeight: 0,
      }}
    >
      {mapped.shownNodes < mapped.totalNodes && (
        <div
          style={{
            fontSize: 12,
            opacity: 0.7,
            marginBottom: 8,
            padding: "0 4px",
            flexShrink: 0,
          }}
        >
          框图按连接度显示前 {mapped.shownNodes} / {mapped.totalNodes} 个节点；完整拓扑请切回「图谱」模式。
        </div>
      )}
      <ArchifySvg
        ir={mapped.ir}
        onNodeClick={onNodeClick}
        interactive={interactive}
        selectedNodeId={selectedNodeId}
        focusRequest={focusRequest}
      />
    </div>
  );
}
