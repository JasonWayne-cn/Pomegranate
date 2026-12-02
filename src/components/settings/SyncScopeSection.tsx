import { useCallback, useEffect, useMemo, useState } from "react";
import type { Key } from "react";
import {
  Alert,
  App as AntdApp,
  Button,
  Input,
  Segmented,
  Space,
  Tag,
  Tree,
  Typography,
} from "antd";
import type { TreeDataNode } from "antd";
import { RefreshCcw } from "lucide-react";
import { syncV1Api } from "@/lib/api";
import type { SyncScopeMode, SyncScopeNode, SyncScopeView } from "@/types";

const { Text } = Typography;

/** 与 Rust `services::sync_v1::scope::UNCATEGORIZED` 保持一致 */
const UNCATEGORIZED = "__uncategorized__";

type ScopeTreeNode = TreeDataNode & {
  name: string;
  noteCount: number;
  syncable: boolean;
  mountId?: number | null;
};

const MODE_OPTIONS: Array<{ value: SyncScopeMode; label: string }> = [
  { value: "all", label: "全部同步" },
  { value: "include", label: "仅同步选中" },
  { value: "exclude", label: "排除选中" },
];

function rawKey(node: SyncScopeNode): string {
  return node.stableUuid ?? `mount-${node.id}`;
}

function walkRaw(
  nodes: SyncScopeNode[],
  visit: (node: SyncScopeNode, parentKey: string | null) => void,
  parentKey: string | null = null,
) {
  for (const node of nodes) {
    const key = rawKey(node);
    visit(node, parentKey);
    walkRaw(node.children ?? [], visit, key);
  }
}

function collectTreeMeta(view: SyncScopeView) {
  const allKeys: string[] = [UNCATEGORIZED];
  const parentMap = new Map<string, string | null>();
  const countByKey = new Map<string, number>();
  const nameByKey = new Map<string, string>();

  countByKey.set(UNCATEGORIZED, view.uncategorizedNoteCount);
  nameByKey.set(UNCATEGORIZED, "未分类文档");
  parentMap.set(UNCATEGORIZED, null);

  walkRaw(view.tree, (node, parentKey) => {
    const key = rawKey(node);
    parentMap.set(key, parentKey);
    countByKey.set(key, node.noteCount);
    nameByKey.set(key, node.name);
    if (node.syncable) allKeys.push(key);
  });

  return { allKeys, parentMap, countByKey, nameByKey };
}

function expandSubtree(key: string, tree: SyncScopeNode[]): string[] {
  if (key === UNCATEGORIZED) return [key];
  const out: string[] = [];
  const visit = (nodes: SyncScopeNode[]) => {
    for (const node of nodes) {
      if (rawKey(node) === key) {
        const collect = (item: SyncScopeNode) => {
          out.push(rawKey(item));
          for (const child of item.children ?? []) collect(child);
        };
        collect(node);
        return true;
      }
      if (visit(node.children ?? [])) return true;
    }
    return false;
  };
  visit(tree);
  return out;
}

function topmost(keys: string[], parentMap: Map<string, string | null>): string[] {
  const set = new Set(keys);
  return keys.filter((key) => {
    let parent = parentMap.get(key) ?? null;
    while (parent) {
      if (set.has(parent)) return false;
      parent = parentMap.get(parent) ?? null;
    }
    return true;
  });
}

function keysFromView(view: SyncScopeView): string[] {
  const { allKeys } = collectTreeMeta(view);
  if (view.mode === "include") return view.roots.filter((key) => key !== "");
  if (view.mode !== "exclude") return [];

  const excluded = new Set<string>();
  for (const root of view.roots) {
    for (const key of expandSubtree(root, view.tree)) excluded.add(key);
  }
  return allKeys.filter((key) => !excluded.has(key));
}

