import { type CSSProperties, type ReactNode } from "react";
import { Card, type CardProps } from "antd";
import { GripVertical } from "lucide-react";
import { HideableCard } from "./HideableCard";
import type { HomeWidgetKey } from "@/store/homeWidgets";

/**
 * 首页 widget id → 隐私设置里的卡片 key。
 * 未列出的 widget（随手记 / 写作活力）不参与遮盖。
 */
const BLUR_KEY_BY_WIDGET: Record<string, HomeWidgetKey> = {
  todo: "todo",
  recent: "recentNotes",
  pinned: "pinned",
  ai: "askAi",
  "daily-tasks": "dailyTasks",
};

export interface HomeWidgetProps {
  id: string;
  title: ReactNode;
  icon?: ReactNode;
  /** 卡片外层 className（用于首页样式定制） */
  className?: string;
  /** 卡片 body 样式覆盖（默认由 antd Card 决定） */
  bodyStyle?: CSSProperties;
  /** 拖拽手柄 props（由 dnd-kit useSortable 注入） */
  dragHandleProps?: Record<string, unknown>;
  /** antd Card 底部额外元素 */
  extra?: ReactNode;
  children: ReactNode;
}

/**
 * 首页可拖拽排序的 Widget 容器（宽高由外层网格缩放手柄调整）。
 */
export function HomeWidget({
  id,
  title,
  icon,
  className,
  bodyStyle,
  dragHandleProps,
  extra,
  children,
}: HomeWidgetProps) {
  const blurKey = BLUR_KEY_BY_WIDGET[id];

  const cardProps: CardProps = {
    size: "small",
    className,
    style: { height: "100%", display: "flex", flexDirection: "column" },
    styles: {
      body: {
        flex: 1,
        minHeight: 0,
        overflow: "hidden",
        ...bodyStyle,
      },
    },
    title: (
      <div
        className="flex items-center gap-2 cursor-grab active:cursor-grabbing select-none flex-1 min-w-0"
        {...dragHandleProps}
      >
        <GripVertical size={14} className="text-gray-400 shrink-0" />
        {icon}
        <span style={{ fontSize: 13, fontWeight: 600, userSelect: "none", minWidth: 0, flex: 1 }}>
          {title}
        </span>
      </div>
    ),
    extra: (
        <div className="flex items-center gap-2">
          {extra}
        </div>
    ),
  };

  // 参与隐私遮盖的卡片走 HideableCard（右上角多一个眼睛按钮）；
  // 其余卡片保持原来的普通 Card。
  return blurKey ? (
    <HideableCard widgetKey={blurKey} {...cardProps}>
      {children}
    </HideableCard>
  ) : (
    <Card {...cardProps}>{children}</Card>
  );
}
