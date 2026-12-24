import { lazy, Suspense, useEffect, useRef, useState } from "react";
import {
  Card,
  Typography,
  Table,
  message,
  Button,
  Space,
  Modal,
  Form,
  Input,
  Select,
  Popconfirm,
  Switch,
  Radio,
  Tabs,
  ColorPicker,
  Slider,
  Spin,
} from "antd";
import { PlusOutlined, PictureOutlined } from "@ant-design/icons";
import { Trash2, Pencil, LayoutTemplate, Power, Palette, Layers, Puzzle, Bell } from "lucide-react";
import { open } from "@tauri-apps/plugin-dialog";
import { useLocation, useSearchParams } from "react-router-dom";
import { invoke } from "@tauri-apps/api/core";
import type { NoteTemplate, NoteTemplateInput } from "@/types";
import { templateApi, autostartApi, configApi } from "@/lib/api";
import { useAppStore } from "@/store";
import { SyncTabs } from "@/components/settings/SyncTabs";
import { ComponentsSection } from "@/components/settings/ComponentsSection";
import { DataDirSection } from "@/components/settings/DataDirSection";
// 本工程中已由「外部挂载」替代，暂不显示
// import { DocumentSettingsSection } from "@/components/settings/DocumentSettingsSection";
import { FeatureModulesSection } from "@/components/settings/FeatureModulesSection";
import { ShortcutsSection } from "@/components/settings/ShortcutsSection";
import { AppLockSection } from "@/components/applock/AppLockSection";
import { McpHttpSection } from "@/components/settings/McpHttpSection";
import { TiptapEditor } from "@/components/editor";
import { AboutDetails, CommunitySection, SponsorSection } from "@/pages/about";
import { FeedbackSection } from "@/components/feedback/FeedbackSection";
import { SettingsNav, SETTINGS_GROUPS, findGroupBySection } from "@/components/settings/SettingsNav";
import { ThemePicker } from "@/components/settings/ThemePicker";
import { HiddenPinSection } from "@/components/hidden/HiddenPinSection";
import { EditorTypographySection } from "@/components/settings/EditorTypographySection";
// import { ImportSection } from "@/components/settings/ImportSection";
// import { ExportSection } from "@/components/settings/ExportSection";
import { AiModelsSection } from "@/components/settings/AiModelsSection";
import { EmbeddingSection } from "@/components/settings/EmbeddingSection";
import { WebSearchSection } from "@/components/settings/WebSearchSection";
import { WebReachSection } from "@/components/settings/WebReachSection";
import { AsrSection } from "@/components/settings/AsrSection";
import { MCPServerSection } from "@/components/settings/MCPServerSection";
import { OcrSection } from "@/components/settings/OcrSection";
import { ReminderSoundSection } from "@/components/settings/ReminderSoundSection";
import { SnapshotSection } from "@/components/settings/SnapshotSection";
import OrphanAssetsPanel from "@/components/settings/OrphanAssetsPanel";

// 扩展 / 模板库按需加载：只有切到对应 Tab 才拉取，不影响设置页首屏
const ExtensionsView = lazy(() =>
  import("@/pages/extensions").then((m) => ({ default: m.ExtensionsView })),
);
const TemplateLibrary = lazy(() => import("@/pages/extensions/TemplateLibrary"));

/** 复用扩展安装服务、由「扩展」列表统一管理的组件 id（避免两处重复展示） */
const EXTENSION_MANAGED_COMPONENT_IDS = ["ppt-master", "research-assistant"];

const { Text } = Typography;

/**
 * 把回调推迟到浏览器空闲时段。
 * Why: 设置页 mount 时一次性发起 6+ 个 invoke 会跟路由 commit / 编辑器 destroy
 *      抢主线程，造成"点击设置时卡一下"。把这些非首屏关键的 IPC 推到 idle 阶段，
 *      用户先看到骨架 UI，数据陆续填充。
 * 兼容：Webview2 / WKWebView 都支持 requestIdleCallback；不支持时回退到 setTimeout(0)。
 */
