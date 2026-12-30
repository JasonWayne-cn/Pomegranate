/** 判断 PDF 打开错误是否为密码相关（pdfium 英文/中文错误统一识别）。 */
export function isPdfPasswordError(error: unknown): boolean {
  const text = error instanceof Error ? error.message : String(error ?? "");
  return /password|密码|口令|encrypted/i.test(text);
}
