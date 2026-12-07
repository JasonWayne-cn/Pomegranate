import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useNavigate } from "react-router-dom";
import {
  Alert,
  Button,
  Card,
  Dropdown,
  Empty,
  Form,
  Input,
  InputNumber,
  Modal,
  Progress,
  Segmented,
  Space,
  Switch,
  Tag,
  Tooltip,
  Tree,
  message,
  theme as antdTheme,
} from "antd";
import {
  FolderInput,
  FolderOpen,
  HardDrive,
  MoreHorizontal,
  Plus,
  RefreshCw,
  Settings2,
  Trash2,
} from "lucide-react";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { mountApi } from "@/lib/api";
import { formatOf } from "@/lib/office/formats";
import { SyncTypeFields } from "@/components/settings/SyncTypeFields";
import { MountScopeSelector } from "@/components/settings/MountScopeSelector";
import { buildFlatList, buildTree } from "@/components/mounts/mountTree";
import type {
  ExternalEntry,
  ExternalMount,
  ExternalMountInput,
  ExternalMountUpdate,
  ExternalSyncState,
  MountScanProgress,
  MountSyncScope,
} from "@/types";

const DEFAULT_SCOPE: MountSyncScope = {
  mode: "all",
  paths: [],
  rootFiles: true,
};

/** Windows canonicalize 会带 \\?\ 前缀，展示时去掉 */
function displayPath(path: string): string {
  return path.replace(/^\\\\\?\\/, "");
}

