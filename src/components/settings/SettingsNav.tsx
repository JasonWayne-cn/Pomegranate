import { useMemo, useState } from "react";
import { Input } from "antd";
import {
  Bell,
  Bot,
  CloudCog,
  Database,
  EyeOff,
  FileText,
  HardDrive,
  Heart,
  History,
  Info,
  Keyboard,
  Layers,
  LayoutTemplate,
  List,
  Lock,
  Mic,
  Package,
  Palette,
  Power,
  Puzzle,
  ScanText,
  Server,
  Settings,
  SlidersHorizontal,
  Trash2,
  Type,
  Search,
  type LucideIcon,
} from "lucide-react";

/**
 * 设置页分区：id 对应分区容器的 DOM id，其他页面带 state.scrollTo / ?tab= 跳过来也用它；
 * keywords 给左侧搜索框用 —— 用户多半搜的是分区里的设置项，而不是分区名。
 */
export interface SettingsSection {
  id: string;
  label: string;
  icon: LucideIcon;
  keywords: string;
}

/** 设置页分组：左侧只列组名，点击后右侧只渲染该组下的分区 */
export interface SettingsGroup {
  id: string;
  label: string;
  icon: LucideIcon;
  sections: SettingsSection[];
}

export const SETTINGS_GROUPS: SettingsGroup[] = [
  {
    id: "system",
    label: "系统设置",
    icon: Settings,
    sections: [
      { id: "settings-about", label: "系统信息", icon: Info, keywords: "关于 版本 系统 信息 更新 官网" },
      { id: "settings-startup", label: "启动设置", icon: Power, keywords: "开机 自启 托盘 关闭窗口 最小化 退出" },
      { id: "settings-app-lock", label: "应用启动锁", icon: Lock, keywords: "应用锁 锁屏 密码 启动锁" },
      { id: "settings-hidden-pin", label: "隐藏文档访问保护", icon: EyeOff, keywords: "PIN 隐藏 保护 访问保护" },
      { id: "settings-sponsor", label: "赞赏支持", icon: Heart, keywords: "赞赏 社区 反馈 推荐 关于作者 捐赠" },
    ],
  },
  {
    id: "data-sync",
    label: "数据&同步",
    icon: Database,
    sections: [
      { id: "settings-data-dir", label: "数据目录", icon: HardDrive, keywords: "存储位置 迁移 路径" },
      { id: "settings-orphan-assets", label: "孤儿素材清理", icon: Trash2, keywords: "素材 图片 附件 清理 维护" },
      { id: "settings-sync", label: "数据同步与备份", icon: CloudCog, keywords: "同步 备份 快照 WebDAV 坚果云 S3 R2 ZIP 多端 LAN 配置备份 数据同步" },
      { id: "settings-snapshots", label: "历史版本", icon: History, keywords: "快照 版本 清理 历史" },
    ],
  },
  {
    id: "extensions",
    label: "扩展设置",
    icon: Puzzle,
    sections: [
      { id: "settings-sidebar", label: "侧边栏", icon: Layers, keywords: "侧边栏 活动栏 模块" },
      { id: "settings-extensions", label: "扩展与组件", icon: Package, keywords: "插件 扩展 组件 安装 PPT 模板包" },
      { id: "settings-ocr", label: "本地 OCR", icon: ScanText, keywords: "识别 图片 扫描件 文字" },
    ],
  },
  {
    id: "document",
    label: "文档设置",
    icon: FileText,
    sections: [
      { id: "settings-notes-list", label: "笔记列表", icon: List, keywords: "行距 每页条数 列表 密度" },
      { id: "settings-templates", label: "文档模板", icon: LayoutTemplate, keywords: "模板 新建 编辑" },
      { id: "settings-editor", label: "编辑器排版", icon: Type, keywords: "字体 字号 行高 标题编号 大纲 阅读模式 纸张 编辑器外观 排版" },
    ],
  },
  {
    id: "display-actions",
    label: "提醒&显示",
    icon: SlidersHorizontal,
    sections: [
      { id: "settings-task-reminder", label: "待办提醒", icon: Bell, keywords: "提醒 通知 提醒音 识别" },
      { id: "settings-appearance", label: "外观自定义", icon: Palette, keywords: "主题 淡紫 暖炭 暗色 强调色 背景图 遮罩 模糊" },
      { id: "settings-shortcuts", label: "全局快捷键", icon: Keyboard, keywords: "快捷键 热键 快速记录" },
    ],
  },
  {
    id: "ai",
    label: "AI配置",
    icon: Bot,
    sections: [
      { id: "settings-ai-models", label: "模型服务", icon: Bot, keywords: "AI 模型 服务商 API Key Ollama DeepSeek ai.profile Embedding RAG 向量 网络检索 搜索" },
      { id: "settings-mcp", label: "MCP服务器", icon: Server, keywords: "MCP Claude Cursor 端口 工具 白名单 DeepSeek Harness HTTP" },
      { id: "settings-asr", label: "语音识别", icon: Mic, keywords: "语音 Whisper 录音 速记 词表 本地模型" },
    ],
  },
];

