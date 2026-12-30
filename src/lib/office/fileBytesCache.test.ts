import { describe, expect, it, vi } from "vitest";
import { FileBytesCache, type FileStatLike } from "./fileBytesCache";

function bytesOf(text: string): ArrayBuffer {
  const bytes = new TextEncoder().encode(text);
  return bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength);
}

function makeLoader(initialStat: FileStatLike | null = { size: 4, mtime: 1 }) {
  let stat = initialStat;
  const read = vi.fn(async () => bytesOf("data"));
  return {
    read,
    setStat(next: FileStatLike | null) {
      stat = next;
    },
    loader: {
      stat: vi.fn(async () => stat),
      read,
    },
  };
}

describe("FileBytesCache", () => {
  it("同版本命中缓存，不重复读取", async () => {
    const { loader, read } = makeLoader();
    const cache = new FileBytesCache(loader);
    const a = await cache.load("C:/a.docx");
    const b = await cache.load("C:/a.docx");
    expect(read).toHaveBeenCalledTimes(1);
    expect(a).toBe(b);
  });

  it("文件版本变化后自动重新读取", async () => {
    const { loader, read, setStat } = makeLoader();
    const cache = new FileBytesCache(loader);
    await cache.load("C:/a.docx");
    setStat({ size: 110, mtime: 2 });
    await cache.load("C:/a.docx");
    expect(read).toHaveBeenCalledTimes(2);
  });

  it("loadFresh 强制回源", async () => {
    const { loader, read } = makeLoader();
    const cache = new FileBytesCache(loader);
    await cache.load("C:/a.docx");
    await cache.loadFresh("C:/a.docx");
    expect(read).toHaveBeenCalledTimes(2);
  });

  it("同级并发读取合并为一次", async () => {
    const { loader, read } = makeLoader();
    const cache = new FileBytesCache(loader);
    const [a, b] = await Promise.all([
      cache.load("C:/a.docx"),
      cache.load("C:/a.docx"),
    ]);
    expect(read).toHaveBeenCalledTimes(1);
    expect(a).toBe(b);
  });

  it("invalidate 后重新读取且不回填旧请求", async () => {
    const { loader, read } = makeLoader();
    const cache = new FileBytesCache(loader);
    const slow = cache.loadFresh("C:/a.docx");
    cache.invalidate("C:/a.docx");
    await slow;
    expect(cache.stats().entries).toBe(0);
    await cache.load("C:/a.docx");
    expect(read).toHaveBeenCalledTimes(2);
  });

  it("超过 maxEntries 时淘汰最久未使用项", async () => {
    const { loader, read } = makeLoader();
    const cache = new FileBytesCache(loader, { maxEntries: 1 });
    await cache.load("C:/a.docx");
    await cache.load("C:/b.docx");
    expect(cache.stats().entries).toBe(1);
    expect(read).toHaveBeenCalledTimes(2);
  });

  it("stat 失败时不读缓存，直接回源", async () => {
    const { loader, read } = makeLoader(null);
    const cache = new FileBytesCache(loader);
    await cache.load("C:/a.docx");
    await cache.load("C:/a.docx");
    expect(read).toHaveBeenCalledTimes(2);
    expect(cache.stats().entries).toBe(0);
  });
});
