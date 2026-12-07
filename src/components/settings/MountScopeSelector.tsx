import { useCallback, useEffect, useMemo, useState } from "react";
import type { Key } from "react";
import {
  App as AntdApp,
  Collapse,
  Segmented,
  Switch,
  Tree,
  Typography,
} from "antd";
import type { TreeDataNode } from "antd";
import { mountApi } from "@/lib/api";
import type { MountScopeMode, MountSubdir, MountSyncScope } from "@/types";

const { Text } = Typography;

type ScopeNode = TreeDataNode & {
  key: string;
  name: string;
  isLeaf?: boolean;
  children?: ScopeNode[];
};

function toNodes(list: MountSubdir[]): ScopeNode[] {
  return list.map((item) => ({
    key: item.relPath,
    name: item.name,
    title: item.name,
    isLeaf: !item.hasChildren,
  }));
}

function updateChildren(
  nodes: ScopeNode[],
  parentKey: string,
  children: ScopeNode[],
): ScopeNode[] {
  return nodes.map((node) => {
    if (node.key === parentKey) {
      return { ...node, children };
    }
    if (node.children?.length) {
      return { ...node, children: updateChildren(node.children, parentKey, children) };
    }
    return node;
  });
}

function parentPath(path: string): string | null {
  const index = path.lastIndexOf("/");
  return index < 0 ? null : path.slice(0, index);
}

function topmostPaths(keys: string[]): string[] {
  const set = new Set(keys);
  return keys.filter((key) => {
    let parent = parentPath(key);
    while (parent) {
      if (set.has(parent)) return false;
      parent = parentPath(parent);
    }
    return true;
  });
}

interface Props {
  /** 已存在的挂载点；新增流程尚无 mount id 时改用 rootPath */
  mountId?: number;
  /** 新增流程：直接按绝对路径浏览（挂载点还没创建） */
  rootPath?: string | null;
  value: MountSyncScope;
  onChange: (value: MountSyncScope) => void;
}

const MODE_OPTIONS: Array<{ value: MountScopeMode; label: string }> = [
  { value: "all", label: "全部子文件夹" },
  { value: "include", label: "仅同步选中" },
  { value: "exclude", label: "排除选中" },
];

/**
 * 外部挂载的子文件夹同步范围选择器。
 *
 * 注意：白名单/黑名单的复选框含义不同，所以标签会根据模式变化：
 * - 仅同步选中：勾选 = 同步
 * - 排除选中：勾选 = 排除
 */
