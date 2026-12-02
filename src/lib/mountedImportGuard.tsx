import { Button, List, Modal, Space, Typography } from "antd";
import type { NavigateFunction } from "react-router-dom";
import { mountApi } from "@/lib/api";
import type { MountedDuplicate } from "@/types";

const { Text } = Typography;

/** Office 工作台可直接打开的扩展名；其余回退到影子文档查看索引文本 */
const OFFICE_EXTS = new Set([
  "pptx",
  "pptm",
  "docx",
  "docm",
  "xlsx",
  "xlsm",
  "pdf",
]);

function fileExt(path: string): string {
  return path.split(/[\\/]/).pop()?.split(".").pop()?.toLowerCase() ?? "";
}

function baseName(path: string): string {
  return path.split(/[\\/]/).pop() || path;
}

/** 跳转到已挂载文件：能进 Office 工作台就打开原文件，否则看影子文档 */
export function openDuplicateTarget(
  dup: MountedDuplicate,
  navigate?: NavigateFunction,
): void {
  const ext = fileExt(dup.absPath || dup.relPath);
  const target =
    dup.typeCategory !== "text" && OFFICE_EXTS.has(ext)
      ? `/office?path=${encodeURIComponent(dup.absPath)}&readonly=${dup.readOnly ? 1 : 0}`
      : `/notes/${dup.noteId}`;
  if (navigate) navigate(target);
  else window.location.hash = `#${target}`;
}

/**
 * 导入前重复预检。
 *
 * 返回 true 表示可以继续导入（没有重复，或用户选择「仍然导入」）；
 * 返回 false 表示用户取消。预检本身失败时放行，不阻塞正常导入。
 */
export async function confirmMountedDuplicates(
  paths: string[],
  navigate?: NavigateFunction,
): Promise<boolean> {
  if (paths.length === 0) return true;

  let duplicates: MountedDuplicate[];
  try {
    duplicates = await mountApi.findDuplicates(paths);
  } catch (e) {
    // 预检失败不该挡住导入
    console.warn("挂载重复预检失败，继续导入:", e);
    return true;
  }
  if (duplicates.length === 0) return true;

  return new Promise<boolean>((resolve) => {
    Modal.confirm({
      title: `有 ${duplicates.length} 个文件已在挂载目录中`,
      width: 580,
      icon: null,
      content: (
        <div>
          <Text type="secondary" style={{ fontSize: 12 }}>
            这些文件已经被外部挂载索引。再次导入会多出一篇文档，并在搜索 / RAG
            里产生重复内容。建议直接打开原文件；确实需要可编辑副本时再继续导入。
          </Text>
          <List
            size="small"
            style={{ marginTop: 8, maxHeight: 280, overflow: "auto" }}
            dataSource={duplicates}
            renderItem={(dup) => (
              <List.Item
                style={{ padding: "6px 0" }}
                actions={[
                  <Button
                    key="open"
                    type="link"
                    size="small"
                    onClick={() => openDuplicateTarget(dup, navigate)}
                  >
                    打开原文件
                  </Button>,
                ]}
              >
                <div className="min-w-0">
                  <Text ellipsis style={{ fontSize: 13 }}>
                    {baseName(dup.inputPath)}
                  </Text>
                  <div>
                    <Text type="secondary" style={{ fontSize: 11 }}>
                      挂载「{dup.mountName}」 · {dup.relPath}
                    </Text>
                  </div>
                </div>
              </List.Item>
            )}
          />
          <Space style={{ marginTop: 4 }}>
            <Text type="secondary" style={{ fontSize: 11 }}>
              选择「仍然导入」将创建一篇新的本地文档。
            </Text>
          </Space>
        </div>
      ),
      okText: "仍然导入",
      cancelText: "取消导入",
      onOk: () => resolve(true),
      onCancel: () => resolve(false),
    });
  });
}
