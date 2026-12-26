import { describe, expect, it } from "vitest";
import {
  decodeAnchorFragment,
  resolveHeadingAnchor,
  toLooseHeadingSlug,
  type HeadingHit,
} from "./headingAnchor";

function hit(text: string, anchor: string, pos = 0): HeadingHit {
  return { anchor, text, pos, nodeSize: 10, level: 1 };
}

describe("headingAnchor 文档内锚点解析", () => {
  it("解码 TOC 里的 percent-encoding 锚点", () => {
    expect(
      decodeAnchorFragment("#1-pomegranate-%E6%98%AF%E4%BB%80%E4%B9%88"),
    ).toBe("1-pomegranate-是什么");
    expect(decodeAnchorFragment("#%E0%A4%A")).toBe("%e0%a4%a");
  });

  it("宽松 slug 去掉标点，与 GitHub TOC 口径一致", () => {
    expect(toLooseHeadingSlug("1. Pomegranate 是什么")).toBe(
      "1-pomegranate-是什么",
    );
    expect(toLooseHeadingSlug("**Hello**, World!")).toBe("hello-world");
    expect(toLooseHeadingSlug("   ")).toBe("untitled");
  });

  it("精确命中本应用 heading anchor（含重复后缀 -2）", () => {
    const headings = [
      hit("概述", "概述", 0),
      hit("概述", "概述-2", 20),
    ];
    expect(resolveHeadingAnchor(headings, "#概述")?.pos).toBe(0);
    expect(resolveHeadingAnchor(headings, "#概述-2")?.pos).toBe(20);
  });

  it("兼容 GitHub TOC 的宽松 slug（标题带标点也能命中）", () => {
    const headings = [
      hit("1. Pomegranate 是什么", "1.-pomegranate-是什么", 5),
    ];
    expect(
      resolveHeadingAnchor(
        headings,
        "#1-pomegranate-%E6%98%AF%E4%BB%80%E4%B9%88",
      )?.pos,
    ).toBe(5);
  });

  it("重复标题兼容 GitHub(-1) 与本应用(-2) 两种后缀", () => {
    const headings = [
      hit("小结", "小结", 0),
      hit("小结", "小结-2", 30),
    ];
    expect(resolveHeadingAnchor(headings, "#小结-1")?.pos).toBe(30);
    expect(resolveHeadingAnchor(headings, "#小结-2")?.pos).toBe(30);
  });

  it("不存在或空锚点返回 null", () => {
    expect(resolveHeadingAnchor([hit("概述", "概述")], "#不存在")).toBeNull();
    expect(resolveHeadingAnchor([hit("概述", "概述")], "#")).toBeNull();
  });
});
