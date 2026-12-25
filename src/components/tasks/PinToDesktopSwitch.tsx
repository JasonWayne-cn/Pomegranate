import { useCallback, useEffect, useState } from "react";
import { App as AntdApp, Switch } from "antd";

import { taskWidgetApi } from "@/lib/api";
import type { TaskWidget, TaskWidgetPage } from "@/types";

interface Props {
  /** 首次贴到桌面时用的整页状态 */
  pageState: TaskWidgetPage;
  /**
   * 判断某张便签是否属于本开关控制的「那张待办页」。
   * 应忽略视图模式等易变字段（用户在桌面窗里切视图后仍是同一张），用于复用最近设置。
   */
  belongs: (w: TaskWidget) => boolean;
  /** 开关文案，默认「贴桌面」 */
  label?: string;
  /** 悬停说明 */
  title?: string;
}

/**
 * 「贴桌面」开关：点击选中把待办页贴到桌面，再次点击关闭。
 * 与 PinToDesktopButton（下拉选列表/颜色）不同，这里只负责「当前待办页」这一张，
 * 后端 find_same 保证同一页不会重复创建。
 */
export function PinToDesktopSwitch({
  pageState,
  belongs,
  label = "贴桌面",
  title = "把待办页贴到桌面常驻，再次点击关闭",
}: Props) {
  const { message } = AntdApp.useApp();
  const [pinned, setPinned] = useState(false);
  const [widgetId, setWidgetId] = useState<number | null>(null);
  const [busy, setBusy] = useState(false);

  const refresh = useCallback(async () => {
    try {
      const list = await taskWidgetApi.list();
      const hit = list.find((w) => w.visible && belongs(w)) ?? null;
      setWidgetId(hit?.id ?? null);
      setPinned(!!hit);
    } catch {
      // 查询失败保持现状
    }
  }, [belongs]);

  useEffect(() => {
    void refresh();
    // 主窗口重新获得焦点时同步：用户在桌面窗点了 ✕ 后开关能反映真实状态
    window.addEventListener("focus", refresh);
    return () => window.removeEventListener("focus", refresh);
  }, [refresh]);

  async function toggle(checked: boolean) {
    if (busy) return;
    setBusy(true);
    try {
      if (checked) {
        // 记住最近设置：之前贴过（即使已关闭）就沿用它的页面状态
        const list = await taskWidgetApi.list();
        const prev = list.find(belongs) ?? null;
        const w = await taskWidgetApi.create(
          "page",
          null,
          undefined,
          prev?.page ?? pageState,
        );
        setWidgetId(w.id);
        setPinned(true);
        message.success("已把待办页贴到桌面");
      } else {
        if (widgetId != null) {
          await taskWidgetApi.close(widgetId);
        }
        setWidgetId(null);
        setPinned(false);
      }
    } catch (e) {
      message.error(checked ? `贴到桌面失败：${e}` : `关闭桌面待办窗失败：${e}`);
      void refresh();
    } finally {
      setBusy(false);
    }
  }

  return (
    <span className="flex items-center gap-1.5" title={title}>
      <Switch size="small" checked={pinned} loading={busy} onChange={toggle} />
      <span style={{ fontSize: 12 }}>{label}</span>
    </span>
  );
}
