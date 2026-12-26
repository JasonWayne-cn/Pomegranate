import { useEditor, EditorContent } from "@tiptap/react";
import StarterKit from "@tiptap/starter-kit";
import Placeholder from "@tiptap/extension-placeholder";
import Highlight from "@tiptap/extension-highlight";
import { Annotation } from "./Annotation";
import TaskList from "@tiptap/extension-task-list";
import TaskItem from "@tiptap/extension-task-item";
import Link from "@tiptap/extension-link";
import Underline from "@tiptap/extension-underline";
import Code from "@tiptap/extension-code";
import { CodeBlockEnhanced } from "./CodeBlockEnhanced";
import { Mathematics } from "@tiptap/extension-mathematics";
import Typography from "@tiptap/extension-typography";
import { Table } from "@tiptap/extension-table";
import { TableRow } from "@tiptap/extension-table-row";
import { TableCell } from "@tiptap/extension-table-cell";
import { TableHeader } from "@tiptap/extension-table-header";
import { Fragment } from "@tiptap/pm/model";
import { getHTMLFromFragment, mergeAttributes } from "@tiptap/core";
import { TextAlign } from "@tiptap/extension-text-align";
import { Color } from "@tiptap/extension-color";
import Superscript from "@tiptap/extension-superscript";
import Subscript from "@tiptap/extension-subscript";
import { FigureImage } from "./FigureExtension";
import { HeadingFold, HEADING_FOLD_REFRESH, HEADING_FOLD_KEY } from "./HeadingFold";
import {
  findHeadingByAnchor,
  decodeAnchorFragment,
  collectHeadings,
  rangeOfFolded,
} from "./headingAnchor";
import { calcEditorStats } from "@/lib/textStats";
import {
  FontSize,
  LineHeight,
  Indent,
  ParagraphWithIndent,
  HeadingWithIndent,
} from "./TextStyleExtras";
// tiptap-markdown 未提供 TS 声明，用 import 后以 any 访问
// eslint-disable-next-line @typescript-eslint/no-explicit-any
import { Markdown } from "tiptap-markdown";
import { repairBrokenImgTags } from "@/lib/imgAltRepair";
import { escapeBlockMarkersAfterHardBreak } from "@/lib/hardBreakEscape";

/** 从编辑器读出 Markdown 字符串（tiptap-markdown 注入的 storage 无类型） */
function getEditorMarkdown(editor: { storage: unknown }): string {
  const storage = editor.storage as { markdown?: { getMarkdown: () => string } };
  // 段内换行后面的「1.」「-」等转义掉，否则重开时会变成真列表、行尾多出「\」
  return escapeBlockMarkersAfterHardBreak(storage.markdown?.getMarkdown() ?? "");
}

/**
 * 修复被编辑器转义成普通文字的任务行：`\- \[ \] 任务` → `- [ ] 任务`。
 * 曾因 `<p></p>\n- [ ]` 被 markdown-it 当 HTML 块吞掉，保存后任务标记被转义；
 * 同一行里被合并的多条任务（`- [ ] a - [ ] b`）也拆回多行，避免任务永久丢失。
 */
function repairEscapedTaskLines(md: string): string {
  return md
    .split("\n")
    .map((line) => {
      if (!/^\s*\\[-*+]\s+\\\[[ xX]\\\]/.test(line)) return line;
      return line
        .replace(
          /(?:\\([-*+])|([-*+]))\s+\\\[([ xX])\\\]\s*/g,
          (_all, escBullet: string | undefined, rawBullet: string | undefined, mark: string) =>
            `\n${escBullet || rawBullet} [${mark}] `,
        )
        .replace(/^\n+/, "")
        .replace(/[ \t]+$/gm, "");
    })
    .join("\n");
}

/** 正文读入编辑器前的修复：被截断的 <img>、段内换行后被误当成列表的行、被转义的任务行（已存坏的旧笔记也能显示对） */
function prepareMarkdown(md: string): string {
  return escapeBlockMarkersAfterHardBreak(
    repairEscapedTaskLines(repairBrokenImgTags(md)),
  );
}

/**
 * 表格是否含手动调过的列宽
 *
 * Tiptap Table 的 `tableCell` / `tableHeader` 在用户拖动列宽分隔条后会写入
 * `colwidth` 属性（数组，元素为 number 或 null）；只要任意单元格里有非 null
 * 的值就视为"自定义列宽"。
 */
// eslint-disable-next-line @typescript-eslint/no-explicit-any
function tableHasCustomColWidth(tableNode: any): boolean {
  let found = false;
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  tableNode.descendants((cell: any) => {
    if (found) return false;
    const name = cell.type.name;
    if (name === "tableCell" || name === "tableHeader") {
      const cw = cell.attrs.colwidth;
      // eslint-disable-next-line @typescript-eslint/no-explicit-any
      if (Array.isArray(cw) && cw.some((w: any) => w != null)) {
        found = true;
        return false;
      }
    }
    return undefined;
  });
  return found;
}

/**
 * 复刻 tiptap-markdown/src/extensions/nodes/table.js 的同名判断：
 * 表格能否用 GFM 管道语法表达。出现 rowspan/colspan、首行非全表头、cell 含
 * 多段落等情况都不行 —— 这些情况下原版 tiptap-markdown 自己也会回退到 HTML。
 */
// eslint-disable-next-line @typescript-eslint/no-explicit-any
function isTableMarkdownSerializable(node: any): boolean {
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  const rows: any[] = [];
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  node.forEach((row: any) => rows.push(row));
  const firstRow = rows[0];
  if (!firstRow) return true;
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  const cellsOf = (row: any): any[] => {
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    const arr: any[] = [];
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    row.forEach((c: any) => arr.push(c));
    return arr;
  };
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  const hasSpan = (c: any) => c.attrs.colspan > 1 || c.attrs.rowspan > 1;
  if (
    cellsOf(firstRow).some(
      (c) => c.type.name !== "tableHeader" || hasSpan(c) || c.childCount > 1,
    )
  ) {
    return false;
  }
  for (let i = 1; i < rows.length; i++) {
    if (
      cellsOf(rows[i]).some(
        (c) => c.type.name === "tableHeader" || hasSpan(c) || c.childCount > 1,
      )
    ) {
      return false;
    }
  }
  return true;
}

/**
 * 自定义 Table：在 tiptap-markdown 默认 serializer 上叠加"含 colwidth → 退成 HTML"。
 *
 * 默认 tiptap-markdown 只检查"是否能用 GFM 管道语法表达"（spans/多段落/首行）；
 * 一旦发现自定义列宽我们也要走 HTML，否则 colwidth 在 markdown 表格里无法保存。
 *
 * tiptap-markdown 的 getMarkdownSpec() 是 `{ ...default, ...userOverride }`，
 * 我们 addStorage 后整段 serialize 会被替换 —— 所以不能"复用默认再补一刀"，
 * 这里把默认的管道语法逻辑原样抄一份。
 */
const TableWithMarkdown = Table.extend({
  addStorage() {
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    const parentStorage = ((this as any).parent?.() ?? {}) as Record<string, unknown>;
    return {
      ...parentStorage,
      markdown: {
        // eslint-disable-next-line @typescript-eslint/no-explicit-any
        serialize(state: any, node: any, _parent: any) {
          // eslint-disable-next-line @typescript-eslint/no-explicit-any
          const editor = (this as any).editor;
          const htmlAllowed = editor?.storage?.markdown?.options?.html;

          // 含自定义列宽 / 不能 markdown 表达 → 走 HTML（前提是 markdown 配 html: true）
          if (
            (tableHasCustomColWidth(node) || !isTableMarkdownSerializable(node)) &&
            htmlAllowed
          ) {
            const html = getHTMLFromFragment(Fragment.from(node), node.type.schema);
            state.write(html);
            state.closeBlock(node);
            return;
          }

          // 默认 GFM 管道语法（与 tiptap-markdown 内置实现一致）
          state.inTable = true;
          // eslint-disable-next-line @typescript-eslint/no-explicit-any
          node.forEach((row: any, _p: number, i: number) => {
            state.write("| ");
            // eslint-disable-next-line @typescript-eslint/no-explicit-any
            row.forEach((col: any, _p2: number, j: number) => {
              if (j) state.write(" | ");
              const cellContent = col.firstChild;
              if (cellContent && cellContent.textContent.trim()) {
                state.renderInline(cellContent);
              }
            });
            state.write(" |");
            state.ensureNewLine();
            if (!i) {
              const delimiterRow = Array.from({ length: row.childCount })
                .map(() => "---")
                .join(" | ");
              state.write(`| ${delimiterRow} |`);
              state.ensureNewLine();
            }
          });
          state.closeBlock(node);
          state.inTable = false;
        },
        parse: {
          // 解析端 tiptap-markdown 走 markdown-it；HTML 表格作为 raw HTML 块直接保留
        },
      },
    };
  },
});
import { common, createLowlight } from "lowlight";
import { openPath, openUrl } from "@tauri-apps/plugin-opener";
import { useEffect, useLayoutEffect, useRef, useCallback, useState } from "react";
import { createPortal } from "react-dom";
import { message } from "antd";
import { theme as antdTheme } from "antd";
import { attachmentApi, imageApi, systemApi, videoApi } from "@/lib/api";
import { parseKbAsset, resolveAssetSrc, toKbAsset, KB_ASSET_SCHEME } from "@/lib/assetUrl";
import { isRelativeFileHref, resolveRelativeFileHref } from "@/lib/localFileLink";
import { isViewer3dExt } from "@/lib/viewer3d";
import { useAppStore } from "@/store";
import { useAttachmentPreviewStore } from "@/store/attachmentPreview";
import { EditorToolbar } from "./EditorToolbar";
import { TableBubbleMenu } from "./TableBubbleMenu";
import { AiWriteMenu } from "./AiWriteMenu";
import { WikiLinkDecoration, type WikiLinkRange } from "./WikiLinkDecoration";
import { WikiLinkSuggestion } from "./WikiLinkSuggestion";
import { WikiLinkEditModal } from "./WikiLinkEditModal";
import { DocumentWithFrontMatter, FrontMatter } from "./FrontMatter";
import {
  HeadingNumber,
  HEADING_NUMBER_KEY,
  HEADING_NUMBER_REFRESH,
} from "./HeadingNumber";
import { SearchReplaceBar } from "./SearchReplaceBar";
import { ImageLightbox } from "./ImageLightbox";
import { keyboardEventToAccel } from "@/lib/shortcuts/registry";
import { looksLikeCode } from "@/lib/pasteCodeHeuristic";
import { useEditorContextMenu } from "./useEditorContextMenu";
import { ContextMenuOverlay } from "@/components/ui/ContextMenuOverlay";
import { Video as VideoNode } from "./VideoNode";
import { VideoTimestamp } from "./VideoTimestamp";
import { Viewer3DNode } from "./Viewer3DNode";
import { EmbedVideo } from "./EmbedVideoNode";
import { AllowFileLink } from "./AllowFileLink";
import { Callout } from "./Callout";
import { Toggle, ToggleSummary, ToggleContent } from "./Toggle";
import { SearchAndReplace } from "./SearchAndReplace";
import { SlashCommand } from "./SlashCommand";
import { DataviewBlock } from "./DataviewBlock";
import { WhiteboardBlock } from "./WhiteboardBlock";
import { Columns, Column } from "./Columns";
import "tippy.js/dist/tippy.css";

