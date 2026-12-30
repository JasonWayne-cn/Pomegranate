import { useEffect, useState } from "react";
import { Spin, Alert } from "antd";
import { systemApi } from "@/lib/api";
import { pptxSpikeApi } from "@/lib/api/pptxSpike";
import {
  PptxWorkerClient,
  type PptxSlidePreviewData,
} from "@/lib/office/pptxWorkerClient";
import { assertSafeZipBytes } from "@/lib/office/zipGuard";

interface Props {
  /** kb-asset:// 相对路径 */
  rel: string;
}

/**
 * PowerPoint（.pptx/.pptm）附件只读预览。
 *
 * 复用 Office 工作台的 GenOffice Worker 渲染引擎：整文件解析后一次性拿到
 * 所有幻灯片的 SVG，点击附件即可查看，不进入可编辑工作台。
 */
export function PptxPreview({ rel }: Props) {
  const [slides, setSlides] = useState<PptxSlidePreviewData[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);

  useEffect(() => {
    let cancelled = false;
    const client = new PptxWorkerClient();
    setLoading(true);
    setError(null);
    setSlides([]);

    const run = async () => {
      try {
        const abs = await systemApi.resolveAssetAbsolute(rel);
        const bytes = new Uint8Array(await pptxSpikeApi.read(abs));
        assertSafeZipBytes(bytes, "演示文稿");
        const buffer = bytes.buffer.slice(
          bytes.byteOffset,
          bytes.byteOffset + bytes.byteLength,
        ) as ArrayBuffer;
        const result = await client.open("pptx", buffer, 960);
        if (cancelled) return;
        if (result.kind !== "pptx") throw new Error("解析结果不是演示文稿");
        setSlides(result.slides);
      } catch (e) {
        if (!cancelled) setError(e instanceof Error ? e.message : String(e));
      } finally {
        if (!cancelled) setLoading(false);
      }
    };
    void run();

    return () => {
      cancelled = true;
      client.terminate();
    };
  }, [rel]);

  if (loading) {
    return (
      <div
        className="flex items-center justify-center"
        style={{ height: "100%", minHeight: 240 }}
      >
        <Spin tip="正在解析演示文稿..." />
      </div>
    );
  }

  if (error) {
    return (
      <Alert
        type="error"
        showIcon
        message="演示文稿预览失败"
        description={error}
      />
    );
  }

  if (slides.length === 0) {
    return <Alert type="info" showIcon message="演示文稿没有可显示的幻灯片" />;
  }

  return (
    <div className="flex flex-col gap-4">
      {slides.map((slide) => (
        <div
          key={slide.index}
          className="rounded border p-2"
          style={{ background: "#fff" }}
        >
          <div
            className="[&>svg]:block [&>svg]:h-auto [&>svg]:w-full"
            style={{ aspectRatio: `${slide.widthPx} / ${slide.heightPx}` }}
            dangerouslySetInnerHTML={{ __html: slide.svg }}
          />
          <div className="pt-1 text-center text-[11px] text-gray-500">
            第 {slide.index + 1} 页 / 共 {slides.length} 页
          </div>
        </div>
      ))}
    </div>
  );
}
