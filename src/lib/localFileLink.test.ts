import { describe, it, expect } from "vitest";
import {
  isMarkdownLikeFile,
  isRelativeFileHref,
  resolveRelativeFileHref,
  stripWindowsExtendedPrefix,
} from "@/lib/localFileLink";

describe("resolveRelativeFileHref · Windows 源文件", () => {
  const src = "C:\\repo\\docs\\README.md";

  it("解析同级 ./xxx.md 链接", () => {
    expect(resolveRelativeFileHref("./architecture.md", src)).toBe(
      "C:\\repo\\docs\\architecture.md",
    );
  });

  it("解码 %20 等 URL 编码文件名", () => {
    expect(resolveRelativeFileHref("./Pomegranate%20Readme.md", src)).toBe(
      "C:\\repo\\docs\\Pomegranate Readme.md",
    );
  });

  it("支持中文百分号编码", () => {
    expect(resolveRelativeFileHref("./%E5%8A%A9%E7%A0%94.md", src)).toBe(
      "C:\\repo\\docs\\助研.md",
    );
  });

  it("支持 ../ 向上跳转与裸相对文件名", () => {
    expect(resolveRelativeFileHref("../README.md", src)).toBe("C:\\repo\\README.md");
    expect(resolveRelativeFileHref("architecture.md", src)).toBe(
      "C:\\repo\\docs\\architecture.md",
    );
  });

  it("去掉 #hash / ?query 后再解析", () => {
    expect(resolveRelativeFileHref("./architecture.md#section", src)).toBe(
      "C:\\repo\\docs\\architecture.md",
    );
    expect(resolveRelativeFileHref("./a.md?v=1", src)).toBe("C:\\repo\\docs\\a.md");
  });

  it("源路径带 canonicalize 的 \\\\?\\ 前缀时结果不带前缀", () => {
    expect(
      resolveRelativeFileHref("./architecture.md", "\\\\?\\C:\\repo\\docs\\README.md"),
    ).toBe("C:\\repo\\docs\\architecture.md");
  });

  it("UNC 路径按共享目录解析", () => {
    expect(
      resolveRelativeFileHref(
        "./architecture.md",
        "\\\\?\\UNC\\server\\share\\docs\\README.md",
      ),
    ).toBe("\\\\server\\share\\docs\\architecture.md");
  });
});

describe("resolveRelativeFileHref · POSIX 源文件", () => {
  const src = "/Users/me/repo/docs/README.md";

  it("解析同级链接与上级链接", () => {
    expect(resolveRelativeFileHref("./architecture.md", src)).toBe(
      "/Users/me/repo/docs/architecture.md",
    );
    expect(resolveRelativeFileHref("../README.md", src)).toBe("/Users/me/repo/README.md");
  });

  it("中文文件名（百分号编码）", () => {
    expect(resolveRelativeFileHref("./%E5%B8%AE%E5%8A%A9%E6%96%87%E6%A1%A3.md", src)).toBe(
      "/Users/me/repo/docs/帮助文档.md",
    );
  });
});

describe("resolveRelativeFileHref · 非相对链接 / 无上下文", () => {
  const src = "C:\\repo\\docs\\README.md";

  it("http / kb-asset / file / 绝对路径返回 null", () => {
    for (const href of [
      "https://example.com/a.md",
      "kb-asset://kb_assets/images/1/a.png",
      "file:///C:/repo/docs/a.md",
      "/abs/path/a.md",
      "C:\\repo\\docs\\a.md",
      "#anchor",
      "",
    ]) {
      expect(resolveRelativeFileHref(href, src), href).toBeNull();
    }
  });

  it("没有源文件路径或源路径本身是相对路径时返回 null", () => {
    expect(resolveRelativeFileHref("./a.md", null)).toBeNull();
    expect(resolveRelativeFileHref("./a.md", undefined)).toBeNull();
    expect(resolveRelativeFileHref("./a.md", "docs/README.md")).toBeNull();
  });
});

describe("辅助判定", () => {
  it("isRelativeFileHref", () => {
    expect(isRelativeFileHref("./a.md")).toBe(true);
    expect(isRelativeFileHref("../a.md")).toBe(true);
    expect(isRelativeFileHref("a.md")).toBe(true);
    expect(isRelativeFileHref("https://a.com")).toBe(false);
    expect(isRelativeFileHref("C:\\a.md")).toBe(false);
    expect(isRelativeFileHref("#top")).toBe(false);
  });

  it("isMarkdownLikeFile", () => {
    expect(isMarkdownLikeFile("C:\\repo\\a.md")).toBe(true);
    expect(isMarkdownLikeFile("/repo/a.MARKDOWN")).toBe(true);
    expect(isMarkdownLikeFile("/repo/a.txt")).toBe(true);
    expect(isMarkdownLikeFile("/repo/a.pdf")).toBe(false);
  });

  it("stripWindowsExtendedPrefix", () => {
    expect(stripWindowsExtendedPrefix("\\\\?\\C:\\a")).toBe("C:\\a");
    expect(stripWindowsExtendedPrefix("\\\\?\\UNC\\s\\sh\\a")).toBe("\\\\s\\sh\\a");
    expect(stripWindowsExtendedPrefix("/a/b")).toBe("/a/b");
  });
});
