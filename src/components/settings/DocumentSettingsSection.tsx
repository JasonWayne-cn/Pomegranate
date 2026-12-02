import { useEffect, useState } from "react";
import { Card, Switch, Typography, message } from "antd";
import { FileText } from "lucide-react";
import { moduleConfigApi } from "@/lib/api";

const { Text } = Typography;

/** 配置键：导入文档时是否把原文件复制到应用数据目录 */
export const IMPORT_COPY_SOURCE_KEY = "import_copy_source_file";

interface Props {
  compact?: boolean;
}

/**
 * 文档设置：导入行为。
 *
 * 默认不复制原文件 —— PDF / Word / Excel 导入后只保留抽取出的正文，
 * 避免同一份文件同时存在于原位置和应用数据目录（挂载场景尤其明显）。
 */
export function DocumentSettingsSection({ compact }: Props) {
  const [copySource, setCopySource] = useState(false);
  const [loaded, setLoaded] = useState(false);
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    moduleConfigApi
      .getMany([IMPORT_COPY_SOURCE_KEY])
      .then((map) => {
        const raw = map[IMPORT_COPY_SOURCE_KEY];
        setCopySource(raw === "1" || raw === "true");
      })
      .catch(() => setCopySource(false))
      .finally(() => setLoaded(true));
  }, []);

  async function handleChange(next: boolean) {
    setCopySource(next);
    setSaving(true);
    try {
      await moduleConfigApi.setMany([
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
    </Card>
  );
}

export default DocumentSettingsSection;
