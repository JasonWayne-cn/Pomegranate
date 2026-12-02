/** 电子表格视图工具：Excel 列字母与“表头行作为首行”的网格数据。 */

export interface SheetMergeRect {
  row: number;
  col: number;
  row_span: number;
  col_span: number;
}

export interface SheetLike {
  headers: string[];
  rows: string[][];
  /** 合并单元格矩形；缺省 = 无合并 */
  merges?: SheetMergeRect[];
}

/** 合并单元格查表：锚点 → span，被覆盖格子 → 跳过 */
export interface MergeLookup {
  anchors: Map<string, { rowSpan: number; colSpan: number }>;
  covered: Set<string>;
}

function cellKey(row: number, col: number): string {
  return `${row}:${col}`;
}

/**
 * 由后端返回的合并矩形构建渲染查表。
 * - anchors：合并区域左上角，渲染时带 rowSpan/colSpan；
 * - covered：区域内其余格子，渲染 cell 时置 span=0 隐藏（antd Table 约定）。
 */
export function buildMergeLookup(merges?: SheetMergeRect[]): MergeLookup {
  const anchors = new Map<string, { rowSpan: number; colSpan: number }>();
  const covered = new Set<string>();
  for (const m of merges ?? []) {
    const rowSpan = Math.max(1, m.row_span);
    const colSpan = Math.max(1, m.col_span);
    anchors.set(cellKey(m.row, m.col), { rowSpan, colSpan });
    for (let r = m.row; r < m.row + rowSpan; r++) {
      for (let c = m.col; c < m.col + colSpan; c++) {
        if (r !== m.row || c !== m.col) covered.add(cellKey(r, c));
      }
    }
  }
  return { anchors, covered };
}

export interface SheetGridRow {
  /** -1 = 文件里的表头行 */
  key: number;
  cells: string[];
  header: boolean;
}

/** 0 → A，25 → Z，26 → AA。 */
export function columnLabel(index: number): string {
  let value = Math.max(0, Math.floor(index)) + 1;
  let label = "";
  while (value > 0) {
    const mod = (value - 1) % 26;
    label = String.fromCharCode(65 + mod) + label;
    value = Math.floor((value - 1) / 26);
  }
  return label;
}

/** 表头行作为第 1 行，数据行从第 2 行开始（与 Excel 一致）。 */
export function buildSheetGrid(sheet: SheetLike): SheetGridRow[] {
  return [
    { key: -1, cells: sheet.headers, header: true },
    ...sheet.rows.map((cells, index) => ({ key: index, cells, header: false })),
  ];
}

export function excelRowNumber(row: SheetGridRow): number {
  return row.header ? 1 : row.key + 2;
}

/** 追加并限制栈深（用于 XLSX 字节撤销栈）。 */
export function pushCapped<T>(stack: T[], item: T, max = 20): T[] {
  const next = [...stack, item];
  return next.length > max ? next.slice(next.length - max) : next;
}
