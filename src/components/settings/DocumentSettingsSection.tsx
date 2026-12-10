import { useEffect, useMemo, useState } from "react";
import { Button, Card, Input, Select, Switch, Typography, message } from "antd";
import { FileText, FolderInput } from "lucide-react";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { folderApi, moduleConfigApi } from "@/lib/api";
import type { Folder } from "@/types";

const { Text } = Typography;

/** 配置键：导入文档时是否把原文件复制到应用数据目录 */
export const IMPORT_COPY_SOURCE_KEY = "import_copy_source_file";

/** 文件夹自动导入的 4 个配置键（对应 services::folder_watch） */
const WATCH_ENABLED_KEY = "folder_watch_enabled";
const WATCH_DIR_KEY = "folder_watch_dir";
const WATCH_TARGET_KEY = "folder_watch_target_folder_id";
const WATCH_DELETE_SOURCE_KEY = "folder_watch_delete_source";

interface Props {
  compact?: boolean;
}

/** 文件夹树 → 带层级缩进的下拉选项 */
function flattenFolders(
  folders: Folder[],
  depth = 0,
): { value: number; label: string }[] {
  const out: { value: number; label: string }[] = [];
  for (const f of folders) {
    out.push({ value: f.id, label: `${"　".repeat(depth)}${f.name}` });
    if (f.children?.length) out.push(...flattenFolders(f.children, depth + 1));
  }
  return out;
}

/**
 * 文档设置：导入行为。
 *
 * 1. 导入 PDF / Word / Excel 时是否复制原文件
 * 2. 文件夹自动导入：盯住一个目录，新落地的 .md 自动进库（services::folder_watch）
 */
