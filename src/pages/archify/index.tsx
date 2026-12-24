/**
 * Archify 框图独立页面（/archify?note=<id>）。
 *
 * - 文档内嵌 ```archify 代码块：逐个解析并渲染为可缩放/拖拽的 Archify 框图
 * - 无内嵌框图：给出空态引导（AI 生成 / 手动编写代码块）
 */
import { useEffect, useMemo, useState } from "react";
import { useNavigate, useSearchParams } from "react-router-dom";
import { Button, Dropdown, Empty, Input, Modal, Popconfirm, Space, Spin, Tag, Tooltip, message, theme as antdTheme } from "antd";
import { ArrowLeft, ChevronDown, Lightbulb, Network, RefreshCw } from "lucide-react";
import { noteApi, archifyAnalysisApi, archifyDiagramApi } from "@/lib/api";
import type { ArchifyAnalysisStatus, ArchifyDiagram, Note } from "@/types";
import { ArchifySvg } from "@/components/archify/ArchifySvg";
import { ArchifyTypeIcon } from "@/components/archify/archifyTypeIcons";
import { parseArchifySource, type ArchifyArchitectureIR } from "@/lib/archify";
import { archifyDiagramLabel, extractArchifyBlocks } from "@/lib/archifyAnalysis";
import { officePathForNote } from "@/lib/office/resolveOffice";
import { useTabsStore } from "@/store/tabs";

/** 用户可选的 Archify 图型（无分析建议时下拉展示全部） */
const ALL_DIAGRAM_TYPES = [
  "architecture",
  "workflow",
  "lifecycle",
  "sequence",
  "erd",
  "dataflow",
  "tree",
  "class",
  "timeline",
  "waterfall",
] as const;

