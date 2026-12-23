#!/usr/bin/env node
/**
 * 构建 3D 查看器可选组件包（平台无关，本地 zip）。
 *
 * 用法：
 *   node scripts/build-viewer3d-component.mjs
 *   node scripts/build-viewer3d-component.mjs --version 0.18.0
 *   node scripts/build-viewer3d-component.mjs --url-base "https://<cdn>/components"
 *
 * 输出（默认 build/components/）：
 *   viewer3d-<version>.zip            上传到发布仓库（R2 / GitHub Release）
 *   viewer3d.components.json          可直接并入 components.json 的片段
 *
 * 生产包不再内嵌 public/viewer3d；用户按需安装后资源位于应用数据目录，
 * 前端通过 asset 协议加载。构建时会给 o3dv.min.js 打补丁，让 OCCT 资源目录
 * 优先读取 window.__KB_VIEWER3D_OCCT_BASE__（由前端注入）。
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

const PATCH_TARGET = 'new URL("/viewer3d/vendor/occt/",location.href).href';
const PATCH_REPLACEMENT =
  '(window.__KB_VIEWER3D_OCCT_BASE__||new URL("/viewer3d/vendor/occt/",location.href).href)';

const args = parseArgs(process.argv.slice(2));
const version = args.version ?? process.env.VIEWER3D_COMPONENT_VERSION ?? "0.18.0";
const urlBase = (args["url-base"] ?? process.env.VIEWER3D_COMPONENT_URL_BASE ?? "").replace(
  /\/+$/,
  "",
);

const sourceDir = path.join(projectRoot, "public", "viewer3d");
const outDir = path.resolve(args.out ?? path.join(projectRoot, "build", "components"));
const stageDir = path.join(outDir, "stage-viewer3d");

if (!fs.existsSync(path.join(sourceDir, "o3dv.min.js"))) {
  throw new Error(`缺少 3D 查看器资源: ${sourceDir}`);
}

fs.rmSync(stageDir, { recursive: true, force: true });
copyDir(sourceDir, stageDir);

const o3dvPath = path.join(stageDir, "o3dv.min.js");
const o3dv = fs.readFileSync(o3dvPath, "utf8");
if (!o3dv.includes(PATCH_TARGET)) {
  throw new Error("o3dv.min.js 补丁目标未找到，Online 3D Viewer 版本可能已变化");
}
fs.writeFileSync(o3dvPath, o3dv.replace(PATCH_TARGET, PATCH_REPLACEMENT), "utf8");

const zipName = `viewer3d-${version}.zip`;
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
const snippetPath = path.join(outDir, "viewer3d.components.json");
const snippet = {
  viewer3d: {
    version,
    url: urlBase ? `${urlBase}/${zipName}` : zipName,
    sha256,
    size,
  },
};
fs.writeFileSync(snippetPath, `${JSON.stringify(snippet, null, 2)}\n`, "utf8");

console.log(`[build] 完成: ${zipPath} (${(size / 1024 / 1024).toFixed(2)} MB)`);
console.log(`[build] sha256: ${sha256}`);
console.log(`[build] 清单片段: ${snippetPath}`);
if (!urlBase) {
  console.log("[build] 提示: 未提供 --url-base，请上传 zip 后把 url 替换为实际下载地址");
}
console.log('[build] 将片段合并进发布仓库 components.json 的 "components" 下即可');

function copyDir(from, to) {
  fs.mkdirSync(to, { recursive: true });
  for (const entry of fs.readdirSync(from, { withFileTypes: true })) {
    const src = path.join(from, entry.name);
    const dst = path.join(to, entry.name);
    if (entry.isDirectory()) copyDir(src, dst);
    else fs.copyFileSync(src, dst);
  }
}
