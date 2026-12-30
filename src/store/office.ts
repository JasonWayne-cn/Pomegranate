/**
 * Office 工作台状态：文档会话元数据 + 最近文件。
 *
 * 重对象（Worker、渲染场景、字节）不进 Zustand，放在页面的 runtime Map 里；
 * 这里只存可序列化的元数据，避免全局状态被大对象撑爆。
 */
import { create } from "zustand";
import type { OfficeFormat } from "@/lib/office/formats";

export interface OfficeSessionMeta {
  id: string;
  path: string;
  name: string;
  format: OfficeFormat;
  status: "loading" | "ready" | "error";
  error?: string;
  dirty: boolean;
  saving: boolean;
  pageCount?: number;
  /** 来自只读挂载：允许编辑但不能保存回原文件 */
  readOnly?: boolean;
  /** 是否已显式进入编辑态（默认 false = 预览锁定，点“开始编辑”后开启） */
  editEnabled?: boolean;
  /** 对应的文档库 note id（从文档库打开时携带），用于跳转思维导图/图谱/框图 */
  noteId?: number;
}

export interface RecentFile {
  path: string;
  name: string;
  format: OfficeFormat;
  at: number;
}

const RECENT_KEY = "office.recentFiles";
const MAX_RECENT = 12;

/**
 * 文件指纹缓存（path → size+mtime）。
 *
 * 用途：硬盘上「原地改名」后，旧绝对路径失效（os error 2）。打开前若发现路径不存在，
 * 用之前记录的同目录 (扩展名, size, mtime) 找回唯一候选，自动把标签切换到新路径。
 */
const FINGERPRINT_KEY = "office.fileFingerprints";
const MAX_FINGERPRINTS = 80;

export interface FileFingerprint {
  size: number;
  mtime: number;
}

function loadFingerprintMap(): Record<string, FileFingerprint> {
  try {
    const raw = localStorage.getItem(FINGERPRINT_KEY);
    if (!raw) return {};
    const parsed: unknown = JSON.parse(raw);
    return parsed && typeof parsed === "object"
      ? (parsed as Record<string, FileFingerprint>)
      : {};
  } catch {
    return {};
  }
}

function persistFingerprintMap(map: Record<string, FileFingerprint>): void {
  try {
    const entries = Object.entries(map).slice(-MAX_FINGERPRINTS);
    localStorage.setItem(FINGERPRINT_KEY, JSON.stringify(Object.fromEntries(entries)));
  } catch {
    /* 存储失败不影响打开 */
  }
}

export function loadFileFingerprint(path: string): FileFingerprint | null {
  return loadFingerprintMap()[path] ?? null;
}

export function saveFileFingerprint(path: string, fp: FileFingerprint): void {
  const map = loadFingerprintMap();
  delete map[path];
  map[path] = fp;
  persistFingerprintMap(map);
}

/** 改名后把指纹从旧路径迁移到新路径 */
export function moveFileFingerprint(
  from: string,
  to: string,
  fp: FileFingerprint,
): void {
  const map = loadFingerprintMap();
  delete map[from];
  delete map[to];
  map[to] = fp;
  persistFingerprintMap(map);
}

/** 去重（按 path）+ 置顶 + 截断；纯函数便于单测。 */
export function mergeRecent(list: RecentFile[], entry: RecentFile): RecentFile[] {
  return [entry, ...list.filter((item) => item.path !== entry.path)].slice(0, MAX_RECENT);
}

function loadRecent(): RecentFile[] {
  try {
    const raw = localStorage.getItem(RECENT_KEY);
    if (!raw) return [];
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    return parsed.filter(
      (item): item is RecentFile =>
        !!item &&
        typeof item === "object" &&
        typeof (item as RecentFile).path === "string" &&
        typeof (item as RecentFile).name === "string" &&
        typeof (item as RecentFile).format === "string",
    );
  } catch {
    return [];
  }
}

function persistRecent(list: RecentFile[]): void {
  try {
    localStorage.setItem(RECENT_KEY, JSON.stringify(list));
  } catch {
    /* 存储失败不影响使用 */
  }
}

interface OfficeStore {
  sessions: OfficeSessionMeta[];
  activeId: string | null;
  recent: RecentFile[];

  addSession: (meta: OfficeSessionMeta) => void;
  updateSession: (id: string, patch: Partial<OfficeSessionMeta>) => void;
  removeSession: (id: string) => void;
  setActive: (id: string | null) => void;

  addRecent: (entry: Omit<RecentFile, "at">) => void;
  removeRecent: (path: string) => void;
  /** 清空全部最近文件记录 */
  clearRecent: () => void;
}

export const useOfficeStore = create<OfficeStore>((set) => ({
  sessions: [],
  activeId: null,
  recent: loadRecent(),

  addSession: (meta) =>
    set((state) => ({ sessions: [...state.sessions, meta], activeId: meta.id })),

  updateSession: (id, patch) =>
    set((state) => ({
      sessions: state.sessions.map((item) => (item.id === id ? { ...item, ...patch } : item)),
    })),

  removeSession: (id) =>
    set((state) => {
      const index = state.sessions.findIndex((item) => item.id === id);
      const sessions = state.sessions.filter((item) => item.id !== id);
      let activeId = state.activeId;
      if (activeId === id) {
        const next = sessions[Math.min(index, sessions.length - 1)];
        activeId = next?.id ?? null;
      }
      return { sessions, activeId };
    }),

  setActive: (id) => set({ activeId: id }),

  addRecent: (entry) =>
    set((state) => {
      const recent = mergeRecent(state.recent, { ...entry, at: Date.now() });
      persistRecent(recent);
      return { recent };
    }),

  removeRecent: (path) =>
    set((state) => {
      const recent = state.recent.filter((item) => item.path !== path);
      persistRecent(recent);
      return { recent };
    }),

  clearRecent: () =>
    set(() => {
      try {
        localStorage.removeItem(RECENT_KEY);
      } catch {
        /* 存储清理失败不影响内存状态 */
      }
      return { recent: [] };
    }),
}));