const lowlight = createLowlight(common);

/**
 * 用 lowlight.highlightAuto 猜代码语言；relevance 太低时返回 null（交给代码块 NodeView
 * 的自动识别去"建议"，避免写死一个错误语言导致高亮更乱）。
 */
function detectCodeLanguage(text: string): string | null {
  try {
    const res = lowlight.highlightAuto(text) as {
      data?: { language?: string };
      relevance?: number;
    };
    const lang = res.data?.language;
    if (lang && (res.relevance ?? 0) >= 5 && lowlight.listLanguages().includes(lang)) {
      return lang;
    }
  } catch {
    // 检测失败静默
  }
  return null;
}

/**
 * T-011 自定义 markdown → Math 节点迁移
 *
 * 官方 `migrateMathStrings` 只处理单行 `$..$` 行内公式，且 regex 会把 `$$expr$$`
 * 错误捕获成内层 `$expr$`。本项目要兼容 OB markdown，行内 + 多行块级都要支持，
 * 因此重写一遍：
 *   1. 整段（textblock 的 textContent）匹配 `$$\n*expr\n*$$` → 替换整个段落为 blockMath
 *   2. 否则扫文本节点，按 inline `$..$` 替换（避开 `$10` 货币、`$$` 双号边界）
 *
 * 倒序应用替换避免位置漂移；不写入 history（迁移不应被撤销到原始 markdown）。
 *
 * 安全保证：失败时不修改 doc（`tr.docChanged` 检查）；KaTeX 渲染若 throw，
 * extension 配的 `throwOnError: false`（默认）会显示错误提示而非崩溃编辑器。
 */
function migrateOpenMathStrings(editor: import("@tiptap/react").Editor): void {
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  const schema: any = editor.schema;
  const blockMath = schema.nodes.blockMath;
  const inlineMath = schema.nodes.inlineMath;
  if (!blockMath && !inlineMath) return;

  const tr = editor.state.tr;
  type Replace = { from: number; to: number; latex: string; kind: "block" | "inline" };
  const replaces: Replace[] = [];

  // ─── 规则 0：跨段落多行块级 — 顶层连续 paragraph 形如 $$ ... $$ ───
  // tiptap-markdown 把 `$$\nmatrix\n$$` 拆成多个 <p>，单段落 regex 抓不到，
  // 这里在 doc 顶层扫 children，找到 `^\s*$$` 起始段 → 直到下一个 `^$$\s*$` 段，
  // 把这一段范围整体替换为 blockMath
  if (blockMath) {
    const docNode = tr.doc;
    const topChildren: { node: import("@tiptap/pm/model").Node; from: number }[] = [];
    docNode.forEach((child, offset) => {
      topChildren.push({ node: child, from: offset });
    });
    const consumed = new Set<number>();
    for (let i = 0; i < topChildren.length; i++) {
      if (consumed.has(i)) continue;
      const c = topChildren[i];
      if (!c.node.isTextblock) continue;
      const t = c.node.textContent.trim();
      if (!t.startsWith("$$")) continue;

      // 单段就闭合（如 `$$expr$$`）
      const single = /^\$\$([\s\S]+?)\$\$$/.exec(t);
      if (single) {
        replaces.push({
          from: c.from,
          to: c.from + c.node.nodeSize,
          latex: single[1].trim(),
          kind: "block",
        });
        consumed.add(i);
        continue;
      }

      // 段首是 `$$`（可能仅 `$$`，也可能 `$$expr...`）但不闭合 → 找闭合段
      // 提取段首 `$$` 之后的内容（可能为空）
      const firstChunk = t.replace(/^\$\$/, "");
      const collected: string[] = [];
      if (firstChunk) collected.push(firstChunk);
      let endIdx = -1;
      let lastChunk = "";
      for (let j = i + 1; j < topChildren.length; j++) {
        const next = topChildren[j];
        if (!next.node.isTextblock) continue;
        const nt = next.node.textContent.trim();
        if (nt.endsWith("$$")) {
          // 闭合段
          const beforeClose = nt.replace(/\$\$$/, "");
          if (beforeClose) lastChunk = beforeClose;
          endIdx = j;
          break;
        }
        collected.push(nt);
        // 防止无限扫描：超过 50 段未闭合视为不是块级公式
        if (j - i > 50) break;
      }
      if (endIdx < 0) continue; // 没找到闭合，放弃

      if (lastChunk) collected.push(lastChunk);
      const latex = collected.join("\n").trim();
      if (!latex) continue;
      const endChild = topChildren[endIdx];
      replaces.push({
        from: c.from,
        to: endChild.from + endChild.node.nodeSize,
        latex,
        kind: "block",
      });
      for (let k = i; k <= endIdx; k++) consumed.add(k);
    }
  }

  // ─── 规则 1 + 2：单段落内的块级 / 行内（与上面跨段落不重叠的部分） ───
  // 用 set 记录跨段落规则吃掉的段范围，避免重复处理
  const blockedRanges = replaces
    .filter((r) => r.kind === "block")
    .map((r) => [r.from, r.to] as [number, number]);

  function isInBlockedRange(pos: number): boolean {
    return blockedRanges.some(([f, t]) => pos >= f && pos < t);
  }

  tr.doc.descendants((node, pos) => {
    if (!node.isTextblock) return;
    if (isInBlockedRange(pos)) return;
    const text = node.textContent;
    if (!text || !text.includes("$")) return;

    if (!inlineMath) return;

    // 规则 2：行内公式 — `$..$`，避开 `$N` 数字（货币）和 `$$` 双号
    // 改写说明：原写法用了 negative lookbehind `(?<!\$)`，老 macOS / Linux
    // webkit2gtk < 2.40 / 老 Edge WebView2 不支持 ES2018 lookbehind，会让
    // `new RegExp` 直接抛 "invalid group specifier name" 致编辑器全屏崩。
    // 改用 `(^|[^$])` 显式捕获前导字符达到等价语义：m[1] 是前导（行首
    // 空串或一个非 $ 字符），m[2] 才是 LaTeX 内容；真正 $...$ 在文本里的
    // 起点要把前导长度加进去。
    const inlineRe = /(^|[^$])\$(?!\$)([^$\n]+?)\$(?!\$|\d)/g;
    const textStartInDoc = pos + 1;
    let m: RegExpExecArray | null;
    while ((m = inlineRe.exec(text)) !== null) {
      const leading = m[1];
      const latex = m[2];
      const dollarStart = m.index + leading.length;
      const dollarLen = latex.length + 2;
      replaces.push({
        from: textStartInDoc + dollarStart,
        to: textStartInDoc + dollarStart + dollarLen,
        latex,
        kind: "inline",
      });
    }
  });

  if (replaces.length === 0) return;

  // 倒序应用，避免前面的替换让后面的 from/to 错位
  const sorted = replaces.sort((a, b) => b.from - a.from);
  for (const r of sorted) {
    try {
      if (r.kind === "block") {
        tr.replaceWith(r.from, r.to, blockMath.create({ latex: r.latex }));
      } else {
        tr.replaceWith(r.from, r.to, inlineMath.create({ latex: r.latex }));
      }
    } catch (e) {
      console.warn("[math] migrate replace skipped:", r, e);
    }
  }

  if (tr.docChanged) {
    tr.setMeta("addToHistory", false);
    editor.view.dispatch(tr);
  }
}

/**
 * 给老文档里没有 id 的 video 节点 backfill 一个稳定 ID。
 *
 * Why: VideoTimestamp 节点通过 [data-video-id="<id>"] 选择器定位视频跳转。
 *      之前插入的 video 节点没有 id attr，老文档打开后无法做时间戳关联。
 *      此处遍历 doc，对所有 video.attrs.id == null 的节点 setNodeAttribute 补齐。
 *
 * 不写入 history（迁移不应被撤销到原始状态）。
 */
function backfillVideoIds(editor: import("@tiptap/react").Editor): void {
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  const schema: any = editor.schema;
  const videoType = schema.nodes.video;
  if (!videoType) return;

  const tr = editor.state.tr;
  let changed = false;
  editor.state.doc.descendants((node, pos) => {
    if (node.type !== videoType) return true;
    if (node.attrs.id) return true;
    const newId = Math.random().toString(36).slice(2, 10);
    tr.setNodeAttribute(pos, "id", newId);
    changed = true;
    return true;
  });

  if (changed) {
    tr.setMeta("addToHistory", false);
    editor.view.dispatch(tr);
  }
}

/**
 * 从 Clipboard/DataTransfer 收集所有文件，按 predicate 筛选。
 *
 * Why "items 优先 + files 兜底"：
 *   - 现代 WebView（Edge/Chromium/WebView2）`items[]` 总是齐全
 *   - 部分老来源 / IM 工具只填 `files`，不填 `items`
 *   - 早期实现是两边都读 + `Set<File>` 身份去重 —— 但 WebView2 粘贴截图时
 *     `getAsFile()` 和 `dt.files[i]` 经常返回内容相同但身份不同的两个 File
 *     对象，导致同一张截图被插入两次（issue: 截图粘贴出现两份）
 *   - 改为：`items` 取到任何文件就不再读 `files`；只有 `items` 完全为空才兜底
 */
function collectFiles(
  dt: DataTransfer | null | undefined,
  predicate: (f: File) => boolean,
): File[] {
  if (!dt) return [];
  const out: File[] = [];
  const push = (f: File | null) => {
    if (f && predicate(f)) out.push(f);
  };
  let itemsHadFile = false;
  if (dt.items) {
    for (let i = 0; i < dt.items.length; i++) {
      const item = dt.items[i];
      if (item.kind === "file") {
        itemsHadFile = true;
        push(item.getAsFile());
      }
    }
  }
  if (!itemsHadFile && dt.files) {
    for (let i = 0; i < dt.files.length; i++) push(dt.files[i]);
  }
  return out;
}

function collectImageFiles(dt: DataTransfer | null | undefined): File[] {
  return collectFiles(dt, (f) => f.type.startsWith("image/"));
}