export function DocumentSettingsSection({ compact }: Props) {
  const [copySource, setCopySource] = useState(false);
  const [loaded, setLoaded] = useState(false);
  const [saving, setSaving] = useState(false);

  // 文件夹自动导入
  const [watchEnabled, setWatchEnabled] = useState(false);
  const [watchDir, setWatchDir] = useState("");
  const [watchTarget, setWatchTarget] = useState<number | null>(null);
  const [watchDeleteSource, setWatchDeleteSource] = useState(false);
  const [watchLoaded, setWatchLoaded] = useState(false);
  const [folders, setFolders] = useState<Folder[]>([]);

  useEffect(() => {
    moduleConfigApi
      .getMany([
        IMPORT_COPY_SOURCE_KEY,
        WATCH_ENABLED_KEY,
        WATCH_DIR_KEY,
        WATCH_TARGET_KEY,
        WATCH_DELETE_SOURCE_KEY,
      ])
      .then((map) => {
        const raw = map[IMPORT_COPY_SOURCE_KEY];
        setCopySource(raw === "1" || raw === "true");
        setWatchEnabled(map[WATCH_ENABLED_KEY] === "1");
        setWatchDir(map[WATCH_DIR_KEY] ?? "");
        const target = Number(map[WATCH_TARGET_KEY] ?? "");
        setWatchTarget(Number.isFinite(target) && target > 0 ? target : null);
        setWatchDeleteSource(map[WATCH_DELETE_SOURCE_KEY] === "1");
      })
      .catch(() => setCopySource(false))
      .finally(() => {
        setLoaded(true);
        setWatchLoaded(true);
      });
    folderApi
      .list()
      .then(setFolders)
      .catch(() => {
        /* 分类拉取失败不影响其它设置 */
      });
  }, []);

  async function setKeys(entries: { key: string; value: string }[]) {
    await moduleConfigApi.setMany(entries);
  }

  async function handleChange(next: boolean) {
    setCopySource(next);
    setSaving(true);
    try {
      await setKeys([
        { key: IMPORT_COPY_SOURCE_KEY, value: next ? "true" : "false" },
      ]);
      message.success(next ? "已开启：导入时复制原文件" : "已关闭：导入时不复制原文件");
    } catch (e) {
      setCopySource(!next);
      message.error(`保存失败: ${e}`);
    } finally {
      setSaving(false);
    }
  }

  /** 保存单个监听配置；失败回滚 UI */
  async function saveWatch(key: string, value: string, revert: () => void) {
    try {
      await setKeys([{ key, value }]);
    } catch (e) {
      revert();
      message.error(`保存失败: ${e}`);
    }
  }

  async function pickWatchDir() {
    try {
      const picked = await openDialog({
        directory: true,
        title: "选择要自动导入的文件夹",
      });
      if (typeof picked !== "string") return;
      setWatchDir(picked);
      await saveWatch(WATCH_DIR_KEY, picked, () => setWatchDir(""));
    } catch (e) {
      message.error(`选择目录失败: ${e}`);
    }
  }

  const folderOptions = useMemo(() => flattenFolders(folders), [folders]);

  return (
    <Card
      id="settings-document"
      size={compact ? "small" : "default"}
      styles={compact ? { body: { padding: 12 } } : undefined}
      title={
        <span className="flex items-center gap-2">
          <FileText size={16} />
          文档
        </span>
      }
    >
      <div className="flex items-center justify-between py-1">
        <div style={{ paddingRight: 16 }}>
          <div>导入文档时复制原文件到本地存储</div>
          <Text type="secondary" style={{ fontSize: 12 }}>
            关闭（默认）：PDF / Word / Excel 只保留抽取出的正文，不再把原文件复制到
            应用数据目录，节省一份磁盘占用；PDF 文档将无法内嵌预览原文件。
            开启：原文件会复制到应用数据目录，便于「打开原文件」和 PDF 内嵌预览。
          </Text>
        </div>
        <Switch
          checked={copySource}
          loading={saving || !loaded}
          onChange={(v) => void handleChange(v)}
        />
      </div>

      {/* 文件夹自动导入：盯住一个目录，新落地的 .md 自动进库 */}
      <div
        className="mt-4 pt-3"
        style={{ borderTop: "1px solid var(--ant-color-border-secondary, #f0f0f0)" }}
      >
        <div className="flex items-center justify-between">
          <div style={{ paddingRight: 16 }}>
            <div className="flex items-center gap-2">
              <FolderInput size={14} />
              文件夹自动导入
            </div>
            <Text type="secondary" style={{ fontSize: 12 }}>
              盯住一个目录，新出现的 .md / .markdown / .txt 自动进库，不用每次手动扫描。
              浏览器剪藏插件把网页存成 Markdown 落到这里就能直接入库；已导入的文件被外部
              改动后会自动同步到原文档。只扫描该目录一层，不递归。
            </Text>
          </div>
          <Switch
            checked={watchEnabled}
            loading={!watchLoaded}
            onChange={(next) => {
              setWatchEnabled(next);
              void saveWatch(
                WATCH_ENABLED_KEY,
                next ? "1" : "0",
                () => setWatchEnabled(!next),
              );
            }}
          />
        </div>

        {watchEnabled && (
          <div
            className="mt-3 pl-3"
            style={{ borderLeft: "2px solid var(--ant-color-border-secondary, #f0f0f0)" }}
          >
            <div className="flex items-center gap-2 py-1 flex-wrap">
              <span className="text-xs shrink-0" style={{ color: "#8c8c8c" }}>
                监听目录
              </span>
              <Input
                size="small"
                readOnly
                value={watchDir}
                placeholder="未选择（点右侧按钮选一个文件夹）"
                style={{ flex: 1, minWidth: 220 }}
              />
              <Button size="small" onClick={() => void pickWatchDir()}>
                选择目录
              </Button>
              {watchDir && (
                <Button
                  size="small"
                  type="text"
                  danger
                  onClick={() => {
                    setWatchDir("");
                    void saveWatch(WATCH_DIR_KEY, "", () => {});
                  }}
                >
                  清空
                </Button>
              )}
            </div>

            <div className="flex items-center gap-2 py-1 flex-wrap">
              <span className="text-xs shrink-0" style={{ color: "#8c8c8c" }}>
                导入到
              </span>
              <Select
                size="small"
                placeholder="未分类"
                allowClear
                style={{ width: 220 }}
                value={watchTarget ?? undefined}
                onChange={(v: number | undefined) => {
                  setWatchTarget(v ?? null);
                  void saveWatch(
                    WATCH_TARGET_KEY,
                    v == null ? "" : String(v),
                    () => {},
                  );
                }}
                options={folderOptions}
              />
            </div>

            <div className="flex items-center justify-between py-1">
              <div style={{ paddingRight: 16 }}>
                <div style={{ fontSize: 13 }}>导入后删除源文件</div>
                <Text type="secondary" style={{ fontSize: 12 }}>
                  开启后目录会保持干净（剪藏插件当「收件箱」用）；关闭则保留源文件，
                  之后改动它还能继续同步回文档。
                </Text>
              </div>
              <Switch
                checked={watchDeleteSource}
                onChange={(next) => {
                  setWatchDeleteSource(next);
                  void saveWatch(
                    WATCH_DELETE_SOURCE_KEY,
                    next ? "1" : "0",
                    () => setWatchDeleteSource(!next),
                  );
                }}
              />
            </div>
          </div>
        )}
      </div>
    </Card>
  );
}

export default DocumentSettingsSection;
