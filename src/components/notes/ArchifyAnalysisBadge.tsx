/**
 * 文档列表徽标：是否有 archify 图 + Archify 适用性（推荐 / 可选）。
 *
 * - 「有 archify 图」优先使用列表已返回的 content 即时检测（不依赖先分析）
 * - 适用性来自持久化分析状态（status）；not_suitable / not_applicable 不显示 Tag
 * - 长信息（建议图型、理由、时间、过期）放 Tooltip
 */
import type { ReactNode } from "react";
import { Tag, Tooltip } from "antd";
import type { ArchifyAnalysisStatus } from "@/types";
import {
  ARCHIFY_SUPPORTED_DIAGRAM_TYPES,
  archifyDiagramLabel,
  detectArchifyBlocks,
} from "@/lib/archifyAnalysis";

const TAG_STYLE = {
  fontSize: 10,
  lineHeight: "14px",
  padding: "0 3px",
  margin: 0,
} as const;

export function ArchifyAnalysisBadge({
  status,
  content,
}: {
  status?: ArchifyAnalysisStatus;
  /** 列表已有正文，用于即时检测 archify 代码块 */
  content?: string;
}) {
  const liveBlocks = content ? detectArchifyBlocks(content) : 0;
  const statusBlocks = status?.has_archify ? status.archify_block_count : 0;
  const blockCount = Math.max(liveBlocks, statusBlocks);
  const hasArchify = blockCount > 0;
  const stale = Boolean(status?.is_stale);

  const archifyTag = hasArchify ? (
    <Tooltip
      title={
        stale
          ? `已包含 ${blockCount} 个 archify 代码块；正文或分析引擎已更新，建议重新分析`
          : `已包含 ${blockCount} 个 archify 代码块`
      }
    >
      <Tag color={stale ? "gold" : "green"} style={TAG_STYLE}>
        {stale ? "Archify·旧" : blockCount > 1 ? `Archify 图×${blockCount}` : "Archify 图"}
      </Tag>
    </Tooltip>
  ) : null;

  let suitabilityTag: ReactNode = null;
  if (status && (status.suitability === "recommended" || status.suitability === "maybe")) {
    const recommended = status.suitability === "recommended";
    const firstType = status.suggested_types?.[0]?.diagram_type;
    const label = firstType ? archifyDiagramLabel(firstType) : "";
    const tip = (
      <div style={{ fontSize: 12, lineHeight: 1.6 }}>
        {status.suggested_types.length > 0 && (
          <div>
            建议图型：
            {status.suggested_types
              .map(
                (t) =>
                  `${archifyDiagramLabel(t.diagram_type)}（${t.score} 分，${
                    ARCHIFY_SUPPORTED_DIAGRAM_TYPES.has(t.diagram_type)
                      ? "已支持渲染"
                      : "待接入渲染"
                  }）`,
              )
              .join("、")}
          </div>
        )}
        {status.reasons.length > 0 && <div>依据：{status.reasons.join("；")}</div>}
        {stale && <div>正文或引擎版本已变化，建议重新分析</div>}
        <div>
          分析时间：{status.analyzed_at}（{status.engine_version}）
        </div>
      </div>
    );
    suitabilityTag = (
      <Tooltip title={tip}>
        <Tag color={recommended ? "blue" : "gold"} style={TAG_STYLE}>
          {recommended ? "可做图" : "可试"}
          {label ? `·${label}` : ""}
        </Tag>
      </Tooltip>
    );
  }

  if (!archifyTag && !suitabilityTag) return null;
  return (
    <span className="inline-flex items-center gap-1">
      {archifyTag}
      {suitabilityTag}
    </span>
  );
}
