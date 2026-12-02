#!/usr/bin/env python3
"""从用户 PPTX 制作可复用模板（确定性镜像流水线）。

由主程序以 `python template_entry.py --job <job.json>` 调用。
编排上游 ppt-master 的镜像发布链路：

    pptx_template_import.py  → mirror_template_materialize.py
    → svg_quality_checker.py（诊断，不阻断）
    → 规范化 design_spec.md
    → 输出 workspace 供主程序安装

进度与结果以 JSON Lines 写到 stdout，主程序逐行读取：
    {"type": "progress", "stage": "...", "percent": 0, "message": "..."}
    {"type": "result", ...}
    {"type": "error", "message": "..."}

依赖宿主提供的 Python 3.10+（上游脚本使用 PEP 604 等新语法）。
"""

from __future__ import annotations

import argparse
import json
import os
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent

STAGE_TIMEOUTS = {
    "import": 900,
    "materialize": 900,
    "quality": 300,
}

VALID_KINDS = ("deck", "layout")
ID_PATTERN = re.compile(r"^[a-z0-9][a-z0-9_-]{0,63}$")


def emit(payload: dict) -> None:
    sys.stdout.write(json.dumps(payload, ensure_ascii=False) + "\n")
    sys.stdout.flush()


def progress(stage: str, percent: int, message: str) -> None:
    emit({"type": "progress", "stage": stage, "percent": percent, "message": message})


def fail(message: str) -> int:
    emit({"type": "error", "message": message})
    return 1


def find_scripts_dir() -> Path | None:
    candidates = (
        ROOT / "ppt-master" / "skills" / "ppt-master" / "scripts",
        ROOT / "skills" / "ppt-master" / "scripts",
    )
    for candidate in candidates:
        if (candidate / "pptx_template_import.py").is_file() and (
            candidate / "mirror_template_materialize.py"
        ).is_file():
            return candidate
    return None


def run_stage(
    python: str,
    scripts_dir: Path,
    stage: str,
    script: str,
    args: list[str],
) -> tuple[int, str, str]:
    """执行一个上游脚本；输出被捕获，避免污染 JSONL 协议。"""
    cmd = [python, str(scripts_dir / script), *args]
    env = dict(os.environ)
    env.update(
        {
            "PYTHONUTF8": "1",
            "PYTHONIOENCODING": "utf-8",
            "PPT_MASTER_DISABLE_WORKFLOW_TRANSCRIPT": "1",
        }
    )
    try:
        completed = subprocess.run(
            cmd,
            cwd=str(scripts_dir),
            capture_output=True,
            timeout=STAGE_TIMEOUTS.get(stage, 600),
            env=env,
        )
    except subprocess.TimeoutExpired as exc:
        text = (exc.stderr or b"").decode("utf-8", errors="replace")[-2000:]
        return -1, "", f"阶段 {stage} 超时。{text}".strip()
    except OSError as exc:
        return -1, "", f"无法启动模板转换脚本：{exc}"

    stdout = completed.stdout.decode("utf-8", errors="replace")
    stderr = completed.stderr.decode("utf-8", errors="replace")
    return completed.returncode, stdout, stderr


def tail(text: str, limit: int = 2000) -> str:
    text = text.strip()
    return text[-limit:] if len(text) > limit else text


def load_manifest(import_dir: Path) -> dict:
    path = import_dir / "analysis" / "manifest.json"
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError):
        return {}


def pick_slide_size(manifest: dict) -> tuple[float, float]:
    size = manifest.get("slideSize") or {}
    width = size.get("width_px") or size.get("width") or 1280
    height = size.get("height_px") or size.get("height") or 720
    try:
        return float(width), float(height)
    except (TypeError, ValueError):
        return 1280.0, 720.0