function toTreeData(nodes: SyncScopeNode[]): ScopeTreeNode[] {
  return nodes.map((node) => ({
    key: rawKey(node),
    name: node.name,
    noteCount: node.noteCount,
    syncable: node.syncable,
    mountId: node.mountId,
    disabled: !node.syncable,
    title: (
      <span className="flex items-center gap-2">
        <span>{node.name}</span>
        <span className="text-xs opacity-60">{node.noteCount} 篇</span>
        {node.mountId != null && <Tag color="default">外部挂载</Tag>}
        {node.mountId == null && node.stableUuid == null && (
          <Tag color="warning">未分配同步 ID</Tag>
        )}
      </span>
    ),
    children: node.children.length ? toTreeData(node.children) : undefined,
  }));
}

function buildUncategorizedNode(visible: boolean, noteCount: number): ScopeTreeNode | null {
  if (!visible) return null;
  return {
    key: UNCATEGORIZED,
    name: "未分类文档",
    noteCount,
    syncable: true,
    mountId: null,
    title: (
      <span className="flex items-center gap-2">
        <span>未分类文档</span>
        <span className="text-xs opacity-60">{noteCount} 篇</span>
      </span>
    ),
  };
}

function filterTree(
  nodes: ScopeTreeNode[],
  keyword: string,
): { nodes: ScopeTreeNode[]; parentKeys: string[] } {
  const term = keyword.trim().toLowerCase();
  if (!term) return { nodes, parentKeys: [] };

  const parentKeys = new Set<string>();
  const walk = (node: ScopeTreeNode): ScopeTreeNode | null => {
    const children = ((node.children ?? []) as ScopeTreeNode[])
      .map(walk)
      .filter((child): child is ScopeTreeNode => child != null);
    const selfMatch = node.name.toLowerCase().includes(term);
    if (!selfMatch && children.length === 0) return null;
    if (children.length > 0) parentKeys.add(String(node.key));
    return { ...node, children: children.length ? children : undefined };
  };

  return {
    nodes: nodes
      .map(walk)
      .filter((node): node is ScopeTreeNode => node != null),
    parentKeys: Array.from(parentKeys),
  };
}

/**
 * 多端同步范围设置。
 *
 * 三种模式互斥；复选框始终表示「同步」：
 * - 白名单：只同步勾选子树，新建顶层文件夹默认不同步；
 * - 黑名单：同步除取消勾选外的所有文件夹，新建文件夹默认同步。
 */
