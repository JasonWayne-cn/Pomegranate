import { useState, useEffect, useRef, useCallback, useMemo } from "react";
import {
  Button,
  Input,
  InputNumber,
  Empty,
  message,
  Modal,
  Popover,
  Select,
  Switch,
  Checkbox,
  Tree,
  Tooltip,
  theme as antdTheme,
} from "antd";
import {
  Send,
  StopCircle,
  BookOpen,
  Edit3,
  Wrench,
  Paperclip,
  Save,
  Settings2,
  X,
  Copy,
  Quote,
  GitBranch,
  ChevronsDownUp,
  FolderOpen,
  UserRound,
} from "lucide-react";
import { CloseCircleFilled } from "@ant-design/icons";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { useNavigate, useLocation, useSearchParams } from "react-router-dom";
import {
  aiChatApi,
  aiModelApi,
  noteApi,
  aiAttachmentApi,
  folderApi,
  dailyApi,
  promptApi,
} from "@/lib/api";
import { useAppStore } from "@/store";
import type {
  AgentPlanItem,
  AiApprovalRequest,
  AiMessage,
  AiModel,
  AiPlanUpdated,
  AttachmentPreview,
  DailyEntry,
  Folder,
  MessageAttachment,
  Note,
  PromptTemplate,
  SkillCall,
} from "@/types";
import { AttachmentChip } from "@/components/ai/AttachmentChip";
import { AskNav } from "@/components/ai/AskNav";
import { useStickToBottom } from "@/hooks/useStickToBottom";
import { MicButton } from "@/components/MicButton";
import { useAiChatStore } from "@/store/aiChat";
import { TurnCard } from "@/components/ai/TurnCard";
import {
  liveAppendReasoning,
  liveAppendToken,
  liveStartRound,
  liveUpsertCall,
  newLiveTurn,
  turnFromLive,
  turnFromMessage,
  describeTool,
  type LiveTurn,
} from "@/components/ai/turnModel";

/** 多附件总字符上限：超过则阻止再加，避免炸 context window */
const TOTAL_ATTACHMENT_CHAR_LIMIT = 80_000;

/** 把前端 AttachmentPreview 转成后端期望的 MessageAttachment（按 kind 分发字段） */
function previewToMessageAttachment(a: AttachmentPreview): MessageAttachment {
  switch (a.kind) {
    case "excel":
      return {
        kind: "excel",
        filePath: a.filePath,
        displayName: a.displayName,
        markdown: a.markdown,
        totalRows: a.totalRows,
        truncatedSheets: a.truncatedSheets,
      };
    case "text":
      return {
        kind: "text",
        filePath: a.filePath,
        displayName: a.displayName,
        content: a.content,
        truncated: a.truncated,
      };
    case "pdf":
      return {
        kind: "pdf",
        filePath: a.filePath,
        displayName: a.displayName,
        content: a.content,
        truncated: a.truncated,
      };
  }
}
import { useContextMenu } from "@/hooks/useContextMenu";
import {
  ContextMenuOverlay,
  type ContextMenuEntry,
} from "@/components/ui/ContextMenuOverlay";

const { TextArea } = Input;

/**
 * 显示 AI 相关错误：
 * - 多行（含 \n）用 Modal.error，保留换行、可细读
 * - 单行用短 toast
 */
function showAiError(err: unknown) {
  const raw = String(err ?? "未知错误");
  if (raw.includes("\n")) {
    Modal.error({
      title: "AI 请求失败",
      content: (
        <pre
          style={{
            whiteSpace: "pre-wrap",
            wordBreak: "break-word",
            fontFamily: "inherit",
            margin: 0,
            maxHeight: 360,
            overflow: "auto",
          }}
        >
          {raw}
        </pre>
      ),
      width: 520,
    });
  } else {
    message.error(`发送失败: ${raw}`);
  }
}

/**
 * 工具轮次用尽后的续跑指令。
 * 作为一条普通用户消息发送，模型凭完整历史（含此前全部工具结果）从中断处继续。
 */
const CONTINUE_PROMPT =
  "请从中断处继续完成刚才的任务，不要重复已完成的部分；需要时继续调用工具。";

