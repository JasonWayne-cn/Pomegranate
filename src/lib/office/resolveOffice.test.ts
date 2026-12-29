import { beforeEach, describe, expect, it, vi } from "vitest";

const getAbsolutePath = vi.fn<(noteId: number) => Promise<string | null>>();

vi.mock("@/lib/api", () => ({
  sourceFileApi: {
    getAbsolutePath: (noteId: number) => getAbsolutePath(noteId),
  },
}));

import { officePathForNote } from "./resolveOffice";

describe("officePathForNote", () => {
  beforeEach(() => {
    getAbsolutePath.mockReset();
  });

  it("source_file_path 缺失但 source_file_type 是 Office/PDF 时仍进 Office 工作台", async () => {
    getAbsolutePath.mockResolvedValue("D:\\mounted\\论文.pdf");
    const path = await officePathForNote({
      id: 7,
      source_file_path: null,
      source_file_type: "pdf",
    });
    expect(getAbsolutePath).toHaveBeenCalledWith(7);
    expect(path).toMatch(/^\/office\?/);
    expect(decodeURIComponent(path!)).toContain("论文.pdf");
    expect(path).toContain("readonly=1");
  });

  it("相对路径通过后端解析成绝对路径", async () => {
    getAbsolutePath.mockResolvedValue("C:\\data\\sources\\a.docx");
    const path = await officePathForNote({
      id: 8,
      source_file_path: "sources/a.docx",
      source_file_type: "docx",
    });
    expect(decodeURIComponent(path!)).toContain("C:\\data\\sources\\a.docx");
  });

  it("后端解析不到路径时返回 null", async () => {
    getAbsolutePath.mockResolvedValue(null);
    const path = await officePathForNote({
      id: 9,
      source_file_path: null,
      source_file_type: "pdf",
    });
    expect(path).toBeNull();
  });

  it("普通文档不进 Office 工作台", async () => {
    const path = await officePathForNote({
      id: 10,
      source_file_path: null,
      source_file_type: "md",
    });
    expect(path).toBeNull();
    expect(getAbsolutePath).not.toHaveBeenCalled();
  });
});