type IdleHandle = { kind: "idle"; id: number } | { kind: "timeout"; id: ReturnType<typeof setTimeout> };
type IdleWindow = Window & {
  requestIdleCallback?: (cb: () => void, opts?: { timeout: number }) => number;
  cancelIdleCallback?: (id: number) => void;
};
function scheduleIdle(fn: () => void): IdleHandle {
  const w = window as IdleWindow;
  if (typeof w.requestIdleCallback === "function") {
    return { kind: "idle", id: w.requestIdleCallback(fn, { timeout: 500 }) };
  }
  return { kind: "timeout", id: setTimeout(fn, 0) };
}
function cancelIdle(handle: IdleHandle): void {
  const w = window as IdleWindow;
  if (handle.kind === "idle" && typeof w.cancelIdleCallback === "function") {
    w.cancelIdleCallback(handle.id);
  } else if (handle.kind === "timeout") {
    clearTimeout(handle.id);
  }
}

// ─── 旧 Tab 深链兼容：/settings?tab=xxx → 滚动到对应分区 ────────

const LEGACY_TAB_TARGETS: Record<string, string> = {
  about: "settings-about",
  community: "settings-sponsor",
  plugins: "settings-extensions",
  extensions: "settings-extensions",
  "app-config": "settings-data-dir",
  extras: "settings-sidebar",
  personal: "settings-templates",
  display: "settings-notes-list",
  startup: "settings-startup",
};

/** ─── 笔记列表偏好 ───────────────────────────────────── */

function NotesListSection() {
  const notesRowSpacing = useAppStore((s) => s.notesRowSpacing);
  const notesPageSize = useAppStore((s) => s.notesPageSize);
  const setNotesRowSpacing = useAppStore((s) => s.setNotesRowSpacing);
  const setNotesPageSize = useAppStore((s) => s.setNotesPageSize);

  return (
    <Card
      id="settings-notes-list"
      title={<span className="flex items-center gap-2"><Layers size={16} />笔记列表</span>}
    >
      <div className="flex items-center justify-between py-1">
        <div>
          <div>行距</div>
          <Text type="secondary" style={{ fontSize: 12 }}>同时影响侧栏文件夹树与文档列表的行高。</Text>
        </div>
        <Radio.Group
          size="small"
          optionType="button"
          buttonStyle="solid"
          value={notesRowSpacing}
          onChange={(e) => setNotesRowSpacing(e.target.value)}
          options={[
            { label: "紧凑", value: "compact" },
            { label: "标准", value: "standard" },
            { label: "宽松", value: "comfortable" },
          ]}
        />
      </div>
      <div className="flex items-center justify-between py-1" style={{ marginTop: 8 }}>
        <div>
          <div>每页条数</div>
          <Text type="secondary" style={{ fontSize: 12 }}>文档列表默认每页 30 条，最大 100 条。</Text>
        </div>
        <Select
          size="small"
          style={{ width: 90 }}
          value={notesPageSize}
          onChange={setNotesPageSize}
          options={[12, 20, 30, 50, 100].map((v) => ({ label: String(v), value: v }))}
        />
      </div>
    </Card>
  );
}

/** ─── 外观自定义组件 ─────────────────────────────────── */