/** 视频识别：MIME 或扩展名命中即视为视频 */
const VIDEO_FILE_EXTS = new Set(["mp4", "webm", "mkv", "mov", "avi", "m4v", "ogv"]);
function isVideoFile(f: File): boolean {
  if (f.type.startsWith("video/")) return true;
  const dot = f.name.lastIndexOf(".");
  if (dot < 0) return false;
  return VIDEO_FILE_EXTS.has(f.name.slice(dot + 1).toLowerCase());
}
function collectVideoFiles(dt: DataTransfer | null | undefined): File[] {
  return collectFiles(dt, isVideoFile);
}

/** 单个视频体积上限（字节）—— 与后端 MAX_BYTES 协同：
 *  - 粘贴：50MB（剪贴板视频极少见，主要给截屏录像用）
 *  - 拖入：100MB（IPC binary 通道传 100MB 体感 1~2s 可接受）
 *  - 超过 → 提示用文件选择器走 saveFromPath（零拷贝） */
const VIDEO_MAX_PASTE_BYTES = 50 * 1024 * 1024;
const VIDEO_MAX_DROP_BYTES = 100 * 1024 * 1024;

/** 文本类拖入：.md/.markdown/.txt（按 MIME 或扩展名识别） */
const TEXT_FILE_EXTS = new Set(["md", "markdown", "txt"]);
function collectTextFiles(dt: DataTransfer | null | undefined): File[] {
  return collectFiles(dt, (f) => {
    if (f.type === "text/plain" || f.type === "text/markdown") return true;
    const dot = f.name.lastIndexOf(".");
    if (dot < 0) return false;
    return TEXT_FILE_EXTS.has(f.name.slice(dot + 1).toLowerCase());
  });
}

/**
 * 通用附件拖入：所有非图片、非文本、非"可执行黑名单"的文件。
 *
 * 黑名单与 Rust 侧 `services/attachment.rs::BLOCKED_EXTS` 保持同步，前端提前拦截
 * 给出友好提示；服务端仍会二次校验（纵深防御）。
 */
const ATTACHMENT_BLOCKED_EXTS = new Set([
  "exe", "msi", "bat", "cmd", "ps1", "vbs", "vbe", "js", "jse", "wsf", "wsh",
  "sh", "app", "dmg", "scr", "com", "pif", "dll", "sys", "drv", "cpl", "hta",
  "jar", "apk", "ipa", "deb", "rpm",
]);

function getExt(name: string): string {
  const dot = name.lastIndexOf(".");
  return dot < 0 ? "" : name.slice(dot + 1).toLowerCase();
}

function collectAttachmentFiles(dt: DataTransfer | null | undefined): {
  files: File[];
  blocked: string[];
} {
  const blocked: string[] = [];
  const files = collectFiles(dt, (f) => {
    if (f.type.startsWith("image/")) return false; // 图片走图片分支
    if (isVideoFile(f)) return false; // 视频走视频分支（内联 <video> 节点）
    const ext = getExt(f.name);
    if (TEXT_FILE_EXTS.has(ext)) return false; // 文本走文本分支
    if (ATTACHMENT_BLOCKED_EXTS.has(ext)) {
      blocked.push(f.name);
      return false;
    }
    return true;
  });
  return { files, blocked };
}

/** 人类可读的字节数（1234 → "1.2 KB"）；纯展示用，不参与持久化 */
function humanSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  const kb = bytes / 1024;
  if (kb < 1024) return `${kb.toFixed(1)} KB`;
  const mb = kb / 1024;
  if (mb < 1024) return `${mb.toFixed(1)} MB`;
  return `${(mb / 1024).toFixed(1)} GB`;
}

/** 反解 file:// URL 拿回绝对路径，供 opener 使用 */
function fileUrlToPath(url: string): string {
  const trimmed = url.replace(/^file:\/\/\/?/, "");
  try {
    return decodeURIComponent(trimmed);
  } catch {
    return trimmed;
  }
}

/** 将 File 对象转为 base64（不含 data URL 前缀） */
/**
 * 判断 HTML 是否只是包裹图片（浏览器复制图片场景）。
 *
 * 浏览器复制图片时 HTML 通常长这样：`<meta charset='utf-8'><img src='https://...'>`，
 * 所有可见内容只是 img；而 Excel/Word 复制表格 HTML 含 <table>/文本/样式。
 *
 * 启发式：strip 掉所有 <img> 后看 body 是否还有实质内容（非空白文本 / 表格 / 列表等）。
 * 任何 strip 后仍有 textContent 或 <table>/<ul>/<ol>/<pre> 节点 → 视为富文本。
 */
/**
 * 把任意 src（http/https/data:/blob:）转成 File。
 * file:// 走另一条通路（Rust imageApi.saveFromPath），不会落到这里。
 */
async function srcToImageFile(src: string, fallbackName: string): Promise<File> {
  if (
    !src.startsWith("http://") &&
    !src.startsWith("https://") &&
    !src.startsWith("data:") &&
    !src.startsWith("blob:")
  ) {
    throw new Error(`unsupported scheme: ${src.slice(0, 30)}`);
  }
  const resp = await fetch(src);
  if (!resp.ok) throw new Error(`HTTP ${resp.status}`);
  const blob = await resp.blob();
  if (!blob.type.startsWith("image/")) {
    throw new Error(`not image: ${blob.type || "unknown"}`);
  }
  // 从 URL 末尾推断扩展名；推断失败用 fallback
  let name = fallbackName;
  if (src.startsWith("http")) {
    try {
      const path = new URL(src).pathname;
      const ext = path.split(".").pop()?.toLowerCase();
      if (ext && /^(png|jpg|jpeg|webp|gif|svg|bmp)$/.test(ext)) {
        name = `pasted-${Date.now()}.${ext}`;
      }
    } catch {
      /* keep fallback */
    }
  }
  return new File([blob], name, { type: blob.type });
}

/**
 * 把 `file:///C:/Users/.../Temp/abc.png` 解码成 Rust 能直接读的本地路径。
 * Windows 上典型形态是 `file:///C:/...`（三个斜杠 + 盘符），URL encode 字符在
 * 中文/空格路径里会出现，需要 decodeURIComponent。
 */
function fileUriToLocalPath(src: string): string {
  if (!src.startsWith("file:")) {
    throw new Error("not a file URI");
  }
  // file:/// 或 file:// 前缀都剥掉
  let path = src.replace(/^file:\/{2,3}/, "");
  try {
    path = decodeURIComponent(path);
  } catch {
    /* 解码失败保持原样（多半是非法 URL，让 Rust 侧报具体错） */
  }
  return path;
}

function isImageOnlyHtml(html: string): boolean {
  if (!html.trim()) return false;
  try {
    const doc = new DOMParser().parseFromString(html, "text/html");
    const body = doc.body;
    if (!body) return false;
    const imgs = body.querySelectorAll("img");
    if (imgs.length === 0) return false;
    imgs.forEach((img) => img.remove());
    // 富文本结构标签存在 → 不是纯图片粘贴
    if (body.querySelector("table, ul, ol, pre, blockquote, h1, h2, h3, h4, h5, h6")) {
      return false;
    }
    // 剩余可见文本去空白后非空 → 富文本
    const text = (body.textContent ?? "").replace(/\s+/g, "");
    return text.length === 0;
  } catch {
    return false;
  }
}

function fileToBase64(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      const result = reader.result as string;
      // 去掉 "data:image/png;base64," 前缀
      const base64 = result.split(",")[1];
      resolve(base64);
    };
    reader.onerror = reject;
    reader.readAsDataURL(file);
  });
}

interface TiptapEditorProps {
  /** 文档内容（Markdown 字符串） */
  content: string;
  /** 保存回调，参数为 Markdown 字符串 */
  onChange: (markdown: string) => void;
  placeholder?: string;
  /** 当前文档 ID，用于图片保存 */
  noteId?: number;
  /**
   * 当 noteId 缺失时，图片插入前调用此回调拉出一个 noteId（例如每日笔记
   * 首次写内容前还未 getOrCreate）。返回 Promise<number>；调用方负责
   * 同步自己的 noteId 状态。
   */
  ensureNoteId?: () => Promise<number>;
  /** Ctrl/Cmd + 点击 [[标题]] 时触发（编辑器内 wiki 链接跳转） */
  onWikiLinkClick?: (title: string) => void;
  /**
   * 选中文本后浮起的「问 AI」按钮回调。
   * 传入选中的纯文本，调用方负责弹抽屉 / 预填问题。
   * 不传则不显示该按钮。
   */
  onAskAi?: (selectedText: string) => void;
  /**
   * 编辑器实例就绪时回调（含 destroy 时传 null）。
   * 用于父组件订阅 doc 变化，例如外挂大纲面板根据 heading 节点渲染。
   */
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  onEditorReady?: (editor: any | null) => void;
  /**
   * 是否显示编辑器底部的简版统计（字数 / 字符 / 阅读时长）。
   * 默认 true。文档编辑器把字数挪到了顶部 MetaBar，且容器有 40vh padding-bottom，
   * 底部 stats 会被推得离视觉底部很远 → 文档页面应传 false 关闭它。
   */
  showFooterStats?: boolean;
  /**
   * 统计结果回调（字数 / 字符 / 阅读时长），300ms 合并后调用。
   * 供编辑器页底部状态栏等外部位置复用同一份数字，避免两处算法不一致。
   */
  onStats?: (stats: { words: number; chars: number; readingTime: string }) => void;
  /** 只读（阅读模式）：隐藏工具栏与 AI 浮条，仅保留正文与查找 */
  readOnly?: boolean;
  /** 外部工具栏槽位（页面顶部吸顶条）：提供时用 portal 把工具栏渲染过去 */
  toolbarSlot?: HTMLElement | null;
  /** 隐藏内置工具栏（手机端用自绘格式条直接调 editor 命令） */
  hideToolbar?: boolean;
  /** 阅读模式：只读 + 隐藏工具栏/AI 浮条；可运行时切换 */
  readingMode?: boolean;
  /** 初次打开查找栏时预填的关键词 */
  initialSearch?: string;
  /** 外部请求打开查找/替换（seq 变化触发；replace=true 带替换行） */
  openSearchRequest?: { seq: number; replace: boolean };
  /** 当前文档关联的源文件绝对路径（外部 .md / 挂载 .md）；用于解析正文里的相对路径链接 */
  sourceFilePath?: string | null;
  /**
   * 打开按当前文档目录解析出的本地文件（绝对路径）。
   * 提供方负责 Markdown 文件的应用内打开；未提供时退化为系统默认程序打开。
   */
  onOpenLinkedFile?: (absPath: string) => void | Promise<void>;
}

