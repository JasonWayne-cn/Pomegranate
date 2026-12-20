/**
 * 按 Archify 建议图型选择对应图标（生成按钮等场景使用）。
 * 未知/空类型回退到 Network（Archify 框图图标）。
 */
import {
  ArrowLeftRight,
  ArrowRightLeft,
  Boxes,
  Clock,
  Database,
  ListTree,
  Network,
  Repeat,
  Timer,
  Workflow,
} from "lucide-react";

export function ArchifyTypeIcon({
  type,
  size = 14,
}: {
  type?: string | null;
  size?: number;
}) {
  switch (type) {
    case "workflow":
      return <Workflow size={size} />;
    case "sequence":
      return <ArrowLeftRight size={size} />;
    case "lifecycle":
      return <Repeat size={size} />;
    case "erd":
      return <Database size={size} />;
    case "dataflow":
      return <ArrowRightLeft size={size} />;
    case "tree":
      return <ListTree size={size} />;
    case "class":
      return <Boxes size={size} />;
    case "timeline":
      return <Clock size={size} />;
    case "waterfall":
      return <Timer size={size} />;
    case "architecture":
    default:
      return <Network size={size} />;
  }
}