export function MountScopeSelector({
  mountId,
  rootPath,
  value,
  onChange,
}: Props) {
  const { message } = AntdApp.useApp();
  const [treeData, setTreeData] = useState<ScopeNode[]>([]);
  const [loadedKeys, setLoadedKeys] = useState<string[]>([]);
  const [loading, setLoading] = useState(false);

  const listSubdirs = useCallback(
    (rel?: string) => {
      if (mountId != null) return mountApi.listSubdirs(mountId, rel);
      if (rootPath) return mountApi.listSubdirsAt(rootPath, rel);
      return Promise.resolve([]);
    },
    [mountId, rootPath],
  );

  useEffect(() => {
    let alive = true;
    setTreeData([]);
    setLoadedKeys([]);
    if (mountId == null && !rootPath) {
      setLoading(false);
      return;
    }
    setLoading(true);
    listSubdirs()
      .then((list) => {
        if (alive) setTreeData(toNodes(list));
      })
      .catch((e) => {
        if (alive) message.error(`读取子文件夹失败：${e}`);
      })
      .finally(() => {
        if (alive) setLoading(false);
      });
    return () => {
      alive = false;
    };
  }, [listSubdirs, mountId, rootPath, message]);

  const loadData = useCallback(
    async (node: TreeDataNode): Promise<void> => {
      const key = String(node.key);
      if (loadedKeys.includes(key)) return;
      try {
        const list = await listSubdirs(key);
        setTreeData((previous) => updateChildren(previous, key, toNodes(list)));
      } catch (e) {
        message.error(`读取子文件夹失败：${e}`);
      }
    },
    [loadedKeys, listSubdirs, message],
  );

  const sortedChecked = useMemo(
    () => topmostPaths(value.paths.map((path) => path.trim()).filter(Boolean)),
    [value.paths],
  );

  const modeHint =
    value.mode === "include"
      ? "只同步勾选的子文件夹及其子树；新建的子文件夹默认不同步。"
      : value.mode === "exclude"
        ? "同步除勾选外的所有子文件夹；新建子文件夹默认同步。"
        : "扫描挂载目录下的全部子文件夹。";

  const treeHint =
    value.mode === "include" ? "勾选要同步的子文件夹" : "勾选要排除的子文件夹";

  const invalid =
    value.mode === "include" && sortedChecked.length === 0 && !value.rootFiles;

  function handleModeChange(next: MountScopeMode) {
    if (next === value.mode) return;
    onChange({ ...value, mode: next, paths: [] });
    if (next !== "all") {
      message.info("已切换模式并清空选择，请重新勾选子文件夹。");
    }
  }

  function handleCheck(checked: Key[]) {
    const keys = checked.map(String);
    // AntD 已经会级联父子；这里再归一化，只存最顶层路径。
    onChange({ ...value, paths: topmostPaths(keys) });
  }

  return (
    <div className="mb-4">
      <div className="mb-2 text-sm" style={{ fontWeight: 600 }}>
        同步范围
      </div>
      <Segmented<MountScopeMode>
        value={value.mode}
        onChange={handleModeChange}
        options={MODE_OPTIONS}
        block
      />
      <div className="mt-1 text-xs opacity-60">{modeHint}</div>

      <div className="mt-2 flex items-center gap-2">
        <Switch
          size="small"
          checked={value.rootFiles}
          onChange={(checked) => onChange({ ...value, rootFiles: checked })}
        />
        <span className="text-sm">同步根目录直属文件</span>
      </div>

      {value.mode !== "all" && (
        <Collapse
          size="small"
          ghost
          defaultActiveKey={[]}
          style={{ marginTop: 4 }}
          items={[
            {
              key: "dirs",
              label: (
                <span className="text-xs" style={{ color: "var(--ant-color-text-secondary)" }}>
                  {treeHint}
                  <span className="opacity-60">
                    （
                    {value.mode === "include"
                      ? `已选 ${sortedChecked.length}`
                      : `已排除 ${sortedChecked.length}`}
                    ）
                  </span>
                </span>
              ),
              children: (
                <div
                  style={{
                    border: "1px solid var(--kb-border)",
                    borderRadius: 8,
                    padding: 8,
                    maxHeight: 220,
                    minHeight: 80,
                    overflow: "auto",
                  }}
                >
                  {loading ? (
                    <Text type="secondary" style={{ fontSize: 12 }}>
                      正在读取子文件夹…
                    </Text>
                  ) : treeData.length === 0 ? (
                    <Text type="secondary" style={{ fontSize: 12 }}>
                      挂载目录下没有可选的子文件夹
                    </Text>
                  ) : (
                    <Tree
                      checkable
                      selectable={false}
                      blockNode
                      treeData={treeData}
                      checkedKeys={sortedChecked}
                      onCheck={(checked) =>
                        handleCheck(
                          Array.isArray(checked) ? checked : checked.checked,
                        )
                      }
                      loadData={loadData}
                      loadedKeys={loadedKeys}
                      onLoad={(keys) => setLoadedKeys(keys.map(String))}
                    />
                  )}
                </div>
              ),
            },
          ]}
        />
      )}

      {invalid && (
        <div className="mt-1 text-xs" style={{ color: "var(--ant-color-error)" }}>
          白名单模式至少选择一个子文件夹，或开启「同步根目录直属文件」。
        </div>
      )}

      <div className="mt-1 text-xs opacity-60">
        移出范围的已索引文档会从程序中删除（磁盘原文件不动）。
      </div>
    </div>
  );
}
