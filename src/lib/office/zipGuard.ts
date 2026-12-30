/**
 * 轻量 ZIP 安全校验（仅解析中央目录，不解压内容）。
 *
 * 用于在把 docx/xlsx/pptx 交给解析器之前识别 zip 炸弹：
 * 条目数、解压后总大小、压缩比超过阈值时直接拒绝。
 */

export const MAX_ZIP_ENTRIES = 20_000;
export const MAX_UNCOMPRESSED_BYTES = 2 * 1024 * 1024 * 1024;
export const RATIO_MIN_BYTES = 64 * 1024 * 1024;
export const MAX_COMPRESSION_RATIO = 200;

export class ZipGuardError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "ZipGuardError";
  }
}

export function checkZipMetrics(
  entries: number,
  compressedBytes: number,
  uncompressedBytes: number,
): void {
  if (entries > MAX_ZIP_ENTRIES) {
    throw new ZipGuardError(
      `Office 文件条目过多（${entries}），疑似异常压缩包`,
    );
  }
  if (uncompressedBytes > MAX_UNCOMPRESSED_BYTES) {
    throw new ZipGuardError(
      `Office 文件解压后过大（${Math.floor(uncompressedBytes / 1024 / 1024)} MB），超过 ${MAX_UNCOMPRESSED_BYTES / 1024 / 1024} MB 上限`,
    );
  }
  if (uncompressedBytes >= RATIO_MIN_BYTES) {
    const tooHighRatio =
      compressedBytes === 0 ||
      Math.floor(uncompressedBytes / Math.max(compressedBytes, 1)) >
        MAX_COMPRESSION_RATIO;
    if (tooHighRatio) {
      throw new ZipGuardError(
        "Office 文件压缩比异常，疑似 zip 炸弹，已拒绝打开",
      );
    }
  }
}

const EOCD_SIGNATURE = 0x06054b50;
const CENTRAL_SIGNATURE = 0x02014b50;

function findEocd(view: DataView): number {
  const minEocd = 22;
  if (view.byteLength < minEocd) return -1;
  const maxComment = Math.min(0xffff, view.byteLength - minEocd);
  // 从尾部向前找 EOCD（注释长度最多 65535 字节）
  for (let i = view.byteLength - minEocd; i >= view.byteLength - minEocd - maxComment; i--) {
    if (i >= 0 && view.getUint32(i, true) === EOCD_SIGNATURE) return i;
  }
  return -1;
}

const OLE_MAGIC = [0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1];

function isOleCompound(bytes: Uint8Array): boolean {
  if (bytes.byteLength < OLE_MAGIC.length) return false;
  return OLE_MAGIC.every((value, index) => bytes[index] === value);
}

/** 校验 Office 压缩包字节；不合格抛 ZipGuardError。 */
export function assertSafeZipBytes(bytes: Uint8Array, label = "Office 文件"): void {
  if (isOleCompound(bytes)) {
    throw new ZipGuardError(
      `${label}已加密或为旧版 OLE 格式，无法在应用内解析，请用系统应用打开`,
    );
  }
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const eocd = findEocd(view);
  if (eocd < 0) {
    throw new ZipGuardError(`${label}不是有效的压缩包`);
  }
  const entries = view.getUint16(eocd + 10, true);
  const cdSize = view.getUint32(eocd + 12, true);
  const cdOffset = view.getUint32(eocd + 16, true);
  // ZIP64：交给解析器处理（正常 Office 文档几乎不会触发）
  if (entries === 0xffff || cdSize === 0xffffffff || cdOffset === 0xffffffff) {
    return;
  }
  if (entries > MAX_ZIP_ENTRIES) {
    checkZipMetrics(entries, 0, 0);
  }
  // 某些自解压/带前缀的 zip 的 cdOffset 是相对文件头的实际偏移
  let cursor = cdOffset;
  if (
    cursor + 4 > view.byteLength ||
    view.getUint32(cursor, true) !== CENTRAL_SIGNATURE
  ) {
    // 回退：在 EOCD 前尝试反推中央目录起点
    cursor = eocd - cdSize;
  }

  let compressed = 0;
  let uncompressed = 0;
  for (let i = 0; i < entries; i++) {
    if (cursor + 46 > view.byteLength) {
      throw new ZipGuardError(`${label}结构损坏`);
    }
    if (view.getUint32(cursor, true) !== CENTRAL_SIGNATURE) {
      throw new ZipGuardError(`${label}结构损坏`);
    }
    const compSize = view.getUint32(cursor + 20, true);
    const uncompSize = view.getUint32(cursor + 24, true);
    const nameLen = view.getUint16(cursor + 28, true);
    const extraLen = view.getUint16(cursor + 30, true);
    const commentLen = view.getUint16(cursor + 32, true);
    compressed += compSize;
    uncompressed += uncompSize;
    cursor += 46 + nameLen + extraLen + commentLen;
  }
  checkZipMetrics(entries, compressed, uncompressed);
}
