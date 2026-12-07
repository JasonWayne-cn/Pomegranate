import { Form, Switch } from "antd";

interface Props {
  counts?: Record<string, number>;
}

/** 外部目录同步文件类型开关（嵌套在 Form 的 syncTypes 字段下） */
export function SyncTypeFields({ counts }: Props) {
  const rows = [
    { key: "text", label: "Markdown / 纯文本" },
    { key: "pdf", label: "PDF" },
    { key: "epub", label: "EPUB 电子书" },
    { key: "word", label: "Word" },
    { key: "slide", label: "PowerPoint" },
    { key: "sheet", label: "Excel / CSV" },
    { key: "ocr", label: "扫描件 OCR（较慢）" },
  ];

  return (
    <div className="grid grid-cols-3 gap-x-4 gap-y-3">
      {rows.map((row) => (
        <div key={row.key} className="flex items-start gap-2">
          <Form.Item
            name={["syncTypes", row.key]}
            valuePropName="checked"
            noStyle
          >
            <Switch size="small" />
          </Form.Item>
          <div className="min-w-0 text-sm leading-5">
            <div>{row.label}</div>
            {counts && row.key !== "ocr" && (
              <div className="text-xs opacity-60">
                已索引 {counts[row.key] ?? 0} 个
              </div>
            )}
          </div>
        </div>
      ))}
    </div>
  );
}

export default SyncTypeFields;