function AppearanceSection() {
  const themeOverridesEnabled = useAppStore((s) => s.themeOverridesEnabled);
  const customAccent = useAppStore((s) => s.customAccent);
  const customBgImage = useAppStore((s) => s.customBgImage);
  const customBgDim = useAppStore((s) => s.customBgDim);
  const customBgBlur = useAppStore((s) => s.customBgBlur);
  const customBgFit = useAppStore((s) => s.customBgFit);
  const setThemeOverridesEnabled = useAppStore((s) => s.setThemeOverridesEnabled);
  const setCustomAccent = useAppStore((s) => s.setCustomAccent);
  const setCustomBgImage = useAppStore((s) => s.setCustomBgImage);
  const setCustomBgDim = useAppStore((s) => s.setCustomBgDim);
  const setCustomBgBlur = useAppStore((s) => s.setCustomBgBlur);
  const setCustomBgFit = useAppStore((s) => s.setCustomBgFit);
  const resetThemeOverrides = useAppStore((s) => s.resetThemeOverrides);

  const [bgPicking, setBgPicking] = useState(false);

  async function pickThemeBg() {
    setBgPicking(true);
    try {
      const picked = await open({
        multiple: false,
        filters: [{ name: "图片", extensions: ["png", "jpg", "jpeg", "webp", "gif", "bmp"] }],
      });
      if (typeof picked !== "string") return;
      try {
        const target = await invoke<string>("copy_theme_bg", { srcPath: picked });
        setCustomBgImage(target);
        if (!themeOverridesEnabled) setThemeOverridesEnabled(true);
      } catch {
        setCustomBgImage(picked);
        if (!themeOverridesEnabled) setThemeOverridesEnabled(true);
      }
    } catch (e) {
      message.error(`选择图片失败: ${e}`);
    } finally {
      setBgPicking(false);
    }
  }

  async function clearThemeBg() {
    setCustomBgImage(null);
    try { await invoke("clear_theme_bg"); } catch { /* Phase 1 */ }
  }

  const hasOverrides =
    themeOverridesEnabled || !!customAccent || !!customBgImage ||
    customBgDim !== 0 || customBgBlur !== 0 || customBgFit !== "cover";

  return (
    <Card
      id="settings-appearance"
      title={<span className="flex items-center gap-2"><Palette size={16} />外观自定义</span>}
      extra={<Button size="small" type="link" onClick={resetThemeOverrides} disabled={!hasOverrides}>重置</Button>}
    >
      <div className="py-1">
        <div className="mb-2">主题</div>
        <ThemePicker />
      </div>
      <div className="py-1 mt-2" style={{ borderTop: "1px solid #f0f0f0", paddingTop: 12 }}>
        <div className="flex items-center justify-between">
          <div><div>启用自定义</div><Text type="secondary" style={{ fontSize: 12 }}>关闭后回到当前主题预设；下方调整不会丢失。</Text></div>
          <Switch checked={themeOverridesEnabled} onChange={setThemeOverridesEnabled} />
        </div>
      </div>
      <div className="py-1 mt-2" style={{ borderTop: "1px solid #f0f0f0", paddingTop: 12 }}>
        <div className="flex items-center justify-between">
          <div><div>强调色</div><Text type="secondary" style={{ fontSize: 12 }}>覆盖按钮/选中态/链接等主色。</Text></div>
          <Space>
            <ColorPicker value={customAccent ?? undefined} onChange={(c) => setCustomAccent(c.toHexString())} disabled={!themeOverridesEnabled} showText
              presets={[{ label: "推荐", colors: ["#6366f1","#8b5cf6","#ec4899","#f43f5e","#f97316","#f59e0b","#10b981","#14b8a6","#0ea5e9","#3b82f6"] }]} />
            <Button size="small" type="text" onClick={() => setCustomAccent(null)} disabled={!customAccent}>清除</Button>
          </Space>
        </div>
        <div className="flex items-center gap-2 mt-2" style={{ flexWrap: "wrap" }}>
          <Text type="secondary" style={{ fontSize: 12, marginRight: 4 }}>快速色板</Text>
          {["经典蓝#1677ff","玫瑰#ec4899","紫罗兰#8b5cf6","海洋#0ea5e9","森林#10b981","橙日#f97316","桃粉#fb7185","灰岩#64748b"].map((p) => {
            const [name, color] = p.split("#"); const hex = `#${color}`;
            const active = customAccent?.toLowerCase() === hex.toLowerCase();
            return (<button key={hex} type="button" title={name}
              onClick={() => { setCustomAccent(hex); if (!themeOverridesEnabled) setThemeOverridesEnabled(true); }}
              disabled={!themeOverridesEnabled}
              style={{ width: 22, height: 22, borderRadius: "50%", background: hex,
                border: active ? "2px solid var(--ant-color-text)" : "1px solid rgba(0,0,0,0.15)",
                cursor: themeOverridesEnabled ? "pointer" : "not-allowed", opacity: themeOverridesEnabled ? 1 : 0.4, padding: 0 }} />);
          })}
        </div>
      </div>
      <div className="py-1 mt-2" style={{ borderTop: "1px solid #f0f0f0", paddingTop: 12 }}>
        <div className="flex items-center justify-between">
          <div><div className="flex items-center gap-2"><PictureOutlined style={{ fontSize: 14 }} />背景图</div><Text type="secondary" style={{ fontSize: 12 }}>选择本地图片作为应用背景。</Text></div>
          <Space>
            <Button size="small" onClick={pickThemeBg} loading={bgPicking} disabled={!themeOverridesEnabled}>{customBgImage ? "更换" : "选择图片"}</Button>
            <Button size="small" type="text" onClick={clearThemeBg} disabled={!customBgImage}>清除</Button>
          </Space>
        </div>
        {customBgImage && <Text type="secondary" style={{ fontSize: 12, display: "block", marginTop: 6, wordBreak: "break-all" }}>当前：{customBgImage}</Text>}
      </div>
      <div className="py-1 mt-2" style={{ borderTop: "1px solid #f0f0f0", paddingTop: 12 }}>
        <div className="flex items-center justify-between mb-1"><div><div>背景遮罩</div><Text type="secondary" style={{ fontSize: 12 }}>在背景图上叠半透明色，保证文字对比度。</Text></div><Text style={{ fontSize: 12 }}>{Math.round(customBgDim * 100)}%</Text></div>
        <Slider min={0} max={1} step={0.05} value={customBgDim} onChange={setCustomBgDim} disabled={!themeOverridesEnabled || !customBgImage} tooltip={{ formatter: (v) => `${Math.round((v ?? 0) * 100)}%` }} />
      </div>
      <div className="py-1 mt-2" style={{ borderTop: "1px solid #f0f0f0", paddingTop: 12 }}>
        <div className="flex items-center justify-between"><div><div>背景适配</div><Text type="secondary" style={{ fontSize: 12 }}>控制背景图的缩放/排布方式。</Text></div>
          <Select value={customBgFit} onChange={setCustomBgFit} disabled={!themeOverridesEnabled || !customBgImage} style={{ width: 140 }}
            options={[{ label: "覆盖（裁切）", value: "cover" },{ label: "包含（留白）", value: "contain" },{ label: "原始大小", value: "center" },{ label: "平铺", value: "repeat" }]} /></div>
      </div>
      <div className="py-1 mt-2" style={{ borderTop: "1px solid #f0f0f0", paddingTop: 12 }}>
        <div className="flex items-center justify-between mb-1"><div><div>背景模糊</div><Text type="secondary" style={{ fontSize: 12 }}>高斯模糊背景图（0=关闭）。</Text></div><Text style={{ fontSize: 12 }}>{customBgBlur}px</Text></div>
        <Slider min={0} max={30} step={1} value={customBgBlur} onChange={setCustomBgBlur} disabled={!themeOverridesEnabled || !customBgImage} tooltip={{ formatter: (v) => `${v ?? 0}px` }} />
      </div>
    </Card>
  );
}/** 插件设置 Tab 的 DOM 挂载器（参考 PluginPanelViewPage 模式） */
function DesktopSettingsPage() {
  // 模板管理状态
  const [tplList, setTplList] = useState<NoteTemplate[]>([]);
  const [tplLoading, setTplLoading] = useState(false);
  const [tplModalOpen, setTplModalOpen] = useState(false);
  const [editingTpl, setEditingTpl] = useState<NoteTemplate | null>(null);
  const [tplForm] = Form.useForm<NoteTemplateInput>();

  // 启动设置
  const [autostartEnabled, setAutostartEnabled] = useState(false);
  const [startMinimized, setStartMinimized] = useState(false);
  const [autostartLoading, setAutostartLoading] = useState(false);
  const [startMinimizedLoading, setStartMinimizedLoading] = useState(false);
  // 关闭按钮行为：ask=每次询问 / minimize=最小化到托盘 / exit=直接退出
  const [closeAction, setCloseAction] = useState<"ask" | "minimize" | "exit">(
    "ask",
  );

  async function loadTemplates() {
    setTplLoading(true);
    try {
      const list = await templateApi.list();
      setTplList(list);
    } catch (e) {
      message.error(`加载模板失败: ${e}`);
    } finally {
      setTplLoading(false);
    }
  }

  function openAddTemplate() {
    setEditingTpl(null);
    tplForm.resetFields();
    setTplModalOpen(true);
  }

  function openEditTemplate(tpl: NoteTemplate) {
    setEditingTpl(tpl);
    tplForm.setFieldsValue({
      name: tpl.name,
      description: tpl.description,
      content: tpl.content,
    });
    setTplModalOpen(true);
  }

  async function handleTemplateSave() {
    try {
      const values = await tplForm.validateFields();
      if (editingTpl) {
        await templateApi.update(editingTpl.id, values);
        message.success("模板已更新");
      } else {
        await templateApi.create(values);
        message.success("模板已创建");
      }
      setTplModalOpen(false);
      loadTemplates();
    } catch (e) {
      if (e && typeof e === "object" && "errorFields" in e) return;
      message.error(`保存失败: ${e}`);
    }
  }

  async function handleDeleteTemplate(id: number) {
    try {
      await templateApi.delete(id);
      message.success("模板已删除");
      loadTemplates();
    } catch (e) {
      message.error(`删除失败: ${e}`);
    }
  }

  // ─── 左侧分组导航与右侧滚动区 ──────────────────────
  const scrollRef = useRef<HTMLDivElement | null>(null);
  const [activeGroup, setActiveGroup] = useState(SETTINGS_GROUPS[0].id);
  /** 待定位的分区 id：先切到所属分组，等该分区挂载后再滚动高亮 */
  const [pendingScroll, setPendingScroll] = useState<string | null>(null);

  function goToSection(id: string) {
    const g = findGroupBySection(id);
    if (g) setActiveGroup(g);
    setPendingScroll(id);
  }

  function selectGroup(groupId: string) {
    setPendingScroll(null);
    setActiveGroup(groupId);
    scrollRef.current?.scrollTo({ top: 0 });
  }

  useEffect(() => {
    const id = pendingScroll;
    if (!id) return;
    let tries = 0;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const attempt = () => {
      const el = document.getElementById(id);
      if (!el) {
        if (++tries <= 20) timer = setTimeout(attempt, 30);
        else setPendingScroll(null);
        return;
      }
      el.scrollIntoView({ behavior: "smooth", block: "start" });
      el.classList.add("settings-target-flash");
      setTimeout(() => el.classList.remove("settings-target-flash"), 1800);
      setPendingScroll(null);
    };
    timer = setTimeout(attempt, 0);
    return () => clearTimeout(timer);
  }, [pendingScroll, activeGroup]);

  // 旧深链 /settings?tab=xxx → 切到对应分组并定位到分区
  const [searchParams] = useSearchParams();
  useEffect(() => {
    const tab = searchParams.get("tab");
    if (!tab) return;
    const target = LEGACY_TAB_TARGETS[tab];
    if (target) {
      const raf = requestAnimationFrame(() => goToSection(target));
      return () => cancelAnimationFrame(raf);
    }
  }, [searchParams]);

  // 从其他页面带 state.scrollTo 跳转过来时，切到对应分组并定位到分区
  const location = useLocation();
  useEffect(() => {
    const target = (location.state as { scrollTo?: string } | null)?.scrollTo;
    if (!target) return;
    const raf = requestAnimationFrame(() => goToSection(target));
    return () => cancelAnimationFrame(raf);
  }, [location.state]);

  useEffect(() => {
    // 把 6 个并发 invoke 推迟到 idle：从文档页切过来时主线程要先吃掉一帧的
    // 路由 commit + Tiptap destroy，立即并发 IPC 会让首屏明显卡顿。
    // idle 后再跑，用户视觉上"先看到 UI、再陆续填充数据"。
    const handle = scheduleIdle(() => {
      // loadFolders 已由 foldersRefreshTick useEffect 在首次挂载时触发
      loadTemplates();
      // 读取启动设置：autostart 状态来自系统注册项，start_minimized 存在 app_config 表
      autostartApi.isEnabled().then(setAutostartEnabled).catch(() => {});
      configApi
        .get("start_minimized")
        .then((v) => setStartMinimized(v === "1"))
        .catch(() => {});
      configApi
        .get("window.close_action")
        .then((v) => {
          if (v === "minimize" || v === "exit" || v === "ask") {
            setCloseAction(v);
          }
        })
        .catch(() => {});
    });
    return () => cancelIdle(handle);
  }, []);

  async function handleAutostartToggle(next: boolean) {
    setAutostartLoading(true);
    try {
      if (next) await autostartApi.enable();
      else await autostartApi.disable();
      setAutostartEnabled(next);
      message.success(next ? "已开启开机启动" : "已关闭开机启动");
    } catch (e) {
      message.error(`设置失败: ${e}`);
    } finally {
      setAutostartLoading(false);
    }
  }

  async function handleStartMinimizedToggle(next: boolean) {
    setStartMinimizedLoading(true);
    try {
      await configApi.set("start_minimized", next ? "1" : "0");
      setStartMinimized(next);
    } catch (e) {
      message.error(`保存失败: ${e}`);
    } finally {
      setStartMinimizedLoading(false);
    }
  }

  async function handleCloseActionChange(next: "ask" | "minimize" | "exit") {
    try {
      await configApi.set("window.close_action", next);
      setCloseAction(next);
    } catch (e) {
      message.error(`保存失败: ${e}`);
    }
  }

  return (
    <div className="editor-page kb-settings">
      <SettingsNav
        activeGroup={activeGroup}
        onSelectGroup={selectGroup}
        onJumpToSection={goToSection}
      />

      <div className="kb-set-scroll" ref={scrollRef}>
        <div className="kb-set-inner">
          {/* ══════════════ 系统设置 ══════════════ */}
          {activeGroup === "system" && (
            <>
              {/* 系统信息 */}
              <div id="settings-about">
                <AboutDetails
                  showHeader={false}
                  showAnchorNav={false}
                  showSettingsButton={false}
                  sections={{ community: false, sponsor: false }}
                />
              </div>

              {/* 启动设置 */}
              <div id="settings-startup">
                <Card
                  title={
                    <span className="flex items-center gap-2">
                      <Power size={16} />
                      启动设置
                    </span>
                  }
                >
                <div className="grid grid-cols-2 gap-6 py-1">
                  <div className="flex items-center justify-between gap-4">
                    <div>
                      <div>开机自动启动</div>
                      <Text type="secondary" style={{ fontSize: 12 }}>
                        登录系统后自动打开 Pomegranate，用于定时提醒等后台任务
                      </Text>
                    </div>
                    <Switch
                      checked={autostartEnabled}
                      loading={autostartLoading}
                      onChange={handleAutostartToggle}
                    />
                  </div>
                  <div className="flex items-center justify-between gap-4">
                    <div>
                      <div>启动时最小化到托盘</div>
                      <Text type="secondary" style={{ fontSize: 12 }}>
                        仅在开机自动启动时生效；手动双击打开仍会正常显示窗口
                      </Text>
                    </div>
                    <Switch
                      checked={startMinimized}
                      loading={startMinimizedLoading}
                      disabled={!autostartEnabled}
                      onChange={handleStartMinimizedToggle}
                    />
                  </div>
                </div>
                <div
                  className="py-1 mt-2"
                  style={{ borderTop: "1px solid #f0f0f0", paddingTop: 12 }}
                >
                  <div className="flex items-start justify-between gap-3">
                    <div style={{ flex: 1 }}>
                      <div>关闭窗口时</div>
                      <Text type="secondary" style={{ fontSize: 12 }}>
                        点击右上角关闭按钮的行为。选"每次询问"会弹出三选一对话框。
                      </Text>
                    </div>
                    <Radio.Group
                      value={closeAction}
                      onChange={(e) => handleCloseActionChange(e.target.value)}
                      optionType="button"
                      buttonStyle="solid"
                    >
                      <Radio.Button value="ask">每次询问</Radio.Button>
                      <Radio.Button value="minimize">最小化到托盘</Radio.Button>
                      <Radio.Button value="exit">直接退出</Radio.Button>
                    </Radio.Group>
                  </div>
                </div>
                </Card>
              </div>

              {/* 应用启动锁 */}
              <AppLockSection />

              {/* 隐藏文档访问保护 */}
              <div id="settings-hidden-pin">
                <HiddenPinSection />
              </div>

              {/* 赞赏支持（含社区 / 反馈） */}
              <div id="settings-sponsor">
                <SponsorSection />
                <CommunitySection />
                <FeedbackSection />
              </div>
            </>
          )}

          {/* ══════════════ 数据&同步 ══════════════ */}
          {activeGroup === "data-sync" && (
            <>
              {/* 数据目录 */}
              <div id="settings-data-dir">
                <DataDirSection />
              </div>

              {/* 孤儿素材清理 */}
              <div id="settings-orphan-assets">
                <OrphanAssetsPanel />
              </div>

              {/* 数据同步与备份 */}
              <div id="settings-sync">
                <SyncTabs />
              </div>

              {/* 历史版本 */}
              <div id="settings-snapshots">
                <SnapshotSection />
              </div>
            </>
          )}

          {/* ══════════════ 扩展设置 ══════════════ */}
          {activeGroup === "extensions" && (
            <>
              {/* 侧边栏 */}
              <div id="settings-sidebar">
                <FeatureModulesSection title="侧边栏" />
              </div>

              {/* 扩展与组件（统一管理组件 / 扩展 / 模板库） */}
              <div id="settings-extensions">
                <Card
                  title={
                    <span className="flex items-center gap-2">
                      <Puzzle size={16} />
                      扩展与组件
                    </span>
                  }
                >
                  <Tabs
                    items={[
                      {
                        key: "components",
                        label: "组件",
                        children: (
                          <ComponentsSection
                            compact
                            hiddenIds={EXTENSION_MANAGED_COMPONENT_IDS}
                          />
                        ),
                      },
                      {
                        key: "extensions",
                        label: "扩展",
                        children: (
                          <Suspense
                            fallback={
                              <div className="flex justify-center py-12">
                                <Spin />
                              </div>
                            }
                          >
                            <ExtensionsView />
                          </Suspense>
                        ),
                      },
                      {
                        key: "templates",
                        label: "模板库",
                        children: (
                          <Suspense
                            fallback={
                              <div className="flex justify-center py-12">
                                <Spin />
                              </div>
                            }
                          >
                            <TemplateLibrary />
                          </Suspense>
                        ),
                      },
                    ]}
                  />
                </Card>
              </div>

              {/* 本地 OCR */}
              <OcrSection />
            </>
          )}

          {/* ══════════════ 文档设置 ══════════════ */}
          {activeGroup === "document" && (
            <>
              {/* 笔记列表 */}
              <NotesListSection />

              {/* 文档模板 */}
              <Card
                id="settings-templates"
                title={
                  <span className="flex items-center gap-2">
                    <LayoutTemplate size={16} />
                    文档模板
                  </span>
                }
                extra={
                  <Button
                    type="primary"
                    size="small"
                    icon={<PlusOutlined />}
                    onClick={openAddTemplate}
                  >
                    新建模板
                  </Button>
                }
              >
                <Table
                  columns={[
                    { title: "模板名称", dataIndex: "name", key: "name" },
                    {
                      title: "描述",
                      dataIndex: "description",
                      key: "description",
                      ellipsis: true,
                      render: (text: string) => (
                        <Text type="secondary" style={{ fontSize: 12 }}>
                          {text || "—"}
                        </Text>
                      ),
                    },
                    {
                      title: "操作",
                      key: "action",
                      width: 100,
                      render: (_: unknown, record: NoteTemplate) => (
                        <Space size="small">
                          <Button type="text" size="small" icon={<Pencil size={14} />} onClick={() => openEditTemplate(record)} />
                          <Popconfirm title="确认删除此模板？" onConfirm={() => handleDeleteTemplate(record.id)}>
                            <Button type="text" size="small" danger icon={<Trash2 size={14} />} />
                          </Popconfirm>
                        </Space>
                      ),
                    },
                  ]}
                  dataSource={tplList}
                  rowKey="id"
                  loading={tplLoading}
                  pagination={false}
                  size="small"
                />
              </Card>

              {/* 编辑器排版 */}
              <div id="settings-editor">
                <EditorTypographySection />
              </div>
            </>
          )}

          {/* ══════════════ 显示&操作 ══════════════ */}
          {activeGroup === "display-actions" && (
            <>
              {/* 待办提醒 */}
              <Card
                id="settings-task-reminder"
                title={
                  <span className="flex items-center gap-2">
                    <Bell size={16} />
                    待办提醒
                  </span>
                }
              >
                <ReminderSoundSection />
              </Card>

              {/* 外观自定义 */}
              <AppearanceSection />

              {/* 全局快捷键 */}
              <div id="settings-shortcuts">
                <ShortcutsSection />
              </div>
            </>
          )}

          {/* ══════════════ AI 配置 ══════════════ */}
          {activeGroup === "ai" && (
            <>
              {/* 模型服务（AI 模型 / Embedding / 网络检索） */}
              <AiModelsSection />
              <EmbeddingSection />
              <WebSearchSection />
              <WebReachSection />

              {/* MCP 服务器（含 MCP HTTP 服务） */}
              <MCPServerSection />
              <McpHttpSection />

              {/* 语音识别 */}
              <AsrSection />
            </>
          )}
        </div>
      </div>

      {/* 模板编辑弹窗 */}
      <Modal
        title={editingTpl ? "编辑模板" : "新建模板"}
        open={tplModalOpen}
        onOk={handleTemplateSave}
        onCancel={() => setTplModalOpen(false)}
        okText="保存"
        cancelText="取消"
        destroyOnHidden
        width={820}
        styles={{ body: { maxHeight: "calc(100vh - 240px)", overflow: "auto" } }}
      >
        <Form form={tplForm} layout="vertical" className="mt-4">
          <Form.Item name="name" label="模板名称" rules={[{ required: true, message: "请输入模板名称" }]}>
            <Input placeholder="如：会议记录" />
          </Form.Item>
          <Form.Item name="description" label="描述" initialValue="">
            <Input placeholder="简要描述模板用途" />
          </Form.Item>
          <Form.Item
            name="content"
            label={
              <div className="flex items-center justify-between w-full">
                <span>模板内容</span>
                <span style={{ fontSize: 12, color: "var(--ant-color-text-tertiary)", fontWeight: "normal" }}>
                  可用变量：{"{{date}} / {{time}} / {{datetime}} / {{weekday}} / {{year}} / {{month}} / {{day}} / {{title}}"}
                </span>
              </div>
            }
            initialValue=""
            valuePropName="content"
          >
            <TiptapEditor content="" onChange={() => {}} placeholder="输入模板内容（支持富文本），创建文档时将自动填充" />
          </Form.Item>
        </Form>
      </Modal>

    </div>
  );
}

import { useIsMobile } from "@/hooks/useIsMobile";
import { MobileMe } from "./MobileMe";

export default function SettingsPage() {
  const isMobile = useIsMobile();
  return isMobile ? <MobileMe /> : <DesktopSettingsPage />;
}
