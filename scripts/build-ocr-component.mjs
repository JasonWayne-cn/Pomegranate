#!/usr/bin/env node
/**
 * 构建 OCR 可选组件包（本地 zip）。
 *
 * 用法：
 *   node scripts/build-ocr-component.mjs
 *   node scripts/build-ocr-component.mjs --platform windows-x86_64 --version 1.0.0
 *   node scripts/build-ocr-component.mjs --url-base "https://<cdn>/components"
 *
 * 输出（默认 build/components/）：
 *   ocr-<platform>-<version>.zip     上传到发布仓库（R2 / GitHub Release）
 *   ocr-<platform>.components.json   可直接并入 components.json 的片段
 *
 * 安装包不再内置 OCR 引擎；主程序通过 components.json 下载并校验 sha256 后安装。
 * macOS 使用系统 Vision，无需构建 OCR 组件。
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

function defaultPlatform() {
  if (process.platform === "win32" && process.arch === "x64") return "windows-x86_64";
  if (process.platform === "linux" && process.arch === "x64") return "linux-x86_64";
  if (process.platform === "darwin") {
    throw new Error("macOS 使用系统 Vision，无需构建 OCR 组件");
  }
  throw new Error(`不支持的平台: ${process.platform}/${process.arch}`);
}

const ENGINE_NAMES = {
  "windows-x86_64": "RapidOCR-json.exe",
  "linux-x86_64": "RapidOCR-json",
};

const args = parseArgs(process.argv.slice(2));
const platform = args.platform ?? defaultPlatform();
const engineName = ENGINE_NAMES[platform];
if (!engineName) throw new Error(`不支持的 platform: ${platform}`);

const version = args.version ?? process.env.OCR_COMPONENT_VERSION ?? "1.0.0";
const urlBase = (args["url-base"] ?? process.env.OCR_COMPONENT_URL_BASE ?? "").replace(/\/+$/, "");

const sourceDir = path.join(projectRoot, "src-tauri", "resources", "ocr");
const outDir = path.resolve(
  args.out ?? path.join(projectRoot, "build", "components"),
);
const stageDir = path.join(outDir, "stage-ocr-" + platform);

const enginePath = path.join(sourceDir, engineName);
if (!fs.existsSync(enginePath)) {
  throw new Error(`缺少 OCR 引擎文件: ${enginePath}`);
}
const modelsDir = path.join(sourceDir, "models");
if (!fs.existsSync(modelsDir)) {
  throw new Error(`缺少 OCR 模型目录: ${modelsDir}`);
}

fs.rmSync(stageDir, { recursive: true, force: true });
fs.mkdirSync(path.join(stageDir, "models"), { recursive: true });
fs.copyFileSync(enginePath, path.join(stageDir, engineName));
for (const entry of fs.readdirSync(modelsDir, { withFileTypes: true })) {
  if (!entry.isFile()) continue;
  if (!/\.(onnx|txt)$/i.test(entry.name)) continue;
  fs.copyFileSync(path.join(modelsDir, entry.name), path.join(stageDir, "models", entry.name));
}

const zipName = `ocr-${platform}-${version}.zip`;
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

const snippetPath = path.join(outDir, `ocr-${platform}.components.json`);
const url = urlBase ? `${urlBase}/${zipName}` : zipName;
const snippet = {
  ocr: {
    platforms: {
      [platform]: { version, url, sha256, size },
    },
  },
};
fs.writeFileSync(snippetPath, `${JSON.stringify(snippet, null, 2)}\n`, "utf8");

console.log(`[build] 完成: ${zipPath} (${(size / 1024 / 1024).toFixed(1)} MB)`);
console.log(`[build] sha256: ${sha256}`);
console.log(`[build] 清单片段: ${snippetPath}`);
if (!urlBase) {
  console.log("[build] 提示: 未提供 --url-base，请上传 zip 后把 url 替换为实际下载地址");
}
console.log("[build] 将上方片段合并进发布仓库 components.json 的 \"components\" 下即可");