export function SyncScopeSection() {
  const { message, modal } = AntdApp.useApp();
  const [view, setView] = useState<SyncScopeView | null>(null);
  const [mode, setMode] = useState<SyncScopeMode>("all");
  const [checkedKeys, setCheckedKeys] = useState<string[]>([]);
  const [expandedKeys, setExpandedKeys] = useState<string[]>([]);
  const [search, setSearch] = useState("");
  const [loading, setLoading] = useState(true);
  const [saving, setSaving] = useState(false);

  const meta = useMemo(() => (view ? collectTreeMeta(view) : null), [view]);

  const applyView = useCallback((next: SyncScopeView) => {
    setView(next);
    setMode(next.mode);
    setCheckedKeys(keysFromView(next));
    const topLevel = next.tree.map((node) => rawKey(node));
    setExpandedKeys([UNCATEGORIZED, ...topLevel]);
  }, []);

  const load = useCallback(async () => {
    setLoading(true);
    try {
      const next = await syncV1Api.getScope();
      applyView(next);
    } catch (e) {
      message.error(`读取同步范围失败：${e}`);
    } finally {
      setLoading(false);
    }
  }, [applyView, message]);

  useEffect(() => {
    void load();
  }, [load]);

  const baseTree = useMemo(() => {
    if (!view) return [];
    const uncategorized = buildUncategorizedNode(true, view.uncategorizedNoteCount);
    const nodes = toTreeData(view.tree);
    return uncategorized ? [uncategorized, ...nodes] : nodes;
  }, [view]);

  const filtered = useMemo(() => filterTree(baseTree, search), [baseTree, search]);

  useEffect(() => {
    if (!search.trim()) return;
    setExpandedKeys((previous) =>
      Array.from(new Set([...previous, ...filtered.parentKeys])),
    );
  }, [search, filtered.parentKeys]);

  const sanitizeExcludeChecked = useCallback(
    (keys: string[]): string[] => {
      if (!meta) return keys;
      const set = new Set(keys);
      return keys.filter((key) => {
        let parent = meta.parentMap.get(key) ?? null;
        while (parent) {
          if (!set.has(parent)) return false;
          parent = meta.parentMap.get(parent) ?? null;
        }
        return true;
      });
    },
    [meta],
  );

  function handleCheck(
    checked: Key[] | { checked: Key[]; halfChecked: Key[] },
  ) {
    const rawKeys = Array.isArray(checked)
      ? checked.map(String)
      : checked.checked.map(String);
    if (mode === "exclude") {
      const sanitized = sanitizeExcludeChecked(rawKeys);
      if (sanitized.length !== rawKeys.length) {
        message.warning("父文件夹未勾选时，不能单独勾选子文件夹；请先勾选父级。");
      }
      setCheckedKeys(sanitized);
    } else {
      setCheckedKeys(rawKeys);
    }
  }

  function handleModeChange(next: SyncScopeMode) {
    if (!view || next === mode) return;
    // 白名单/黑名单的"部分勾选"含义不同（父级不同步但子级同步在白名单可表达，
    // 在黑名单不可表达）。切换时统一重置为全选，避免把选择静默解释成另一个范围。
    if (next !== "all" && meta) {
      setCheckedKeys(meta.allKeys);
      if (mode !== "all") {
        message.info("已切换模式并默认全选，请重新勾选需要同步的文件夹。");
      }
    }
    setMode(next);
  }

  function buildRoots(): string[] | null {
    if (!meta || !view) return null;
    if (mode === "all") return [];
    if (mode === "include") {
      const roots = topmost(checkedKeys, meta.parentMap);
      if (roots.length === 0) {
        message.error("白名单模式至少选择一个文件夹或「未分类文档」。");
        return null;
      }
      return roots;
    }
    const checked = new Set(checkedKeys);
    const unchecked = meta.allKeys.filter((key) => !checked.has(key));
    return topmost(unchecked, meta.parentMap);
  }

  function syncStats(): { folders: number; notes: number } {
    if (!view || !meta) return { folders: 0, notes: 0 };
    if (mode === "all") {
      return { folders: meta.allKeys.length - 1, notes: view.totalNoteCount };
    }
    if (mode === "include") {
      const roots = topmost(checkedKeys, meta.parentMap);
      const folders = roots.filter((key) => key !== UNCATEGORIZED).length;
      const notes = roots.reduce(
        (sum, key) => sum + (meta.countByKey.get(key) ?? 0),
        0,
      );
      return { folders, notes };
    }
    const allFolders = meta.allKeys.filter((key) => key !== UNCATEGORIZED).length;
    const checked = new Set(checkedKeys);
    const excluded = topmost(
      meta.allKeys.filter((key) => !checked.has(key)),
      meta.parentMap,
    );
    const excludedFolders = excluded.filter((key) => key !== UNCATEGORIZED).length;
    const excludedNotes = excluded.reduce(
      (sum, key) => sum + (meta.countByKey.get(key) ?? 0),
      0,
    );
    return {
      folders: Math.max(0, allFolders - excludedFolders),
      notes: Math.max(0, view.totalNoteCount - excludedNotes),
    };
  }

  const stats = syncStats();
  const modeHint =
    mode === "include"
      ? "只同步勾选的文件夹及其子文件夹。新建的顶层文件夹默认不同步，需要手动勾选。"
      : mode === "exclude"
        ? "同步除取消勾选外的所有文件夹。新建文件夹默认同步。"
        : "所有文件夹与未分类文档都会同步。";

  async function handleSave() {
    const roots = buildRoots();
    if (roots == null) return;
    setSaving(true);
    try {
      const next = await syncV1Api.setScope(mode, roots);
      applyView(next);
      message.success("同步范围已保存，下次同步生效");
    } catch (e) {
      message.error(`保存同步范围失败：${e}`);
    } finally {
      setSaving(false);
    }
  }

  function confirmSave() {
    const roots = buildRoots();
    if (roots == null) return;
    modal.confirm({
      title: "保存同步范围？",
      okText: "保存",
      cancelText: "取消",
      content: (
        <div style={{ fontSize: 13 }}>
          <p style={{ marginBottom: 8 }}>
            将同步约 <b>{stats.folders}</b> 个文件夹、<b>{stats.notes}</b> 篇文档。
          </p>
          <Alert
            type="warning"
            showIcon
            message="不会删除云端已有数据"
            description="排除只影响本机后续同步；重新包含后，两端都修改过的文档会生成冲突文件。"
          />
        </div>
      ),
      onOk: handleSave,
    });
  }

  if (!view) {
    return (
      <Alert
        type="info"
        showIcon
        message={loading ? "正在读取同步范围…" : "同步范围暂不可用"}
        style={{ marginBottom: 12 }}
      />
    );
  }

  return (
    <div className="mb-4">
      <div className="flex items-center justify-between" style={{ marginBottom: 8 }}>
        <span style={{ fontSize: 13, fontWeight: 600 }}>同步范围</span>
        <Button
          size="small"
          icon={<RefreshCcw size={14} />}
          onClick={() => void load()}
          loading={loading}
        >
          重新加载
        </Button>
      </div>

      <Segmented<SyncScopeMode>
        value={mode}
        onChange={handleModeChange}
        options={MODE_OPTIONS}
        block
      />

      <div className="mt-2" style={{ fontSize: 12 }}>
        <Text type="secondary" style={{ fontSize: 12 }}>
          {modeHint} 对所有「多端实时同步」源生效，不影响快照归档。
        </Text>
      </div>

      {mode !== "all" && (
        <div className="mt-3">
          <Space direction="vertical" size="small" style={{ width: "100%" }}>
            <Space.Compact style={{ width: "100%" }}>
              <Input
                allowClear
                value={search}
                onChange={(e) => setSearch(e.target.value)}
                placeholder="搜索文件夹…"
              />
              <Button
                onClick={() => meta && setCheckedKeys(meta.allKeys)}
                disabled={!meta}
              >
                全选
              </Button>
              <Button
                onClick={() => setCheckedKeys([])}
              >
                全不选
              </Button>
            </Space.Compact>

            <div
              style={{
                border: "1px solid var(--kb-border)",
                borderRadius: 8,
                padding: 8,
                maxHeight: 320,
                overflow: "auto",
              }}
            >
              <Tree
                checkable
                selectable={false}
                blockNode
                showLine
                treeData={filtered.nodes}
                checkedKeys={checkedKeys}
                onCheck={handleCheck}
                expandedKeys={expandedKeys}
                onExpand={(keys) => setExpandedKeys(keys.map(String))}
              />
            </div>

          </Space>
        </div>
      )}

      <div className="mt-3">
        <Space direction="vertical" size="small" style={{ width: "100%" }}>
          <Text style={{ fontSize: 12 }}>
            将同步 <b>{stats.folders}</b> 个文件夹、<b>{stats.notes}</b> 篇文档。
          </Text>
          <Space>
            <Button
              type="primary"
              onClick={confirmSave}
              loading={saving}
            >
              保存
            </Button>
            <Button onClick={() => void load()} disabled={saving}>
              重置
            </Button>
          </Space>
        </Space>
      </div>
    </div>
  );
}