export default function MountsPage() {
  const navigate = useNavigate();
  const { token } = antdTheme.useToken();
  const [mounts, setMounts] = useState<ExternalMount[]>([]);
  const [loading, setLoading] = useState(false);
  const [entries, setEntries] = useState<ExternalEntry[]>([]);
  const [activeMountId, setActiveMountId] = useState<number | null>(null);
  const [entriesLoading, setEntriesLoading] = useState(false);
  const [scanningId, setScanningId] = useState<number | null>(null);
  const [progress, setProgress] = useState<MountScanProgress | null>(null);
  const [addOpen, setAddOpen] = useState(false);
  const [form] = Form.useForm<ExternalMountInput>();
  const [addScope, setAddScope] = useState<MountSyncScope>(DEFAULT_SCOPE);
  const addRootPath = Form.useWatch("rootPath", form);
  const [editOpen, setEditOpen] = useState(false);
  const [editingMount, setEditingMount] = useState<ExternalMount | null>(null);
  const [editEntries, setEditEntries] = useState<ExternalEntry[]>([]);
  const [editForm] = Form.useForm<ExternalMountUpdate>();
  const [editScope, setEditScope] = useState<MountSyncScope>(DEFAULT_SCOPE);
  const [entryFilter, setEntryFilter] = useState<"all" | ExternalSyncState>("all");
  // 文档列表展示风格：false = 原始树形，true = 扁平列表
  const [flatView, setFlatView] = useState(false);
  const activeMountIdRef = useRef<number | null>(null);

  useEffect(() => {
    activeMountIdRef.current = activeMountId;
  }, [activeMountId]);

  /**
   * `silent=true` 用于后台 external:changed 刷新：
   * 不切 loading 骨架、不清空当前树，避免页面明显跳动。
   */
  const loadMounts = useCallback(async (silent = false) => {
    if (!silent) setLoading(true);
    try {
      const list = await mountApi.list();
      setMounts(list);
      setActiveMountId((cur) =>
        cur && list.some((m) => m.id === cur) ? cur : list[0]?.id ?? null,
      );
    } catch (e) {
      message.error(`读取挂载点失败: ${e}`);
    } finally {
      if (!silent) setLoading(false);
    }
  }, []);

  const loadEntries = useCallback(
    async (mountId: number | null, silent = false) => {
      if (mountId == null) {
        if (!silent) setEntries([]);
        return;
      }
      if (!silent) {
        // 切换挂载点时先清空旧树，避免短暂显示上一个挂载点的文件
        setEntries([]);
        setEntriesLoading(true);
      }
      try {
        setEntries(await mountApi.entries(mountId));
      } catch (e) {
        message.error(`读取文件列表失败: ${e}`);
      } finally {
        if (!silent) setEntriesLoading(false);
      }
    },
    [],
  );

  useEffect(() => {
    loadMounts();
  }, [loadMounts]);

  useEffect(() => {
    loadEntries(activeMountId);
  }, [activeMountId, loadEntries]);

  useEffect(() => {
    setEntryFilter("all");
  }, [activeMountId]);

  useEffect(() => {
    let unlistenProgress: UnlistenFn | undefined;
    let unlistenChanged: UnlistenFn | undefined;
    let changedTimer: ReturnType<typeof setTimeout> | undefined;
    void (async () => {
      unlistenProgress = await listen<MountScanProgress>(
        "mount:scan-progress",
        (e) => setProgress(e.payload),
      );
      unlistenChanged = await listen<number>("external:changed", (e) => {
        // 合并短时间内的多次变更，且只静默刷新，避免整页闪烁。
        if (changedTimer) clearTimeout(changedTimer);
        changedTimer = setTimeout(() => {
          void loadMounts(true);
          if (e.payload === activeMountIdRef.current) {
            void loadEntries(e.payload, true);
          }
        }, 500);
      });
    })();
    return () => {
      unlistenProgress?.();
      unlistenChanged?.();
      if (changedTimer) clearTimeout(changedTimer);
    };
  }, [loadMounts, loadEntries]);

  async function pickFolder() {
    try {
      const selected = await openDialog({ directory: true, multiple: false });
      if (typeof selected !== "string") return;
      const name = selected.split(/[\\/]/).filter(Boolean).pop() || "外部目录";
      form.setFieldsValue({
        name,
        rootPath: selected,
        readOnly: false,
        indexEnabled: true,
        dailyMode: false,
        scanInterval: 600,
      });
      setAddScope(DEFAULT_SCOPE);
      setAddOpen(true);
    } catch (e) {
      message.error(`选择目录失败: ${e}`);
    }
  }

  async function submitAdd() {
    if (
      addScope.mode === "include" &&
      addScope.paths.length === 0 &&
      !addScope.rootFiles
    ) {
      message.error(
        "白名单模式至少选择一个子文件夹，或开启「同步根目录直属文件」。",
      );
      return;
    }
    try {
      const values = await form.validateFields();
      const mount = await mountApi.add({ ...values, syncScope: addScope });
      message.success(`已挂载「${mount.name}」，开始建立索引…`);
      setAddOpen(false);
      form.resetFields();
      setAddScope(DEFAULT_SCOPE);
      await loadMounts();
      setActiveMountId(mount.id);
      await runScan(mount.id);
    } catch (e) {
      if (e && typeof e === "object" && "errorFields" in e) return;
      message.error(`挂载失败: ${e}`);
    }
  }

  async function openEdit(m: ExternalMount) {
    setEditingMount(m);
    setEditScope(m.syncScope ?? DEFAULT_SCOPE);
    editForm.setFieldsValue({
      name: m.name,
      readOnly: m.readOnly,
      indexEnabled: m.indexEnabled,
      dailyMode: m.dailyMode,
      scanInterval: m.scanInterval,
      syncTypes: m.syncTypes,
    });
    setEditOpen(true);

    // 类型开关旁显示已索引数量；非当前浏览的挂载点单独拉一次
    if (m.id === activeMountId) {
      setEditEntries(entries);
    } else {
      setEditEntries([]);
      try {
        setEditEntries(await mountApi.entries(m.id));
      } catch {
        // 数量展示失败不影响设置
      }
    }
  }

  async function submitEdit() {
    if (!editingMount) return;
    const mount = editingMount;
    if (
      editScope.mode === "include" &&
      editScope.paths.length === 0 &&
      !editScope.rootFiles
    ) {
      message.error(
        "白名单模式至少选择一个子文件夹，或开启「同步根目录直属文件」。",
      );
      return;
    }
    try {
      const values = await editForm.validateFields();
      const scopeChanged =
        JSON.stringify(mount.syncScope ?? DEFAULT_SCOPE) !==
        JSON.stringify(editScope);
      await mountApi.update(mount.id, { ...values, syncScope: editScope });
      message.success("同步设置已更新");
      setEditOpen(false);
      setEditingMount(null);
      await loadMounts(true);

      // 新开启的类型或新纳入的文件夹需要立即扫描一次，否则要等下一轮轮询
      const after = values.syncTypes;
      const enabledAdded =
        after &&
        (Object.keys(after) as Array<keyof typeof after>).some(
          (key) => after[key] && !mount.syncTypes[key],
        );
      if (enabledAdded || scopeChanged) void runScan(mount.id);
    } catch (e) {
      if (e && typeof e === "object" && "errorFields" in e) return;
      message.error(`保存失败: ${e}`);
    }
  }

  async function runScan(mountId: number) {
    setScanningId(mountId);
    setProgress(null);
    try {
      const r = await mountApi.scan(mountId);
      if (r.errors.length) {
        message.warning(
          `扫描完成：新增 ${r.added}，更新 ${r.updated}，待同步 ${r.stale}，缺失 ${r.missing}；${r.errors.length} 个错误`,
        );
      } else {
        message.success(
          `扫描完成：新增 ${r.added}，更新 ${r.updated}，未变 ${r.unchanged}，待同步 ${r.stale}，缺失 ${r.missing}`,
        );
      }
      await loadMounts();
      if (activeMountId === mountId) await loadEntries(mountId);
    } catch (e) {
      message.error(`扫描失败: ${e}`);
    } finally {
      setScanningId(null);
      setProgress(null);
    }
  }

  async function removeMount(mount: ExternalMount, detach: boolean) {
    Modal.confirm({
      title: detach ? "转为本地文档？" : "移除挂载点？",
      content: detach
        ? "影子文档会转换成本地文档保留在数据库中，原磁盘文件不会被删除。"
        : "只删除索引和影子文档，磁盘上的原始文件不受影响。",
      okText: detach ? "转为本地" : "移除索引",
      okButtonProps: { danger: !detach },
      cancelText: "取消",
      async onOk() {
        try {
          await mountApi.remove(mount.id, detach);
          message.success(detach ? "已转为本地文档" : "已移除挂载点");
          await loadMounts();
        } catch (e) {
          message.error(`操作失败: ${e}`);
        }
      },
    });
  }

  /**
   * 点击文件：
   * - 二进制文档（PDF / Word / Excel）直接进 Office 工作台打开磁盘原文件
   * - 文本文件 / Office 不支持的旧格式仍打开影子文档
   */
  function openEntry(entry: ExternalEntry) {
    if (entry.typeCategory && entry.typeCategory !== "text" && entry.absPath) {
      const format = formatOf(entry.absPath);
      if (format) {
        const mount = mounts.find((m) => m.id === activeMountId);
        // 用 URLSearchParams 统一编码：Windows 挂载常带 `\\?\` 前缀，
        // 手拼查询串时 ? / \ 容易被路由二次解析。
        const params = new URLSearchParams({
          path: entry.absPath,
          readonly: mount?.readOnly ? "1" : "0",
          // t 保证重复点击同一文件也会触发工作台定位
          t: String(Date.now()),
        });
        navigate(`/office?${params.toString()}`);
        return;
      }
    }
    void openShadowNote(entry.noteId);
  }

  async function openShadowNote(noteId: number) {
    try {
      const r = await mountApi.openFile(noteId);
      if (r.readOnly) {
        message.info("该挂载点为只读：编辑内容不会写回原文件");
      }
      if (r.stale) {
        message.warning("原文件已更新，影子文档有本地编辑，已保留当前内容");
      }
      navigate(`/notes/${noteId}`);
    } catch (e) {
      message.error(`打开文件失败: ${e}`);
    }
  }

  /** 二进制文档行尾菜单：点击行仍进 Office，菜单里可查看抽取出的索引文本 */
  function renderEntryActions(entry: ExternalEntry) {
    if (!entry.typeCategory || entry.typeCategory === "text") return null;
    return (
      <Dropdown
        trigger={["click"]}
        menu={{
          items: [{ key: "index-text", label: "查看索引文本" }],
          onClick: ({ key, domEvent }) => {
            domEvent.stopPropagation();
            if (key === "index-text") void openShadowNote(entry.noteId);
          },
        }}
      >
        <Button
          type="text"
          size="small"
          icon={<MoreHorizontal size={14} />}
          aria-label="更多操作"
          onClick={(e) => e.stopPropagation()}
        />
      </Dropdown>
    );
  }

  const filteredEntries = useMemo(() => {
    if (entryFilter === "all") return entries;
    return entries.filter((e) => e.syncState === entryFilter);
  }, [entries, entryFilter]);

  const treeData = useMemo(
    () =>
      flatView
        ? buildFlatList(filteredEntries, { renderActions: renderEntryActions })
        : buildTree(filteredEntries, { renderActions: renderEntryActions }),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [filteredEntries, flatView],
  );

  const editTypeCounts = useMemo(() => {
    const counts: Record<string, number> = {
      text: 0,
      pdf: 0,
      word: 0,
      slide: 0,
      sheet: 0,
    };
    for (const entry of editEntries) {
      if (entry.typeCategory) counts[entry.typeCategory] += 1;
    }
    return counts;
  }, [editEntries]);

  const activeMount = mounts.find((m) => m.id === activeMountId) || null;
  const progressPercent =
    progress && progress.total > 0
      ? Math.round((progress.current / progress.total) * 100)
      : 0;

  function syncSummary(m: ExternalMount): string {
    const labels: string[] = [];
    if (m.syncTypes.text) labels.push("文本");
    if (m.syncTypes.pdf) labels.push("PDF");
    if (m.syncTypes.epub) labels.push("EPUB");
    if (m.syncTypes.word) labels.push("Word");
    if (m.syncTypes.slide) labels.push("演示文稿");
    if (m.syncTypes.sheet) labels.push("表格");
    if (m.syncTypes.ocr) labels.push("OCR");
    return labels.length === 0 ? "全部暂停" : labels.join(" / ");
  }

  return (
    <div className="h-full overflow-auto p-6">
      <div className="mx-auto max-w-6xl space-y-4">
        <div className="flex items-center justify-between">
          <div>
            <h1 className="m-0 text-xl font-semibold">文档来源设置</h1>
            <div className="mt-1 text-xs opacity-60">
              外部目录是文档的来源设置：直接挂载磁盘文件夹，文件不复制；内容会进入全文搜索、标签与双链索引。
            </div>
          </div>
          <Space>
            <Button onClick={() => navigate("/notes")}>返回文档</Button>
            <Button
              icon={<RefreshCw size={14} />}
              loading={loading || entriesLoading}
              onClick={() => {
                // 只有刷新挂载点不够：文档树也要一起重拉
                void loadMounts();
                void loadEntries(activeMountId);
              }}
            >
              刷新
            </Button>
            <Button type="primary" icon={<Plus size={14} />} onClick={pickFolder}>
              添加外部目录
            </Button>
          </Space>
        </div>

        {progress && (
          <Card size="small">
            <div className="mb-1 text-xs opacity-70">
              正在扫描：{progress.fileName}（{progress.current}/{progress.total}）
            </div>
            <Progress percent={progressPercent} size="small" />
          </Card>
        )}

        {mounts.length === 0 ? (
          loading ? (
            <Card size="small" loading />
          ) : (
            <Card size="small">
              <Empty description="还没有挂载外部目录" />
            </Card>
          )
        ) : (
          <div className="space-y-3">
            {mounts.map((m) => (
              <Card
                key={m.id}
                size="small"
                onClick={() => setActiveMountId(m.id)}
                style={{
                  cursor: "pointer",
                  borderColor:
                    activeMountId === m.id ? token.colorPrimary : undefined,
                }}
              >
                <div className="flex flex-wrap items-start justify-between gap-3">
                  <div className="min-w-0 flex-1">
                    <Space wrap>
                      <HardDrive size={15} />
                      <span className="font-medium">{m.name}</span>
                      {m.readOnly && <Tag>只读</Tag>}
                      {!m.available && <Tag color="red">不可用</Tag>}
                      <Tag color="processing">同步：{syncSummary(m)}</Tag>
                    </Space>
                    <Tooltip title={displayPath(m.rootPath)}>
                      <div
                        className="mt-1 truncate text-xs opacity-60"
                        style={{ fontFamily: "monospace" }}
                      >
                        {displayPath(m.rootPath)}
                      </div>
                    </Tooltip>
                    <Space size="middle" wrap className="mt-2 text-xs opacity-80">
                      <span>{m.noteCount} 个文件</span>
                      {m.missingCount > 0 && (
                        <Tag color="warning" style={{ marginInlineEnd: 0 }}>
                          缺 {m.missingCount}
                        </Tag>
                      )}
                      <span>同步间隔 {m.scanInterval} 秒</span>
                      <span>上次扫描 {m.lastScanAt || "从未"}</span>
                    </Space>
                  </div>
                  <div onClick={(e) => e.stopPropagation()}>
                    <Space wrap>
                      <Button
                        size="small"
                        icon={<RefreshCw size={13} />}
                        loading={scanningId === m.id}
                        onClick={() => runScan(m.id)}
                      >
                        扫描
                      </Button>
                      <Button size="small" onClick={() => setActiveMountId(m.id)}>
                        浏览
                      </Button>
                      <Button
                        size="small"
                        icon={<Settings2 size={13} />}
                        onClick={() => void openEdit(m)}
                      >
                        设置
                      </Button>
                      <Dropdown
                        menu={{
                          items: [
                            {
                              key: "detach",
                              icon: <FolderInput size={13} />,
                              label: "转为本地文档",
                              onClick: () => removeMount(m, true),
                            },
                            {
                              key: "remove",
                              icon: <Trash2 size={13} />,
                              label: "移除索引",
                              danger: true,
                              onClick: () => removeMount(m, false),
                            },
                          ],
                        }}
                      >
                        <Button size="small" danger>
                          移除
                        </Button>
                      </Dropdown>
                    </Space>
                  </div>
                </div>
              </Card>
            ))}
          </div>
        )}

        {!activeMount && loading && (
          <Card size="small" loading title="文件列表" />
        )}

        {activeMount && (
          <Card
            size="small"
            title={
              <Space>
                <FolderOpen size={15} />
                {activeMount.name}
                <span className="text-xs opacity-60">
                  {entries.length} 个文件
                </span>
                {entries.some((e) => e.stale) && (
                  <Tag color="warning" style={{ marginInlineEnd: 0 }}>
                    {entries.filter((e) => e.stale).length} 个待同步
                  </Tag>
                )}
              </Space>
            }
            extra={
              <Space wrap>
                <Space size={4}>
                  <span className="text-xs opacity-60">扁平显示</span>
                  <Switch
                    size="small"
                    checked={flatView}
                    onChange={setFlatView}
                  />
                </Space>
                <Segmented
                  size="small"
                  value={entryFilter}
                  onChange={(v) => setEntryFilter(v as "all" | ExternalSyncState)}
                  options={[
                    { label: "全部", value: "all" },
                    { label: "已同步", value: "synced" },
                    { label: "待同步", value: "stale" },
                    { label: "失败", value: "failed" },
                    { label: "缺失", value: "missing" },
                    { label: "暂停", value: "paused" },
                  ]}
                />
                <Button
                  size="small"
                  icon={<RefreshCw size={13} />}
                  loading={scanningId === activeMount.id}
                  onClick={() => runScan(activeMount.id)}
                >
                  重新扫描
                </Button>
              </Space>
            }
          >
            {entries.some((e) => e.stale) && (
              <Alert
                type="warning"
                showIcon
                style={{ marginBottom: 12 }}
                message={`${entries.filter((e) => e.stale).length} 个影子文档落后于原文件`}
                description="这些文件的原文件已更新，但影子文档有本地编辑。打开文档后可选择「重新抽取」覆盖本地编辑，或保留当前内容。"
              />
            )}
            <div style={{ height: 420, overflow: "hidden" }}>
              {entriesLoading && entries.length === 0 ? (
                <div className="py-8 text-center text-sm opacity-60">加载中…</div>
              ) : treeData.length === 0 ? (
                <Empty
                  description={
                    entries.length === 0
                      ? "目录中没有可索引的文件"
                      : "没有符合筛选条件的文件"
                  }
                />
              ) : (
                <Tree
                  // 切换展示风格时强制重建，defaultExpandAll 才会重新生效
                  key={`${activeMount.id}-${entryFilter}-${flatView ? "flat" : "tree"}`}
                  blockNode
                  height={420}
                  defaultExpandAll={!flatView}
                  treeData={treeData}
                  onSelect={(_, info) => {
                    const node = info.node as unknown as {
                      noteId?: number;
                      entry?: ExternalEntry;
                    };
                    if (node.entry) void openEntry(node.entry);
                    else if (node.noteId) void openShadowNote(node.noteId);
                  }}
                />
              )}
            </div>
          </Card>
        )}
      </div>

      <Modal
        title="添加外部目录"
        width={620}
        open={addOpen}
        onOk={submitAdd}
        onCancel={() => {
          setAddOpen(false);
          setAddScope(DEFAULT_SCOPE);
        }}
        okText="挂载并扫描"
        cancelText="取消"
        destroyOnClose
        styles={{ body: { maxHeight: "70vh", overflowY: "auto" } }}
      >
        <Form
          form={form}
          layout="vertical"
          initialValues={{
            readOnly: false,
            indexEnabled: true,
            dailyMode: false,
            scanInterval: 600,
            syncTypes: {
              text: true,
              pdf: true,
              epub: true,
              word: true,
              slide: true,
              sheet: true,
              ocr: false,
            },
          }}
        >
          <div className="flex items-start gap-4">
            <Form.Item
              name="name"
              label="显示名称"
              rules={[{ required: true, message: "请输入挂载名称" }]}
              className="flex-1"
            >
              <Input placeholder="例如：Obsidian 仓库" />
            </Form.Item>
            <Form.Item
              name="scanInterval"
              label="同步间隔（秒）"
              tooltip="后台每隔多久检查一次原文件变化；默认 10 分钟（600 秒）。后台调度器每 5 秒巡检一次，到期的挂载点才会扫描。"
              rules={[{ required: true, message: "请输入同步间隔" }]}
              className="w-[180px] shrink-0"
            >
              <InputNumber min={2} max={3600} style={{ width: "100%" }} />
            </Form.Item>
          </div>
          <Form.Item
            name="rootPath"
            label="目录"
            rules={[{ required: true, message: "请选择目录" }]}
          >
            <Input readOnly />
          </Form.Item>
          <div className="mb-4">
            <div className="mb-2 text-sm">同步文件类型</div>
            <SyncTypeFields />
            <div className="mt-2 text-xs opacity-60">
              关闭的类型不会扫描新文件；可在下方设置子文件夹同步范围（白名单 / 黑名单），首次扫描即生效。
            </div>
          </div>
          <MountScopeSelector
            rootPath={addRootPath ?? null}
            value={addScope}
            onChange={setAddScope}
          />
          <Space size="large">
            <Form.Item
              name="readOnly"
              label="只读"
              valuePropName="checked"
              tooltip="只读挂载仍会建立索引，但不会把编辑写回原文件"
            >
              <Switch />
            </Form.Item>
            <Form.Item
              name="indexEnabled"
              label="自动索引"
              valuePropName="checked"
              tooltip="后台定时扫描外部变化"
            >
              <Switch />
            </Form.Item>
            <Form.Item
              name="dailyMode"
              label="识别日记"
              valuePropName="checked"
              tooltip="按日期文件夹/文件名识别为日记（预留）"
            >
              <Switch disabled />
            </Form.Item>
          </Space>
        </Form>
      </Modal>

      <Modal
        title="同步设置"
        width={720}
        open={editOpen}
        styles={{ body: { maxHeight: "70vh", overflowY: "auto" } }}
        onOk={submitEdit}
        onCancel={() => {
          setEditOpen(false);
          setEditingMount(null);
        }}
        okText="保存"
        cancelText="取消"
        destroyOnClose
      >
        <Form form={editForm} layout="vertical">
          <div className="flex items-start gap-4">
            <Form.Item
              name="name"
              label="显示名称"
              rules={[{ required: true, message: "请输入挂载名称" }]}
              className="flex-1"
            >
              <Input />
            </Form.Item>
            <Form.Item
              name="scanInterval"
              label="同步间隔（秒）"
              tooltip="后台每隔多久检查一次原文件变化；后台调度器每 5 秒巡检一次，到期的挂载点才会扫描。"
              rules={[{ required: true, message: "请输入同步间隔" }]}
              className="w-[180px] shrink-0"
            >
              <InputNumber min={2} max={3600} style={{ width: "100%" }} />
            </Form.Item>
          </div>
          <div className="mb-4">
            <div className="mb-2 text-sm">同步文件类型</div>
            <SyncTypeFields counts={editTypeCounts} />
            <div className="mt-2 text-xs opacity-60">
              关闭类型后已索引的文档会保留，但停止同步；重新开启后会在下一次扫描时恢复。
            </div>
          </div>
          {editingMount && (
            <MountScopeSelector
              mountId={editingMount.id}
              value={editScope}
              onChange={setEditScope}
            />
          )}
          <Space size="large">
            <Form.Item
              name="readOnly"
              label="只读"
              valuePropName="checked"
              tooltip="只读挂载仍会建立索引，但不会把编辑写回原文件"
            >
              <Switch />
            </Form.Item>
            <Form.Item
              name="indexEnabled"
              label="自动索引"
              valuePropName="checked"
              tooltip="关闭后暂停后台轮询；仍可手动扫描"
            >
              <Switch />
            </Form.Item>
            <Form.Item
              name="dailyMode"
              label="识别日记"
              valuePropName="checked"
              tooltip="按日期文件夹/文件名识别为日记（预留）"
            >
              <Switch disabled />
            </Form.Item>
          </Space>
        </Form>
      </Modal>
    </div>
  );
}