export default function ArchifyPage() {
  const { token } = antdTheme.useToken();
  const navigate = useNavigate();
  const [searchParams] = useSearchParams();

  const noteId = useMemo(() => {
    const raw = searchParams.get("note");
    if (!raw) return null;
    const id = Number(raw);
    return Number.isFinite(id) && id > 0 ? id : null;
  }, [searchParams]);

  const [note, setNote] = useState<Note | null>(null);
  const openTab = useTabsStore((s) => s.openTab);
  const [noteError, setNoteError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [reloadKey, setReloadKey] = useState(0);

  /** 该文档已持久化的适用性分析（用于给出建议图型按钮） */
  const [analysisStatus, setAnalysisStatus] = useState<ArchifyAnalysisStatus | null>(null);
  /** AI 生成候选（预览后用户手动确认插入文档 / 保存） */
  const [generated, setGenerated] = useState<{
    ir: ArchifyArchitectureIR;
    diagramType: string;
    title: string;
    /** 自动落草的 DB 记录 id（草稿保存失败时为 null） */
    draftId?: number | null;
  } | null>(null);
  const [generatedError, setGeneratedError] = useState<string | null>(null);
  const [generating, setGenerating] = useState(false);
  const [analyzing, setAnalyzing] = useState(false);
  const [savingDiagram, setSavingDiagram] = useState(false);

  /** 已保存的独立框图（note_archify_diagrams，不写入原文档正文） */
  const [savedDiagrams, setSavedDiagrams] = useState<ArchifyDiagram[]>([]);
  const [savedLoading, setSavedLoading] = useState(false);
  const [expandedSavedId, setExpandedSavedId] = useState<number | null>(null);
  const [renaming, setRenaming] = useState<ArchifyDiagram | null>(null);
  const [renameValue, setRenameValue] = useState("");

  useEffect(() => {
    if (noteId == null) {
      setAnalysisStatus(null);
      setGenerated(null);
      setGeneratedError(null);
      return;
    }
    let cancelled = false;
    archifyAnalysisApi
      .getStatuses([noteId])
      .then((list) => {
        if (!cancelled) setAnalysisStatus(list[0] ?? null);
      })
      .catch(() => {
        if (!cancelled) setAnalysisStatus(null);
      });
    return () => {
      cancelled = true;
    };
  }, [noteId, reloadKey]);

  useEffect(() => {
    setGenerated(null);
    setGeneratedError(null);
    setExpandedSavedId(null);
  }, [noteId]);

  // 加载该文档已保存的框图 + 恢复上次未确认的生成草稿（返回文档不丢）
  useEffect(() => {
    if (noteId == null) {
      setSavedDiagrams([]);
      return;
    }
    let cancelled = false;
    setSavedLoading(true);
    Promise.all([
      archifyDiagramApi.list(noteId),
      archifyDiagramApi.getDraft(noteId),
    ])
      .then(([list, draft]) => {
        if (cancelled) return;
        setSavedDiagrams(list.filter((d) => d.status === "saved"));
        if (draft) {
          try {
            const ir = parseArchifySource(draft.ir_json);
            setGenerated((prev) =>
              prev ?? {
                ir,
                diagramType: draft.diagram_type,
                title: draft.title,
                draftId: draft.id,
              },
            );
          } catch {
            // 草稿内容损坏：忽略，不打断页面
          }
        }
      })
      .catch(() => {
        if (!cancelled) setSavedDiagrams([]);
      })
      .finally(() => {
        if (!cancelled) setSavedLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [noteId, reloadKey]);

  const suggestedTypes = analysisStatus?.suggested_types ?? [];
  const primaryType = suggestedTypes[0]?.diagram_type ?? null;

  // 图型下拉菜单：分析建议图型（带分数）排前，其余图型补齐为可选
  const generateMenuItems = useMemo(() => {
    const seen = new Set<string>();
    const ordered: string[] = [];
    for (const t of analysisStatus?.suggested_types ?? []) {
      if (!seen.has(t.diagram_type)) {
        seen.add(t.diagram_type);
        ordered.push(t.diagram_type);
      }
    }
    for (const t of ALL_DIAGRAM_TYPES) {
      if (!seen.has(t)) {
        seen.add(t);
        ordered.push(t);
      }
    }
    return ordered.map((type) => {
      const score = (analysisStatus?.suggested_types ?? []).find(
        (t) => t.diagram_type === type,
      )?.score;
      return {
        key: type,
        label: (
          <span style={{ display: "inline-flex", alignItems: "center", gap: 6 }}>
            <ArchifyTypeIcon type={type} size={13} />
            <span>
              {archifyDiagramLabel(type)}
              {score != null ? `（建议 ${score}）` : ""}
            </span>
          </span>
        ),
      };
    });
  }, [analysisStatus]);

  useEffect(() => {
    if (noteId == null) {
      setNote(null);
      setNoteError(null);
      return;
    }
    let cancelled = false;
    setLoading(true);
    setNoteError(null);
    noteApi
      .get(noteId)
      .then((n) => {
        if (!cancelled) setNote(n);
      })
      .catch((e) => {
        if (!cancelled) {
          setNote(null);
          setNoteError(String(e));
          message.error(`加载文档失败: ${e}`);
        }
      })
      .finally(() => {
        if (!cancelled) setLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [noteId, reloadKey]);

  // 从文档列表直接进入框图页时不会经过编辑器（编辑器才会 openTab），
  // 这里为当前文档登记并激活标签，保证顶部 TabBar（文档列表按钮 + 文档名 tab）可见。
  useEffect(() => {
    if (!note) return;
    openTab({
      id: note.id,
      title: note.title,
      sourceFileType: note.source_file_type,
      noteType: note.note_type,
    });
  }, [note, openTab]);

  const blockSources = useMemo(() => extractArchifyBlocks(note?.content), [note?.content]);
  const parsedBlocks = useMemo(
    () =>
      blockSources.map((src, idx) => {
        try {
          return { index: idx + 1, ir: parseArchifySource(src), error: null as string | null };
        } catch (e) {
          return {
            index: idx + 1,
            ir: null,
            error: e instanceof Error ? e.message : String(e),
          };
        }
      }),
    [blockSources],
  );

  /** 调用默认 AI 模型生成框图（不直接改写文档；生成后自动落草到独立表） */
  async function handleGenerate(diagramType?: string) {
    if (noteId == null || generating) return;
    setGenerating(true);
    setGeneratedError(null);
    try {
      const res = await archifyAnalysisApi.generate(
        noteId,
        diagramType ?? suggestedTypes[0]?.diagram_type ?? null,
      );
      const ir = parseArchifySource(res.archify_json);
      const title = res.title?.trim() || `${archifyDiagramLabel(res.diagram_type)}框图`;
      const irJson = JSON.stringify(ir, null, 2);
      let draftId: number | null = null;
      try {
        const draft = await archifyDiagramApi.saveDraft(
          noteId,
          title,
          res.diagram_type,
          irJson,
        );
        draftId = draft.id;
      } catch (saveErr) {
        console.warn("[archify] 生成草稿保存失败:", saveErr);
      }
      setGenerated({ ir, diagramType: res.diagram_type, title, draftId });
      message.success(
        draftId != null
          ? `已生成「${archifyDiagramLabel(res.diagram_type)}」框图，草稿已自动保存`
          : `已生成「${archifyDiagramLabel(res.diagram_type)}」框图（草稿保存失败）`,
      );
    } catch (e) {
      setGeneratedError(String(e));
      message.error(`生成框图失败: ${e}`);
    } finally {
      setGenerating(false);
    }
  }

  /** 把 AI 生成的框图以 ```archify 代码块追加到文档末尾 */
  async function handleInsertGenerated() {
    if (!note || !generated || savingDiagram) return;
    setSavingDiagram(true);
    try {
      const fence = "```archify\n" + JSON.stringify(generated.ir, null, 2) + "\n```";
      const nextContent = `${note.content.trimEnd()}\n\n${fence}\n`;
      const updated = await noteApi.update(note.id, {
        title: note.title,
        content: nextContent,
        folder_id: note.folder_id,
      });
      setNote(updated);
      // 已写入正文，草稿使命结束
      if (generated.draftId != null) {
        await archifyDiagramApi.delete(generated.draftId).catch(() => {});
      }
      setGenerated(null);
      setGeneratedError(null);
      setReloadKey((k) => k + 1);
      message.success("已插入文档（```archify 代码块）");
    } catch (e) {
      message.error(`插入文档失败: ${e}`);
    } finally {
      setSavingDiagram(false);
    }
  }

  /** 把当前生成结果保存为独立框图（草稿转正 / 直接保存），不修改原文档 */
  async function handleSaveGenerated() {
    if (!note || !generated || savingDiagram) return;
    setSavingDiagram(true);
    try {
      if (generated.draftId != null) {
        await archifyDiagramApi.promote(generated.draftId);
      } else {
        await archifyDiagramApi.save(
          note.id,
          generated.title,
          generated.diagramType,
          JSON.stringify(generated.ir, null, 2),
        );
      }
      setGenerated(null);
      setGeneratedError(null);
      setReloadKey((k) => k + 1);
      message.success("已保存到「已保存框图」");
    } catch (e) {
      message.error(`保存框图失败: ${e}`);
    } finally {
      setSavingDiagram(false);
    }
  }

  /** 放弃当前生成结果（同时清掉草稿） */
  async function handleDiscardGenerated() {
    if (savingDiagram) return;
    const draftId = generated?.draftId ?? null;
    setGenerated(null);
    setGeneratedError(null);
    if (draftId != null) {
      try {
        await archifyDiagramApi.delete(draftId);
      } catch {
        // 草稿清理失败不影响界面
      }
    }
  }

  function parseSavedIr(diagram: ArchifyDiagram): {
    ir: ArchifyArchitectureIR | null;
    error: string | null;
  } {
    try {
      return { ir: parseArchifySource(diagram.ir_json), error: null };
    } catch (e) {
      return { ir: null, error: e instanceof Error ? e.message : String(e) };
    }
  }

  /** 把已保存框图以 ```archify 代码块追加到文档末尾 */
  async function handleInsertSavedDiagram(diagram: ArchifyDiagram) {
    if (!note || savingDiagram) return;
    setSavingDiagram(true);
    try {
      const fence = "```archify\n" + diagram.ir_json + "\n```";
      const nextContent = `${note.content.trimEnd()}\n\n${fence}\n`;
      const updated = await noteApi.update(note.id, {
        title: note.title,
        content: nextContent,
        folder_id: note.folder_id,
      });
      setNote(updated);
      setReloadKey((k) => k + 1);
      message.success(`已将「${diagram.title || "未命名框图"}」插入文档`);
    } catch (e) {
      message.error(`插入文档失败: ${e}`);
    } finally {
      setSavingDiagram(false);
    }
  }

  async function handleDeleteSavedDiagram(diagram: ArchifyDiagram) {
    try {
      await archifyDiagramApi.delete(diagram.id);
      setExpandedSavedId((prev) => (prev === diagram.id ? null : prev));
      setReloadKey((k) => k + 1);
      message.success("已删除框图");
    } catch (e) {
      message.error(`删除失败: ${e}`);
    }
  }

  async function handleSubmitRename() {
    if (!renaming) return;
    try {
      await archifyDiagramApi.rename(renaming.id, renameValue);
      setRenaming(null);
      setReloadKey((k) => k + 1);
      message.success("已重命名");
    } catch (e) {
      message.error(`重命名失败: ${e}`);
    }
  }

  const canGenerate =
    note != null && note.note_type !== "whiteboard" && !note.is_encrypted;

  /** 本地规则计算当前文档的框图适用性与建议图型（不调用 AI） */
  async function handleAnalyzeArchify() {
    if (noteId == null || analyzing) return;
    setAnalyzing(true);
    try {
      const statuses = await archifyAnalysisApi.analyze([noteId]);
      const status = statuses[0] ?? null;
      setAnalysisStatus(status);
      const top = (status?.suggested_types ?? [])
        .slice(0, 3)
        .map((t) => `${archifyDiagramLabel(t.diagram_type)}(${t.score})`)
        .join("、");
      message.success(top ? `分析完成：${top}` : "分析完成：未发现明显的框图结构信号");
    } catch (e) {
      message.error(`分析框图失败: ${e}`);
    } finally {
      setAnalyzing(false);
    }
  }

  return (
    <div className="flex flex-col h-full">
      <div
        className="flex items-center justify-between px-4 py-2 shrink-0 kb-surface"
        style={{
          borderBottom: `1px solid ${token.colorBorderSecondary}`,
          background: token.colorBgContainer,
        }}
      >
        <div className="flex items-center gap-3 min-w-0">
          <Button
            size="small"
            icon={<ArrowLeft size={14} />}
            onClick={() => {
              // 与文档列表打开逻辑一致：外部 PDF/Word/Excel 的影子文档
              // 应回到 Office 工作台打开原文件，而不是进 /notes/:id 显示抽取文本
              if (noteId == null) {
                navigate("/notes");
                return;
              }
              void (async () => {
                const officePath = await officePathForNote(note);
                navigate(officePath ?? `/notes/${noteId}`);
              })();
            }}
          >
            {noteId != null ? "返回文档" : "返回列表"}
          </Button>
          <span
            className="inline-flex items-center gap-1.5 text-sm font-semibold truncate"
            style={{ color: token.colorText }}
          >
            <Network size={15} />
            框图
            {note ? ` · ${note.title}` : ""}
          </span>
          {noteId != null &&
            (analysisStatus ? (
              <Tooltip
                title={
                  <div style={{ fontSize: 12, lineHeight: 1.6 }}>
                    {analysisStatus.suggested_types.length > 0 && (
                      <div>
                        建议图型：
                        {analysisStatus.suggested_types
                          .map(
                            (t) =>
                              `${archifyDiagramLabel(t.diagram_type)}（${t.score} 分）`,
                          )
                          .join("、")}
                      </div>
                    )}
                    {analysisStatus.reasons.length > 0 && (
                      <div>依据：{analysisStatus.reasons.join("；")}</div>
                    )}
                    {analysisStatus.is_stale && (
                      <div>正文或分析引擎已更新，建议重新分析</div>
                    )}
                    <div>
                      分析时间：{analysisStatus.analyzed_at}（
                      {analysisStatus.engine_version}）
                    </div>
                  </div>
                }
              >
                <Tag
                  color={
                    analysisStatus.is_stale
                      ? "gold"
                      : analysisStatus.suitability === "recommended"
                        ? "blue"
                        : analysisStatus.suitability === "maybe"
                          ? "gold"
                          : "default"
                  }
                  style={{ margin: 0 }}
                >
                  {analysisStatus.is_stale
                    ? "分析需更新"
                    : analysisStatus.suitability === "recommended"
                      ? `可做图${
                          analysisStatus.suggested_types[0]
                            ? `·${archifyDiagramLabel(
                                analysisStatus.suggested_types[0].diagram_type,
                              )}`
                            : ""
                        }`
                      : analysisStatus.suitability === "maybe"
                        ? `可试${
                            analysisStatus.suggested_types[0]
                              ? `·${archifyDiagramLabel(
                                  analysisStatus.suggested_types[0].diagram_type,
                                )}`
                              : ""
                          }`
                        : "已分析"}
                </Tag>
              </Tooltip>
            ) : (
              <Tag style={{ margin: 0 }}>未分析</Tag>
            ))}
          {blockSources.length > 0 && (
            <Tag color="green" style={{ margin: 0 }}>
              嵌入框图 {blockSources.length}
            </Tag>
          )}
        </div>
        <div className="flex items-center gap-2 shrink-0">
          {noteId != null && canGenerate && (
            <Tooltip
              title={
                <div style={{ fontSize: 12, lineHeight: 1.6 }}>
                  本地规则计算（不调用 AI）：根据标题层级、代码块、表格、
                  步骤/接口/实体等关键词信号统计各图型得分，给出最多 3 个建议图型；
                  结果缓存在本地，正文变化后需重新分析。
                </div>
              }
            >
              <Button
                size="small"
                icon={<Lightbulb size={14} />}
                loading={analyzing}
                onClick={() => void handleAnalyzeArchify()}
              >
                分析框图
              </Button>
            </Tooltip>
          )}
          {noteId != null && canGenerate && (
            <Space.Compact size="small">
              <Button
                type="primary"
                title={`AI 生成框图${
                  primaryType ? `（建议图型：${archifyDiagramLabel(primaryType)}）` : ""
                }`}
                icon={<ArchifyTypeIcon type={primaryType} size={14} />}
                loading={generating}
                onClick={() => void handleGenerate(primaryType ?? undefined)}
              >
                AI 生成{primaryType ? `「${archifyDiagramLabel(primaryType)}」` : "框图"}
              </Button>
              <Dropdown
                trigger={["click"]}
                disabled={generating}
                menu={{
                  items: generateMenuItems,
                  onClick: ({ key }) => void handleGenerate(key),
                }}
              >
                <Button
                  type="primary"
                  icon={<ChevronDown size={12} />}
                  aria-label="选择框图类型"
                  title="选择其它图型生成"
                />
              </Dropdown>
            </Space.Compact>
          )}
          <Tooltip title="刷新">
            <Button
              size="small"
              icon={<RefreshCw size={14} />}
              onClick={() => setReloadKey((k) => k + 1)}
            />
          </Tooltip>
        </div>
      </div>

      <div className="flex-1" style={{ position: "relative", minHeight: 0 }}>
        {noteId == null ? (
          <div className="absolute inset-0 flex items-center justify-center">
            <Empty
              image={Empty.PRESENTED_IMAGE_SIMPLE}
              description="请从文档列表的「框图」列选择一篇文档"
            />
          </div>
        ) : loading ? (
          <div className="absolute inset-0 flex items-center justify-center">
            <Spin tip="加载文档..." />
          </div>
        ) : !note ? (
          <div className="absolute inset-0 flex items-center justify-center">
            <Empty
              image={Empty.PRESENTED_IMAGE_SIMPLE}
              description={noteError ?? "未找到该文档"}
            />
          </div>
        ) : generated ? (
          <div
            style={{
              position: "absolute",
              inset: 0,
              overflow: "auto",
              padding: "16px 20px",
              display: "flex",
              flexDirection: "column",
            }}
          >
            <div
              style={{
                flex: 1,
                minHeight: 360,
                display: "flex",
                flexDirection: "column",
                background: token.colorBgContainer,
                border: `1px solid ${token.colorBorderSecondary}`,
                borderRadius: 10,
                padding: "10px 12px",
              }}
            >
              <div
                style={{
                  display: "flex",
                  alignItems: "center",
                  justifyContent: "space-between",
                  gap: 8,
                  marginBottom: 8,
                  flexShrink: 0,
                  flexWrap: "wrap",
                }}
              >
                <div
                  style={{
                    display: "flex",
                    alignItems: "center",
                    gap: 8,
                    flexWrap: "wrap",
                    minWidth: 0,
                  }}
                >
                  <span style={{ fontSize: 12, fontWeight: 600, color: token.colorTextSecondary }}>
                    AI 生成框图 · {archifyDiagramLabel(generated.diagramType)}
                    {generated.title ? ` · ${generated.title}` : ""}
                  </span>
                  <Tooltip title="草稿自动保存在独立表，不修改文档正文；点「插入到文档」才会写入正文">
                    <Tag color={generated.draftId != null ? "blue" : "orange"} style={{ margin: 0 }}>
                      {generated.draftId != null ? "草稿已保存 · 不修改正文" : "草稿未保存 · 不修改正文"}
                    </Tag>
                  </Tooltip>
                </div>
                <Space size={6}>
                  <Dropdown
                    trigger={["click"]}
                    disabled={generating}
                    menu={{
                      items: generateMenuItems,
                      onClick: ({ key }) => void handleGenerate(key),
                    }}
                  >
                    <Button
                      size="small"
                      icon={<ArchifyTypeIcon type={generated.diagramType} size={13} />}
                      loading={generating}
                      title="切换图型重新生成（选择当前图型则重新生成）"
                    >
                      {archifyDiagramLabel(generated.diagramType)} · 切换图型
                      <ChevronDown size={12} />
                    </Button>
                  </Dropdown>
                  <Button
                    size="small"
                    type="primary"
                    loading={savingDiagram}
                    onClick={() => void handleSaveGenerated()}
                  >
                    保存框图
                  </Button>
                  <Button
                    size="small"
                    loading={savingDiagram}
                    onClick={() => void handleInsertGenerated()}
                  >
                    插入到文档
                  </Button>
                  <Button
                    size="small"
                    onClick={() => void handleDiscardGenerated()}
                  >
                    放弃
                  </Button>
                </Space>
              </div>
              {generatedError && (
                <div
                  style={{
                    fontSize: 12,
                    color: "#cf1322",
                    marginBottom: 8,
                    whiteSpace: "pre-wrap",
                    wordBreak: "break-word",
                    flexShrink: 0,
                  }}
                >
                  生成失败：{generatedError}
                </div>
              )}
              <ArchifySvg ir={generated.ir} interactive />
            </div>
          </div>
        ) : parsedBlocks.length > 0 || savedDiagrams.length > 0 || savedLoading ? (
          <div
            style={{
              position: "absolute",
              inset: 0,
              overflow: "auto",
              padding: "16px 20px",
              display: "flex",
              flexDirection: "column",
              gap: 16,
            }}
          >
            {parsedBlocks.map((block) => (
              <div
                key={`${reloadKey}-${block.index}`}
                style={{
                  flex: 1,
                  minHeight: 320,
                  display: "flex",
                  flexDirection: "column",
                  background: token.colorBgContainer,
                  border: `1px solid ${token.colorBorderSecondary}`,
                  borderRadius: 10,
                  padding: "10px 12px",
                }}
              >
                <div
                  style={{
                    fontSize: 12,
                    fontWeight: 600,
                    marginBottom: 8,
                    color: token.colorTextSecondary,
                    flexShrink: 0,
                  }}
                >
                  框图 #{block.index}
                </div>
                {block.ir ? (
                  <ArchifySvg ir={block.ir} interactive />
                ) : (
                  <div
                    style={{
                      fontSize: 12,
                      color: "#cf1322",
                      whiteSpace: "pre-wrap",
                      wordBreak: "break-word",
                    }}
                  >
                    框图解析失败：{block.error}
                  </div>
                )}
              </div>
            ))}

            {(savedDiagrams.length > 0 || savedLoading) && (
              <div style={{ display: "flex", flexDirection: "column", gap: 10 }}>
                <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
                  <span style={{ fontSize: 12, fontWeight: 600, color: token.colorTextSecondary }}>
                    已保存框图
                  </span>
                  {savedDiagrams.length > 0 && (
                    <Tag color="purple" style={{ margin: 0 }}>
                      {savedDiagrams.length}
                    </Tag>
                  )}
                  <span style={{ fontSize: 11, color: token.colorTextTertiary }}>
                    独立保存，不写入原文档正文
                  </span>
                  {savedLoading && <Spin size="small" />}
                </div>
                {savedDiagrams.map((diagram) => {
                  const expanded = expandedSavedId === diagram.id;
                  const parsed = expanded ? parseSavedIr(diagram) : null;
                  return (
                    <div
                      key={diagram.id}
                      style={{
                        background: token.colorBgContainer,
                        border: `1px solid ${token.colorBorderSecondary}`,
                        borderRadius: 10,
                        padding: "10px 12px",
                        display: "flex",
                        flexDirection: "column",
                      }}
                    >
                      <div
                        style={{
                          display: "flex",
                          alignItems: "center",
                          justifyContent: "space-between",
                          gap: 8,
                          flexWrap: "wrap",
                        }}
                      >
                        <div
                          style={{
                            display: "flex",
                            alignItems: "center",
                            gap: 8,
                            minWidth: 0,
                            flex: 1,
                          }}
                        >
                          <ArchifyTypeIcon type={diagram.diagram_type} size={14} />
                          <span
                            style={{
                              fontSize: 13,
                              fontWeight: 500,
                              color: token.colorText,
                              overflow: "hidden",
                              textOverflow: "ellipsis",
                              whiteSpace: "nowrap",
                            }}
                            title={diagram.title}
                          >
                            {diagram.title || "未命名框图"}
                          </span>
                          <Tag style={{ margin: 0 }}>
                            {archifyDiagramLabel(diagram.diagram_type)}
                          </Tag>
                          <span style={{ fontSize: 11, color: token.colorTextTertiary }}>
                            {diagram.updated_at}
                          </span>
                        </div>
                        <Space size={6}>
                          <Button
                            size="small"
                            onClick={() =>
                              setExpandedSavedId(expanded ? null : diagram.id)
                            }
                          >
                            {expanded ? "收起" : "查看"}
                          </Button>
                          <Button
                            size="small"
                            loading={savingDiagram}
                            onClick={() => void handleInsertSavedDiagram(diagram)}
                          >
                            插入到文档
                          </Button>
                          <Button
                            size="small"
                            onClick={() => {
                              setRenaming(diagram);
                              setRenameValue(diagram.title);
                            }}
                          >
                            重命名
                          </Button>
                          <Popconfirm
                            title="删除这张已保存框图？"
                            okText="删除"
                            okButtonProps={{ danger: true }}
                            cancelText="取消"
                            onConfirm={() => void handleDeleteSavedDiagram(diagram)}
                          >
                            <Button size="small" danger>
                              删除
                            </Button>
                          </Popconfirm>
                        </Space>
                      </div>
                      {expanded && (
                        <div
                          style={{
                            height: "min(60vh, 600px)",
                            minHeight: 280,
                            marginTop: 10,
                            display: "flex",
                            flexDirection: "column",
                          }}
                        >
                          {parsed?.ir ? (
                            <ArchifySvg ir={parsed.ir} interactive />
                          ) : (
                            <div
                              style={{
                                fontSize: 12,
                                color: "#cf1322",
                                whiteSpace: "pre-wrap",
                                wordBreak: "break-word",
                              }}
                            >
                              框图解析失败：{parsed?.error}
                            </div>
                          )}
                        </div>
                      )}
                    </div>
                  );
                })}
              </div>
            )}
          </div>
        ) : (
          <div className="absolute inset-0 flex items-center justify-center">
            <Empty
              image={Empty.PRESENTED_IMAGE_SIMPLE}
              description="该文档暂无框图"
            >
              <div
                style={{
                  fontSize: 12,
                  color: token.colorTextTertiary,
                  maxWidth: 520,
                  textAlign: "center",
                  marginBottom: 12,
                }}
              >
                {analysisStatus && suggestedTypes.length > 0 ? (
                  <>
                    分析建议：
                    {suggestedTypes
                      .map((t) => `${archifyDiagramLabel(t.diagram_type)}(${t.score})`)
                      .join("、")}
                    。可直接 AI 生成框图并插入文档，或在编辑器中手动编写 archify 代码块。
                  </>
                ) : analysisStatus ? (
                  <>
                    规则分析认为该文档不太适合自动生成框图；仍可尝试 AI 生成，或到编辑器中手动编写 archify 代码块。
                  </>
                ) : (
                  <>
                    未检测到 ```archify 代码块。可以点击下方按钮由 AI
                    生成框图并插入文档，或到编辑器中手动编写 archify 代码块。
                  </>
                )}
              </div>
              <Space size={8} wrap style={{ justifyContent: "center" }}>
                {canGenerate && (
                  <Tooltip
                    title={
                      <div style={{ fontSize: 12, lineHeight: 1.6 }}>
                        本地规则计算（不调用 AI）：根据标题层级、代码块、表格、
                        步骤/接口/实体等关键词信号统计各图型得分，给出最多 3 个建议图型；
                        结果缓存在本地，正文变化后需重新分析。
                      </div>
                    }
                  >
                    <Button
                      size="small"
                      icon={<Lightbulb size={14} />}
                      loading={analyzing}
                      onClick={() => void handleAnalyzeArchify()}
                    >
                      分析框图
                    </Button>
                  </Tooltip>
                )}
                {canGenerate &&
                  (suggestedTypes.length > 0 ? (
                    suggestedTypes.slice(0, 3).map((t, idx) => (
                      <Button
                        key={t.diagram_type}
                        size="small"
                        type={idx === 0 ? "primary" : "default"}
                        icon={<ArchifyTypeIcon type={t.diagram_type} size={14} />}
                        loading={generating}
                        onClick={() => void handleGenerate(t.diagram_type)}
                      >
                        AI 生成「{archifyDiagramLabel(t.diagram_type)}」
                      </Button>
                    ))
                  ) : (
                    <Button
                      size="small"
                      type="primary"
                      icon={<ArchifyTypeIcon type={suggestedTypes[0]?.diagram_type} size={14} />}
                      loading={generating}
                      onClick={() => void handleGenerate()}
                    >
                      AI 生成框图
                    </Button>
                  ))}
              </Space>
              {generating && (
                <div
                  style={{
                    marginTop: 10,
                    fontSize: 12,
                    color: token.colorTextTertiary,
                    display: "inline-flex",
                    alignItems: "center",
                    gap: 6,
                  }}
                >
                  <Spin size="small" /> 正在调用默认 AI 模型生成框图…
                </div>
              )}
              {generatedError && (
                <div
                  style={{
                    marginTop: 10,
                    fontSize: 12,
                    color: "#cf1322",
                    maxWidth: 520,
                    textAlign: "center",
                    whiteSpace: "pre-wrap",
                    wordBreak: "break-word",
                  }}
                >
                  {generatedError}
                </div>
              )}
            </Empty>
          </div>
        )}
      </div>

      <Modal
        open={renaming !== null}
        title="重命名框图"
        okText="保存"
        cancelText="取消"
        onOk={() => void handleSubmitRename()}
        onCancel={() => setRenaming(null)}
      >
        <Input
          value={renameValue}
          onChange={(e) => setRenameValue(e.target.value)}
          onPressEnter={() => void handleSubmitRename()}
          maxLength={120}
          placeholder="框图标题"
          autoFocus
        />
      </Modal>
    </div>
  );
}