def format_facts(manifest: dict, page_count: int, source_name: str) -> dict[str, str]:
    """把源清单中的事实整理成可读文本，用于替换规范骨架中的 TODO。"""
    theme = manifest.get("theme") or {}
    colors = theme.get("colors") or {}
    fonts = theme.get("fonts") or {}

    if isinstance(colors, dict) and colors:
        color_text = "\n".join(f"- `{name}`: {value}" for name, value in colors.items())
    else:
        color_text = "- 源文件未声明主题色，沿用各页 SVG 内联颜色。"

    if isinstance(fonts, dict) and fonts:
        font_text = "\n".join(f"- `{name}`: {value}" for name, value in fonts.items())
    else:
        font_text = "- 源文件未声明主题字体，沿用各页 SVG 内联字体。"

    resources = manifest.get("resources") or {}
    image_count = 0
    if isinstance(resources, dict):
        for value in resources.values():
            if isinstance(value, list):
                image_count += len(value)

    return {
        "I": (
            f"由用户 PPT《{source_name}》通过镜像流水线生成，保留源版式与页面结构，"
            f"共 {page_count} 页原型。模板中的文字与图片槽位可直接被 PPT 生成流程复用。"
        ),
        "II": color_text,
        "III": font_text,
        "IV": "- 镜像模式保留源文件的母版、版式与装饰元素；如需调整请编辑对应 SVG。",
        "VI": (
            f"- 已导出源图片 {image_count} 张（如启用保留图片）。\n"
            "- 仅导入源文件实际引用的资源，未使用的素材不会进入模板。"
        ),
    }


def rewrite_spec(
    spec_path: Path,
    manifest: dict,
    template_id: str,
    display_name: str,
    description: str,
    kind: str,
    page_count: int,
    source_name: str,
) -> Path:
    """把镜像骨架规范补全为可安装的 design_spec.md。"""
    raw = spec_path.read_text(encoding="utf-8")
    facts = format_facts(manifest, page_count, source_name)

    frontmatter_lines: list[str] = []
    body_lines: list[str] = []
    in_frontmatter = False
    frontmatter_done = False
    for line in raw.splitlines():
        if not frontmatter_done and line.strip() == "---":
            in_frontmatter = not in_frontmatter
            if not in_frontmatter:
                frontmatter_done = True
            continue
        if in_frontmatter and not frontmatter_done:
            frontmatter_lines.append(line)
        elif frontmatter_done:
            body_lines.append(line)

    values: dict[str, str] = {}
    order: list[str] = []
    for line in frontmatter_lines:
        if ":" not in line:
            continue
        key, value = line.split(":", 1)
        key = key.strip()
        if not key:
            continue
        if key not in values:
            order.append(key)
        values[key] = value.strip()
    # 去掉 TODO 型 id
    for key in list(values):
        if key.endswith("_id") and values[key] == "TODO":
            order.remove(key)
            del values[key]

    width, height = pick_slide_size(manifest)
    values.update(
        {
            "kind": kind,
            f"{kind}_id": template_id,
            "name": display_name,
            "summary": description or f"由用户 PPT《{source_name}》镜像生成",
            "replication_mode": "mirror",
            "canvas_width": str(int(round(width))),
            "canvas_height": str(int(round(height))),
        }
    )
    if "canvas_format" not in values:
        values["canvas_format"] = "custom"

    paragraph = []
    section = ""
    for line in body_lines:
        if line.startswith("## "):
            section = line[3:].strip().split(".")[0]
        if line.strip() == "<!-- TODO -->":
            key = section if section in facts else ""
            line = facts.get(key, "- 由镜像流水线自动生成。")
        paragraph.append(line)

    # 去掉重复的首行标题空白
    while paragraph and not paragraph[0].strip():
        paragraph.pop(0)

    frontmatter_out = ["---"]
    for key in ["kind", f"{kind}_id", "name", "summary"]:
        if key in values:
            frontmatter_out.append(f"{key}: {values.pop(key)}")
    for key in order:
        if key in values:
            frontmatter_out.append(f"{key}: {values[key]}")
            values.pop(key)
    for key, value in values.items():
        frontmatter_out.append(f"{key}: {value}")
    frontmatter_out.append("---")

    target = spec_path.with_name("design_spec.md")
    target.write_text("\n".join(frontmatter_out + [""] + paragraph) + "\n", encoding="utf-8")
    if spec_path != target and spec_path.exists():
        spec_path.unlink()
    return target


