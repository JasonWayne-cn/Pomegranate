import { useEffect, useState } from "react";
import { App as AntdApp, Image, Spin, theme as antdTheme } from "antd";
import { FileText, FolderOpen, X } from "lucide-react";
import { openPath } from "@tauri-apps/plugin-opener";
import { taskAttachmentApi } from "@/lib/api";
import { isImageAttachment } from "./TaskAttachments";
import type { TaskLinkInput } from "@/types";

interface Props {
  link: TaskLinkInput;
  /** 只读模式下不传，不显示移除按钮 */
  onRemove?: () => void;
}

/**
 * 任务「关联」里本地文件 / 目录的展示项：
 * - 图片文件：按附件缩略图样式显示，点击可放大预览
 * - 其他文件 / 目录：按附件文件条样式显示，点击用系统默认程序打开
 *
 * 图片通过后端 `load_paste_image` 读成 base64 data URL（任意绝对路径不受
 * assetProtocol scope 限制），同时沿用其扩展名/大小安全校验。
 */
export function TaskLinkFileItem({ link, onRemove }: Props) {
  const { message } = AntdApp.useApp();
  const { token } = antdTheme.useToken();
  const basename =
    link.target.split(/[\\/]/).filter(Boolean).pop() ?? link.target;
  const name = link.label || basename;
  const isImage = isImageAttachment({ file_name: basename });

  const [src, setSrc] = useState<string | null>(null);
  const [failed, setFailed] = useState(false);
  const [loading, setLoading] = useState(isImage);

  useEffect(() => {
    if (!isImage) return;
    let cancelled = false;
    setLoading(true);
    setFailed(false);
    setSrc(null);
    taskAttachmentApi
      .loadPasteImage(link.target)
      .then((img) => {
        if (cancelled) return;
        setSrc(`data:${img.mime};base64,${img.base64}`);
      })
      .catch(() => {
        if (!cancelled) setFailed(true);
      })
      .finally(() => {
        if (!cancelled) setLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [isImage, link.target]);

  const removeBtn = onRemove ? (
    <button
      type="button"
      title="移除"
      onClick={(e) => {
        e.stopPropagation();
        onRemove();
      }}
      className="absolute -top-1.5 -right-1.5 z-10 hidden h-4 w-4 items-center justify-center rounded-full border-0 bg-black/60 text-white group-hover:flex cursor-pointer"
    >
      <X size={10} />
    </button>
  ) : null;

  if (isImage && !failed) {
    return (
      <div className="group relative">
        {loading || !src ? (
          <div
            className="flex items-center justify-center rounded"
            style={{
              width: 64,
              height: 64,
              background: token.colorFillQuaternary,
            }}
          >
            <Spin size="small" />
          </div>
        ) : (
          <Image
            src={src}
            alt={name}
            width={64}
            height={64}
            className="rounded object-cover"
            styles={{ image: { objectFit: "cover", borderRadius: 4 } }}
            preview={{ mask: "查看" }}
          />
        )}
        {removeBtn}
      </div>
    );
  }

  // 非图片 / 图片加载失败：退化成附件同款文件条，点击交给系统打开
  const looksLikeDir = !/\.[^./\\]+$/.test(basename);
  return (
    <div
      className="group relative flex max-w-[220px] cursor-pointer items-center gap-1.5 rounded border border-solid px-2 text-xs"
      style={{
        height: 32,
        borderColor: token.colorBorderSecondary,
        background: token.colorFillQuaternary,
      }}
      title={`${link.target}（点击打开）`}
      onClick={async () => {
        try {
          await openPath(link.target);
        } catch (e) {
          message.error(`打开失败：${e}`);
        }
      }}
    >
      {looksLikeDir ? (
        <FolderOpen size={14} className="shrink-0 opacity-60" />
      ) : (
        <FileText size={14} className="shrink-0 opacity-60" />
      )}
      <span className="truncate" style={{ color: token.colorTextSecondary }}>
        {name}
      </span>
      {removeBtn}
    </div>
  );
}
