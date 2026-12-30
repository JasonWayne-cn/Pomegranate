/**
 * Office 工作台文件字节缓存。
 *
 * - 以 `path + size + mtime` 作为版本键，文件变化自动失效
 * - LRU 淘汰 + 总大小上限，避免把大文件常驻内存
 * - 同一版本的并发读取合并为一次 IPC
 * - `loadFresh` 强制回源（保存前冲突检测用），并保证失效后的旧请求不回填缓存
 */
import { pptxSpikeApi } from "@/lib/api/pptxSpike";

export interface FileStatLike {
  size: number;
  mtime: number;
}

export interface FileBytesLoader {
  stat(path: string): Promise<FileStatLike | null>;
  read(path: string): Promise<ArrayBuffer>;
}

export interface FileBytesCacheOptions {
  maxEntries?: number;
  maxBytes?: number;
}

interface CacheEntry {
  version: string;
  bytes: Uint8Array;
}

const DEFAULT_MAX_ENTRIES = 6;
const DEFAULT_MAX_BYTES = 128 * 1024 * 1024;

export class FileBytesCache {
  private entries = new Map<string, CacheEntry>();
  private inflight = new Map<string, Promise<CacheEntry>>();
  private generations = new Map<string, number>();
  private totalBytes = 0;
  private readonly maxEntries: number;
  private readonly maxBytes: number;

  constructor(
    private readonly loader: FileBytesLoader,
    options: FileBytesCacheOptions = {},
  ) {
    this.maxEntries = options.maxEntries ?? DEFAULT_MAX_ENTRIES;
    this.maxBytes = options.maxBytes ?? DEFAULT_MAX_BYTES;
  }

  private versionKey(stat: FileStatLike | null): string {
    return stat ? `${stat.size}:${stat.mtime}` : "unknown";
  }

  private async currentVersion(path: string): Promise<string> {
    try {
      return this.versionKey(await this.loader.stat(path));
    } catch {
      return "unknown";
    }
  }

  private touch(path: string, entry: CacheEntry): void {
    this.entries.delete(path);
    this.entries.set(path, entry);
  }

  private store(path: string, entry: CacheEntry): void {
    if (entry.bytes.byteLength > this.maxBytes) return;
    const prev = this.entries.get(path);
    if (prev) {
      this.totalBytes -= prev.bytes.byteLength;
      this.entries.delete(path);
    }
    this.entries.set(path, entry);
    this.totalBytes += entry.bytes.byteLength;
    while (this.entries.size > this.maxEntries || this.totalBytes > this.maxBytes) {
      const oldest = this.entries.keys().next().value as string | undefined;
      if (oldest == null || oldest === path) break;
      const removed = this.entries.get(oldest);
      if (removed) this.totalBytes -= removed.bytes.byteLength;
      this.entries.delete(oldest);
    }
  }

  private async loadEntry(path: string, fresh: boolean): Promise<CacheEntry> {
    // 在任何 await 之前捕获代际：invalidate 期间在途的旧请求不得回填缓存
    const generation = this.generations.get(path) ?? 0;
    const version = await this.currentVersion(path);
    if (!fresh && version !== "unknown") {
      const hit = this.entries.get(path);
      if (hit && hit.version === version) {
        this.touch(path, hit);
        return hit;
      }
    }
    const inflightKey = `${path}\n${version}`;
    const existing = this.inflight.get(inflightKey);
    if (existing) return existing;

    const pending = (async () => {
      const bytes = new Uint8Array(await this.loader.read(path));
      const entry: CacheEntry = { version, bytes };
      const currentGeneration = this.generations.get(path) ?? 0;
      if (version !== "unknown" && currentGeneration === generation) {
        this.store(path, entry);
      }
      return entry;
    })();
    this.inflight.set(inflightKey, pending);
    try {
      return await pending;
    } finally {
      if (this.inflight.get(inflightKey) === pending) {
        this.inflight.delete(inflightKey);
      }
    }
  }

  async load(path: string): Promise<Uint8Array> {
    return (await this.loadEntry(path, false)).bytes;
  }

  /** 强制回源读取，并刷新缓存（版本变化时自动生效）。 */
  async loadFresh(path: string): Promise<Uint8Array> {
    return (await this.loadEntry(path, true)).bytes;
  }

  invalidate(path: string): void {
    this.generations.set(path, (this.generations.get(path) ?? 0) + 1);
    const removed = this.entries.get(path);
    if (removed) {
      this.totalBytes -= removed.bytes.byteLength;
      this.entries.delete(path);
    }
    for (const key of [...this.inflight.keys()]) {
      if (key.startsWith(`${path}\n`)) this.inflight.delete(key);
    }
  }

  clear(): void {
    this.entries.clear();
    this.inflight.clear();
    this.totalBytes = 0;
  }

  /** 测试/诊断用 */
  stats(): { entries: number; totalBytes: number } {
    return { entries: this.entries.size, totalBytes: this.totalBytes };
  }
}

export const officeFileBytesCache = new FileBytesCache({
  stat: (path) => pptxSpikeApi.fileStat(path),
  read: (path) => pptxSpikeApi.read(path),
});