/** 分区 id → 所属分组 id（含不单独出现在导航里的辅助锚点） */
const SECTION_GROUP_EXTRA: Record<string, string> = {
  "settings-app-lock": "system",
  "settings-feedback": "system",
  "settings-web-reach": "ai",
};

export function findGroupBySection(sectionId: string): string | undefined {
  if (SECTION_GROUP_EXTRA[sectionId]) return SECTION_GROUP_EXTRA[sectionId];
  for (const g of SETTINGS_GROUPS) {
    if (g.sections.some((s) => s.id === sectionId)) return g.id;
  }
  return undefined;
}

/**
 * 设置页左侧导航：标题 + 搜索 + 分组列表。
 * 点击组名切换右侧只显示该组配置；搜索时列出命中的分区，点击跳到所属分组并定位到分区。
 */
export function SettingsNav({
  activeGroup,
  onSelectGroup,
  onJumpToSection,
}: {
  activeGroup: string;
  onSelectGroup: (groupId: string) => void;
  onJumpToSection: (sectionId: string) => void;
}) {
  const [keyword, setKeyword] = useState("");

  const results = useMemo(() => {
    const kw = keyword.trim().toLowerCase();
    if (!kw) return [];
    const out: { group: SettingsGroup; section: SettingsSection }[] = [];
    for (const g of SETTINGS_GROUPS) {
      for (const s of g.sections) {
        if (`${s.label} ${g.label} ${s.keywords}`.toLowerCase().includes(kw)) {
          out.push({ group: g, section: s });
        }
      }
    }
    return out;
  }, [keyword]);

  const searching = keyword.trim().length > 0;

  return (
    <nav className="kb-set-nav">
      <h1>设置</h1>
      <p className="kb-set-nav-sub">应用配置与模型服务管理</p>
      <Input
        className="kb-set-search"
        allowClear
        prefix={<Search size={14} />}
        placeholder="搜索设置项"
        value={keyword}
        onChange={(e) => setKeyword(e.target.value)}
        // 回车跳到第一个匹配分区
        onPressEnter={() => results[0] && onJumpToSection(results[0].section.id)}
      />
      {searching ? (
        <>
          {results.map(({ group, section }) => {
            const Icon = section.icon;
            return (
              <a
                key={`${group.id}-${section.id}`}
                className="kb-set-nav-i"
                title={`${group.label} / ${section.label}`}
                onClick={() => onJumpToSection(section.id)}
              >
                <Icon size={15} />
                {section.label}
              </a>
            );
          })}
          {results.length === 0 && <p className="kb-set-nav-empty">没有匹配的设置项</p>}
        </>
      ) : (
        SETTINGS_GROUPS.map((g) => {
          const Icon = g.icon;
          return (
            <a
              key={g.id}
              className={"kb-set-nav-i" + (activeGroup === g.id ? " is-on" : "")}
              onClick={() => onSelectGroup(g.id)}
            >
              <Icon size={15} />
              {g.label}
            </a>
          );
        })
      )}
    </nav>
  );
}
