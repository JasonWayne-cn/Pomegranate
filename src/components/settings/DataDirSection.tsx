/**
 * T-013 自定义数据目录设置区
 *
 * 让用户把 db + 附件搬到自己的 D 盘 / 大磁盘，避免占 C 盘。
 *
 * 设计：
 * - 修改路径只写指针文件（`<framework_app_data_dir>/data_dir.txt`），**重启生效**
 * - 不自动迁移老数据；明确提示用户手动复制 `app.db + kb_assets/`
 * - 显示当前 / 默认 / 待生效路径 + 来源 tag（env / pointer / default）
 */
import { useEffect, useState } from "react";
import {
  Alert,
  App as AntdApp,
  Button,
  Card,
  Modal,
  Popconfirm,
  Radio,
  Space,
  Tag,
  Tooltip,
  Typography,
  theme as antdTheme,
} from "antd";
import { QuestionCircleOutlined } from "@ant-design/icons";
import {
  HardDrive,
  Database,
  FolderOpen,
  RotateCcw,
  AlertTriangle,
  Copy,
  Sparkles,
} from "lucide-react";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { dataDirApi } from "@/lib/api";
import { DataMigrationSection } from "./DataMigrationSection";
import type {
  DataDirInspect,
  DataDirSource,
  DbFileInspect,
  DbFileSource,
  ResolvedDataDir,
  ResolvedDbFile,
} from "@/types";

const { Text } = Typography;

const SOURCE_LABEL: Record<DataDirSource, { label: string; color: string }> = {
  env: { label: "环境变量", color: "purple" },
  portable: { label: "便携模式", color: "cyan" },
  pointer: { label: "自定义路径", color: "geekblue" },
  default: { label: "默认", color: "default" },
};

const DB_SOURCE_LABEL: Record<DbFileSource, { label: string; color: string }> = {
  pointer: { label: "自定义文件", color: "geekblue" },
  default: { label: "默认", color: "default" },
};

