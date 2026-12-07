import { useCallback, useRef } from "react";

/**
 * 「粘底」滚动：流式内容追加时自动跟到底部，但用户一旦向上滚动查看历史，
 * 就暂停自动滚动；等用户自己滚回接近底部后再恢复。
 *
 * 用法：
 * ```tsx
 * const { ref, onScroll, scrollToBottom, shouldStick, forceStick } =
 *   useStickToBottom<HTMLDivElement>();
 * <div ref={ref} onScroll={onScroll}>…</div>;
 * useEffect(() => {
 *   if (shouldStick()) scrollToBottom();
 * }, [messages]);
 * ```
 */
export function useStickToBottom<T extends HTMLElement>(threshold = 80) {
  const ref = useRef<T | null>(null);
  const stickRef = useRef(true);

  const onScroll = useCallback(() => {
    const el = ref.current;
    if (!el) return;
    stickRef.current =
      el.scrollHeight - el.scrollTop - el.clientHeight < threshold;
  }, [threshold]);

  const shouldStick = useCallback(() => stickRef.current, []);

  const scrollToBottom = useCallback((behavior: ScrollBehavior = "smooth") => {
    const el = ref.current;
    if (!el) return;
    el.scrollTo({ top: el.scrollHeight, behavior });
  }, []);

  /** 用户主动发问 / 切换会话时强制恢复跟随 */
  const forceStick = useCallback(() => {
    stickRef.current = true;
  }, []);

  return { ref, onScroll, shouldStick, scrollToBottom, forceStick };
}