def collect_page_types(template_dir: Path) -> list[str]:
    page_types: list[str] = []
    for svg in sorted(template_dir.glob("*.svg")):
        stem = svg.stem
        page_types.append(stem.split("_", 1)[-1] if "_" in stem else stem)
    return page_types


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--job", required=True)
    args = parser.parse_args()

    try:
        job = json.loads(Path(args.job).read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as exc:
        return fail(f"读取作业文件失败：{exc}")

    job_id = str(job.get("jobId") or "unknown")
    source = Path(str(job.get("sourcePptx") or ""))
    workspace = Path(str(job.get("workspaceDir") or ""))
    template_id = str(job.get("templateId") or "").strip()
    display_name = str(job.get("displayName") or "").strip()
    description = str(job.get("description") or "").strip()
    kind = str(job.get("kind") or "deck").strip().lower()
    python = str(job.get("pythonPath") or sys.executable)

    if not source.is_file():
        return fail(f"源 PPTX 不存在：{source}")
    if source.suffix.lower() != ".pptx":
        return fail("仅支持 .pptx 文件")
    if not ID_PATTERN.match(template_id):
        return fail("模板 ID 只能包含小写字母、数字、- 和 _，且以字母或数字开头")
    if not display_name:
        return fail("模板名称不能为空")
    if kind not in VALID_KINDS:
        return fail(f"未知模板类型：{kind}")
    if not str(workspace):
        return fail("缺少工作目录")

    scripts_dir = find_scripts_dir()
    if scripts_dir is None:
        return fail("扩展包缺少模板转换脚本，请更新 PPT 扩展包")

    workspace.mkdir(parents=True, exist_ok=True)
    import_dir = workspace.parent / f"{workspace.name}.import"
    template_dir = workspace

    try:
        progress("import", 5, "正在解析 PPTX（母版/版式/页面）…")
        code, out, err = run_stage(
            python,
            scripts_dir,
            "import",
            "pptx_template_import.py",
            [str(source), "-o", str(import_dir), "--inheritance-mode", "both"],
        )
        if code != 0:
            return fail(f"PPTX 解析失败：{tail(err or out)}")

        progress("materialize", 45, "正在生成镜像模板…")
        code, out, err = run_stage(
            python,
            scripts_dir,
            "materialize",
            "mirror_template_materialize.py",
            [str(import_dir), str(template_dir), "--kind", kind],
        )
        if code != 0:
            return fail(f"模板生成失败：{tail(err or out)}")

        roster = template_dir / "templates"
        if not roster.is_dir() or not any(roster.glob("*.svg")):
            return fail("模板生成结果为空（未找到 SVG 原型）")

        progress("quality", 75, "正在校验模板…")
        warnings: list[str] = []
        code, out, err = run_stage(
            python,
            scripts_dir,
            "quality",
            "svg_quality_checker.py",
            [str(roster), "--template-mode", "--canonical-authoring"],
        )
        if code != 0:
            warnings.append(f"模板质量检查未通过（可继续使用）：{tail(err or out, 600)}")

        progress("finalize", 88, "正在补全模板说明…")
        manifest = load_manifest(import_dir)
        spec_files = sorted(roster.glob("design_spec*.md"))
        page_count = len(list(roster.glob("*.svg")))
        if spec_files:
            rewrite_spec(
                spec_files[0],
                manifest,
                template_id,
                display_name,
                description,
                kind,
                page_count,
                source.name,
            )

        page_types = collect_page_types(roster)
        progress("finalize", 95, "模板已生成，准备安装…")
        emit(
            {
                "type": "result",
                "jobId": job_id,
                "unitId": template_id,
                "workspace": str(template_dir),
                "pageCount": page_count,
                "pageTypes": page_types,
                "warnings": warnings,
            }
        )
        return 0
    except Exception as exc:  # 兜底：绝不把 traceback 混进协议
        return fail(f"模板制作失败：{exc}")


if __name__ == "__main__":
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(encoding="utf-8")
    raise SystemExit(main())