export function DataDirSection() {
  const { token } = antdTheme.useToken();
  const { message } = AntdApp.useApp();
  const [info, setInfo] = useState<ResolvedDataDir | null>(null);
  const [loading, setLoading] = useState(false);
  const [restartHint, setRestartHint] = useState<string | null>(null);
  const [pickedPath, setPickedPath] = useState<string | null>(null);
  // 自定义数据库文件（可选）：只改 app.db 文件路径，附件目录仍跟随数据目录
  const [dbInfo, setDbInfo] = useState<ResolvedDbFile | null>(null);
  const [dbPicked, setDbPicked] = useState<string | null>(null);
  const [dbInspect, setDbInspect] = useState<DbFileInspect | null>(null);
  const [inspectInfo, setInspectInfo] = useState<DataDirInspect | null>(null);
  const [migrateChoice, setMigrateChoice] = useState<
    "auto" | "manual" | "use-existing"
  >("auto");
  // 数据迁移说明作为帮助信息，默认折叠以节省空间
  const [migrationOpen, setMigrationOpen] = useState(false);

  useEffect(() => {
    void load();
  }, []);

  async function load() {
    setLoading(true);
    try {
      const [dirInfo, dbFileInfo] = await Promise.all([
        dataDirApi.getInfo(),
        dataDirApi.getDbFileInfo(),
      ]);
      setInfo(dirInfo);
      setDbInfo(dbFileInfo);
    } catch (e) {
      message.error(`读取数据目录信息失败: ${e}`);
    } finally {
      setLoading(false);
    }
  }

  async function handlePickDbFile() {
    try {
      const cur = dbInfo?.currentFile ?? dbInfo?.defaultFile;
      const defaultPath = cur ? cur.replace(/[\\/][^\\/]*$/, "") : undefined;
      const picked = await openDialog({
        multiple: false,
        title: "选择数据库文件（app.db）",
        defaultPath,
        filters: [
          { name: "SQLite 数据库", extensions: ["db", "sqlite", "sqlite3"] },
        ],
      });
      if (typeof picked !== "string") return;
      const ins = await dataDirApi.inspectDbFile(picked);
      if (!ins.exists || !ins.isFile) {
        message.error("所选文件不存在");
        return;
      }
      if (!ins.isSqlite) {
        message.error("所选文件不是有效的 SQLite 数据库（app.db）");
        return;
      }
      setDbInspect(ins);
      setDbPicked(picked);
    } catch (e) {
      message.error(`选择数据库文件失败: ${e}`);
    }
  }

  async function handleConfirmDbFile() {
    if (!dbPicked) return;
    try {
      await dataDirApi.setPendingDbFile(dbPicked);
      message.success("已写入数据库文件指针；重启后使用该数据库文件");
      setDbPicked(null);
      setDbInspect(null);
      await load();
    } catch (e) {
      message.error(String(e));
    }
  }

  async function handleClearDbFile() {
    try {
      await dataDirApi.clearPendingDbFile();
      message.success("已清除自定义数据库文件，重启后恢复默认数据库文件");
      await load();
    } catch (e) {
      message.error(String(e));
    }
  }

  async function handlePick() {
    const sel = await openDialog({
      directory: true,
      multiple: false,
      title: "选择新的数据目录",
      // 让对话框默认定位到当前数据目录的父级，方便用户在原位置附近找新目录
      defaultPath: info?.currentDir,
    });
    if (typeof sel !== "string") return;

    if (info && sel === info.currentDir) {
      message.info("和当前数据目录相同，无需修改");
      return;
    }

    // 只读探查目标目录，决定默认策略：已有库 → 默认直接使用，绝不默认覆盖
    let ins: DataDirInspect | null = null;
    try {
      ins = await dataDirApi.inspect(sel);
    } catch (e) {
      message.error(`读取目标目录失败: ${e}`);
      return;
    }
    setInspectInfo(ins);
    setPickedPath(sel);
    setMigrateChoice(ins.hasDb ? "use-existing" : "auto");
  }

  async function handleConfirmMove() {
    if (!pickedPath) return;
    try {
      if (migrateChoice === "use-existing") {
        await dataDirApi.setPending(pickedPath);
        message.success("已写入指针；重启后直接使用该目录已有的数据");
      } else if (migrateChoice === "auto") {
        await dataDirApi.setPendingWithMigration(
          pickedPath,
          inspectInfo?.hasDb ?? false,
        );
        message.success(
          "已写入指针 + 迁移 marker；关闭应用后重启，启动时会自动迁移",
        );
      } else {
        await dataDirApi.setPending(pickedPath);
        message.success(
          "已写入指针；关闭应用后请手动复制 app.db + 资产到新目录，再重启",
        );
      }
      setRestartHint(pickedPath);
      setPickedPath(null);
      await load();
    } catch (e) {
      message.error(`保存失败: ${e}`);
    }
  }

  async function handleClear() {
    try {
      await dataDirApi.clearPending();
      message.success("已清除指针，重启后回到默认数据目录");
      setRestartHint(info?.defaultDir ?? null);
      await load();
    } catch (e) {
      message.error(`清除失败: ${e}`);
    }
  }

  async function copyPath(path: string) {
    try {
      await navigator.clipboard.writeText(path);
      message.success("路径已复制到剪贴板");
    } catch (e) {
      message.error(`复制失败: ${e}`);
    }
  }

  const sourceTag = info ? SOURCE_LABEL[info.source] : null;
  const isEnvOverride = info?.source === "env";
  const isPortable = info?.source === "portable";
  // env / portable 模式下 UI 不允许改路径（改了也会被启动期覆盖）
  const lockUi = isEnvOverride || isPortable;
  const hasPending = info?.pendingDir != null;

  return (
    <Card
      size="small"
      className="mt-4"
      title={
        <span className="flex items-center gap-2">
          <HardDrive size={16} style={{ color: token.colorPrimary }} />
          数据目录（数据库 + 附件存储位置）
          <Tooltip
            title={migrationOpen ? "收起数据迁移说明" : "查看数据迁移说明"}
          >
            <Button
              type="text"
              size="small"
              aria-label="数据迁移说明"
              aria-expanded={migrationOpen}
              icon={<QuestionCircleOutlined />}
              style={{ width: 20, height: 20, padding: 0 }}
              onClick={() => setMigrationOpen((open) => !open)}
            />
          </Tooltip>
        </span>
      }
      loading={loading}
    >
      <div className="mb-3" style={{ fontSize: 12, lineHeight: 1.6 }}>
        <Text type="secondary" style={{ fontSize: 12 }}>
          把数据搬到自己选的目录（如 D 盘），避免占 C 盘 + 防重装系统丢数据。
          修改后<Text strong style={{ fontSize: 12 }}>重启生效</Text>；不自动迁移老数据，需手动复制{" "}
          <Text code style={{ fontSize: 11 }}>app.db</Text> + 资产目录到新位置。
        </Text>
      </div>

      {info && (
        <div className="space-y-2">
          {/* 当前数据目录：路径展示 + 行末尾的「选择/更换」「恢复默认」按钮组，
              环境变量覆盖时按钮被隐藏（UI 不允许在 env 模式下改路径）。 */}
          <PathRow
            label="当前数据目录"
            path={info.currentDir}
            tag={sourceTag}
            onCopy={copyPath}
            trailing={
              !lockUi && (
                <Space size={4}>
                  {info.source === "pointer" && (
                    <Popconfirm
                      title="恢复默认数据目录?"
                      description="清除指针文件，重启后回到默认 app_data 路径。本地数据不会被删除。"
                      onConfirm={handleClear}
                      okText="恢复默认"
                      cancelText="取消"
                    >
                      <Button size="small" icon={<RotateCcw size={12} />}>
                        恢复默认
                      </Button>
                    </Popconfirm>
                  )}
                  <Button
                    type="primary"
                    size="small"
                    icon={<FolderOpen size={12} />}
                    onClick={handlePick}
                  >
                    {info.source === "default" ? "选择新数据目录…" : "更换…"}
                  </Button>
                </Space>
              )
            }
          />

          {/* 默认 */}
          {info.source !== "default" && (
            <PathRow
              label="默认目录"
              path={info.defaultDir}
              dim
              onCopy={copyPath}
            />
          )}

          {/* 待生效 */}
          {hasPending && info.pendingDir !== info.currentDir && (
            <Alert
              type="warning"
              showIcon
              className="mt-1"
              message="环境变量 KB_DATA_DIR 临时覆盖了你的设置"
              description={
                <span style={{ fontSize: 12 }}>
                  指针文件里记的是{" "}
                  <Text code>{info.pendingDir}</Text>
                  ；当前进程被环境变量临时覆盖到{" "}
                  <Text code>{info.currentDir}</Text>。
                  下次启动如果环境变量没设，会回到指针文件的路径。
                </span>
              }
            />
          )}

          {/* 重启提示 */}
          {restartHint && (
            <Alert
              type="success"
              showIcon
              className="mt-2"
              message="指针已写入，下次重启使用："
              description={<Text code>{restartHint}</Text>}
            />
          )}

          {/* 操作按钮已提到 Card 标题栏右侧 extra 槽，保持与其它卡片一致；
              仅 KB_DATA_DIR 环境变量覆盖时显示状态提示（此时 extra 不渲染按钮） */}
          {isEnvOverride && (
            <div className="mt-2">
              <Text type="secondary" style={{ fontSize: 12 }}>
                提示：当前由 <Text code>KB_DATA_DIR</Text>{" "}
                环境变量驱动，UI 不允许覆盖；要修改请先 unset 该环境变量
              </Text>
            </div>
          )}
          {isPortable && (
            <Alert
              type="info"
              showIcon
              className="mt-2"
              message="便携模式已启用"
              description={
                <span style={{ fontSize: 12 }}>
                  exe 同级存在 <Text code>portable.txt</Text>{" "}
                  哨兵文件 → 数据绑死在安装目录，不再写 C 盘 AppData。
                  要更换数据位置，直接编辑该文件的内容（空 ={" "}
                  <Text code>&lt;exe同级&gt;/data/</Text>
                  ；或填绝对路径 / 相对路径），重启生效。
                </span>
              }
            />
          )}

          {/* ── 数据库文件（可选）：单独指定 app.db，附件仍用上方数据目录 ── */}
          {dbInfo && (
            <div
              style={{
                marginTop: 14,
                paddingTop: 12,
                borderTop: `1px solid ${token.colorBorderSecondary}`,
              }}
            >
              <div className="flex items-center gap-2 mb-2">
                <Database size={14} style={{ color: token.colorPrimary }} />
                <Text strong style={{ fontSize: 13 }}>
                  数据库文件（可选）
                </Text>
              </div>
              <div className="mb-2" style={{ fontSize: 12 }}>
                <Text type="secondary" style={{ fontSize: 12 }}>
                  可单独指定 <Text code style={{ fontSize: 11 }}>app.db</Text>{" "}
                  文件（放在任意磁盘），图片 / 附件 / PDF 仍使用上方的数据目录；修改后
                  <Text strong style={{ fontSize: 12 }}>重启生效</Text>。
                </Text>
              </div>
              <div className="space-y-2">
                <PathRow
                  label="当前数据库文件"
                  path={dbInfo.currentFile}
                  tag={DB_SOURCE_LABEL[dbInfo.source]}
                  onCopy={copyPath}
                  trailing={
                    dbInfo.customSupported && (
                      <Space size={4}>
                        {dbInfo.pendingFile && dbInfo.source === "pointer" && (
                          <Popconfirm
                            title="恢复默认数据库文件?"
                            description="清除自定义数据库文件指针，重启后使用数据目录下的默认 app.db。当前数据库文件不会被删除。"
                            onConfirm={handleClearDbFile}
                            okText="恢复默认"
                            cancelText="取消"
                          >
                            <Button size="small" icon={<RotateCcw size={12} />}>
                              恢复默认
                            </Button>
                          </Popconfirm>
                        )}
                        <Button
                          type="primary"
                          size="small"
                          icon={<FolderOpen size={12} />}
                          onClick={handlePickDbFile}
                        >
                          选择数据库文件…
                        </Button>
                      </Space>
                    )
                  }
                />
                {dbInfo.source !== "default" && (
                  <PathRow
                    label="默认数据库文件"
                    path={dbInfo.defaultFile}
                    dim
                    onCopy={copyPath}
                  />
                )}
                {dbInfo.pendingFile && dbInfo.pendingFile !== dbInfo.currentFile && (
                  <PathRow
                    label="待生效数据库文件"
                    path={dbInfo.pendingFile}
                    tag={{ label: "重启后生效", color: "orange" }}
                    onCopy={copyPath}
                  />
                )}
                {dbInfo.missingFile && (
                  <Alert
                    type="warning"
                    showIcon
                    message="自定义数据库文件不可用，已回落默认数据库文件"
                    description={
                      <span style={{ fontSize: 12 }}>
                        <Text code>{dbInfo.missingFile}</Text>{" "}
                        不存在或不是有效的 SQLite 数据库（app.db）。请重新选择或恢复默认。
                      </span>
                    }
                  />
                )}
                {!dbInfo.customSupported && (
                  <Text type="secondary" style={{ fontSize: 12 }}>
                    当前为多开实例模式，不支持自定义数据库文件；每个实例使用各自数据目录下的默认库。
                  </Text>
                )}
              </div>
            </div>
          )}
        </div>
      )}

      {/* 数据迁移说明：由标题栏问号按钮按需展开，默认不占空间 */}
      {migrationOpen && (
        <div
          style={{
            marginTop: 16,
            paddingTop: 12,
            borderTop: `1px solid ${token.colorBorderSecondary}`,
          }}
        >
          <DataMigrationSection embedded />
        </div>
      )}

      {/* 修改数据目录确认 Modal — 在 Modal 内部让用户选迁移策略 */}
      <Modal
        title={
          <span className="flex items-center gap-2">
            <AlertTriangle size={18} style={{ color: token.colorWarning }} />
            修改数据目录
          </span>
        }
        open={pickedPath != null}
        onOk={handleConfirmMove}
        onCancel={() => setPickedPath(null)}
        okText={
          migrateChoice === "use-existing"
            ? "保存（直接使用该目录）"
            : migrateChoice === "auto"
              ? "保存（重启时自动迁移）"
              : "保存（手动迁移）"
        }
        cancelText="取消"
        width={600}
        destroyOnHidden
      >
        {pickedPath && info && (
          <div className="text-sm leading-6">
            <div className="mb-2">
              <Text type="secondary">从：</Text>
              <Text code>{info.currentDir}</Text>
            </div>
            <div className="mb-3">
              <Text type="secondary">到：</Text>
              <Text code>{pickedPath}</Text>
            </div>

            {inspectInfo && (
              <div className="mb-3">
                {inspectInfo.hasDb ? (
                  <Alert
                    type="warning"
                    showIcon
                    message={`目标目录已有知识库：${inspectInfo.noteCount ?? "?"} 篇笔记，${formatBytes(inspectInfo.size)}`}
                    description={
                      <span style={{ fontSize: 12 }}>
                        默认为「直接使用该目录的数据」；只有明确选择「替换」才会迁移并覆盖，
                        原库会整组改名留档（<Text code style={{ fontSize: 11 }}>.before-migrate-*</Text>），不会删除。
                        {inspectInfo.modifiedAt && ` 最后修改：${inspectInfo.modifiedAt}`}
                      </span>
                    }
                  />
                ) : (
                  <Text type="secondary" style={{ fontSize: 12 }}>
                    目标目录没有现成知识库，可安全迁移。
                  </Text>
                )}
              </div>
            )}

            <Radio.Group
              value={migrateChoice}
              onChange={(e) => setMigrateChoice(e.target.value)}
              className="w-full"
            >
              <Space direction="vertical" className="w-full">
                {inspectInfo?.hasDb && (
                  <Radio value="use-existing">
                    <span className="ml-1">
                      <Text strong>直接使用该目录的数据（推荐）</Text>
                      <span style={{ fontSize: 12, color: token.colorTextSecondary, marginLeft: 8 }}>
                        不迁移、不覆盖，重启后打开该目录里已有的库
                      </span>
                    </span>
                  </Radio>
                )}
                <Radio value="auto">
                  <Space className="ml-1">
                    <Sparkles size={14} style={{ color: token.colorPrimary }} />
                    <span>
                      <Text strong>
                        {inspectInfo?.hasDb ? "替换为当前数据（迁移）" : "自动迁移（推荐）"}
                      </Text>
                      <span style={{ fontSize: 12, color: token.colorTextSecondary, marginLeft: 8 }}>
                        {inspectInfo?.hasDb
                          ? "用当前数据替换目标库；目标原库整组留档，失败不覆盖"
                          : "重启时弹独立窗口跑迁移，进度可见，旧目录保留作备份"}
                      </span>
                    </span>
                  </Space>
                </Radio>
                <Radio value="manual">
                  <span className="ml-1">
                    <Text strong>不迁移，我自己复制</Text>
                    <span style={{ fontSize: 12, color: token.colorTextSecondary, marginLeft: 8 }}>
                      重启后空库，需手动复制
                      <Text code style={{ fontSize: 11 }}>
                        app.db
                      </Text>{" "}
                      + 资产目录
                    </span>
                  </span>
                </Radio>
              </Space>
            </Radio.Group>

            {migrateChoice === "auto" ? (
              <Alert
                type="info"
                showIcon
                className="mt-3"
                message="迁移过程"
                description={
                  <ol className="pl-4 my-0" style={{ fontSize: 12, lineHeight: 1.7 }}>
                    <li>关闭应用</li>
                    <li>重启 → 启动早期弹一个 splash 窗口显示迁移进度</li>
                    <li>迁移完成（同盘几乎瞬间，跨盘按附件大小耗时）→ 主窗口自动打开</li>
                    <li>旧目录会保留并写入 <Text code style={{ fontSize: 11 }}>_MIGRATED_README.txt</Text>，确认数据 OK 后可手动删除</li>
                  </ol>
                }
              />
            ) : (
              <Alert
                type="warning"
                showIcon
                className="mt-3"
                message="手动迁移注意"
                description={
                  <span style={{ fontSize: 12 }}>
                    需要复制：
                    <Text code style={{ fontSize: 11 }}>app.db</Text>{" "}
                    <Text code style={{ fontSize: 11 }}>kb_assets/</Text>{" "}
                    <Text code style={{ fontSize: 11 }}>attachments/</Text>{" "}
                    <Text code style={{ fontSize: 11 }}>pdfs/</Text>{" "}
                    <Text code style={{ fontSize: 11 }}>sources/</Text>
                  </span>
                }
              />
            )}
          </div>
        )}
      </Modal>

      {/* 选择数据库文件确认 Modal */}
      <Modal
        title={
          <span className="flex items-center gap-2">
            <Database size={18} style={{ color: token.colorPrimary }} />
            选择数据库文件
          </span>
        }
        open={dbPicked != null}
        onOk={handleConfirmDbFile}
        onCancel={() => {
          setDbPicked(null);
          setDbInspect(null);
        }}
        okText="保存（重启生效）"
        cancelText="取消"
        width={560}
        destroyOnHidden
      >
        {dbPicked && dbInspect && (
          <div className="text-sm leading-6">
            <div className="mb-2">
              <Text type="secondary">数据库文件：</Text>
              <Text code>{dbPicked}</Text>
            </div>
            <div className="mb-2">
              <Text type="secondary">大小：</Text>
              {formatBytes(dbInspect.size)}
              {dbInspect.modifiedAt && ` · 最后修改：${dbInspect.modifiedAt}`}
            </div>
            <Alert
              type="info"
              showIcon
              message="重启后生效"
              description={
                <span style={{ fontSize: 12 }}>
                  仅切换数据库文件；图片、附件等仍保存在当前数据目录。原数据库文件不会被移动或删除。
                </span>
              }
            />
          </div>
        )}
      </Modal>
    </Card>
  );
}

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  if (bytes < 1024 * 1024 * 1024)
    return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
  return `${(bytes / 1024 / 1024 / 1024).toFixed(2)} GB`;
}

