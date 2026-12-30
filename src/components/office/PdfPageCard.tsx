import { useEffect, useMemo, useRef, useState, type CSSProperties } from "react";
import type { PdfPageMeta } from "@/lib/api/pptxSpike";
import {
  charHighlightState,
  findPdfMatches,
} from "@/lib/office/pdfSearch";

type PdfPageView = PdfPageMeta & {
  /** 二进制传输后的 Blob URL */
  png_url?: string;
  /** 旧 base64 链路兼容字段 */
  png_base64?: string;
};

interface Props {
  page: PdfPageView;
  /** 搜索关键词（在所有已加载页文本层中高亮） */
  query?: string;
  /** 当前命中在本页内的序号（仅当本页是当前命中页时传入） */
  activeOrdinal?: number | null;
}

/**
 * 单页 PDF：位图 + 透明文本层 + 视口懒挂载。
 *
 * - 远离视口的页面只渲染等高占位，不创建 img / 文本层 span
 * - 文本层按 PDF 点坐标等比铺在图片上，字符透明、可选中复制
 * - 搜索命中用背景色高亮；当前命中页强制渲染文本层保证能滚动定位
 */
export function PdfPageCard({ page, query, activeOrdinal }: Props) {
  const cardRef = useRef<HTMLDivElement | null>(null);
  const wrapRef = useRef<HTMLDivElement | null>(null);
  const [near, setNear] = useState(false);
  const [renderWidth, setRenderWidth] = useState(0);

  const forceRender = activeOrdinal != null;
  const render = near || forceRender;

  useEffect(() => {
    const el = cardRef.current;
    if (!el) return;
    if (typeof IntersectionObserver === "undefined") {
      setNear(true);
      return;
    }
    const observer = new IntersectionObserver(
      (entries) => {
        for (const entry of entries) {
          setNear(entry.isIntersecting);
        }
      },
      { root: null, rootMargin: "800px 0px" },
    );
    observer.observe(el);
    return () => observer.disconnect();
  }, []);

  useEffect(() => {
    if (!render) return;
    const el = wrapRef.current;
    if (!el) return;
    const update = () => setRenderWidth(el.clientWidth);
    update();
    const observer = new ResizeObserver(update);
    observer.observe(el);
    return () => observer.disconnect();
  }, [render]);

  const scale =
    renderWidth > 0 && page.page_width && page.page_width > 0
      ? renderWidth / page.page_width
      : 0;

  const chars = useMemo(() => page.chars ?? [], [page.chars]);
  const pageHits = useMemo(
    () =>
      render && query && query.trim() ? findPdfMatches([page], query) : [],
    [page, query, render],
  );
  const activeHit =
    activeOrdinal != null ? (pageHits[activeOrdinal] ?? null) : null;

  const imgSrc =
    page.png_url ??
    (page.png_base64 ? `data:image/png;base64,${page.png_base64}` : "");
  const aspect =
    page.page_width && page.page_height
      ? `${page.page_width} / ${page.page_height}`
      : "1 / 1.414";

  return (
    <div
      ref={cardRef}
      data-pdf-page={page.page}
      className="rounded bg-white p-2 shadow-sm"
    >
      {render ? (
        <div ref={wrapRef} className="relative overflow-hidden rounded border">
          <img
            src={imgSrc}
            alt={`第 ${page.page} 页`}
            className="block w-full select-none"
            draggable={false}
          />
          {scale > 0 && chars.length > 0 && (
            <div
              className="pdf-text-layer absolute inset-0 overflow-hidden"
              style={{ pointerEvents: "none" }}
              aria-label={`第 ${page.page} 页文本层`}
            >
              {chars.map((ch, index) => {
                const state = charHighlightState(index, pageHits, activeHit);
                const style: CSSProperties = {
                  position: "absolute",
                  left: ch.x * scale,
                  top: ch.y * scale,
                  width: Math.max(1, ch.w * scale),
                  height: Math.max(1, ch.h * scale),
                  fontSize: Math.max(4, ch.h * scale * 0.86),
                  lineHeight: `${Math.max(1, ch.h * scale)}px`,
                  color: "transparent",
                  whiteSpace: "pre",
                  overflow: "visible",
                  pointerEvents: "auto",
                  userSelect: "text",
                  backgroundColor:
                    state === "active"
                      ? "rgba(56, 132, 255, 0.45)"
                      : state === "hit"
                        ? "rgba(255, 214, 10, 0.55)"
                        : undefined,
                };
                return (
                  <span
                    key={index}
                    data-pdf-hit={state === "active" ? "active" : undefined}
                    style={style}
                  >
                    {ch.c}
                  </span>
                );
              })}
            </div>
          )}
        </div>
      ) : (
        <div
          className="w-full rounded border bg-gray-50"
          style={{ aspectRatio: aspect }}
        />
      )}
      <div className="pt-1 text-center text-[11px] text-gray-500">
        第 {page.page} 页
      </div>
    </div>
  );
}
