#!/usr/bin/env node
/**
 * 构建白板中文字体可选组件包（平台无关，本地 zip）。
 *
 * 用法：
 *   node scripts/build-whiteboard-fonts-component.mjs
 *   node scripts/build-whiteboard-fonts-component.mjs --version 1.0.0
 *   node scripts/build-whiteboard-fonts-component.mjs --url-base "https://<cdn>/components"
 *
 * 输出（默认 build/components/）：
 *   whiteboard-fonts-<version>.zip    上传到发布仓库（R2 / GitHub Release）
 *   whiteboard-fonts.components.json  可直接并入 components.json 的片段
 *
 * 生产包不再内嵌 Excalidraw 的 Xiaolai 中文字体（约 12 MB）；用户按需安装后
 * 资源位于应用数据目录，前端通过 asset 协议作为 EXCALIDRAW_ASSET_PATH 首选基址加载。
 */

import fs from "node:fs";
import path from "node:path";
import crypto from "node:crypto";
import { execFileSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const projectRoot = path.resolve(__dirname, "..");

function parseArgs(argv) {
  const args = {};
  for (let i = 0; i < argv.length; i += 1) {
    const key = argv[i];
    if (key.startsWith("--")) {
      args[key.slice(2)] = argv[i + 1];
      i += 1;
    }
  }
  return args;
}

const args = parseArgs(process.argv.slice(2));
const version = args.version ?? process.env.WHITEBOARD_FONTS_COMPONENT_VERSION ?? "1.0.0";
const urlBase = (args["url-base"] ?? process.env.WHITEBOARD_FONTS_COMPONENT_URL_BASE ?? "").replace(
  /\/+$/,
  "",
);

const sourceCandidates = [
  path.join(
    projectRoot,
    "node_modules/@excalidraw/excalidraw/dist/prod/fonts/Xiaolai",
  ),
  path.join(projectRoot, "public/excalidraw/fonts/Xiaolai"),
];
const sourceDir = sourceCandidates.find((dir) => fs.existsSync(dir));
if (!sourceDir) {
  throw new Error(`缺少 Xiaolai 字体源目录: ${sourceCandidates.join(" / ")}`);
}

const outDir = path.resolve(args.out ?? path.join(projectRoot, "build", "components"));
const stageDir = path.join(outDir, "stage-whiteboard-fonts");

fs.rmSync(stageDir, { recursive: true, force: true });
const fontDest = path.join(stageDir, "fonts", "Xiaolai");
fs.mkdirSync(fontDest, { recursive: true });
let count = 0;
for (const entry of fs.readdirSync(sourceDir, { withFileTypes: true })) {
  if (!entry.isFile()) continue;
  if (!entry.name.toLowerCase().endsWith(".woff2")) continue;
  fs.copyFileSync(path.join(sourceDir, entry.name), path.join(fontDest, entry.name));
  count += 1;
}
if (count === 0) {
  throw new Error(`字体源目录中没有 .woff2 文件: ${sourceDir}`);
}

const zipName = `whiteboard-fonts-${version}.zip`;
const zipPath = path.join(outDir, zipName);
fs.rmSync(zipPath, { force: true });
if (process.platform === "win32") {
  const psQuote = (value) => value.replace(/'/g, "''");
  const psCommand =
    `Compress-Archive -Path '${psQuote(path.join(stageDir, "*"))}' ` +
    `-DestinationPath '${psQuote(zipPath)}' -Force`;
  execFileSync("powershell.exe", ["-NoProfile", "-NonInteractive", "-Command", psCommand], {
    stdio: "inherit",
  });
} else {
  execFileSync("zip", ["-r", "-q", zipPath, "."], { cwd: stageDir, stdio: "inherit" });
}

const bytes = fs.readFileSync(zipPath);
const sha256 = crypto.createHash("sha256").update(bytes).digest("hex");
const size = bytes.length;
const snippetPath = path.join(outDir, "whiteboard-fonts.components.json");
const snippet = {
  "whiteboard-fonts": {
    version,
    url: urlBase ? `${urlBase}/${zipName}` : zipName,
    sha256,
    size,
  },
};
fs.writeFileSync(snippetPath, `${JSON.stringify(snippet, null, 2)}\n`, "utf8");

console.log(`[build] 完成: ${zipPath} (${(size / 1024 / 1024).toFixed(2)} MB, ${count} 个 woff2)`);
console.log(`[build] sha256: ${sha256}`);
console.log(`[build] 清单片段: ${snippetPath}`);
if (!urlBase) {
  console.log("[build] 提示: 未提供 --url-base，请上传 zip 后把 url 替换为实际下载地址");
}
console.log('[build] 将片段合并进发布仓库 components.json 的 "components" 下即可');
