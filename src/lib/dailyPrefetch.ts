import { dailyApi } from "@/lib/api";
import type { Note } from "@/types";

/**
 * 日记内容预取缓存：鼠标悬停在月历日期格 / DatePicker 日期上时预取，
 * 点击切换日期时直接复用，减少 spinner 等待。
 *
 * 只缓存最近 32 个日期的 in-flight Promise，消费一次即删除（避免数据过期）。
 */
const cache = new Map<string, Promise<Note | null>>();
const MAX_ENTRIES = 32;

export function prefetchDaily(date: string): void {
  if (!date || cache.has(date)) return;
  const p = dailyApi.get(date);
  cache.set(date, p);
  // 失败的预取立刻移除，让真正点击时重新请求并正常走错误提示
  p.catch(() => {
    if (cache.get(date) === p) cache.delete(date);
  });
  if (cache.size > MAX_ENTRIES) {
    const first = cache.keys().next().value;
    if (first) cache.delete(first);
  }
}

/** 取出并消费某日期的预取结果；没有则返回 null */
export function takePrefetchedDaily(date: string): Promise<Note | null> | null {
  const p = cache.get(date);
  if (!p) return null;
  cache.delete(date);
  return p;
}

export function clearDailyPrefetch(): void {
  cache.clear();
}