export function TiptapEditor({
  content,
  onChange,
  placeholder = "开始写点什么...",
  noteId,
  ensureNoteId,
  onWikiLinkClick,
  onAskAi,
  onEditorReady,
  showFooterStats = true,
  onStats,
  readOnly = false,
  toolbarSlot,
  hideToolbar = false,
  readingMode = false,
  initialSearch,
  openSearchRequest,
  sourceFilePath,
  onOpenLinkedFile,
}: TiptapEditorProps) {
  const effectiveReadOnly = readOnly || readingMode;
  const isExternalUpdate = useRef(false);
  const noteIdRef = useRef<number | undefined>(noteId);
  noteIdRef.current = noteId;
  const sourceFilePathRef = useRef<string | null | undefined>(sourceFilePath);
  sourceFilePathRef.current = sourceFilePath;
  const openLinkedFileRef = useRef(onOpenLinkedFile);
  useEffect(() => {
    openLinkedFileRef.current = onOpenLinkedFile;
  }, [onOpenLinkedFile]);

  // 用 ref 保持 onWikiLinkClick 最新引用，避免 Tiptap 扩展闭包过期
  const wikiClickRef = useRef(onWikiLinkClick);
  // ensureNoteId 同样用 ref：它常是组件每次渲染新建的闭包，不能进依赖数组
  const ensureNoteIdRef = useRef(ensureNoteId);
  ensureNoteIdRef.current = ensureNoteId;
  useEffect(() => {
    wikiClickRef.current = onWikiLinkClick;
  }, [onWikiLinkClick]);

  // onUpdate 防抖：每次按键都序列化整篇文档（O(doc size)）代价不低，长文档在 WKWebView 上肉眼可感。
  // 用 ref 承载最新 onChange，避免依赖变化重建 editor；用 timer ref 做 300ms 尾触发，
  // unmount / editor blur 时强制 flush，保证保存按钮永远能拿到最新 markdown。
  const onChangeRef = useRef(onChange);
  useEffect(() => {
    onChangeRef.current = onChange;
  }, [onChange]);
  const flushTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const pendingEditorRef = useRef<{ storage: unknown } | null>(null);
  // 「上一次上报给父组件的 markdown」基线：过滤不改变 markdown 的 onUpdate 与
  // DB 内容归一化，避免打开空白日期/切换日记时被误判为用户编辑而自动建档。
  const lastEmittedRef = useRef<string | null>(null);
  const emitIfChanged = useCallback((pending: { storage: unknown }) => {
    const md = getEditorMarkdown(pending);
    if (md === lastEmittedRef.current) return;
    lastEmittedRef.current = md;
    onChangeRef.current(md);
  }, []);
  const flushNow = useCallback(() => {
    if (flushTimerRef.current) {
      clearTimeout(flushTimerRef.current);
      flushTimerRef.current = null;
    }
    const pending = pendingEditorRef.current;
    if (pending) {
      pendingEditorRef.current = null;
      emitIfChanged(pending);
    }
  }, [emitIfChanged]);

  /** 处理图片文件：并发保存后一次性批量插入编辑器 */
  const handleImageFiles = useCallback(
    async (files: File[], editor: ReturnType<typeof useEditor>) => {
      if (!editor) return;

      // 优先用显式 noteId；不存在时尝试 ensureNoteId（例如每日笔记自动建档）
      let effectiveNoteId = noteId;
      if (!effectiveNoteId && ensureNoteIdRef.current) {
        try {
          effectiveNoteId = await ensureNoteIdRef.current();
        } catch (e) {
          message.error(`图片插入失败: ${e}`);
          return;
        }
      }
      if (!effectiveNoteId) {
        message.warning("请先保存文档后再插入图片");
        return;
      }

      const images = files.filter((f) => f.type.startsWith("image/"));
      console.log("[image-drop] received files:", images.length, images.map((f) => f.name));

      // Why: 原版在 for-await 里每次 insertContent，会让 onUpdate 连环触发、debounce 反复刷新；
      //      且 Tiptap 在同一批次中对同一 src 的 node 行为不稳定。改成全部保存完后一次性插入。
      const results = await Promise.all(
        images.map(async (file) => {
          try {
            const base64 = await fileToBase64(file);
            // imageApi.save 返回相对 data_dir 的 POSIX 路径（如 kb_assets/images/1/x.png）
            const relPath = await imageApi.save(effectiveNoteId!, file.name, base64);
            return { ok: true as const, relPath, name: file.name };
          } catch (e) {
            return { ok: false as const, err: String(e), name: file.name };
          }
        }),
      );

      const nodes: { type: string; attrs: { src: string } }[] = [];
      for (const r of results) {
        if (r.ok) {
          console.log("[image-drop] saved:", r.name, "=>", r.relPath);
          nodes.push({
            type: "imageResize",
            // 写入 kb-asset:// 虚拟 URL；DOM 渲染时由 MutationObserver 解析为 asset URL / Blob URL
            attrs: { src: toKbAsset(r.relPath) },
          });
        } else {
          message.error(`图片插入失败(${r.name}): ${r.err}`);
        }
      }
      if (nodes.length === 0) return;

      // 去重：若 Rust 侧仍返回了相同 filePath（比如旧二进制没重编），至少提示用户
      const uniqueSrc = new Set(nodes.map((n) => n.attrs.src));
      if (uniqueSrc.size !== nodes.length) {
        console.warn(
          "[image-drop] 后端返回了重复路径（旧二进制？）",
          nodes.map((n) => n.attrs.src),
        );
      }

      editor.chain().focus().insertContent(nodes).run();
    },
    [noteId],
  );

  /**
   * 把 HTML 里所有可访问的 &lt;img src&gt; 抓下来保存到本地，src 替换为 kb-asset://。
   * 不可访问（file:// / 跨域 fetch 失败 / 非图片资源）的节点直接剥离，避免裂图。
   *
   * 用于「场景 B」图文混合粘贴：用户从浏览器 / 文档里复制带多张图的段落，
   * 剪贴板 HTML 中的 &lt;img src=https://...&gt; 在 Tauri WebView 不能直接渲染（CSP /
   * 防盗链 / 临时文件），必须先抓回字节存到 kb_assets 后再让 ProseMirror 解析。
   */
  const localizeHtmlImages = useCallback(
    async (
      html: string,
    ): Promise<{ html: string; ok: number; failed: number; total: number }> => {
      let effectiveNoteId = noteId;
      if (!effectiveNoteId && ensureNoteIdRef.current) {
        try {
          effectiveNoteId = await ensureNoteIdRef.current();
        } catch (e) {
          throw new Error(`无法建档：${e}`);
        }
      }
      if (!effectiveNoteId) {
        throw new Error("请先保存文档后再粘贴图文");
      }

      const doc = new DOMParser().parseFromString(html, "text/html");
      const imgs = Array.from(doc.body.querySelectorAll("img"));
      let ok = 0;
      let failed = 0;
      await Promise.all(
        imgs.map(async (img, idx) => {
          const src = img.getAttribute("src") ?? "";
          if (!src || src.startsWith("kb-asset://")) {
            // 已是本地协议，无需处理
            return;
          }
          try {
            let rel: string;
            if (src.startsWith("file:")) {
              // Office Word / 截图工具 / 资源管理器复制带图：HTML 里是
              // file:///C:/Users/.../AppData/Local/Temp/xxx.png 这种本地临时
              // 路径，前端 fetch 不到（WebView 安全策略），但 Rust 侧可以直接读盘。
              const localPath = fileUriToLocalPath(src);
              rel = await imageApi.saveFromPath(effectiveNoteId!, localPath);
            } else if (src.startsWith("http://") || src.startsWith("https://")) {
              // 远程图：优先走 Rust reqwest（绕开 WebView Origin/Referer/CORS，
              // 钉钉 / 微信 / 知乎 / CSDN 等防盗链图床基本只有这条路能成）。
              // Rust 失败再回退前端 fetch（少数站点没限制反而前端能直连）。
              try {
                rel = await imageApi.downloadFromUrl(effectiveNoteId!, src);
              } catch (rustErr) {
                console.warn("[paste] rust download failed, fallback to fetch:", {
                  srcSample: src.slice(0, 120),
                  error: String(rustErr),
                });
                const file = await srcToImageFile(
                  src,
                  `pasted-${Date.now()}-${idx}.png`,
                );
                const base64 = await fileToBase64(file);
                rel = await imageApi.save(effectiveNoteId!, file.name, base64);
              }
            } else {
              // data: / blob: → WebView 内部资源，前端 fetch 直接拿即可
              const file = await srcToImageFile(
                src,
                `pasted-${Date.now()}-${idx}.png`,
              );
              const base64 = await fileToBase64(file);
              rel = await imageApi.save(
                effectiveNoteId!,
                file.name,
                base64,
              );
            }
            img.setAttribute("src", toKbAsset(rel));
            // 清理可能的尺寸属性，让图片自然渲染（避免远程 width/height 太奇怪）
            img.removeAttribute("width");
            img.removeAttribute("height");
            img.removeAttribute("style");
            ok++;
          } catch (e) {
            console.warn(
              "[paste] localize img failed:",
              { srcSample: src.slice(0, 120), error: String(e) },
            );
            img.remove();
            failed++;
          }
        }),
      );
      return { html: doc.body.innerHTML, ok, failed, total: imgs.length };
    },
    [noteId],
  );

  /**
   * 处理粘贴/拖入的视频：Uint8Array 走 binary IPC 直传后端落盘，
   * 返回 asset URL 后插入自定义 Video 节点（内联 <video controls preload="metadata">）。
   *
   * `maxBytesEach` 控制单文件上限（粘贴 50MB / 拖入 100MB），超限提示用工具栏。
   */
  const handleVideoFiles = useCallback(
    async (files: File[], editor: ReturnType<typeof useEditor>, maxBytesEach: number) => {
      if (!editor || files.length === 0) return;

      let effectiveNoteId = noteId;
      if (!effectiveNoteId && ensureNoteIdRef.current) {
        try {
          effectiveNoteId = await ensureNoteIdRef.current();
        } catch (e) {
          message.error(`视频插入失败: ${e}`);
          return;
        }
      }
      if (!effectiveNoteId) {
        message.warning("请先保存文档后再插入视频");
        return;
      }

      // 单独筛超大文件 → 一次性提示
      const ok: File[] = [];
      const oversized: string[] = [];
      for (const f of files) {
        if (f.size > maxBytesEach) {
          oversized.push(`${f.name} (${humanSize(f.size)})`);
        } else {
          ok.push(f);
        }
      }
      if (oversized.length > 0) {
        message.warning(
          `${oversized.length} 个视频超过单文件 ${maxBytesEach / 1024 / 1024} MB 上限，请用工具栏的「插入视频」按钮选择文件：${oversized.join("、")}`,
          6,
        );
      }
      if (ok.length === 0) return;

      const results = await Promise.all(
        ok.map(async (file) => {
          try {
            const buf = await file.arrayBuffer();
            const relPath = await videoApi.save(
              effectiveNoteId!,
              file.name,
              new Uint8Array(buf),
            );
            return { ok: true as const, relPath, name: file.name };
          } catch (e) {
            return { ok: false as const, err: String(e), name: file.name };
          }
        }),
      );

      const nodes: { type: string; attrs: { src: string; id: string } }[] = [];
      for (const r of results) {
        if (r.ok) {
          nodes.push({
            type: "video",
            // 给每个视频生成稳定 id，VideoTimestamp 通过此 id 锚定跳转
            attrs: { src: toKbAsset(r.relPath), id: Math.random().toString(36).slice(2, 10) },
          });
        } else {
          message.error(`视频插入失败(${r.name}): ${r.err}`);
        }
      }
      if (nodes.length === 0) return;
      editor.chain().focus().insertContent(nodes).run();
    },
    [noteId],
  );

  /**
   * 处理拖入的通用附件：上传到 kb_assets/attachments/<note_id>/ 后，
   * 以普通 markdown 链接插入到光标处 —— 链接文本形如 "📎 filename.pdf (1.2 MB)"，
   * href 是 file:// 绝对路径；点击时由 DOM 级 click handler 拦截并调 opener。
   *
   * Why 不用自定义 Tiptap 节点：保持 markdown 序列化零改造（依赖现有 Link 扩展），
   *      将来需要卡片化 UI 时，可升级为自定义 node + nodeView，不影响存储格式。
   */
  const handleAttachmentFiles = useCallback(
    async (files: File[], editor: ReturnType<typeof useEditor>) => {
      if (!editor || files.length === 0) return;

      // 与图片同一套 noteId 获取流程（daily note 首次写入时自动建档）
      let effectiveNoteId = noteId;
      if (!effectiveNoteId && ensureNoteIdRef.current) {
        try {
          effectiveNoteId = await ensureNoteIdRef.current();
        } catch (e) {
          message.error(`附件保存失败: ${e}`);
          return;
        }
      }
      if (!effectiveNoteId) {
        message.warning("请先保存文档后再拖入附件");
        return;
      }

      const results = await Promise.all(
        files.map(async (file) => {
          try {
            const base64 = await fileToBase64(file);
            const info = await attachmentApi.save(
              effectiveNoteId!,
              file.name,
              base64,
            );
            return { ok: true as const, info };
          } catch (e) {
            return { ok: false as const, name: file.name, err: String(e) };
          }
        }),
      );

      // 批量构造要插入的 link nodes，最后一次性 insert（避免多次 onUpdate 连环刷新）
      const nodes: Array<{
        type: "text";
        text: string;
        marks: Array<{ type: "link"; attrs: { href: string } }>;
      }> = [];
      for (const r of results) {
        if (r.ok) {
          const label = `📎 ${r.info.fileName} (${humanSize(r.info.size)})`;
          // info.path 已是相对 data_dir 的 POSIX 路径；存 kb-asset:// 让 content 跨数据目录可移植
          const href = toKbAsset(r.info.path);
          nodes.push({
            type: "text",
            text: label,
            marks: [{ type: "link", attrs: { href } }],
          });
          // 在相邻附件之间加换行，避免挤在一起
          nodes.push({ type: "text", text: "\n" } as unknown as (typeof nodes)[number]);
        } else {
          message.error(`附件保存失败(${r.name}): ${r.err}`);
        }
      }
      if (nodes.length === 0) return;

      editor.chain().focus().insertContent(nodes).run();
    },
    [noteId],
  );

  /**
   * 处理拖入的 .md/.txt：读文本后附加到文末，走 setContent 经 tiptap-markdown 解析渲染。
   * Why: ProseMirror 的 insertContent 不走 markdown 解析管线；replace 整篇才能让 md 语法正确渲染。
   *      代价是光标会跳到末尾，但"拖入新文件 = 追加内容"的心智模型下可接受。
   */
  const handleTextFiles = useCallback(
    async (files: File[], editor: ReturnType<typeof useEditor>) => {
      if (!editor || files.length === 0) return;
      try {
        const texts = await Promise.all(files.map((f) => f.text()));
        const currentMd = getEditorMarkdown(editor);
        const separator = currentMd.trim() ? "\n\n" : "";
        const appendMd = texts.join("\n\n");
        editor.commands.setContent(currentMd + separator + appendMd);
        editor.commands.focus("end");
        message.success(`已插入 ${files.length} 个文本文件`);
      } catch (e) {
        message.error(`文件读取失败: ${e}`);
      }
    },
    [],
  );

  // ── 查找替换浮条（Ctrl+F / Ctrl+H 或工具栏按钮触发） ──
  const [searchOpen, setSearchOpen] = useState(false);
  const [searchShowReplace, setSearchShowReplace] = useState(false);
  const [searchInitial, setSearchInitial] = useState<string | undefined>(undefined);
  // 右键双链 →「修改链接」：记住待改双链的范围，弹选择器换目标文档
  const [editingWikiLink, setEditingWikiLink] = useState<WikiLinkRange | null>(null);
  // Ctrl/⌘+Shift+V 显式纯文本粘贴标记：一次性消费，压过"像代码"的启发式猜测
  const plainPasteShortcutRef = useRef(false);
  const wrapperRef = useRef<HTMLDivElement>(null);

  const editor = useEditor({
    extensions: [
      StarterKit.configure({
        document: false, // 用 DocumentWithFrontMatter 替代，给文档开头的属性块留位置
        // 用 ParagraphWithIndent / HeadingWithIndent 替换默认实现：
        // 缩进 / 对齐输出 HTML 块存进 .md；标题内换行输出 <br>（标题只能占一行）
        paragraph: false,
        heading: false,
        codeBlock: false, // 用 CodeBlockLowlight 替代
        // Tiptap 3.x StarterKit 自带 link/underline，这里禁用以避免和下方
        // 手动 Link.configure / Underline 重复（控制台会打印 Duplicate extension names）
        link: false,
        underline: false,
        // 行内 code 默认 excludes:"_" 会排斥所有其他 mark（包括 textStyle/fontSize），
        // 导致选中行内代码后改字号失败。这里禁用 starter-kit 自带的 code，
        // 下方手动引入 Code 并清空 excludes，让 fontSize/color/highlight 等可与
        // code mark 同时存在
        code: false,
      }),
      // YAML front-matter：文档开头 `---` 元数据块，显示为属性卡片，保存按原文写回
      DocumentWithFrontMatter,
      FrontMatter,
      ParagraphWithIndent,
      HeadingWithIndent,
      Code.configure({
        HTMLAttributes: {},
      }).extend({
        // 清空 excludes 让 textStyle / highlight / link 等其他 mark 可与 code 共存
        excludes: "",
      }),
      Placeholder.configure({ placeholder }),
      // 高亮：禁用 Tiptap 内置 Mod-Shift-h，键位改由 editorProps.handleKeyDown 读
      // store.editorHighlightShortcut 实时触发，实现"高亮快捷键可自定义"。
      // 保留内置键位会和 handleKeyDown 双触发 → toggleHighlight 跑两次互相抵消。
      Highlight.extend({
        priority: 1000,
        addKeyboardShortcuts() {
          return {};
        },
      }).configure({ multicolor: true }),
      // 批注：选中文字加补充说明，data-comment 直接存在 mark 里，跟着文档走
      Annotation,
      TaskList,
      TaskItem.configure({ nested: true }),
      // SafeLink：渲染成 <span data-href="..." role="link"> 而非 <a href>，
      // 彻底避开 Tauri WebView 对 anchor 的 navigation 旁路（preventDefault 拦不住）。
      // markdown 序列化由 prosemirror-markdown 直接读 mark.attrs.href，不读 DOM，
      // 所以输出仍是 [label](url) 标准 markdown link，往返不丢失。
      //
      // ⚠ 必须同时改 parseHTML：从 DOM 反向解析时（复制粘贴/HMR 重挂载等路径）
      //   要识别 span[data-href]，否则 label 会被当纯文本入 doc，下次保存就会
      //   出现 "label[label](url)" 的双重 bug（已踩过坑）。
      Link.extend({
        parseHTML() {
          return [
            // 兼容外部 markdown 导入的标准 anchor
            { tag: "a[href]:not([href *= 'javascript:' i])" },
            // SafeLink 自己渲染的 span
            {
              tag: "span[data-href]",
              getAttrs: (el) => ({
                href: (el as HTMLElement).getAttribute("data-href"),
              }),
            },
          ];
        },
        renderHTML({ HTMLAttributes }) {
          const realHref = (HTMLAttributes as { href?: string }).href ?? "";
          const { href: _ignored, target: _t, rel: _r, ...rest } =
            HTMLAttributes as Record<string, unknown>;
          void _ignored; void _t; void _r;
          // 邮件 / 电话链接要 Ctrl+单击才拉起系统程序（见下方点击拦截），悬停给出提示
          const hint = /^mailto:/i.test(realHref)
            ? "Ctrl+单击发送邮件"
            : /^tel:/i.test(realHref)
              ? "Ctrl+单击拨打电话"
              : undefined;
          return [
            "span",
            mergeAttributes(this.options.HTMLAttributes, rest, {
              "data-href": realHref,
              role: "link",
              tabindex: "0",
              ...(hint ? { title: hint } : {}),
            }),
            0,
          ];
        },
      }).configure({
        openOnClick: false,
        HTMLAttributes: { class: "tiptap-link" },
      }),
      Underline,
      Superscript,
      Subscript,
      // FontSize 直接继承 TextStyle，复用 textStyle mark name；Color 扩展默认就用这个
      FontSize,
      Color,
      LineHeight,
      Indent,
      CodeBlockEnhanced.configure({ lowlight }),
      // T-011: LaTeX 公式渲染（行内 $...$、块级 $$...$$，KaTeX 后端）
      Mathematics,
      Typography,
      TableWithMarkdown.configure({
        resizable: true,
        HTMLAttributes: { class: "tiptap-table" },
      }),
      TableRow,
      TableCell,
      TableHeader,
      TextAlign.configure({
        types: ["heading", "paragraph"],
      }),
      FigureImage.configure({
        inline: false,
        minWidth: 50,
        maxWidth: 1200,
      }),
      VideoNode,
      VideoTimestamp,
      Viewer3DNode,
      EmbedVideo,
      Callout,
      Toggle,
      ToggleSummary,
      ToggleContent,
      DataviewBlock,
      WhiteboardBlock,
      Columns,
      Column,
      SearchAndReplace,
      SlashCommand,
      WikiLinkDecoration.configure({
        onClick: (title: string) => wikiClickRef.current?.(title),
      }),
      WikiLinkSuggestion,
      // 标题折叠（H1–H3 左侧 chevron 折叠到下一同级标题；走 noteId 维度持久化）
      HeadingFold.configure({
        // 用 ref 读最新 noteId：日记页跨日期复用同一个编辑器实例时，
        // 扩展配置只在创建时执行一次，直接闭包旧 noteId 会把折叠状态串到别的日期。
        getFolded: () => {
          const id = noteIdRef.current;
          if (id == null) return new Set<string>();
          const arr = useAppStore.getState().notesHeadingFolded[id] ?? [];
          return new Set(arr);
        },
        onToggle: (anchor) => {
          const id = noteIdRef.current;
          if (id == null) return;
          useAppStore.getState().toggleNoteHeadingFold(id, anchor);
        },
        maxLevel: 3,
      }),
      // 标题自动编号（设置页可开关 / 选格式 / 起始层级 / 跳过手写编号）
      HeadingNumber.configure({
        getEnabled: () => useAppStore.getState().editorHeadingNumber,
        getOptions: () => {
          const s = useAppStore.getState();
          return {
            format: s.editorHeadingNumberFormat,
            startLevel: s.editorHeadingNumberStartLevel,
            skipManual: s.editorHeadingNumberSkipManual,
          };
        },
      }),
      // Markdown 序列化/反序列化：setContent 吃 Markdown，editor.storage.markdown.getMarkdown() 吐 Markdown
      Markdown.configure({
        html: true,               // 允许内联 HTML 片段（表格等复杂结构）
        tightLists: true,         // 紧凑列表
        bulletListMarker: "-",
        linkify: true,
        // 单换行 → <br>。markdown 严格语义（false 时单换行 = 空格）对非技术用户
        // 反直觉：导入 .md 段内多行内容 / 复制粘贴文本，都会因"换行被吃掉"困惑。
        // 改 true 后所见即所得（与 Notion / Logseq / GitHub Issue 一致），写回原文件
        // 时 hard break 序列化为 "  \n"（两空格+换行），下次读取还原相同视觉。
        breaks: true,
        transformPastedText: true,
        transformCopiedText: false,
      }),
      // 必须放在 Markdown 之后：onBeforeCreate 时依赖 markdown.parser 已初始化
      AllowFileLink,
    ],
    content: prepareMarkdown(content),
    editable: !(readOnly || readingMode),
    onCreate: ({ editor }) => {
      // T-011: 初始内容里如果含 $..$ / $$..$$ 字面量，编辑器创建后立即升级为 math 节点
      // 用自定义 migrate 而非官方 `migrateMathStrings`：官方只处理单行 $..$ 且会
      // 错误捕获 $$..$$，参见 migrateOpenMathStrings 文档
      try {
        migrateOpenMathStrings(editor);
      } catch (e) {
        console.warn("[math] initial migrate failed:", e);
      }
      // 给老的没有 id 的 video 节点补 ID（时间戳跳转依赖此 ID 定位视频）
      try {
        backfillVideoIds(editor);
      } catch (e) {
        console.warn("[video] backfill ids failed:", e);
      }
      // 建立 dirty 基线：编辑器加载初始 content（+ math/video 迁移）后的真实序列化输出。
      // 后续 onUpdate 以此为基准判断是否「实质变化」，避免 NodeView 属性回写 / DB 非定点
      // 内容归一化被误判为用户编辑（打开空白日期时不会触发自动保存建档）。
      lastEmittedRef.current = getEditorMarkdown(editor);
    },
    onUpdate: ({ editor }) => {
      if (isExternalUpdate.current) return;
      pendingEditorRef.current = editor;
      if (flushTimerRef.current) clearTimeout(flushTimerRef.current);
      flushTimerRef.current = setTimeout(() => {
        flushTimerRef.current = null;
        const pending = pendingEditorRef.current;
        if (pending) {
          pendingEditorRef.current = null;
          emitIfChanged(pending);
        }
      }, 300);
    },
    onBlur: () => {
      // 失焦立即 flush，避免用户切走 / 点击保存后读到 300ms 之内的旧内容
      flushNow();
    },
    editorProps: {
      handlePaste: (_view, event) => {
        // 三种主要场景：
        //   A. 浏览器复制图片：剪贴板同时有 text/html (<meta><img src=https://...>)
        //      和 image/png bytes。直接走默认 HTML 路径会渲染远程 src（Tauri WebView
        //      加载失败 → 破图）；要优先保存 bytes 到本地。
        //   B. Excel/Word/WPS 复制单元格：剪贴板同时有 HTML（<table>...）和 image/png
        //      （表格位图截图）。要保留 HTML 让 Tiptap Table 接住，不能走图片分支。
        //   C. 系统截图工具（如 Snipaste）：纯 image/png 无文本。直接图片分支。
        //
        // 区分 A vs B 的启发式：HTML strip 掉所有 <img> 后剩余文本/标签是否仍有"实质"内容
        const dt = event.clipboardData;
        const types = Array.from(dt?.types ?? []);
        const hasText = types.includes("text/html") || types.includes("text/plain");
        const html = dt?.getData("text/html") ?? "";

        // 视频永远优先（视频文件不会和富文本混合）
        const videos = collectVideoFiles(dt);
        if (videos.length > 0) {
          handleVideoFiles(videos, editor, VIDEO_MAX_PASTE_BYTES);
          return true;
        }

        const images = collectImageFiles(dt);
        if (images.length > 0) {
          // 场景 C：纯图片
          if (!hasText) {
            handleImageFiles(images, editor);
            return true;
          }
          // 场景 A：HTML 实际只是包裹一个/多个 img（浏览器复制图片）
          if (isImageOnlyHtml(html)) {
            handleImageFiles(images, editor);
            return true;
          }
          // 场景 B：富文本 + 图片（Excel 表格等）→ 让 ProseMirror 走 HTML 路径
        }

        // 场景 D：图文混合（HTML 含 <img>，但不属于 A/B/C）。
        // 典型来源：浏览器复制带多张图的整段、Notion / 飞书 / 钉钉富文本片段。
        // ProseMirror 默认 HTML 路径会保留远程 src，Tauri WebView 大概率拉不到 →
        // 用户体验"图片消失"。这里异步抓远程图存本地后再插入。
        if (html && /<img[^>]/i.test(html)) {
          void (async () => {
            try {
              const { html: localized, ok, failed, total } =
                await localizeHtmlImages(html);
              editor.chain().focus().insertContent(localized).run();
              if (failed > 0) {
                message.warning(
                  `粘贴完成：${ok}/${total} 张图已保存到本地，${failed} 张无法访问已移除`,
                );
              } else if (ok > 0) {
                message.success(`已粘贴并保存 ${ok} 张图到本地`);
              }
            } catch (e) {
              message.error(`粘贴处理失败：${e}`);
            }
          })();
          return true;
        }

        // 场景 F：纯文本代码 → 包成代码块，绕开 markdown 往返。
        // 笔记以 Markdown 存储，纯文本代码当普通文本粘贴时，4 空格缩进会被当成缩进代码块、
        // 行首 `*` 会变列表、ASCII 对齐空格会被折叠 —— 粘完当场就坏。
        // 触发条件（保守）：设置开启 + 剪贴板无富文本 HTML + 用户没显式要求纯文本 + 像代码。
        const plainText = dt?.getData("text/plain") ?? "";
        const explicitPlainPaste = plainPasteShortcutRef.current;
        plainPasteShortcutRef.current = false;
        if (
          useAppStore.getState().pasteCodeAsBlock &&
          !explicitPlainPaste &&
          !html.trim() &&
          plainText.trim().length > 0 &&
          looksLikeCode(plainText)
        ) {
          const code = plainText.replace(/\r\n?/g, "\n").replace(/\s+$/, "");
          const language = detectCodeLanguage(code);
          editor
            .chain()
            .focus()
            .insertContent({
              type: "codeBlock",
              attrs: { language },
              content: [{ type: "text", text: code }],
            })
            .run();
          message.success({
            content: "已识别为代码并粘贴为代码块（Ctrl+Z 撤销）",
            duration: 2,
          });
          return true;
        }

        return false;
      },
      handleKeyDown: (_view, event) => {
        // Ctrl/⌘+Shift+V = 浏览器的「粘贴为纯文本」，标记一次性纯文本意图
        if (
          (event.ctrlKey || event.metaKey) &&
          event.shiftKey &&
          (event.key === "v" || event.key === "V")
        ) {
          plainPasteShortcutRef.current = true;
        }
        // 高亮快捷键：实时读 store，实现"可自定义"
        const accel = useAppStore.getState().editorHighlightShortcut;
        if (!accel) return false; // 空串 = 用户已禁用高亮快捷键
        const pressed = keyboardEventToAccel(event);
        if (pressed && pressed === accel) {
          editor.chain().focus().toggleHighlight().run();
          return true;
        }
        return false;
      },
      handleDrop: (_view, event) => {
        const videos = collectVideoFiles(event.dataTransfer);
        if (videos.length > 0) {
          event.preventDefault();
          handleVideoFiles(videos, editor, VIDEO_MAX_DROP_BYTES);
          return true;
        }
        const images = collectImageFiles(event.dataTransfer);
        if (images.length > 0) {
          event.preventDefault();
          handleImageFiles(images, editor);
          return true;
        }
        const texts = collectTextFiles(event.dataTransfer);
        if (texts.length > 0) {
          event.preventDefault();
          handleTextFiles(texts, editor);
          return true;
        }
        const { files: attachments, blocked } = collectAttachmentFiles(
          event.dataTransfer,
        );
        if (blocked.length > 0) {
          message.warning(
            `已拦截 ${blocked.length} 个可执行/脚本文件（禁止作为附件）`,
          );
        }
        if (attachments.length > 0) {
          event.preventDefault();
          handleAttachmentFiles(attachments, editor);
          return true;
        }
        return false;
      },
    },
  });

  // 资产渲染拦截：文档 content 里的 <img>/<video> src 是 `kb-asset://<rel>`，
  // 浏览器看不懂这种协议，需要在 DOM 阶段替换为可显示 URL。
  //
  // 三条分支：
  //   A. `kb-asset://<rel>` 且 rel 以 .enc 结尾   → 加密图，invoke get_image_blob → Blob URL
  //   B. `kb-asset://<rel>` 普通明文            → resolveAssetSrc → http://asset.localhost/...
  //   C. 旧 `asset://...xxx.png.enc`（迁移前历史） → 走加密分支兼容
  //
  // ProseMirror state 里 attrs.src 永远是 `kb-asset://...`，所以 getHTML/serialize
  // 输出的 markdown 与 DB 里的一致；只有 DOM 上的 src 被替换成可视 URL。
  // 替换后 mutation 再次触发但识别不到 kb-asset:// → 自然终止，不会死循环。
  const dataDir = useAppStore((s) => s.instanceInfo?.dataDir ?? null);
  useEffect(() => {
    if (!editor) return;
    const dom = editor.view.dom as HTMLElement;
    // 单 editor 实例内复用 Blob URL，避免重复 invoke + 重复创建
    const blobCache = new Map<string, string>();

    /** 历史 asset URL → .enc 文件本地绝对路径（兼容未跑 Step 4 迁移的存量文档） */
    const extractLegacyEncPath = (src: string): string | null => {
      if (!src) return null;
      let encoded = src;
      if (encoded.startsWith("http://asset.localhost/")) {
        encoded = encoded.slice("http://asset.localhost/".length);
      } else if (encoded.startsWith("asset://localhost/")) {
        encoded = encoded.slice("asset://localhost/".length);
      } else {
        return null;
      }
      let decoded: string;
      try {
        decoded = decodeURIComponent(encoded);
      } catch {
        return null;
      }
      return decoded.endsWith(".enc") ? decoded : null;
    };

    /** 走 Blob URL 通道（加密图共用）。`pathArg` 是后端能直接读的路径（相对 OR 绝对） */
    const applyBlob = async (el: HTMLElement, pathArg: string) => {
      const cached = blobCache.get(pathArg);
      if (cached) {
        if ((el as HTMLImageElement).src !== cached) (el as HTMLImageElement).src = cached;
        return;
      }
      try {
        const bytes = await imageApi.getBlob(pathArg);
        const blob = new Blob([bytes as BlobPart]);
        const url = URL.createObjectURL(blob);
        blobCache.set(pathArg, url);
        (el as HTMLImageElement).src = url;
      } catch (e) {
        console.warn("[asset-resolve] 解密失败:", pathArg, e);
      }
    };

    const processEl = (el: HTMLElement) => {
      const src = el.getAttribute("src") ?? "";
      if (!src || src.startsWith("blob:")) return;

      const rel = parseKbAsset(src);
      if (rel) {
        // 新格式 kb-asset://
        if (rel.endsWith(".enc")) {
          void applyBlob(el, rel); // 后端 get_image_blob 已能接受相对路径
        } else if (dataDir) {
          const next = resolveAssetSrc(src, dataDir);
          if (next !== src) el.setAttribute("src", next);
        }
        return;
      }

      // 兼容老格式：未跑迁移的文档 src 仍是 asset://...xxx.enc
      const legacy = extractLegacyEncPath(src);
      if (legacy) void applyBlob(el, legacy);
    };

    const scanAll = () => {
      dom.querySelectorAll("img, video").forEach((el) => processEl(el as HTMLElement));
    };

    scanAll();

    const observer = new MutationObserver((mutations) => {
      for (const m of mutations) {
        if (m.type === "childList") {
          m.addedNodes.forEach((node) => {
            if (node instanceof HTMLImageElement || node instanceof HTMLVideoElement) {
              processEl(node);
            } else if (node instanceof HTMLElement) {
              node.querySelectorAll("img, video").forEach((el) => processEl(el as HTMLElement));
            }
          });
        } else if (
          m.type === "attributes" &&
          m.attributeName === "src" &&
          (m.target instanceof HTMLImageElement || m.target instanceof HTMLVideoElement)
        ) {
          processEl(m.target);
        }
      }
    });
    observer.observe(dom, {
      childList: true,
      subtree: true,
      attributes: true,
      attributeFilter: ["src"],
    });

    return () => {
      observer.disconnect();
      blobCache.forEach((url) => URL.revokeObjectURL(url));
      blobCache.clear();
    };
  }, [editor, dataDir]);

  // 拦截编辑器内链接点击 → 分发给系统对应程序：
  //   file:// / 本地绝对路径 → openPath（系统默认程序打开 PDF/DOC/视频等）
  //   http(s) / mailto      → openUrl（系统默认浏览器/邮箱）
  //
  // SafeLink 把 link mark 渲染成 <span data-href="..." role="link"> 而非 <a>，
  // 完全避开 Tauri WebView 对 anchor 的 navigation 旁路（tauri-apps/tauri#2791）。
  // 这里通过 [data-href] 选择器拿到真实 URL 再分发。
  useEffect(() => {
    if (!editor) return;
    const dom = editor.view.dom as HTMLElement;

    const scrollToAnchor = (href: string) => {
      const hit = findHeadingByAnchor(editor.state.doc, href);
      if (!hit) {
        message.info(`未找到对应标题：${decodeAnchorFragment(href) || href}`);
        return;
      }
      // 目标标题被折叠藏起来了 → 先展开所有包住它的折叠标题
      const currentNoteId = noteIdRef.current;
      if (currentNoteId != null) {
        const store = useAppStore.getState();
        const folded = store.notesHeadingFolded[currentNoteId] ?? [];
        if (folded.length > 0) {
          const hits = collectHeadings(editor.state.doc, 3);
          const docSize = editor.state.doc.content.size;
          const blockers = folded.filter((anchor) => {
            const range = rangeOfFolded(hits, anchor, docSize);
            return range && hit.pos >= range.from && hit.pos < range.to;
          });
          if (blockers.length > 0) {
            store.setNoteHeadingFolded(
              currentNoteId,
              folded.filter((a) => !blockers.includes(a)),
            );
          }
        }
      }
      const el = editor.view.nodeDOM(hit.pos) as HTMLElement | null;
      if (!el) {
        editor
          .chain()
          .focus()
          .setTextSelection(hit.pos + 1)
          .scrollIntoView()
          .run();
        return;
      }
      // 找最近的纵向滚动容器，避开 sticky 工具栏遮挡（与 EditorOutline 跳转同口径）
      let root: HTMLElement | null = el.parentElement;
      while (root) {
        const oy = getComputedStyle(root).overflowY;
        if (
          (oy === "auto" || oy === "scroll") &&
          root.scrollHeight > root.clientHeight
        ) {
          break;
        }
        root = root.parentElement;
      }
      if (root) {
        const toolbar = root.querySelector(
          ".tiptap-toolbar",
        ) as HTMLElement | null;
        const toolbarH = toolbar ? toolbar.getBoundingClientRect().height : 0;
        const containerRect = root.getBoundingClientRect();
        const elRect = el.getBoundingClientRect();
        const target =
          root.scrollTop + (elRect.top - containerRect.top) - toolbarH - 12;
        root.scrollTo({ top: Math.max(0, target), behavior: "smooth" });
      } else {
        el.scrollIntoView({ behavior: "smooth", block: "start" });
      }
    };

    const handler = (ev: MouseEvent) => {
      if (ev.type === "auxclick" && ev.button !== 1) return;
      const target = ev.target as HTMLElement | null;
      // 优先 SafeLink 渲染的 [data-href]；兜底 anchor[href]（兼容旧节点 / wikilink）
      const linkEl = target?.closest("[data-href], a[href]") as HTMLElement | null;
      if (!linkEl) return;
      const href =
        linkEl.getAttribute("data-href") || linkEl.getAttribute("href") || "";
      if (!href || href === "javascript:void(0)") return;

      // 文档内锚点链接（目录 TOC 等）：按标题 slug 匹配并滚动到对应标题，
      // 不走 WebView 的 location.hash（HashRouter 会被冲掉）
      if (href.startsWith("#")) {
        ev.preventDefault();
        ev.stopPropagation();
        scrollToAnchor(href);
        return;
      }

      // 邮件 / 电话：单击只提示，Ctrl/⌘+单击才拉起系统程序 ——
      // 正文里常写邮箱做示例，单击就弹邮件客户端很打扰；http(s) 保持单击打开。
      const isMailOrTel = /^(mailto:|tel:)/i.test(href);
      if (isMailOrTel && !(ev.ctrlKey || ev.metaKey)) {
        ev.preventDefault();
        ev.stopPropagation();
        message.info(
          href.startsWith("tel:")
            ? "Ctrl+单击拨打电话"
            : "Ctrl+单击发送邮件",
        );
        return;
      }

      ev.preventDefault();
      ev.stopPropagation();

      if (href.startsWith(KB_ASSET_SCHEME)) {
        const rel = parseKbAsset(href) ?? "";
        // 三维附件：优先用应用内查看器，而不是外部程序
        if (isViewer3dExt(rel)) {
          useAttachmentPreviewStore.getState().open({
            rel,
            fileName: rel.split("/").pop() || rel,
          });
          return;
        }
        // 其它附件：resolve 当前 data_dir 拿绝对路径再喂 opener
        void systemApi
          .resolveAssetAbsolute(rel)
          .then((abs) => openPath(abs))
          .catch((e) => {
            message.error(`打开附件失败: ${e}`);
          });
      } else if (href.startsWith("file://")) {
        // 旧格式：迁移 SQL 跑完后历史链接已被替换；这里保留兜底兼容未迁移的文档
        const path = fileUrlToPath(href);
        void openPath(path).catch((e) => {
          message.error(`打开附件失败: ${e}`);
        });
      } else if (/^https?:\/\//i.test(href) || href.startsWith("mailto:") || href.startsWith("tel:")) {
        void openUrl(href).catch((e) => {
          message.error(`打开链接失败: ${e}`);
        });
      } else {
        // 相对路径（如外部 README 里的 `./architecture.md`）按当前文档源文件所在目录解析；
        // 直接交给 openPath 会因为不是绝对路径而报错。
        const resolved = resolveRelativeFileHref(href, sourceFilePathRef.current);
        if (resolved) {
          const openLinked = openLinkedFileRef.current;
          if (openLinked) {
            void Promise.resolve(openLinked(resolved)).catch((e) => {
              message.error(`打开链接失败: ${e}`);
            });
          } else {
            void openPath(resolved).catch((e) => {
              message.error(`打开文件失败: ${e}`);
            });
          }
          return;
        }
        if (isRelativeFileHref(href)) {
          message.warning(
            "该链接是相对路径，但当前文档没有关联的源文件目录，无法解析；请改用绝对路径或 http(s) 链接",
          );
          return;
        }
        void openPath(href).catch((e) => {
          message.error(`打开失败: ${e}`);
        });
      }
    };
    dom.addEventListener("click", handler, true);
    dom.addEventListener("auxclick", handler, true);
    return () => {
      dom.removeEventListener("click", handler, true);
      dom.removeEventListener("auxclick", handler, true);
    };
  }, [editor]);

  // 阅读模式切换：实时改 editable，无需重建编辑器
  useEffect(() => {
    if (editor) editor.setEditable(!(readOnly || readingMode));
  }, [editor, readOnly, readingMode]);

  // 外部 content 变化时同步（如初次加载 / 日记切换日期）。
  // 用 layout effect：在浏览器绘制前完成 setContent，避免切日期时闪现上一天的正文。
  useLayoutEffect(() => {
    if (!editor) return;
    // 传进来的正是我们最后上报出去的那份 → 只是自己 onChange 的回声，跳过
    if (content === lastEmittedRef.current) return;
    const current = getEditorMarkdown(editor);
    if (content !== current) {
      isExternalUpdate.current = true;
      editor.commands.setContent(prepareMarkdown(content), { emitUpdate: false });
      // T-011: 把刚 setContent 进来的 markdown 里的 $..$ / $$..$$ 升级成 math 节点
      // tiptap-markdown 解析后是普通文本，自定义 migrate 同时处理行内 + 多行块级
      try {
        migrateOpenMathStrings(editor);
      } catch (e) {
        console.warn("[math] migrate failed:", e);
      }
      isExternalUpdate.current = false;
      // 重置 dirty 基线为本次外部内容加载后的真实序列化输出，避免随后的
      // NodeView 属性回写触发 onUpdate 被误判为用户编辑（误建空白日记）。
      lastEmittedRef.current = getEditorMarkdown(editor);
    } else {
      lastEmittedRef.current = current;
    }
  }, [content, editor]);

  // unmount 时强制 flush 防抖中的最后一次编辑，避免切 tab / 跳转时丢失末尾未传给父组件的内容
  useEffect(() => {
    return () => {
      flushNow();
    };
  }, [flushNow]);

  const { token } = antdTheme.useToken();

  // 编辑器节点右键菜单：图片/视频/附件/wiki 链接的自定义右键操作；
  // 普通文本继续走浏览器原生剪切/复制/粘贴菜单
  const { ctx: nodeCtxMenu, menuItems: nodeMenuItems } = useEditorContextMenu(
    editor,
    noteId,
    setEditingWikiLink,
  );

  /**
   * 用选中的新目标替换整段 `[[旧标题]]`。
   * 一律写成带 ID 锚点的 `[[标题|123]]`：手敲形式没有锚点，目标文档改名就断链。
   */
  function applyWikiLinkEdit(title: string, id: number) {
    const range = editingWikiLink;
    setEditingWikiLink(null);
    if (!editor || !range) return;
    editor
      .chain()
      .focus()
      .insertContentAt({ from: range.from, to: range.to }, `[[${title}|${id}]]`)
      .run();
    message.success(`已改为链接到「${title}」`);
  }

  // 编辑器统计信息：打字时不实时算，停顿 300ms 后再遍历整篇。
  // 算法与右上角 EditorStats 共用 src/lib/textStats.ts，确保两处数字永远一致。
  const [stats, setStats] = useState({ chars: 0, words: 0, readingTime: "< 1 min" });
  // onStats 常是父组件每次渲染新建的闭包，用 ref 保持最新，避免进依赖数组反复重置防抖
  const onStatsRef = useRef(onStats);
  onStatsRef.current = onStats;
  useEffect(() => {
    if (!editor) {
      setStats({ chars: 0, words: 0, readingTime: "< 1 min" });
      return;
    }
    const timer = setTimeout(() => {
      const s = calcEditorStats(editor);
      const next = {
        chars: s.chars,
        words: s.words,
        readingTime: `${s.readMinutes} min`,
      };
      setStats(next);
      onStatsRef.current?.(next);
    }, 300);
    return () => clearTimeout(timer);
    // 依赖 content prop：父组件在 onChange 后会更新 content，
    // 这反过来表示编辑器内容刚刚变过，此时触发一次 debounced 重算即可。
  }, [editor, content]);

  // 上抛 editor 实例给父组件（外挂大纲面板、调试用），unmount 时传 null 让父侧能解绑
  useEffect(() => {
    if (!onEditorReady) return;
    onEditorReady(editor);
    return () => onEditorReady(null);
  }, [editor, onEditorReady]);

  // HeadingFold：当用户点 chevron 改变折叠集合时，dispatch 一个 meta 让 plugin 重算装饰
  // （editor 的扩展 options.getFolded 总是读最新 store，但 plugin state 不会自动重算
  //   除非有 tx 经过；这里 subscribe zustand 让 store 变化主动驱动一次重算）
  const foldedForThisNote = useAppStore((s) =>
    noteId != null ? s.notesHeadingFolded[noteId] : undefined,
  );
  useEffect(() => {
    if (!editor || noteId == null) return;
    editor.view.dispatch(
      editor.view.state.tr.setMeta(HEADING_FOLD_KEY, HEADING_FOLD_REFRESH),
    );
  }, [editor, noteId, foldedForThisNote]);

  // HeadingNumber：扩展 options 读的是最新 store，但 plugin state 要有 tx 才重算，
  // 设置页改开关 / 格式 / 起始层级 / 跳过手写编号时主动推一条 meta。
  const headingNumberOn = useAppStore((s) => s.editorHeadingNumber);
  const headingNumberFormat = useAppStore((s) => s.editorHeadingNumberFormat);
  const headingNumberStartLevel = useAppStore((s) => s.editorHeadingNumberStartLevel);
  const headingNumberSkipManual = useAppStore((s) => s.editorHeadingNumberSkipManual);
  useEffect(() => {
    if (!editor) return;
    editor.view.dispatch(
      editor.view.state.tr.setMeta(HEADING_NUMBER_KEY, HEADING_NUMBER_REFRESH),
    );
  }, [
    editor,
    headingNumberOn,
    headingNumberFormat,
    headingNumberStartLevel,
    headingNumberSkipManual,
  ]);

  // Ctrl+F / Ctrl+H：编辑器 mount 后即可响应，不要求光标先进正文。
  // 多编辑器同挂载时：跳过隐藏实例；焦点在另一个 tiptap-wrapper 时让它自己处理。
  useEffect(() => {
    if (!editor) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (!(e.ctrlKey || e.metaKey) || e.shiftKey || e.altKey) return;
      const key = e.key.toLowerCase();
      if (key !== "f" && key !== "h") return;
      const wrap = wrapperRef.current;
      if (!wrap || wrap.offsetParent === null) return;
      const active = document.activeElement as HTMLElement | null;
      const other = active?.closest?.(".tiptap-wrapper");
      if (other && other !== wrap) return;
      e.preventDefault();
      setSearchInitial(undefined);
      setSearchShowReplace(key === "h");
      setSearchOpen(true);
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [editor]);

  // 工具栏「查找替换」按钮：通过 kb:find-replace 事件带上当前选区文字
  useEffect(() => {
    const onFind = (e: Event) => {
      // 多编辑器同挂载时只让可见实例响应，避免后台编辑器弹浮条
      if (!wrapperRef.current || wrapperRef.current.offsetParent === null) return;
      const detail = (e as CustomEvent<{ searchText?: string }>).detail;
      setSearchInitial(detail?.searchText?.trim() || undefined);
      setSearchShowReplace(false);
      setSearchOpen(true);
    };
    document.addEventListener("kb:find-replace", onFind as EventListener);
    return () =>
      document.removeEventListener("kb:find-replace", onFind as EventListener);
  }, []);

  // 外部请求打开查找/替换（手机端「更多 → 查找和替换」）
  useEffect(() => {
    if (!openSearchRequest) return;
    setSearchInitial(initialSearch);
    setSearchShowReplace(!!openSearchRequest.replace);
    setSearchOpen(true);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [openSearchRequest?.seq]);

  if (!editor) return null;

  return (
    <div ref={wrapperRef} className="tiptap-wrapper" style={{ position: "relative" }}>
      {!effectiveReadOnly && !hideToolbar &&
        (toolbarSlot ? (
          // 页面提供吸顶槽位时，工具栏搬到卡片外、贴在页面上方
          createPortal(
            <EditorToolbar editor={editor} noteId={noteId} ensureNoteId={ensureNoteId} />,
            toolbarSlot,
          )
        ) : (
          <EditorToolbar editor={editor} noteId={noteId} ensureNoteId={ensureNoteId} />
        ))}
      {/* 查找替换浮条（Ctrl+F / Ctrl+H 触发；Esc 关闭）。
          放在 EditorContent 之前：内部用 sticky 容器吸顶。阅读模式只查不换。 */}
      <SearchReplaceBar
        editor={editor}
        open={searchOpen}
        showReplace={searchShowReplace && !effectiveReadOnly}
        onClose={() => setSearchOpen(false)}
        initialQuery={searchInitial}
      />
      <EditorContent editor={editor} className="tiptap-content" />
      {/* 图片双击放大：事件委托覆盖正文 / 表格 / figure 内所有图片 */}
      <ImageLightbox containerRef={wrapperRef} />
      {/* 表格浮动菜单：光标在 table 内时在表格上方显示加列/加行/删列/删行/合并/拆分/删表 */}
      {!effectiveReadOnly && <TableBubbleMenu editor={editor} />}
      {/* 「问 AI 这段」与续写/总结/改写等工具按钮共享同一个浮动菜单：
          AiWriteMenu 接 onAskAi prop 后会在按钮行最前面渲染蓝色 CTA，
          整个菜单跟随鼠标位置出现，零重叠，无需独立定位逻辑 */}
      {!effectiveReadOnly && (
        <AiWriteMenu editor={editor} noteId={noteId} onAskAi={onAskAi} />
      )}
      {/* 右键双链 →「修改链接」的目标选择器 */}
      <WikiLinkEditModal
        open={!!editingWikiLink}
        currentTitle={editingWikiLink?.title ?? ""}
        onSubmit={applyWikiLinkEdit}
        onCancel={() => setEditingWikiLink(null)}
      />
      {showFooterStats && (
        <div
          className="flex items-center gap-4 px-3 pt-4 pb-3 text-xs"
          style={{ color: token.colorTextTertiary }}
        >
          <span>{stats.words} 字</span>
          <span>{stats.chars} 字符</span>
          <span>{stats.readingTime} 阅读</span>
        </div>
      )}

      {/* 节点级右键菜单（图片/视频/附件/wiki 链接） */}
      <ContextMenuOverlay
        open={!!nodeCtxMenu.state.payload}
        x={nodeCtxMenu.state.x}
        y={nodeCtxMenu.state.y}
        items={nodeMenuItems}
        onClose={nodeCtxMenu.close}
      />
    </div>
  );
}
