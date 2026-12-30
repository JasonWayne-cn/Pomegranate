import { describe, expect, it } from "vitest";
import { isPdfPasswordError } from "./pdfPassword";

describe("isPdfPasswordError", () => {
  it("识别英文与中文密码错误", () => {
    expect(isPdfPasswordError("打开 PDF 失败: password required")).toBe(true);
    expect(isPdfPasswordError("该 PDF 已加密，请输入密码")).toBe(true);
    expect(isPdfPasswordError("incorrect password")).toBe(true);
  });

  it("普通错误不误判", () => {
    expect(isPdfPasswordError("打开 PDF 失败: file not found")).toBe(false);
    expect(isPdfPasswordError("渲染第 1 页失败")).toBe(false);
  });
});
