import { useEffect } from "react";

/**
 * 桌面便签窗口（轻量便签 / 整页待办窗）的透明度。
 * 窗口在 Rust 侧以 transparent(true) 创建，这里把 html / body 底层背景置透明。
 *
 * - fade 模式（轻量便签）：用 body opacity 整体淡入淡出；
 * - glass 模式（整页待办窗）：body 保持不透明，把 0~1（透明度，1 = 完全透出桌面）
 *   映射到玻璃底色 alpha 写入 `--kb-widget-alpha`，文字不随滑杆变淡。
 *   线性 `alpha = 1 - opacity`：0 → 1 完全不透明，1 → 0 完全透明，中间平滑过渡。
 */
export function useTaskWidgetWindowOpacity(
  opacity: number | undefined,
  mode: "fade" | "glass" = "fade",
) {
  useEffect(() => {
    const html = document.documentElement;
    const body = document.body;
    const prevHtmlBg = html.style.background;
    const prevBodyBg = body.style.background;
    const prevBodyOpacity = body.style.opacity;
    html.style.background = "transparent";
    body.style.background = "transparent";
    return () => {
      html.style.background = prevHtmlBg;
      body.style.background = prevBodyBg;
      body.style.opacity = prevBodyOpacity;
    };
  }, []);

  useEffect(() => {
    if (opacity == null) return;
    const clamped = Math.min(1, Math.max(0, opacity));
    if (mode === "fade") {
      document.body.style.opacity = String(clamped);
      return;
    }
    document.body.style.opacity = "1";
    const alpha = (1 - clamped).toFixed(3);
    const root = document.documentElement;
    const prev = root.style.getPropertyValue("--kb-widget-alpha");
    root.style.setProperty("--kb-widget-alpha", alpha);
    return () => {
      if (prev) root.style.setProperty("--kb-widget-alpha", prev);
      else root.style.removeProperty("--kb-widget-alpha");
    };
  }, [opacity, mode]);
}
