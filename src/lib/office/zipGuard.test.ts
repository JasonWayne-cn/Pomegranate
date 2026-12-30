import { describe, expect, it } from "vitest";
import { zipSync, strToU8 } from "fflate";
import {
  ZipGuardError,
  assertSafeZipBytes,
  checkZipMetrics,
  MAX_ZIP_ENTRIES,
  MAX_UNCOMPRESSED_BYTES,
  RATIO_MIN_BYTES,
} from "./zipGuard";

describe("checkZipMetrics", () => {
  it("正常文档通过", () => {
    expect(() => checkZipMetrics(20, 100_000, 1_000_000)).not.toThrow();
  });

  it("拒绝条目过多", () => {
    expect(() => checkZipMetrics(MAX_ZIP_ENTRIES + 1, 1, 1)).toThrow(ZipGuardError);
  });

  it("拒绝解压后超大", () => {
    expect(() =>
      checkZipMetrics(10, 1_000_000, MAX_UNCOMPRESSED_BYTES + 1),
    ).toThrow(ZipGuardError);
  });

  it("拒绝异常压缩比", () => {
    expect(() =>
      checkZipMetrics(10, 100_000, RATIO_MIN_BYTES * 2),
    ).toThrow(/压缩比异常/);
  });

  it("小文件高压缩比不误伤", () => {
    expect(() =>
      checkZipMetrics(10, 100, RATIO_MIN_BYTES - 1),
    ).not.toThrow();
  });
});

describe("assertSafeZipBytes", () => {
  it("合法的 docx 形态 zip 通过", () => {
    const bytes = zipSync({
      "[Content_Types].xml": strToU8("<Types/>"),
      "word/document.xml": strToU8("<w:document/>"),
    });
    expect(() => assertSafeZipBytes(bytes)).not.toThrow();
  });

  it("非 zip 字节被拒绝", () => {
    expect(() => assertSafeZipBytes(strToU8("not a zip"))).toThrow(/不是有效的压缩包/);
  });

  it("加密 Office（OLE 复合文档）给出明确提示", () => {
    const ole = new Uint8Array([0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1, 0, 0]);
    expect(() => assertSafeZipBytes(ole, "Word 文件")).toThrow(/已加密/);
  });
});