function PathRow({
  label,
  path,
  tag,
  dim,
  onCopy,
  trailing,
}: {
  label: string;
  path: string;
  tag?: { label: string; color: string } | null;
  dim?: boolean;
  onCopy: (p: string) => void;
  /** 行末尾自定义槽（如"选择新数据目录"按钮组），跟在复制按钮后面 */
  trailing?: React.ReactNode;
}) {
  const { token } = antdTheme.useToken();
  return (
    <div className="flex items-center gap-2 flex-wrap" style={{ fontSize: 13 }}>
      <span
        style={{
          color: dim ? token.colorTextTertiary : token.colorTextSecondary,
          minWidth: 88,
          flexShrink: 0,
        }}
      >
        {label}
      </span>
      <code
        className="flex-1 break-all"
        style={{
          background: token.colorFillTertiary,
          padding: "2px 6px",
          borderRadius: 4,
          fontSize: 12,
          color: dim ? token.colorTextTertiary : token.colorText,
          minWidth: 200,
        }}
      >
        {path}
      </code>
      {tag && <Tag color={tag.color}>{tag.label}</Tag>}
      <Button
        type="text"
        size="small"
        icon={<Copy size={12} />}
        onClick={() => onCopy(path)}
        title="复制路径"
      />
      {trailing}
    </div>
  );
}
