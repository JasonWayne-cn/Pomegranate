import { theme as antdTheme } from "antd";
import { Pin } from "lucide-react";
import type { TaskWidgetEdgeSide } from "@/types";

interface Props {
  /** 当前选中的边；null 表示关闭贴边自动隐藏 */
  value: TaskWidgetEdgeSide | null;
  /** 选中某条边；点击当前已选中的边传 null（取消） */
  onChange: (side: TaskWidgetEdgeSide | null) => void;
  /** 是否固定在桌面（层级 = 贴桌面） */
  pinned?: boolean;
  /** 点击中心钉子切换固定到桌面；不传时中心显示提示文字 */
  onTogglePinned?: (pinned: boolean) => void;
  /** 固定到桌面时停用四边选择（固定桌面与贴边隐藏互斥） */
  edgesDisabled?: boolean;
}

const SIDES: { side: TaskWidgetEdgeSide; label: string; style: React.CSSProperties }[] = [
  { side: "top", label: "上", style: { top: 0, left: 18, right: 18, height: 16 } },
  { side: "bottom", label: "下", style: { bottom: 0, left: 18, right: 18, height: 16 } },
  { side: "left", label: "左", style: { left: 0, top: 16, bottom: 16, width: 18 } },
  { side: "right", label: "右", style: { right: 0, top: 16, bottom: 16, width: 18 } },
];

/**
 * 贴边自动隐藏的四边选择器：一个矩形，上 / 下 / 左 / 右各一条可点边。
 * 选中的边高亮；再次点击已选中的边取消。选择后 Rust 侧会把窗口贴到该边并自动隐藏。
 */
export function EdgeDockPicker({
  value,
  onChange,
  pinned = false,
  onTogglePinned,
  edgesDisabled = false,
}: Props) {
  const { token } = antdTheme.useToken();
  return (
    <div
      role="group"
      aria-label="选择贴边方向"
      style={{
        position: "relative",
        width: 200,
        height: 84,
        margin: "2px auto 0",
        borderRadius: 6,
        border: `1px solid ${token.colorBorderSecondary}`,
        background: token.colorFillQuaternary,
      }}
    >
      {SIDES.map(({ side, label, style }) => {
        const active = !edgesDisabled && value === side;
        return (
          <button
            key={side}
            type="button"
            disabled={edgesDisabled}
            aria-label={`贴靠${label}边`}
            aria-pressed={active}
            title={
              edgesDisabled
                ? "固定在桌面时不贴边隐藏（先点击中心钉子取消固定）"
                : active
                  ? `已选择贴靠${label}边（点击取消）`
                  : `贴靠${label}边并自动隐藏`
            }
            onClick={() => onChange(active ? null : side)}
            style={{
              position: "absolute",
              ...style,
              display: "flex",
              alignItems: "center",
              justifyContent: "center",
              padding: 0,
              border: "none",
              borderRadius: 3,
              cursor: edgesDisabled ? "not-allowed" : "pointer",
              opacity: edgesDisabled ? 0.35 : 1,
              fontSize: 11,
              lineHeight: 1,
              background: active ? token.colorPrimary : "transparent",
              color: active ? "#fff" : token.colorTextTertiary,
              fontWeight: active ? 600 : 400,
              transition: "background 120ms",
            }}
          >
            {label}
          </button>
        );
      })}
      {onTogglePinned ? (
        <button
          type="button"
          aria-label={pinned ? "取消固定在桌面" : "固定在桌面"}
          aria-pressed={pinned}
          title={
            pinned
              ? "已固定在桌面（始终在普通窗口下方，点击取消）"
              : "固定在桌面（始终在普通窗口下方）"
          }
          onClick={() => onTogglePinned(!pinned)}
          style={{
            position: "absolute",
            inset: 16,
            display: "flex",
            alignItems: "center",
            justifyContent: "center",
            border: "none",
            borderRadius: 999,
            cursor: "pointer",
            // 中心底色保持不变；选中时只让钉子本身变紫色加重
            background: "transparent",
            color: pinned ? token.colorPrimary : token.colorTextTertiary,
            padding: 0,
          }}
        >
          <Pin
            size={14}
            strokeWidth={pinned ? 2.8 : 2}
            fill={pinned ? "currentColor" : "none"}
            style={{
              // 未固定时水平放置（横躺），固定后竖直钉住并高亮
              transform: pinned ? "rotate(0deg)" : "rotate(90deg)",
              transition: "transform 120ms",
              filter: pinned ? "drop-shadow(0 0 1px currentColor)" : "none",
            }}
          />
        </button>
      ) : (
        <span
          style={{
            position: "absolute",
            inset: 16,
            display: "flex",
            alignItems: "center",
            justifyContent: "center",
            fontSize: 11,
            color: token.colorTextQuaternary,
            pointerEvents: "none",
          }}
        >
          {value ? "已贴边" : "点击选择边"}
        </span>
      )}
    </div>
  );
}