function DesktopAiChatPage() {
  const { token } = antdTheme.useToken();
  const navigate = useNavigate();
  const location = useLocation();
  const [searchParams, setSearchParams] = useSearchParams();

  // 对话列表与选中会话放共享 store：左侧历史面板（AiPanel）与右侧问答区同源
  const conversations = useAiChatStore((s) => s.conversations);
  const activeConvId = useAiChatStore((s) => s.activeConvId);
  const setActiveConvId = useAiChatStore((s) => s.setActiveConvId);
  const loadConversations = useAiChatStore((s) => s.loadConversations);
  const createConversation = useAiChatStore((s) => s.createConversation);
  const updateConversationModel = useAiChatStore((s) => s.updateConversationModel);
  const updateAgentSettings = useAiChatStore((s) => s.updateAgentSettings);

  // AI 写权限：控制内置 MCP 写工具能否被 AI 调用（后端 app_config 为真相源）
  const aiWritable = useAppStore((s) => s.aiWritable);
  const setAiWritable = useAppStore((s) => s.setAiWritable);
  const loadAiWritable = useAppStore((s) => s.loadAiWritable);

  const [messages, setMessages] = useState<AiMessage[]>([]);
  const [models, setModels] = useState<AiModel[]>([]);
  const [inputText, setInputText] = useState("");
  // 智能模式：默认开启 = 让 LLM 自己调 search_notes / list_tags / get_today_tasks
  // 等内置工具 + 所有外部 MCP 工具。关掉就是纯聊天（不接入任何知识库）。
  //
  // 设计上不再区分"RAG 模式 / Skills 模式"——RAG 本质就是预先调一次 search_notes，
  // Skills 让 LLM 按需调，是 RAG 的超集。把选择权交给 LLM，用户只管开关。
  const [useSkills, setUseSkills] = useState(true);
  const [streaming, setStreaming] = useState(false);
  // 截断自动续写进行中（A4）：后端 finish_reason=length 时自动追加请求
  const [continuing, setContinuing] = useState(false);
  // 流式中的这一轮：思考 / 各轮工具调用 / 正在写的回答，统一累积成 LiveTurn，
  // 再交给 TurnCard 渲染成和历史消息完全一致的卡片。
  const [liveTurn, setLiveTurn] = useState<LiveTurn | null>(null);
  // 附加文档（A 方向）：当前对话的 attached_note_ids 对应的完整文档对象
  const [attachedNotes, setAttachedNotes] = useState<Note[]>([]);
  const [attachOpen, setAttachOpen] = useState(false);
  // 归档（B 方向）：把对话存为文档的 Modal
  const [archiveOpen, setArchiveOpen] = useState(false);
  const [archiveTitle, setArchiveTitle] = useState("");
  const [archiving, setArchiving] = useState(false);
  // 路线 A 会话附件：当前输入框「待发送」的附件列表（Excel/Text/PDF 混合），发送后清空
  const [pendingAttachments, setPendingAttachments] = useState<AttachmentPreview[]>([]);
  const [attachingFile, setAttachingFile] = useState(false);
  // 会话级 Agent 设置（工具轮数 / 超时 / 外部 MCP 开关）
  const [agentOpen, setAgentOpen] = useState(false);
  const [agentSaving, setAgentSaving] = useState(false);
  const [agentDraft, setAgentDraft] = useState<{
    rounds: number;
    timeout: number;
    mcp: boolean;
    approval: "ask" | "auto" | "never";
    plan: boolean;
  }>({
    rounds: 20,
    timeout: 30,
    mcp: true,
    approval: "ask",
    plan: false,
  });

  // 写工具审批：后端 emit ai:approval_request，前端弹窗应答
  const [approvalRequest, setApprovalRequest] = useState<AiApprovalRequest | null>(null);
  const [approvalBusy, setApprovalBusy] = useState(false);
  // 计划/待办：会话级状态，后端 emit ai:plan_updated 时同步
  const [plan, setPlan] = useState<{ active: boolean; items: AgentPlanItem[] }>({
    active: false,
    items: [],
  });
  // 模型请求瞬时失败自动重试的提示
  const [retrying, setRetrying] = useState<{ attempt: number; max: number } | null>(null);
  // 审批参数美化（解析不了就原样展示）
  const approvalArgs = useMemo(() => {
    if (!approvalRequest) return "";
    try {
      return JSON.stringify(JSON.parse(approvalRequest.argsJson), null, 2);
    } catch {
      return approvalRequest.argsJson;
    }
  }, [approvalRequest]);

  // 角色预设（复用提示词库）：选中后由后端把正文追加到 system prompt 末尾
  const [presets, setPresets] = useState<PromptTemplate[]>([]);

  // 文件夹范围（scope_folder_ids）：限定本对话的 RAG / 工具检索范围（可多选）
  const [scopeOpen, setScopeOpen] = useState(false);
  const [folders, setFolders] = useState<Folder[]>([]);
  const [scopePick, setScopePick] = useState<number[]>([]);

  // 范围 chip 需要显示文件夹名：进入页面就先拉一次文件夹树
  useEffect(() => {
    folderApi
      .list()
      .then(setFolders)
      .catch(() => setFolders([]));
  }, []);

  const folderNameById = useMemo(() => {
    const map = new Map<number, string>();
    const walk = (list: Folder[]) => {
      for (const f of list) {
        map.set(f.id, f.name);
        if (f.children?.length) walk(f.children);
      }
    };
    walk(folders);
    return map;
  }, [folders]);


  // 会话切换 / 列表刷新时，同步计划面板（后端会话字段是真相源）
  useEffect(() => {
    const conv = conversations.find((c) => c.id === activeConvId);
    setPlan({
      active: conv?.agent_plan_mode ?? false,
      items: conv?.agent_plan ?? [],
    });
  }, [activeConvId, conversations]);

  // 「全部收起」按钮每点一次 +1，TurnCard 据此收起执行过程
  const [collapseSignal, setCollapseSignal] = useState(0);

  // 编辑重发：被编辑的提问；不为空时发送会先撤回它及之后的消息
  const [editingFrom, setEditingFrom] = useState<AiMessage | null>(null);

  // ─── 消息气泡右键菜单 ────────────────────────
  const msgCtx = useContextMenu<AiMessage>();

  const msgMenuItems: ContextMenuEntry[] = useMemo(() => {
    const m = msgCtx.state.payload;
    if (!m) return [];
    return [
      {
        key: "copy",
        label: "复制内容",
        icon: <Copy size={13} />,
        onClick: () => {
          msgCtx.close();
          navigator.clipboard
            .writeText(m.content)
            .then(() => message.success("已复制"))
            .catch((e) => message.error(`复制失败：${e}`));
        },
      },
      {
        key: "copy-quote",
        label: "复制为引用块",
        icon: <Quote size={13} />,
        onClick: () => {
          msgCtx.close();
          // 每行前加 "> " 转 markdown 引用，方便贴回文档保留出处
          const quoted = m.content
            .split("\n")
            .map((line) => `> ${line}`)
            .join("\n");
          navigator.clipboard
            .writeText(quoted)
            .then(() => message.success("已复制为引用"))
            .catch((e) => message.error(`复制失败：${e}`));
        },
      },
      // A2：从这条回答分叉出新会话（只复制到当前消息为止）
      ...(m.role === "assistant" && activeConvId
        ? [
            {
              key: "fork",
              label: "从这里分叉",
              icon: <GitBranch size={13} />,
              onClick: async () => {
                msgCtx.close();
                try {
                  const conv = await aiChatApi.forkConversation(
                    activeConvId,
                    m.id,
                  );
                  await loadConversations();
                  setActiveConvId(conv.id);
                  message.success("已从该回答分叉");
                } catch (e) {
                  message.error(`分叉失败：${e}`);
                }
              },
            } satisfies ContextMenuEntry,
          ]
        : []),
    ];
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [msgCtx.state.payload, activeConvId]);

  // A3：消息滚动容器 + 提问导航；同时负责「用户上滚时不自动跟底」
  const {
    ref: listRef,
    onScroll: handleListScroll,
    shouldStick,
    scrollToBottom,
    forceStick,
  } = useStickToBottom<HTMLDivElement>(160);
  const userQuestions = useMemo(
    () =>
      messages
        .filter((m) => m.role === "user")
        .map((m) => ({ id: m.id, text: m.content })),
    [messages],
  );

  // A3：Alt+↑/↓ 跳上/下一条提问（输入框 / 文本域聚焦时不拦截）
  useEffect(() => {
    function onKey(e: KeyboardEvent) {
      if (!e.altKey || (e.key !== "ArrowUp" && e.key !== "ArrowDown")) return;
      const target = e.target as HTMLElement | null;
      const tag = target?.tagName;
      if (tag === "INPUT" || tag === "TEXTAREA" || target?.isContentEditable) {
        return;
      }
      const container = listRef.current;
      if (!container) return;
      e.preventDefault();

      const tops = userQuestions.map((q) => {
        const el = container.querySelector<HTMLElement>(`#ask-${q.id}`);
        return el ? el.offsetTop : null;
      });
      const y = container.scrollTop;
      let targetTop: number | null = null;
      if (e.key === "ArrowDown") {
        for (const t of tops) {
          if (t != null && t > y + 24) {
            targetTop = t;
            break;
          }
        }
      } else {
        for (let i = tops.length - 1; i >= 0; i--) {
          const t = tops[i];
          if (t != null && t < y - 24) {
            targetTop = t;
            break;
          }
        }
      }
      if (targetTop != null) {
        container.scrollTo({
          top: Math.max(0, targetTop - 16),
          behavior: "smooth",
        });
      }
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [userQuestions]);
  // 跟踪组件挂载状态（防 setState on unmounted）
  const mountedRef = useRef(true);
  // activeConvId 的 ref 镜像 —— 给 ai:done handler 用，避免 mount-once useEffect 闭包陷阱
  const activeConvIdRef = useRef<number | null>(null);

  // 初始化
  useEffect(() => {
    loadConversations().catch((e) => console.error("加载对话列表失败:", e));
    loadModels();
    void loadAiWritable();
    promptApi
      .list(true)
      .then(setPresets)
      .catch(() => setPresets([]));
    return () => {
      mountedRef.current = false;
    };
  }, []);

  // ─── 全局 ai:* 事件监听（mount once） ─────────────────────────
  //
  // 历史 bug：之前在 handleSend 里 await listen() 4 次再 await sendMessage。
  // - 切走时 useEffect cleanup → unlisten → 流式 token 丢失 → 切回只能 loadMessages
  //   看到完整答案，streaming 期间 UI 一直空白
  // - 4 次串行 await listen() 的 100~200ms 注册延迟期间如果上游就开始流，可能丢前几个 token
  //
  // 修复：listen 提到顶层，整个组件生命周期内只注册一次。
  // 切走 → 组件 unmount → cleanup unlisten；切回 mount → 重新 listen，无需依赖 send。
  // 各 setter 是 stable 引用，闭包陷阱不存在；activeConvId 通过 ref 镜像拿最新。
  useEffect(() => {
    let unlistens: UnlistenFn[] = [];
    let cancelled = false;

    (async () => {
      /** 事件可能在 handleSend 之前/之后到达，统一保证 LiveTurn 已存在 */
      const withLive = (fn: (t: LiveTurn) => LiveTurn) => {
        setLiveTurn((prev) =>
          fn(prev ?? newLiveTurn(activeConvIdRef.current ?? 0)),
        );
      };

      const tokenUnlisten = await listen<string>("ai:token", (event) => {
        setRetrying(null);
        withLive((t) => liveAppendToken(t, event.payload));
      });
      // 推理模型的思考过程：单独通道，展示在「思考过程」折叠块里
      const reasoningUnlisten = await listen<string>(
        "ai:reasoning",
        (event) => {
          withLive((t) => liveAppendReasoning(t, event.payload));
        },
      );
      // 新一轮工具调用开始，时间线按 round 分组
      const roundUnlisten = await listen<number>("ai:round", (event) => {
        withLive((t) => liveStartRound(t, event.payload));
      });
      // tool_call 事件可能多次触发（running → ok/error），按 id upsert
      const toolCallUnlisten = await listen<SkillCall>(
        "ai:tool_call",
        (event) => {
          withLive((t) => liveUpsertCall(t, event.payload));
        },
      );
      // A4：回答因长度截断、后端自动续写时提示「继续生成…」
      const continuingUnlisten = await listen("ai:continuing", () => {
        setContinuing(true);
      });
      const doneUnlisten = await listen("ai:done", async () => {
        setStreaming(false);
        setContinuing(false);
        setLiveTurn(null);
        setRetrying(null);
        setApprovalRequest(null);
        const conv = activeConvIdRef.current;
        if (conv) {
          await loadMessages(conv);
          await loadConversations().catch((e) =>
            console.error("加载对话列表失败:", e),
          );
        }
      });
      const errorUnlisten = await listen<string>("ai:error", (event) => {
        setStreaming(false);
        setContinuing(false);
        setLiveTurn(null);
        setRetrying(null);
        setApprovalRequest(null);
        message.error(`AI 错误: ${event.payload}`);
      });
      // 设置页/其它窗口新增、编辑、删除模型后刷新下拉列表
      const modelsChangedUnlisten = await listen("ai:models-changed", () => {
        void loadModels();
      });
      // 写工具审批：弹窗让用户允许一次 / 本会话自动允许 / 拒绝
      const approvalUnlisten = await listen<AiApprovalRequest>(
        "ai:approval_request",
        (event) => {
          if (event.payload.conversationId !== activeConvIdRef.current) return;
          setApprovalBusy(false);
          setApprovalRequest(event.payload);
        },
      );
      // 计划/待办更新：同步侧栏状态并刷新会话列表（保存 active/items）
      const planUnlisten = await listen<AiPlanUpdated>(
        "ai:plan_updated",
        (event) => {
          if (event.payload.conversationId !== activeConvIdRef.current) return;
          setPlan({
            active: event.payload.active,
            items: event.payload.items ?? [],
          });
          loadConversations().catch((e) =>
            console.error("刷新会话计划失败:", e),
          );
        },
      );
      // 模型请求瞬时失败后的自动重试提示
      const retryUnlisten = await listen<{
        conversationId: number;
        attempt: number;
        max: number;
      }>("ai:retrying", (event) => {
        if (event.payload.conversationId !== activeConvIdRef.current) return;
        setRetrying({ attempt: event.payload.attempt, max: event.payload.max });
      });
      // 连续重复工具调用提醒（后端已插入提示，这里只做用户可见的轻提示）
      const repeatUnlisten = await listen<{ conversationId: number }>(
        "ai:repeat_warning",
        (event) => {
          if (event.payload.conversationId !== activeConvIdRef.current) return;
          message.warning("检测到重复的工具调用，已提醒模型调整策略");
        },
      );

      if (cancelled) {
        // 注册期间已 unmount，立即解绑
        tokenUnlisten();
        reasoningUnlisten();
        roundUnlisten();
        toolCallUnlisten();
        continuingUnlisten();
        doneUnlisten();
        errorUnlisten();
        modelsChangedUnlisten();
        approvalUnlisten();
        planUnlisten();
        retryUnlisten();
        repeatUnlisten();
      } else {
        unlistens = [
          tokenUnlisten,
          reasoningUnlisten,
          roundUnlisten,
          toolCallUnlisten,
          continuingUnlisten,
          doneUnlisten,
          errorUnlisten,
          modelsChangedUnlisten,
          approvalUnlisten,
          planUnlisten,
          retryUnlisten,
          repeatUnlisten,
        ];
      }
    })();

    return () => {
      cancelled = true;
      unlistens.forEach((fn) => fn());
    };
    // 故意空依赖：mount once。state setters 都是 stable，
    // activeConvId 通过 activeConvIdRef.current 拿最新值
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // 同步 activeConvId 到 ref，给 ai:done handler 用
  useEffect(() => {
    activeConvIdRef.current = activeConvId;
  }, [activeConvId]);

  // 待发送的自动 prompt（首页"问 AI"入口跳过来时携带）
  // 等 activeConvId 切到目标对话后再触发 handleSend(prompt)
  const pendingAutoSendRef = useRef<{ convId: number; prompt: string } | null>(
    null,
  );

  // 接收外部跳转过来的"激活对话 ID"（文档列表"发到 AI" / 首页"问 AI" 入口）
  // 拿到一次后清掉 state，避免用户后续再切回 AI 页又被自动跳走
  useEffect(() => {
    const state = location.state as
      | { activeConvId?: number; pendingPrompt?: string }
      | null;
    const incomingId = state?.activeConvId;
    if (incomingId) {
      setActiveConvId(incomingId);
      // 触发对话列表刷新让 chip 区拿到 attached_note_ids
      loadConversations().catch((e) => console.error("加载对话列表失败:", e));
      if (state?.pendingPrompt) {
        pendingAutoSendRef.current = {
          convId: incomingId,
          prompt: state.pendingPrompt,
        };
      }
      navigate(location.pathname, { replace: true, state: null });
    }
  }, [location.state]);

  // 兼容 /ai?cid=123 深链：切到指定会话后清掉 cid 参数
  useEffect(() => {
    const cidParam = searchParams.get("cid");
    if (!cidParam) return;
    const cid = Number(cidParam);
    if (Number.isFinite(cid) && cid > 0) {
      setActiveConvId(cid);
      loadConversations().catch((e) => console.error("加载对话列表失败:", e));
    }
    const next = new URLSearchParams(searchParams);
    next.delete("cid");
    setSearchParams(next, { replace: true });
  }, [searchParams, setSearchParams, setActiveConvId, loadConversations]);

  // 切换对话时加载消息，并恢复「跟随最新」
  useEffect(() => {
    forceStick();
    if (activeConvId) {
      loadMessages(activeConvId);
    } else {
      setMessages([]);
    }
  }, [activeConvId]);

  // 切换对话时同步「附加文档」chips：从对话的 attached_note_ids 拉对应文档对象
  // conversations 列表更新时也跟随（用户在 Modal 里改完会通过 loadConversations 触发重拉）
  useEffect(() => {
    const conv = conversations.find((c) => c.id === activeConvId);
    const ids = conv?.attached_note_ids ?? [];
    if (ids.length === 0) {
      setAttachedNotes([]);
      return;
    }
    let cancelled = false;
    Promise.all(
      ids.map((id) =>
        noteApi.get(id).catch(() => null),
      ),
    ).then((arr) => {
      if (cancelled) return;
      // 过滤掉拉取失败的（文档被删了）
      setAttachedNotes(arr.filter((n): n is Note => n !== null));
    });
    return () => {
      cancelled = true;
    };
  }, [activeConvId, conversations]);

  // 自动滚动到底部：仅在用户本来就在底部（或主动发问）时跟随；
  // 用户向上翻看历史时不打扰。
  useEffect(() => {
    if (shouldStick()) scrollToBottom("smooth");
  }, [messages, liveTurn, shouldStick, scrollToBottom]);

  async function loadModels() {
    try {
      const list = await aiModelApi.list();
      setModels(list);
    } catch (e) {
      console.error("加载模型列表失败:", e);
    }
  }

  async function loadMessages(convId: number) {
    try {
      const list = await aiChatApi.listMessages(convId);
      setMessages(list);
    } catch (e) {
      message.error(`加载消息失败: ${e}`);
    }
  }

  /** A 方向：移除单条挂载文档（从 chip 区点 × 触发） */
  async function handleRemoveAttached(noteId: number) {
    if (!activeConvId) return;
    const newIds = attachedNotes.filter((n) => n.id !== noteId).map((n) => n.id);
    try {
      await aiChatApi.setAttachedNotes(activeConvId, newIds);
      // 重新拉对话列表让 useEffect 重计算 chips
      await loadConversations();
    } catch (e) {
      message.error(`移除失败: ${e}`);
    }
  }

  /** A 方向：Modal 里点确认提交新的挂载列表 */
  async function handleAttachConfirm(ids: number[]) {
    if (!activeConvId) return;
    try {
      await aiChatApi.setAttachedNotes(activeConvId, ids);
      await loadConversations();
      setAttachOpen(false);
      message.success(
        ids.length === 0 ? "已清空附加文档" : `已附加 ${ids.length} 篇文档`,
      );
    } catch (e) {
      message.error(`保存失败: ${e}`);
    }
  }

  /** B 方向：归档当前对话为一篇文档 */
  async function handleArchiveConfirm() {
    if (!activeConvId) return;
    setArchiving(true);
    try {
      const note = await aiChatApi.archiveToNote(
        activeConvId,
        archiveTitle.trim() || undefined,
      );
      message.success("已归档为文档");
      setArchiveOpen(false);
      setArchiveTitle("");
      // 顺手跳到新建的文档编辑器，方便用户立刻整理
      navigate(`/notes/${note.id}`);
    } catch (e) {
      message.error(`归档失败: ${e}`);
    } finally {
      setArchiving(false);
    }
  }

  async function handleNewConversation() {
    try {
      await createConversation();
    } catch (e) {
      message.error(`创建对话失败: ${e}`);
    }
  }

  async function handleChangeConvModel(modelId: number) {
    if (!activeConvId) return;
    try {
      await updateConversationModel(activeConvId, modelId);
    } catch (e) {
      message.error(`切换模型失败: ${e}`);
    }
  }

  /** 打开"限定文件夹"弹窗：加载文件夹树 + 回填当前范围 */
  function openScopeModal() {
    if (!activeConvId) return;
    const conv = conversations.find((c) => c.id === activeConvId);
    const fromList = conv?.scope_folder_ids ?? [];
    setScopePick(
      fromList.length > 0
        ? fromList
        : conv?.scope_folder_id != null
          ? [conv.scope_folder_id]
          : [],
    );
    folderApi.list().then(setFolders).catch(() => setFolders([]));
    setScopeOpen(true);
  }

  /** 确认设置文件夹范围（每个文件夹均含子孙）；留空则清除范围 */
  async function handleConfirmScope() {
    if (!activeConvId) return;
    try {
      await aiChatApi.setScopeFolders(activeConvId, scopePick);
      await loadConversations();
      setScopeOpen(false);
      message.success(
        scopePick.length === 0
          ? "已清除文件夹范围"
          : `已限定 ${scopePick.length} 个文件夹范围`,
      );
    } catch (e) {
      message.error(`设置范围失败: ${e}`);
    }
  }

  /**
   * 单个文件夹 chip 上的 ×：
   * chip 可能是折叠后的父文件夹，所以移除它整棵子树里所有已选 id。
   */
  async function handleRemoveScopeFolder(folderId: number) {
    if (!activeConvId) return;
    const removeIds = new Set<number>();
    const addAll = (f: Folder) => {
      removeIds.add(f.id);
      (f.children ?? []).forEach(addAll);
    };
    const find = (nodes: Folder[]): boolean => {
      for (const f of nodes) {
        if (f.id === folderId) {
          addAll(f);
          return true;
        }
        if (find(f.children ?? [])) return true;
      }
      return false;
    };
    find(folders);
    if (removeIds.size === 0) removeIds.add(folderId);
    const next = activeScopeIds.filter((id) => !removeIds.has(id));
    try {
      await aiChatApi.setScopeFolders(activeConvId, next);
      await loadConversations();
      if (next.length === 0) message.success("已清除文件夹范围");
    } catch (e) {
      message.error(`移除范围失败: ${e}`);
    }
  }

  /** 切换本会话的角色预设；null = 默认助手 */
  async function handleSetPreset(presetId: number | null) {
    if (!activeConvId) return;
    try {
      await aiChatApi.setPreset(activeConvId, presetId);
      await loadConversations();
    } catch (e) {
      message.error(`设置角色失败: ${e}`);
    }
  }

  function handleOpenAgentSettings() {
    if (!activeConv) return;
    setAgentDraft({
      rounds: activeConv.agent_max_rounds ?? 20,
      timeout: activeConv.agent_tool_timeout ?? 30,
      mcp: activeConv.agent_mcp_enabled ?? true,
      approval: activeConv.agent_approval_mode ?? "ask",
      plan: activeConv.agent_plan_mode ?? false,
    });
    setAgentOpen(true);
  }

  async function handleSaveAgentSettings() {
    if (!activeConvId) return;
    setAgentSaving(true);
    try {
      await updateAgentSettings(
        activeConvId,
        agentDraft.rounds,
        agentDraft.timeout,
        agentDraft.mcp,
        agentDraft.approval,
      );
      if (agentDraft.plan !== (activeConv?.agent_plan_mode ?? false)) {
        await aiChatApi.setPlanMode(activeConvId, agentDraft.plan);
      }
      await loadConversations().catch(() => undefined);
      message.success("Agent 设置已保存");
      setAgentOpen(false);
    } catch (e) {
      message.error(`保存 Agent 设置失败: ${e}`);
    } finally {
      setAgentSaving(false);
    }
  }

  /**
   * 发送一条提问。
   *
   * @param textOverride 不传就取输入框
   * @param opts.resendFrom 「重新生成 / 编辑重发」：先撤回这条提问及之后的所有消息再发
   * @param opts.skipAttachments 重新生成时附件内容已经在原提问正文里了，别重复塞
   */
  const handleSend = useCallback(async (
    textOverride?: string,
    opts: { resendFrom?: AiMessage; skipAttachments?: boolean } = {},
  ) => {
    const raw = textOverride ?? inputText;
    const text = raw.trim();
    if (!text || !activeConvId || streaming) return;
    // 用户主动发问：无论之前翻到哪，发送后恢复跟随最新回答
    forceStick();
    const convId = activeConvId;
    const resendFrom = opts.resendFrom ?? editingFrom ?? undefined;
    if (!textOverride) setInputText("");
    setEditingFrom(null);
    setStreaming(true);
    setContinuing(false);
    setLiveTurn(newLiveTurn(convId));
    setRetrying(null);
    setApprovalRequest(null);

    if (resendFrom) {
      try {
        await aiChatApi.truncateFrom(convId, resendFrom.id);
      } catch (e) {
        setStreaming(false);
        setLiveTurn(null);
        showAiError(e);
        return;
      }
    }

    // 乐观添加用户消息（撤回的那几条同时从列表里拿掉）
    const userMsg: AiMessage = {
      id: Date.now(),
      conversation_id: convId,
      role: "user",
      content: text,
      references: null,
      skill_calls: null,
      created_at: new Date().toISOString(),
    };
    setMessages((prev) => [
      ...(resendFrom ? prev.filter((m) => m.id < resendFrom.id) : prev),
      userMsg,
    ]);

    // 注：ai:* 事件 listener 已经在顶层 useEffect 全局注册（mount once），
    // 这里只管发请求。事件流期间 liveTurn 会被
    // 全局 listener 持续刷新，无需再 register / cleanup。

    // 把 AttachmentPreview 按 kind 转成后端期望的 MessageAttachment
    const attachmentsPayload: MessageAttachment[] = opts.skipAttachments
      ? []
      : pendingAttachments.map(previewToMessageAttachment);

    try {
      // use_rag 永远传 false：智能模式下由 LLM 自己调 search_notes，
      // 不再走自动预召回（避免 token 浪费 + 让 LLM 有判断空间）。
      // 关掉智能模式时也不开 RAG，纯聊天体验最干净。
      await aiChatApi.sendMessage(
        convId,
        text,
        false,
        useSkills,
        attachmentsPayload.length > 0 ? attachmentsPayload : undefined,
      );
      // 发送成功后清空附件（失败时保留，让用户重试）
      if (!opts.skipAttachments) setPendingAttachments([]);
    } catch (e) {
      setStreaming(false);
      setLiveTurn(null);
      showAiError(e);
    }
  }, [inputText, activeConvId, streaming, useSkills, pendingAttachments, editingFrom]);

  /** 重新生成：撤回这一轮的提问及回答，用原提问再问一次 */
  function handleRegenerate(assistantIdx: number) {
    const question = messages
      .slice(0, assistantIdx)
      .reverse()
      .find((m) => m.role === "user");
    if (!question) {
      message.warning("找不到这条回答对应的提问");
      return;
    }
    void handleSend(question.content, { resendFrom: question, skipAttachments: true });
  }

  /** 编辑重发：把提问放回输入框，发送时撤回它及之后的消息 */
  function startEdit(msg: AiMessage) {
    setEditingFrom(msg);
    setInputText(msg.content);
  }

  function cancelEdit() {
    setEditingFrom(null);
    setInputText("");
  }

  // handleSend 是 useCallback,闭包会随依赖变化重新生成；
  // pendingAutoSend 触发时需要拿最新的 handleSend,用 ref 桥接
  const handleSendRef = useRef(handleSend);
  useEffect(() => {
    handleSendRef.current = handleSend;
  }, [handleSend]);

  // activeConvId 切到目标对话且未在 streaming → 触发待发送的 prompt
  useEffect(() => {
    const pending = pendingAutoSendRef.current;
    if (!pending) return;
    if (activeConvId !== pending.convId) return;
    if (streaming) return;
    pendingAutoSendRef.current = null;
    // microtask 让 handleSendRef 收到最新闭包(activeConvId 变化触发的 useCallback 重建)
    Promise.resolve().then(() => handleSendRef.current(pending.prompt));
  }, [activeConvId, streaming, handleSend]);

  /**
   * 选一个或多个文件 → 后端按扩展名自动分发到 Excel/Text/PDF 解析器 → 加入附件列表。
   *
   * 总字符守门：累计 > TOTAL_ATTACHMENT_CHAR_LIMIT 时拒绝继续加，避免爆 context window。
   * 同名文件去重：filePath 已存在则跳过（用户重复点同一文件不会叠加）。
   */
  async function handleAddAttachment() {
    if (attachingFile || streaming) return;
    try {
      const picked = await openDialog({
        multiple: true,
        filters: [
          {
            name: "支持的文件",
            extensions: [
              "xlsx", "xls", "xlsm", "xlsb", "ods",
              "pdf",
              "md", "markdown", "txt", "json", "csv", "log",
            ],
          },
        ],
      });
      if (!picked) return;
      const paths = Array.isArray(picked) ? picked : [picked];
      if (paths.length === 0) return;

      setAttachingFile(true);
      const existingPaths = new Set(pendingAttachments.map((a) => a.filePath));
      let totalChars = pendingAttachments.reduce(
        (sum, a) => sum + a.charsEstimated,
        0,
      );

      const addedNames: string[] = [];
      const truncatedNames: string[] = [];
      const skippedTooLarge: string[] = [];
      const failed: string[] = [];

      for (const path of paths) {
        if (existingPaths.has(path)) continue;
        try {
          const preview = await aiAttachmentApi.parseAttachment(path);
          if (totalChars + preview.charsEstimated > TOTAL_ATTACHMENT_CHAR_LIMIT) {
            skippedTooLarge.push(preview.displayName);
            continue;
          }
          totalChars += preview.charsEstimated;
          existingPaths.add(path);
          setPendingAttachments((prev) => [...prev, preview]);
          addedNames.push(preview.displayName);
          if (
            (preview.kind === "excel" && preview.truncatedSheets.length > 0) ||
            (preview.kind !== "excel" && preview.truncated)
          ) {
            truncatedNames.push(preview.displayName);
          }
        } catch (e) {
          const fileName = path.split(/[\\/]/).pop() || path;
          failed.push(`${fileName}: ${e}`);
        }
      }

      if (addedNames.length > 0) {
        message.success(`已添加 ${addedNames.length} 个附件`);
      }
      if (truncatedNames.length > 0) {
        message.warning(
          `${truncatedNames.length} 个附件体积较大，已自动截断：${truncatedNames.join("、")}`,
        );
      }
      if (skippedTooLarge.length > 0) {
        message.error(
          `已跳过 ${skippedTooLarge.length} 个附件：累计字符将超过 ${Math.round(TOTAL_ATTACHMENT_CHAR_LIMIT / 1000)}k 上限`,
        );
      }
      if (failed.length > 0) {
        message.error(`${failed.length} 个文件解析失败：${failed.join("；")}`);
      }
    } catch (e) {
      message.error(`选择文件失败：${e}`);
    } finally {
      setAttachingFile(false);
    }
  }

  function handleRemoveAttachment(filePath: string) {
    setPendingAttachments((prev) => prev.filter((a) => a.filePath !== filePath));
  }

  async function handleCancel() {
    setRetrying(null);
    setApprovalRequest(null);
    if (activeConvId) {
      try {
        await aiChatApi.cancelGeneration(activeConvId);
      } catch (e) {
        console.error("取消生成失败:", e);
      }
    }
  }

  /** 应答写工具审批 */
  async function handleRespondApproval(
    decision:
      | "allow_once"
      | "allow_session"
      | "allow_shape"
      | "allow_always"
      | "reject",
  ) {
    if (!approvalRequest) return;
    setApprovalBusy(true);
    try {
      await aiChatApi.respondApproval(approvalRequest.id, decision);
      setApprovalRequest(null);
      if (decision === "allow_session" && activeConvId) {
        // 后端已把该会话切到 auto，刷新列表让设置面板同步
        await loadConversations().catch(() => undefined);
      }
    } catch (e) {
      message.error(`审批应答失败: ${e}`);
    } finally {
      setApprovalBusy(false);
    }
  }

  function handleKeyDown(e: React.KeyboardEvent) {
    if (e.key === "Enter" && !e.shiftKey) {
      e.preventDefault();
      handleSend();
    }
  }

  const activeConv = conversations.find((c) => c.id === activeConvId);
  // 当前会话的文件夹范围（兼容旧单值字段）及用于 chip 展示的名称
  const activeScopeIds = useMemo(() => {
    if (!activeConv) return [] as number[];
    const ids = activeConv.scope_folder_ids ?? [];
    if (ids.length > 0) return ids;
    return activeConv.scope_folder_id != null
      ? [activeConv.scope_folder_id]
      : [];
  }, [activeConv]);

  /**
   * 范围 chip 的折叠显示：
   * 同级全部被覆盖（选中）时向上折叠成父文件夹，一直折到根；
   * 只要同级有未选中的兄弟，就停在该层单独显示。
   */
  const scopeDisplayIds = useMemo(() => {
    if (activeScopeIds.length === 0) return [] as number[];
    const parentById = new Map<number, number | null>();
    const childrenById = new Map<number, number[]>();
    const walk = (list: Folder[], parent: number | null) => {
      for (const f of list) {
        parentById.set(f.id, f.parent_id ?? parent);
        childrenById.set(
          f.id,
          (f.children ?? []).map((c) => c.id),
        );
        if (f.children?.length) walk(f.children, f.id);
      }
    };
    walk(folders, null);

    // 选中父文件夹语义上等于选中整棵子树，先展开成覆盖集合再判断同级。
    const covered = new Set<number>();
    const cover = (id: number) => {
      if (covered.has(id)) return;
      covered.add(id);
      for (const childId of childrenById.get(id) ?? []) cover(childId);
    };
    activeScopeIds.forEach(cover);

    const allSiblingsCovered = (id: number) => {
      const parentId = parentById.get(id);
      if (parentId == null) return false;
      const siblings = childrenById.get(parentId) ?? [];
      return siblings.length > 0 && siblings.every((sid) => covered.has(sid));
    };

    const display = new Set<number>();
    for (const id of activeScopeIds) {
      if (!parentById.has(id)) {
        // 文件夹树还没加载 / 文件夹已被删除：原样显示
        display.add(id);
        continue;
      }
      let current = id;
      let guard = 0;
      while (guard++ < 64) {
        if (!allSiblingsCovered(current)) break;
        const parentId = parentById.get(current);
        if (parentId == null) break;
        current = parentId;
      }
      display.add(current);
    }
    return [...display];
  }, [activeScopeIds, folders]);

  return (
    <div className="h-full flex flex-col min-h-0" style={{ overflow: "hidden" }}>
      {/* 右侧聊天区域（左侧历史记录由 SidePanel 的 AiPanel 提供） */}
      <div className="flex-1 flex flex-col min-w-0 min-h-0">
        {!activeConvId ? (
          <div className="flex-1 flex items-center justify-center">
            <Empty
              description="选择或创建一个对话，开始与 AI 助手对话"
              image={Empty.PRESENTED_IMAGE_SIMPLE}
            >
              <Button type="primary" onClick={handleNewConversation}>
                开始新对话
              </Button>
            </Empty>
          </div>
        ) : (
          <>
            {/* 顶部栏 */}
            <div
              className="px-4 py-2 shrink-0"
              style={{
                borderBottom: `1px solid ${token.colorBorderSecondary}`,
                background: token.colorBgContainer,
              }}
            >
              <div className="flex w-full items-center justify-between gap-3">
              <div className="flex items-center gap-2 min-w-0">
                <span
                  className="font-medium truncate"
                  style={{ color: token.colorText }}
                >
                  {activeConv?.title || "对话"}
                </span>
                <Tooltip title="切换当前会话使用的 AI 模型">
                  <Select
                    size="small"
                    value={activeConv?.model_id}
                    style={{ width: 180 }}
                    disabled={streaming || models.length === 0}
                    onChange={handleChangeConvModel}
                    options={models.map((m) => ({
                      value: m.id,
                      label: m.is_default ? `${m.name} (默认)` : m.name,
                    }))}
                    placeholder="选择模型"
                  />
                </Tooltip>
                {/* 角色预设：给本会话套一个身份（复用提示词库） */}
                {presets.length > 0 && (
                  <Tooltip
                    title="给本会话套一个角色；角色只影响语气与视角，不改变检索与工具使用规则"
                    placement="right"
                  >
                    <Select
                      size="small"
                      allowClear
                      prefix={<UserRound size={12} />}
                      popupMatchSelectWidth={false}
                      placeholder="默认助手"
                      style={{ minWidth: 120, maxWidth: 200 }}
                      disabled={streaming}
                      value={activeConv?.preset_id ?? undefined}
                      onChange={(v) => void handleSetPreset(v ?? null)}
                      // 下拉项说明用 Tooltip 固定在右侧：原生 title 提示在 WebView 里
                      // 会被下拉层盖住/贴边裁掉，右侧浮层既能看全也不挡选项。
                      optionRender={(option) => {
                        const data = option.data as {
                          value: number;
                          label: string;
                          hint: string;
                        };
                        return (
                          <Tooltip
                            title={data.hint}
                            placement="right"
                            mouseEnterDelay={0.25}
                          >
                            <span
                              style={{
                                display: "inline-block",
                                maxWidth: 260,
                                overflow: "hidden",
                                textOverflow: "ellipsis",
                                whiteSpace: "nowrap",
                                verticalAlign: "bottom",
                              }}
                            >
                              {data.label}
                            </span>
                          </Tooltip>
                        );
                      }}
                      options={presets.map((p) => ({
                        value: p.id,
                        label: p.title,
                        hint: p.description || p.prompt.slice(0, 60),
                        // 压掉 rc-select 自动加的原生 title 提示：否则悬停选中项
                        // 会再冒出一个“续写”，和右侧说明叠在一起。
                        title: "",
                        className: "ai-preset-option",
                      }))}
                    />
                  </Tooltip>
                )}
              </div>
              <div className="flex items-center gap-3 shrink-0">
                <Tooltip
                  title={
                    useSkills
                      ? "智能模式（已开启）：AI 自动调用搜文档 / 读文档 / 列标签 / 今日待办 等内置工具，并接入「设置 → MCP 服务器」里所有外部 MCP 工具。关掉切换为纯聊天（不接入知识库）"
                      : "智能模式（已关闭）：纯聊天，AI 不会读取你的文档和外部工具"
                  }
                >
                  <div className="flex items-center gap-1.5 shrink-0 whitespace-nowrap">
                    <Wrench
                      size={14}
                      style={{
                        color: useSkills
                          ? token.colorPrimary
                          : token.colorTextSecondary,
                      }}
                    />
                    <span
                      className="text-xs"
                      style={{ color: token.colorTextSecondary }}
                    >
                      智能模式
                    </span>
                    <Switch
                      size="small"
                      checked={useSkills}
                      onChange={setUseSkills}
                    />
                  </div>
                </Tooltip>
                {/* AI 写权限：控制内置 MCP 写工具（创建/修改/删除）能否被 AI 调用 */}
                <Tooltip
                  title={
                    aiWritable
                      ? "AI 写权限（已开启）：AI 可以创建/修改/删除你的文档、文件夹、标签、任务。关掉变只读，所有写操作会被后端拦截。"
                      : "AI 写权限（已关闭，只读）：AI 只能读取知识库。打开后 AI 才能帮你建文档、改任务、加标签等。"
                  }
                >
                  <div className="flex items-center gap-1.5 shrink-0 whitespace-nowrap">
                    <Edit3
                      size={14}
                      style={{
                        color: aiWritable
                          ? token.colorPrimary
                          : token.colorTextSecondary,
                      }}
                    />
                    <span
                      className="text-xs"
                      style={{ color: token.colorTextSecondary }}
                    >
                      AI 写权限
                    </span>
                    <Switch
                      size="small"
                      checked={aiWritable}
                      onChange={async (v) => {
                        try {
                          await setAiWritable(v);
                          message.success(
                            v ? "已允许 AI 修改知识库" : "已切换为只读，AI 写操作将被拦截",
                          );
                        } catch (e) {
                          message.error(`切换失败：${e}`);
                        }
                      }}
                    />
                  </div>
                </Tooltip>
                {/* 把当前会话所有回复的执行过程收成一行摘要 */}
                <Tooltip title="把所有回复的执行过程收成一行摘要">
                  <Button
                    size="small"
                    type="text"
                    icon={<ChevronsDownUp size={14} />}
                    disabled={messages.length === 0}
                    onClick={() => setCollapseSignal((n) => n + 1)}
                    className="whitespace-nowrap"
                  >
                    收起过程
                  </Button>
                </Tooltip>
                <Popover
                  open={agentOpen}
                  onOpenChange={(open) => {
                    if (open) {
                      handleOpenAgentSettings();
                    } else {
                      setAgentOpen(false);
                    }
                  }}
                  trigger="click"
                  placement="bottomRight"
                  title="Agent 设置"
                  content={
                    <div style={{ width: 260 }}>
                      <div className="flex items-center justify-between py-1">
                        <span className="text-xs">工具轮数上限</span>
                        <InputNumber
                          size="small"
                          min={1}
                          max={30}
                          value={agentDraft.rounds}
                          onChange={(v) =>
                            setAgentDraft((d) => ({
                              ...d,
                              rounds: Number(v ?? 20),
                            }))
                          }
                        />
                      </div>
                      <div className="flex items-center justify-between py-1">
                        <span className="text-xs">单工具超时（秒）</span>
                        <InputNumber
                          size="small"
                          min={5}
                          max={300}
                          value={agentDraft.timeout}
                          onChange={(v) =>
                            setAgentDraft((d) => ({
                              ...d,
                              timeout: Number(v ?? 30),
                            }))
                          }
                        />
                      </div>
                      <div className="flex items-center justify-between py-1">
                        <span className="text-xs">启用外部 MCP 工具</span>
                        <Switch
                          size="small"
                          checked={agentDraft.mcp}
                          onChange={(v) =>
                            setAgentDraft((d) => ({ ...d, mcp: v }))
                          }
                        />
                      </div>
                      <div className="flex items-center justify-between py-1">
                        <span className="text-xs" title="写文档/任务的工具如何确认">
                          写操作审批
                        </span>
                        <Select
                          size="small"
                          value={agentDraft.approval}
                          style={{ width: 96 }}
                          onChange={(v) =>
                            setAgentDraft((d) => ({
                              ...d,
                              approval: v as "ask" | "auto" | "never",
                            }))
                          }
                          options={[
                            { value: "ask", label: "逐次确认" },
                            { value: "auto", label: "自动允许" },
                            { value: "never", label: "禁止写入" },
                          ]}
                        />
                      </div>
                      <div className="flex items-center justify-between py-1">
                        <span className="text-xs" title="先列计划再执行，适合多步任务">
                          计划模式
                        </span>
                        <Switch
                          size="small"
                          checked={agentDraft.plan}
                          onChange={(v) =>
                            setAgentDraft((d) => ({ ...d, plan: v }))
                          }
                        />
                      </div>
                      <div className="flex justify-end pt-2">
                        <Button
                          size="small"
                          type="primary"
                          loading={agentSaving}
                          onClick={handleSaveAgentSettings}
                        >
                          保存
                        </Button>
                      </div>
                    </div>
                  }
                >
                  <Tooltip title="Agent 设置（工具轮数 / 超时 / MCP）">
                    <Button
                      size="small"
                      type="text"
                      icon={<Settings2 size={14} />}
                      disabled={!activeConvId || streaming}
                    />
                  </Tooltip>
                </Popover>
                {/* B 方向：把整个对话归档成文档 */}
                <Tooltip title="把整个对话归档成一篇文档">
                  <Button
                    size="small"
                    type="text"
                    icon={<Save size={14} />}
                    disabled={messages.length === 0 || streaming}
                    onClick={() => {
                      // 默认标题用对话现有 title（首问截短）
                      const conv = conversations.find((c) => c.id === activeConvId);
                      setArchiveTitle(conv?.title ?? "");
                      setArchiveOpen(true);
                    }}
                    className="whitespace-nowrap"
                  >
                    存为文档
                  </Button>
                </Tooltip>
              </div>
              </div>
            </div>

            {/* 消息列表（外层 relative 用于 AskNav 右边缘定位） */}
            <div className="flex-1 relative" style={{ minHeight: 0 }}>
              <div
                ref={listRef}
                onScroll={handleListScroll}
                className="absolute inset-0 overflow-auto px-4 py-4"
              >
              <div className="mx-auto flex min-h-full w-full max-w-[860px] flex-col">
              {messages.length === 0 && !streaming && (
                <div className="flex flex-1 items-center justify-center">
                  <div className="text-center">
                    <Edit3
                      size={40}
                      style={{
                        color: token.colorTextQuaternary,
                        marginBottom: 12,
                      }}
                    />
                    <div style={{ color: token.colorTextSecondary }}>
                      输入问题开始对话，AI 会参考你的文档内容回答
                    </div>
                  </div>
                </div>
              )}

              {/* 计划模式 / 会话待办：由 update_plan 工具写入，ai:plan_updated 事件刷新 */}
              {(plan.active || plan.items.length > 0) && (
                <div
                  className="mb-3 rounded-lg px-3 py-2"
                  style={{
                    background: token.colorFillQuaternary,
                    boxShadow: `inset 0 0 0 1px ${token.colorBorderSecondary}`,
                  }}
                >
                  <div className="mb-1 flex items-center gap-2 text-xs">
                    <span style={{ color: token.colorTextSecondary, fontWeight: 600 }}>
                      任务计划
                    </span>
                    {plan.active && (
                      <span
                        className="rounded px-1.5"
                        style={{
                          background: token.colorPrimaryBg,
                          color: token.colorPrimary,
                          lineHeight: "18px",
                        }}
                      >
                        计划模式
                      </span>
                    )}
                    <span style={{ color: token.colorTextTertiary }}>
                      {plan.items.filter((i) => i.status === "done").length}/
                      {plan.items.length} 完成
                    </span>
                  </div>
                  {plan.items.length === 0 ? (
                    <div className="text-xs" style={{ color: token.colorTextTertiary }}>
                      等待 AI 列出计划…
                    </div>
                  ) : (
                    <div className="flex flex-col gap-0.5">
                      {plan.items.map((item, i) => {
                        const mark =
                          item.status === "done"
                            ? "✓"
                            : item.status === "in_progress"
                              ? "▸"
                              : "○";
                        const color =
                          item.status === "done"
                            ? token.colorSuccess
                            : item.status === "in_progress"
                              ? token.colorPrimary
                              : token.colorTextTertiary;
                        return (
                          <div
                            key={`${i}-${item.content}`}
                            className="flex items-start gap-1.5 text-xs"
                            style={{ color: token.colorTextSecondary }}
                          >
                            <span style={{ color, flexShrink: 0 }}>{mark}</span>
                            <span
                              style={{
                                textDecoration:
                                  item.status === "done" ? "line-through" : undefined,
                                opacity: item.status === "done" ? 0.65 : 1,
                              }}
                            >
                              {item.content}
                            </span>
                          </div>
                        );
                      })}
                    </div>
                  )}
                </div>
              )}

              {messages.map((msg, idx) =>
                msg.role === "user" ? (
                  <MessageBubble
                    key={msg.id}
                    message={msg}
                    token={token}
                    editing={editingFrom?.id === msg.id}
                    canEdit={!streaming && !isOptimisticId(msg.id)}
                    onEdit={() => startEdit(msg)}
                    onContextMenu={(e, m) => msgCtx.open(e.nativeEvent, m)}
                    contextActive={msgCtx.state.payload?.id === msg.id}
                  />
                ) : (
                  // AI 回复统一走 TurnCard：思考过程 / 工具执行时间线默认折叠
                  <div key={msg.id} className="mb-4 w-full">
                    <TurnCard
                      view={turnFromMessage(msg)}
                      isLast={idx === messages.length - 1}
                      busy={streaming}
                      collapseSignal={collapseSignal}
                      onRegenerate={() => handleRegenerate(idx)}
                      onContinue={() => void handleSend(CONTINUE_PROMPT)}
                      onContextMenu={(e, m) => msgCtx.open(e.nativeEvent, m)}
                      contextActive={msgCtx.state.payload?.id === msg.id}
                    />
                  </div>
                ),
              )}

              {/* 流式响应中：同样用 TurnCard，生成结束切历史卡片时样式不跳 */}
              {streaming && liveTurn && (
                <div className="mb-4 w-full">
                  <TurnCard
                    view={turnFromLive(liveTurn)}
                    isLast
                    busy
                    collapseSignal={collapseSignal}
                    onStop={handleCancel}
                  />
                </div>
              )}

              {streaming && continuing && (
                <div
                  className="mb-3 text-xs"
                  style={{ color: token.colorTextSecondary }}
                >
                  继续生成…
                </div>
              )}

              {streaming && retrying && (
                <div
                  className="mb-3 text-xs"
                  style={{ color: token.colorTextSecondary }}
                >
                  模型请求暂时失败，正在重试（{retrying.attempt}/{retrying.max}）…
                </div>
              )}

              </div>
              </div>
              <AskNav questions={userQuestions} containerRef={listRef} />
            </div>

            {/* 输入区（对齐 KB composer）：一张卡片 = 顶部 chip 行 + 无框输入 + 底栏按钮 + 圆形发送 */}
            <div className="shrink-0 px-4 pt-2 pb-4">
              <div className="mx-auto w-full max-w-[860px]">
              {editingFrom && (
                <div
                  className="flex items-center gap-2 mb-2 text-xs px-2 py-1 rounded"
                  style={{ background: token.colorWarningBg, color: token.colorWarningText }}
                >
                  <Edit3 size={12} />
                  <span className="flex-1">
                    正在编辑一条提问：发送后会撤回它
                    {(() => {
                      const after = messages.filter((m) => m.id > editingFrom.id).length;
                      return after > 0 ? `及之后的 ${after} 条消息` : "";
                    })()}
                    ，再用新内容重新提问
                  </span>
                  <Button size="small" type="link" className="!px-0" onClick={cancelEdit}>
                    取消编辑
                  </Button>
                </div>
              )}

              <div
                style={{
                  borderRadius: 16,
                  padding: "10px 12px 8px",
                  background: token.colorBgElevated,
                  boxShadow: `inset 0 0 0 1px ${token.colorBorder}, 0 10px 30px -12px rgba(0,0,0,0.18)`,
                }}
              >
                {/* 顶部小标签行：文件夹范围 / 已附加文档 / 本次附件，有任一项才出现 */}
                {(activeScopeIds.length > 0 ||
                  attachedNotes.length > 0 ||
                  pendingAttachments.length > 0) && (
                  <div className="flex flex-wrap items-center gap-1.5 mb-1">
                    {scopeDisplayIds.map((folderId) => {
                      const name = folderNameById.get(folderId) ?? `#${folderId}`;
                      return (
                        <span
                          key={`scope-${folderId}`}
                          className="inline-flex items-center gap-1.5 text-xs"
                          style={{
                            height: 24,
                            padding: "0 6px 0 9px",
                            borderRadius: 7,
                            background: token.colorFillTertiary,
                            boxShadow: `inset 0 0 0 0.5px ${token.colorBorder}`,
                            color: token.colorTextSecondary,
                            maxWidth: 280,
                          }}
                          title={`本会话在该文件夹及其子文件夹内检索：${name}`}
                        >
                          <FolderOpen size={12} style={{ flexShrink: 0 }} />
                          <span className="truncate">已限定：{name}</span>
                          <X
                            size={11}
                            style={{ cursor: "pointer", flexShrink: 0, opacity: 0.6 }}
                            onClick={() => void handleRemoveScopeFolder(folderId)}
                          />
                        </span>
                      );
                    })}
                    {attachedNotes.map((n) => (
                      <span
                        key={n.id}
                        className="inline-flex items-center gap-1.5 text-xs"
                        style={{
                          height: 24,
                          padding: "0 6px 0 9px",
                          borderRadius: 7,
                          background: token.colorFillTertiary,
                          boxShadow: `inset 0 0 0 0.5px ${token.colorBorder}`,
                          color: token.colorTextSecondary,
                          maxWidth: 280,
                        }}
                        title={n.title || "未命名"}
                      >
                        <BookOpen size={12} />
                        <span className="truncate">已附加：{n.title || "未命名"}</span>
                        <X
                          size={11}
                          style={{ cursor: "pointer", flexShrink: 0, opacity: 0.6 }}
                          onClick={() => handleRemoveAttached(n.id)}
                        />
                      </span>
                    ))}
                    {pendingAttachments.map((a) => (
                      <AttachmentChip
                        key={a.filePath}
                        attachment={a}
                        onRemove={() => handleRemoveAttachment(a.filePath)}
                      />
                    ))}
                  </div>
                )}

                {/* 无框输入框：右侧浮动清空按钮 */}
                <div style={{ position: "relative" }}>
                  <TextArea
                    variant="borderless"
                    value={inputText}
                    onChange={(e) => setInputText(e.target.value)}
                    onKeyDown={handleKeyDown}
                    placeholder="输入问题开始对话，AI 会参考你的笔记内容回答"
                    autoSize={{ minRows: 2, maxRows: 8 }}
                    disabled={streaming}
                    style={{
                      padding: "6px 28px 4px 4px",
                      fontSize: 14,
                      lineHeight: 1.65,
                      resize: "none",
                    }}
                  />
                  {inputText && !streaming && (
                    <CloseCircleFilled
                      onClick={() => setInputText("")}
                      title="清空"
                      style={{
                        position: "absolute",
                        top: 8,
                        right: 4,
                        fontSize: 14,
                        color: token.colorTextTertiary,
                        cursor: "pointer",
                      }}
                    />
                  )}
                </div>

                {/* 底栏：功能按钮 + 快捷键提示 + 圆形发送 */}
                <div className="flex items-center mt-1" style={{ gap: 4 }}>
                  <Popover
                    open={attachOpen}
                    onOpenChange={(v) => setAttachOpen(v)}
                    trigger="click"
                    placement="topLeft"
                    arrow={false}
                    destroyTooltipOnHide
                    content={
                      <AttachNotesPanel
                        open={attachOpen}
                        currentIds={attachedNotes.map((n) => n.id)}
                        onClose={() => setAttachOpen(false)}
                        onConfirm={handleAttachConfirm}
                      />
                    }
                  >
                    <Button
                      type="text"
                      size="small"
                      icon={<BookOpen size={14} />}
                      title="附加文档到本对话上下文（整对话共享）"
                      disabled={streaming}
                      style={{ height: 26, padding: "0 10px", fontSize: 12, color: token.colorTextSecondary }}
                    >
                      附加文档
                    </Button>
                  </Popover>
                  <Popover
                    open={scopeOpen}
                    onOpenChange={(v) => {
                      if (v) openScopeModal();
                      else setScopeOpen(false);
                    }}
                    trigger="click"
                    placement="topLeft"
                    arrow={false}
                    destroyTooltipOnHide
                    content={
                      <div style={{ width: 320 }} className="flex flex-col gap-3">
                        <div className="text-xs" style={{ color: token.colorTextSecondary }}>
                          本对话只在这些文件夹及子文件夹内检索；留空 = 全库。
                        </div>
                        <div
                          style={{
                            maxHeight: 240,
                            overflowY: "auto",
                            border: `1px solid ${token.colorBorderSecondary}`,
                            borderRadius: 8,
                            padding: 6,
                          }}
                        >
                          {folders.length === 0 ? (
                            <div className="p-2 text-xs" style={{ color: token.colorTextTertiary }}>
                              暂无文件夹
                            </div>
                          ) : (
                            <Tree
                              checkable
                              selectable={false}
                              checkedKeys={scopePick}
                              onCheck={(checked) => {
                                const keys = Array.isArray(checked)
                                  ? checked
                                  : checked.checked;
                                setScopePick(keys.map(Number));
                              }}
                              treeData={
                                folders as unknown as React.ComponentProps<
                                  typeof Tree
                                >["treeData"]
                              }
                              fieldNames={{
                                title: "name",
                                key: "id",
                                children: "children",
                              }}
                            />
                          )}
                        </div>
                        <div className="flex items-center justify-between">
                          <Button
                            size="small"
                            type="text"
                            disabled={scopePick.length === 0}
                            onClick={() => setScopePick([])}
                          >
                            清除
                          </Button>
                          <div className="flex gap-2">
                            <Button size="small" onClick={() => setScopeOpen(false)}>
                              取消
                            </Button>
                            <Button
                              size="small"
                              type="primary"
                              onClick={handleConfirmScope}
                            >
                              确定
                              {scopePick.length > 0 ? ` (${scopePick.length})` : ""}
                            </Button>
                          </div>
                        </div>
                      </div>
                    }
                  >
                    <Button
                      type="text"
                      size="small"
                      icon={<FolderOpen size={14} />}
                      title="限定文件夹：只在某文件夹（含子文件夹）范围内检索作答"
                      disabled={streaming}
                      style={{ height: 26, padding: "0 10px", fontSize: 12, color: token.colorTextSecondary }}
                    >
                      限定文件夹
                    </Button>
                  </Popover>
                  <Tooltip title="附加文件作为本次提问的上下文（支持 Excel / PDF / Markdown / TXT 等，可多选）">
                    <Button
                      type="text"
                      size="small"
                      icon={<Paperclip size={14} />}
                      loading={attachingFile}
                      onClick={handleAddAttachment}
                      disabled={streaming}
                      style={{ height: 26, padding: "0 10px", fontSize: 12, color: token.colorTextSecondary }}
                    >
                      附件
                    </Button>
                  </Tooltip>
                  <MicButton
                    disabled={streaming}
                    onTranscribed={(text) =>
                      setInputText((prev) => (prev ? `${prev} ${text}` : text))
                    }
                  />
                  <span className="flex-1" />
                  <span
                    className="text-xs whitespace-nowrap"
                    style={{ marginRight: 8, color: token.colorTextTertiary }}
                  >
                    Enter 发送 · Shift+Enter 换行
                  </span>
                  {streaming ? (
                    <Tooltip title="停止生成">
                      <Button
                        danger
                        shape="circle"
                        icon={<StopCircle size={16} />}
                        onClick={handleCancel}
                        style={{ width: 36, height: 36, borderRadius: 10 }}
                      />
                    </Tooltip>
                  ) : (
                    <Tooltip title="发送">
                      <Button
                        type="primary"
                        shape="circle"
                        icon={<Send size={15} />}
                        onClick={() => handleSend()}
                        disabled={!inputText.trim()}
                        style={{ width: 36, height: 36, borderRadius: 10 }}
                      />
                    </Tooltip>
                  )}
                </div>
              </div>
              </div>
            </div>
          </>
        )}
      </div>

      {/* B 方向：归档对话 Modal */}
      <Modal
        title="把对话归档为文档"
        open={archiveOpen}
        onCancel={() => setArchiveOpen(false)}
        onOk={handleArchiveConfirm}
        confirmLoading={archiving}
        okText="归档并打开"
        cancelText="取消"
        destroyOnHidden
      >
        <div className="flex flex-col gap-3">
          <div className="text-sm" style={{ color: token.colorTextSecondary }}>
            会把本对话所有消息按 Q/A 顺序拼成 markdown 存为一篇新文档，并跳到编辑器。
          </div>
          <Input
            value={archiveTitle}
            onChange={(e) => setArchiveTitle(e.target.value)}
            placeholder="文档标题（留空则用对话标题）"
            maxLength={120}
          />
        </div>
      </Modal>

      {/* 写工具审批：逐次确认，失败即拒绝 */}
      <Modal
        title="AI 请求修改知识库"
        open={!!approvalRequest}
        closable={false}
        maskClosable={false}
        keyboard={false}
        footer={[
          <Button
            key="reject"
            danger
            loading={approvalBusy}
            onClick={() => void handleRespondApproval("reject")}
          >
            拒绝
          </Button>,
          <Button
            key="session"
            loading={approvalBusy}
            onClick={() => void handleRespondApproval("allow_session")}
          >
            本会话自动允许
          </Button>,
          <Button
            key="shape"
            loading={approvalBusy}
            onClick={() => void handleRespondApproval("allow_shape")}
          >
            本会话同参数允许
          </Button>,
          <Button
            key="always"
            loading={approvalBusy}
            onClick={() => void handleRespondApproval("allow_always")}
          >
            始终允许
          </Button>,
          <Button
            key="once"
            type="primary"
            loading={approvalBusy}
            onClick={() => void handleRespondApproval("allow_once")}
          >
            仅本次允许
          </Button>,
        ]}
      >
        {approvalRequest && (
          <div className="flex flex-col gap-2">
            <div className="text-sm" style={{ color: token.colorTextSecondary }}>
              AI 想调用
              <strong style={{ color: token.colorText }}>
                {" "}
                {describeTool(approvalRequest.toolName).label}{" "}
              </strong>
              <code className="text-xs">({approvalRequest.toolName})</code>
              写入你的知识库。请确认参数无误；本次决定会写入审计记录。
            </div>
            <pre
              className="text-xs"
              style={{
                margin: 0,
                maxHeight: 260,
                overflow: "auto",
                padding: 10,
                borderRadius: 8,
                background: token.colorFillQuaternary,
                boxShadow: `inset 0 0 0 1px ${token.colorBorderSecondary}`,
                whiteSpace: "pre-wrap",
                wordBreak: "break-word",
              }}
            >
              {approvalArgs || "（无参数）"}
            </pre>
            <div className="text-xs" style={{ color: token.colorTextTertiary }}>
              「本会话自动允许」只对当前会话生效；可在 Agent 设置中随时改回逐次确认。
            </div>
          </div>
        )}
      </Modal>

      <ContextMenuOverlay
        open={!!msgCtx.state.payload}
        x={msgCtx.state.x}
        y={msgCtx.state.y}
        items={msgMenuItems}
        onClose={msgCtx.close}
      />
    </div>
  );
}

/**
 * 附加文档 / 日记：锚定在输入框上方的弹出面板。
 *
 * 数据加载沿用旧 Modal 的分页拉全逻辑；展示改成「搜索 + 复选列表」，
 * 避免在弹出层里再套一个 Select 下拉（两层浮层互相抢焦点）。
 */
function AttachNotesPanel({
  open,
  currentIds,
  onClose,
  onConfirm,
}: {
  open: boolean;
  currentIds: number[];
  onClose: () => void;
  onConfirm: (ids: number[]) => void;
}) {
  const [allNotes, setAllNotes] = useState<Note[]>([]);
  const [allDailies, setAllDailies] = useState<DailyEntry[]>([]);
  const [includeDaily, setIncludeDaily] = useState(false);
  const [selected, setSelected] = useState<number[]>([]);
  const [loading, setLoading] = useState(false);
  const [query, setQuery] = useState("");
  const [page, setPage] = useState(1);
  const listRef = useRef<HTMLDivElement | null>(null);
  // 翻页后把列表滚回顶部，避免停在上页的滚动位置
  useEffect(() => {
    listRef.current?.scrollTo({ top: 0 });
  }, [page]);

  // 打开时拉全部文档 + 日记，并把当前已挂载的 ID 同步到选择状态
  // 日记本质是 notes 表里 is_daily=1 的文档，id 与文档同一空间，后端 get_note 透明可拉
  useEffect(() => {
    if (!open) return;
    setSelected(currentIds);
    setQuery("");
    setPage(1);
    setLoading(true);

    // 后端 list_notes 把 page_size 夹在 1~100，单次请求 500 实际只回 100 条。
    // 文档多时后面的文档永远进不了选项（表现为"查询不到文档"），这里分页拉全。
    const PAGE_SIZE = 100;
    const MAX_PAGES = 100; // 兜底：最多 1 万篇，避免异常 total 导致死循环
    async function loadAllNotes(): Promise<Note[]> {
      const out: Note[] = [];
      for (let page = 1; page <= MAX_PAGES; page += 1) {
        const res = await noteApi.list({ page, page_size: PAGE_SIZE });
        out.push(...res.items);
        if (res.items.length === 0 || out.length >= res.total) break;
      }
      return out;
    }

    // 日记接口失败不应连累文档列表：单独兜底为空数组
    const dailiesPromise = dailyApi.listAll().catch((e) => {
      console.warn("[ai-attach] 日记列表加载失败，已忽略:", e);
      return [] as DailyEntry[];
    });
    Promise.all([loadAllNotes(), dailiesPromise])
      .then(([notes, dailies]) => {
        setAllNotes(notes);
        setAllDailies(dailies);
        const dailyIdSet = new Set(dailies.map((d) => d.id));
        setIncludeDaily(currentIds.some((id) => dailyIdSet.has(id)));
      })
      .catch((e) => message.error(`加载失败: ${e}`))
      .finally(() => setLoading(false));
  }, [open, currentIds]);

  // 取消勾选"附加日记"时，把已选中的日记从选择里剔除，避免遗留隐藏选择
  function handleIncludeDailyChange(checked: boolean) {
    setIncludeDaily(checked);
    if (!checked) {
      const dailyIdSet = new Set(allDailies.map((d) => d.id));
      setSelected((prev) => prev.filter((id) => !dailyIdSet.has(id)));
    }
  }

  function toggle(id: number) {
    setSelected((prev) =>
      prev.includes(id) ? prev.filter((x) => x !== id) : [...prev, id],
    );
  }

  const keyword = query.trim().toLowerCase();
  const filteredNotes = keyword
    ? allNotes.filter((n) => (n.title || "").toLowerCase().includes(keyword))
    : allNotes;
  const filteredDailies = includeDaily
    ? allDailies.filter((d) => {
        if (!keyword) return true;
        const label = `📅 ${d.daily_date} ${d.title ?? ""}`.toLowerCase();
        return label.includes(keyword);
      })
    : [];
  // 弹出层不做虚拟滚动：文档每页固定 50 篇，翻页浏览；日记只展示前 50 条。
  const PAGE_SIZE = 50;
  const DAILY_LIMIT = 50;
  const totalPages = Math.max(1, Math.ceil(filteredNotes.length / PAGE_SIZE));
  const safePage = Math.min(page, totalPages);
  const notesShown = filteredNotes.slice(
    (safePage - 1) * PAGE_SIZE,
    safePage * PAGE_SIZE,
  );
  const dailiesShown = filteredDailies.slice(0, DAILY_LIMIT);
  const dailiesTruncated = filteredDailies.length > DAILY_LIMIT;

  return (
    <div style={{ width: 360 }} className="flex flex-col gap-2">
      <div className="text-xs" style={{ color: "var(--kb-text-tertiary)" }}>
        被选中的内容会作为本对话的强制上下文（整个对话共享）。
        每篇按 60% 模型上下文的均分预算自动截断。
      </div>
      <div className="flex items-center justify-between">
        <Checkbox
          checked={includeDaily}
          onChange={(e) => handleIncludeDailyChange(e.target.checked)}
        >
          同时附加日记
        </Checkbox>
        {selected.length > 0 && (
          <Button size="small" type="text" onClick={() => setSelected([])}>
            清空
          </Button>
        )}
      </div>
      <Input
        size="small"
        allowClear
        value={query}
        onChange={(e) => {
          setQuery(e.target.value);
          setPage(1);
        }}
        placeholder="搜索文档…"
      />
      <div
        ref={listRef}
        style={{
          maxHeight: 260,
          overflowY: "auto",
          border: "1px solid var(--kb-border, rgba(0,0,0,0.08))",
          borderRadius: 8,
          padding: "2px 8px",
        }}
      >
        {loading ? (
          <div
            className="py-6 text-center text-xs"
            style={{ color: "var(--kb-text-tertiary)" }}
          >
            加载中…
          </div>
        ) : notesShown.length === 0 && dailiesShown.length === 0 ? (
          <Empty
            image={Empty.PRESENTED_IMAGE_SIMPLE}
            description="没有匹配的文档"
            style={{ margin: "12px 0" }}
          />
        ) : (
          <>
            {notesShown.length > 0 && (
              <>
                <div
                  className="pt-1 pb-0.5 text-xs"
                  style={{ color: "var(--kb-text-tertiary)" }}
                >
                  文档
                </div>
                {notesShown.map((n) => (
                  <div key={n.id} className="flex items-center py-1 min-w-0">
                    <Checkbox
                      checked={selected.includes(n.id)}
                      onChange={() => toggle(n.id)}
                    >
                      <span
                        className="text-xs"
                        style={{
                          display: "inline-block",
                          maxWidth: 280,
                          overflow: "hidden",
                          textOverflow: "ellipsis",
                          whiteSpace: "nowrap",
                          verticalAlign: "bottom",
                        }}
                        title={n.title || `文档 #${n.id}`}
                      >
                        {n.title || `文档 #${n.id}`}
                      </span>
                    </Checkbox>
                  </div>
                ))}
              </>
            )}
            {dailiesShown.length > 0 && (
              <>
                <div
                  className="pt-1 pb-0.5 text-xs"
                  style={{ color: "var(--kb-text-tertiary)" }}
                >
                  日记
                </div>
                {dailiesShown.map((d) => {
                  const label = `📅 ${d.daily_date}${
                    d.title && d.title !== d.daily_date ? ` ${d.title}` : ""
                  }`;
                  return (
                    <div key={d.id} className="flex items-center py-1 min-w-0">
                      <Checkbox
                        checked={selected.includes(d.id)}
                        onChange={() => toggle(d.id)}
                      >
                        <span
                          className="text-xs"
                          style={{
                            display: "inline-block",
                            maxWidth: 280,
                            overflow: "hidden",
                            textOverflow: "ellipsis",
                            whiteSpace: "nowrap",
                            verticalAlign: "bottom",
                          }}
                          title={label}
                        >
                          {label}
                        </span>
                      </Checkbox>
                    </div>
                  );
                })}
              </>
            )}
          </>
        )}
      </div>
      <div className="flex items-center justify-between">
        <span className="text-xs" style={{ color: "var(--kb-text-tertiary)" }}>
          共 {filteredNotes.length} 篇
          {filteredNotes.length > 0 ? ` · 第 ${safePage}/${totalPages} 页` : ""}
        </span>
        <div className="flex items-center gap-1">
          <Button
            size="small"
            disabled={safePage <= 1}
            onClick={() => setPage(Math.max(1, safePage - 1))}
          >
            上一页
          </Button>
          <Button
            size="small"
            disabled={safePage >= totalPages}
            onClick={() => setPage(Math.min(totalPages, safePage + 1))}
          >
            下一页
          </Button>
        </div>
      </div>
      {dailiesTruncated && (
        <div className="text-xs" style={{ color: "var(--kb-text-tertiary)" }}>
          日记较多，仅显示前 {DAILY_LIMIT} 条。
        </div>
      )}
      <div className="flex items-center justify-between">
        <span className="text-xs" style={{ color: "var(--kb-text-tertiary)" }}>
          已选 {selected.length} 篇
        </span>
        <div className="flex gap-2">
          <Button size="small" onClick={onClose}>
            取消
          </Button>
          <Button size="small" type="primary" onClick={() => onConfirm(selected)}>
            确定
          </Button>
        </div>
      </div>
    </div>
  );
}

/**
 * 乐观插入的提问用 `Date.now()` 当临时 id（毫秒时间戳，13 位），真实 id 是自增主键。
 * 临时 id 在库里不存在，不能拿来「编辑重发」—— 等 ai:done 重拉列表换成真 id 后再允许。
 */
function isOptimisticId(id: number): boolean {
  return id >= 1_000_000_000_000;
}

/** 用户消息气泡（AI 回复由 TurnCard 渲染） */
function MessageBubble({
  message: msg,
  token,
  editing,
  canEdit,
  onEdit,
  onContextMenu,
  contextActive,
}: {
  message: AiMessage;
  token: any;
  editing?: boolean;
  canEdit?: boolean;
  onEdit?: () => void;
  onContextMenu?: (e: React.MouseEvent, m: AiMessage) => void;
  contextActive?: boolean;
}) {
  return (
    <div
      id={`ask-${msg.id}`}
      data-ask-id={msg.id}
      className="flex gap-3 mb-4 flex-row-reverse"
      onContextMenu={
        onContextMenu
          ? (e) => {
              e.preventDefault();
              onContextMenu(e, msg);
            }
          : undefined
      }
    >
      {/* 头像 */}
      <div
        className="w-7 h-7 rounded-full flex items-center justify-center shrink-0 text-xs font-bold"
        style={{ background: token.colorPrimary, color: "#fff" }}
      >
        我
      </div>

      {/* 内容
          min-w-0：默认 flex 子项 min-width: auto = 内容固有宽度，会顶破 max-w-[75%]；
          手动归零才能让 max-width 生效，长文本/无空格长串才能被裁到 75% 以内。 */}
      <div className="max-w-[75%] min-w-0 flex flex-col gap-2 items-end">
        <div
          className="px-3 py-2 rounded-lg text-sm break-words whitespace-pre-wrap"
          style={{
            background: token.colorPrimary,
            color: "#fff",
            // overflowWrap: anywhere 比 break-word 更激进：连无空格的纯英文长串
            // （如 DOI / URL）也能在任意字符处断行，避免气泡被撑开溢出聊天区
            overflowWrap: "anywhere",
            maxWidth: "100%",
            outline: contextActive || editing ? `2px solid ${token.colorPrimaryBorder}` : "none",
            outlineOffset: 2,
            opacity: editing ? 0.7 : 1,
            transition: "outline .1s, opacity .1s",
          }}
        >
          {msg.content}
        </div>
        {canEdit && onEdit && !editing && (
          <button
            type="button"
            onClick={onEdit}
            className="inline-flex items-center gap-1 text-xs px-1"
            style={{ color: token.colorTextTertiary, background: "transparent", border: "none", cursor: "pointer" }}
          >
            <Edit3 size={11} />
            编辑
          </button>
        )}
      </div>
    </div>
  );
}

import { useIsMobile } from "@/hooks/useIsMobile";
import { MobileAi } from "./MobileAi";

export default function AiChatPage() {
  const isMobile = useIsMobile();
  return isMobile ? <MobileAi /> : <DesktopAiChatPage />;
}
