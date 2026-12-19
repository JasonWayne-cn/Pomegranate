export interface ArchifyCompiledArchitecture {
  validateArchitecture: (...args: unknown[]) => void;
  renderSvg: (repairLegend?: unknown) => string;
  renderLegend: (repairLegend?: unknown) => string;
  buildLayoutReport: () => unknown;
  hasVisibleLegend: () => boolean;
}

export function compileArchitecture(arch: unknown): ArchifyCompiledArchitecture;
