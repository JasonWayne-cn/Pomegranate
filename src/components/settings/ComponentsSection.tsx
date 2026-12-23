import { useEffect, useState } from "react";
import {
  Button,
  Card,
  List,
  Popconfirm,
  Space,
  Tag,
  Tooltip,
  Typography,
  message,
} from "antd";
import { Download, Puzzle, RefreshCw, Trash2 } from "lucide-react";
import { componentApi } from "@/lib/api";
import type { ComponentInfo } from "@/types";

const { Text } = Typography;

function formatSize(bytes: number | null): string {
  if (!bytes || bytes <= 0) return "";
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(0)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

function StatusTag({ item }: { item: ComponentInfo }) {
  if (item.updateAvailable && item.latestVersion) {
    return <Tag color="processing">可更新 v{item.latestVersion}</Tag>;
  }
  if (!item.platformSupported && item.latestVersion === null) {
    // 未检查更新时 platformSupported 默认为 true，这里只处理明确不支持
    return <Tag color="orange">当前平台不可用</Tag>;
  }
  if (item.installed) {
    return (
      <Tag color="green">
        已安装
        {item.installedVersion ? ` v${item.installedVersion}` : ""}
      </Tag>
    );
  }
  return <Tag>未安装</Tag>;
}

interface Props {
  compact?: boolean;
  /**
   * 由扩展 / 插件系统统一管理的组件 id：这些组件复用扩展安装服务，
   * 在「扩展」列表中已有完整的管理入口，组件列表不再重复展示。
   */
  hiddenIds?: string[];
}

/**
 * 可选组件管理：OCR 引擎 / PPT 扩展 / 3D 查看器 / 白板中文字体 / 助研插件。
 *
 * 组件通过发布仓库的 components.json 获取（Gitee 主、GitHub 备），
 * 下载后校验 sha256 再安装；卸载后不会随下次启动自动装回。
 */
export function ComponentsSection({ compact, hiddenIds }: Props) {
  const [items, setItems] = useState<ComponentInfo[]>([]);
  const [loading, setLoading] = useState(false);
  const [checking, setChecking] = useState(false);
  const [busyId, setBusyId] = useState<string | null>(null);

  async function load() {
    setLoading(true);
    try {
      setItems(await componentApi.list());
    } catch (e) {
      message.error(`加载组件失败: ${e}`);
    } finally {
      setLoading(false);
    }
  }

  useEffect(() => {
    void load();
  }, []);

  async function handleCheck() {
    setChecking(true);
    const hide = message.loading("正在检查组件更新...", 0);
    try {
      setItems(await componentApi.checkUpdates());
      message.success("已获取最新组件清单");
    } catch (e) {
      message.error(`检查更新失败: ${e}`);
    } finally {
      hide();
      setChecking(false);
    }
  }

  async function handleInstall(id: string) {
    setBusyId(id);
    const hide = message.loading("正在下载并安装组件...", 0);
    try {
      setItems(await componentApi.install(id));
      message.success("组件安装完成");
    } catch (e) {
      message.error(`安装失败: ${e}`);
    } finally {
      hide();
      setBusyId(null);
    }
  }

  async function handleUninstall(id: string) {
    setBusyId(id);
    const hide = message.loading("正在卸载组件...", 0);
    try {
      setItems(await componentApi.uninstall(id));
      message.success("组件已卸载");
    } catch (e) {
      message.error(`卸载失败: ${e}`);
    } finally {
      hide();
      setBusyId(null);
    }
  }

  return (
    <Card
      id="settings-components"
      size={compact ? "small" : "default"}
      styles={compact ? { body: { padding: 12 } } : undefined}
      title={
        <span className="flex items-center gap-2">
          <Puzzle size={16} />
          可选组件
        </span>
      }
      extra={
        <Button
          size="small"
          icon={<RefreshCw size={13} />}
          loading={checking}
          onClick={() => void handleCheck()}
        >
          检查更新
        </Button>
      }
    >
      <Text type="secondary" style={{ fontSize: 12 }}>
        按需安装 OCR 引擎、PPT 扩展、3D 查看器、白板中文字体与助研插件；下载后校验完整性，卸载后不会自动装回。
      </Text>

      <List
        size="small"
        loading={loading}
        style={{ marginTop: 8 }}
        dataSource={
          hiddenIds?.length
            ? items.filter((item) => !hiddenIds.includes(item.id))
            : items
        }
        renderItem={(item) => (
          <List.Item
            style={{ padding: "8px 0" }}
            actions={[
              <Space key="actions" size={4}>
                {item.latestVersion &&
                  (!item.installed ||
                    (item.updateAvailable &&
                      item.latestVersion !== item.installedVersion)) && (
                    <Tooltip
                      title={
                        item.size
                          ? `下载 ${formatSize(item.size)}`
                          : "从发布源下载"
                      }
                    >
                      <Button
                        size="small"
                        type={item.installed ? "default" : "primary"}
                        icon={<Download size={13} />}
                        loading={busyId === item.id}
                        disabled={!item.platformSupported && !item.installed}
                        onClick={() => void handleInstall(item.id)}
                      >
                        {item.installed ? "更新" : "安装"}
                      </Button>
                    </Tooltip>
                  )}
                {item.installed && (
                  <Popconfirm
                    title={`卸载「${item.name}」？`}
                    description="卸载后可随时重新安装。"
                    okText="卸载"
                    cancelText="取消"
                    okButtonProps={{ danger: true }}
                    onConfirm={() => void handleUninstall(item.id)}
                  >
                    <Button
                      size="small"
                      danger
                      icon={<Trash2 size={13} />}
                      loading={busyId === item.id}
                    >
                      卸载
                    </Button>
                  </Popconfirm>
                )}
              </Space>,
            ]}
          >
            <div className="min-w-0">
              <div className="flex items-center gap-2">
                <Text strong>{item.name}</Text>
                <StatusTag item={item} />
                {item.size ? (
                  <Text type="secondary" style={{ fontSize: 11 }}>
                    {formatSize(item.size)}
                  </Text>
                ) : null}
              </div>
              <Text type="secondary" style={{ fontSize: 12 }}>
                {item.description}
              </Text>
            </div>
          </List.Item>
        )}
      />
    </Card>
  );
}

export default ComponentsSection;
