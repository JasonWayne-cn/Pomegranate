# PPT 用户配图支持方案

> 状态：P1–P3 已实施（2026-11-29）
> 参考实现：`D:\AI\ALL-Agent_Skills\ppt-master-main`（上游 PPT Master）

## 1. 背景

当前 `/ppt` 生成链路只接收文本素材（md/txt/pdf/doc/docx/xlsx），
`PptSlide.images` 字段虽然存在，但规划、渲染、导出均未使用。
用户需要把自己提供的图片放进生成的 PPT。

上游 PPT Master 已支持完整图片链路，本项目复用其导出器与嵌入规范即可，
缺口集中在应用层的“收图 → 绑页 → 渲染引用 → 预览内联”。

## 2. 上游如何读图

| 通道 | 实现 | 说明 |
|---|---|---|
| `user` | 图片放入项目 `images/`，SVG 用 `<image href="../images/x.png">` | 本方案核心 |
| `ai` | `scripts/image_gen.py` | 需生图后端，可选 |
| `web` | `scripts/image_search.py` | 需网络与版权登记，可选 |
| `slice` | `slice_images.py` 切插画表 | 可选 |

关键机制：

1. SVG 只存相对项目路径，不存 base64。
2. `svg_output/` 保留外链；`finalize_svg.py` 才生成 base64 预览 `svg_final/`。
3. 导出直接读 `svg_output/`，`svg_to_pptx` 原生嵌入 `ppt/media`。
4. Agent 依据文件名、图注、位置、caption、alt 决定是否使用图片；
   视觉模型只在必要时单张查看。
5. DOCX 内嵌图片会被抽取到素材目录并登记清单。

## 3. 本项目差距

| 能力 | 现状 | 缺口 |
|---|---|---|
| 素材入口 | 仅文本类文档 | 不收图片 |
| 数据结构 | `PptSlide.images` 已存在 | 从未填充 |
| 规划 prompt | 不输出 images | 需注入图片清单 |
| 页级 SVG prompt | 禁止外部图片 | 需放行白名单本地图片 |
| 程序化渲染 | 纯文字/图表布局 | 无图文布局 |
| 模板兜底 | picture 占位只去 bounds | 不填图 |
| 预览 | SVG 以 data URL 加载 | 相对路径图片无法显示，需内联 |
| 导出 | 只复制模板资源 | 未复制作业图片 |
| AI 客户端 | 仅文本 content | 暂不支持视觉输入 |

## 4. 方案选型

| 方案 | 内容 | 结论 |
|---|---|---|
| A 手动最小闭环 | 上传、手动绑定页、程序化/模板渲染、导出 | 推荐先做 |
| B 手动 + 启发式自动分配 + DOCX 抽图 | 在 A 上增加自动分配与文档图片抽取 | 第二阶段 |
| C 全量对齐上游 | 视觉读图、AI 生图、网络搜图、切片 | 按需追加 |

落地顺序：A → B → C。

## 5. 总体数据流

```
用户选择/拖入图片
  → Rust 校验格式/尺寸/大小，按内容哈希重命名 <sha8>.<ext>
  → job/input/images/<sha8>.<ext>
  → job/project/images/<sha8>.<ext>
  → job/input/images_manifest.json
  → plan.json 每页 images = ["<sha8>.jpg"]
  → 渲染：
       程序化：ImageHero / ImageSplit / ImageGrid
       AI SVG：prompt 注入本页可用图，允许白名单本地 href
       模板兜底：entry.py 填充 picture 占位槽
  → 预览：Rust 读取 SVG 时把 ../images/x 内联为降采样 data URI
  → 导出：svg_to_pptx 读 svg_output，原生嵌入 ppt/media
```

内容哈希命名使“替换图片”必然改变 `slide.images`，
现有 `outline_hash` 已包含 `images`，草稿会自动失效，无需额外指纹逻辑。

## 6. 后端改造

### 6.1 新增 `services/ppt_images.rs`

- `import_images(job_dir, paths)`：扩展名 + magic bytes 校验；
  支持 PNG/JPG/JPEG/WebP；单张 ≤20MB、单作业 ≤50 张 / 200MB；
  读取宽高；按 `sha256[..8]` 命名；复制到 `input/images/` 与 `project/images/`；
  更新 `input/images_manifest.json`。
- `list_images / remove_image / update_caption`
- `assign_image(job_id, image_id, page)`：更新 `plan.json` 的 `slide.images`，
  删除该页草稿 SVG 与候选。
- `set_slide_images(job_id, page, filenames)`。
- `prepare_project_images(job_dir)`：渲染/导出前同步图片。
- `inline_images_for_preview(job_dir, svg)`：把 `href="../images/..."` 替换为
  1280px 降采样 data URI，仅用于前端预览。
- `image_preview(path)`：上传前缩略图，返回 data URL。

### 6.2 模型与接口

- `PptImageAsset { id, filename, width, height, bytes, caption, page }`
- `PptJobInput.imagePaths`、`imageAssignments`
- Commands：
  - `ppt_extension_import_images`
  - `ppt_extension_list_images`
  - `ppt_extension_remove_image`
  - `ppt_extension_assign_image`
  - `ppt_extension_set_slide_images`
  - `ppt_extension_image_preview`
- `Cargo.toml` 的 `image` 开启 `jpeg`、`webp`、`gif`。

### 6.3 主流程

- `create_job` 导入图片并写 manifest。
- 规划 prompt 注入“可用配图清单”，AI 只能引用清单内文件名。
- 页级 prompt 增加【本页可用配图】，允许 `<image href="../images/...">`。
- QA：href 必须以 `../images/` 开头且文件存在；禁止 `http(s)`、`data:`、SVG。
- 草稿读取、候选读取、模板预览统一内联图片。
- `render` 前与 `export` 前同步 `project/images`。

### 6.4 程序化渲染

新增：

- `ImageHero`：全幅图片 + 渐变蒙层 + 标题/主张。
- `ImageSplit`：左图右文或右图左文。
- `ImageGrid`：2 图并排 / 4 图网格。

`choose_layout` 在有图片时优先图文布局；`qa_svg` 放行本地 `<image>`。

## 7. 扩展包改造

- 启动时把 `input/images/*` 复制到 `project/images/`。
- 模板页命中 `picture` / `image` / `photo` / `img` 占位槽时，
  用该页第一张图替换，保留 bounds 与裁剪方式。
- `content_text_image` 页型选择已有逻辑，图片就绪后自动生效。
- 版本号递增，重新构建扩展 zip 后在扩展页重装。

## 8. 前端 UI

### 8.1 步骤 0「设置与素材」

新增整宽「配图素材（可选）」卡片：

- 右上：「添加图片」按钮、可选「AI 自动分配」开关。
- 图片网格：缩略图、文件名、图注、页绑定下拉（未分配 / P1…Pn）、删除。
- 点击缩略图预览；hover 可替换。
- 无作业时本地暂存；已创建作业时直接持久化。
- 模型不支持视觉时提示“按文件名/图注/页标题分配”。

### 8.2 步骤 1「制定大纲」

- 左侧页列表显示配图标记。
- 右侧编辑卡增加「本页配图」：缩略图、更换、移除。
- 修改绑定后沿用现有 `planDirty` 提示。

### 8.3 步骤 2/3/4

- 模板与草稿预览直接显示图片。
- 草稿页头显示“配图 N 张”，支持本页换图。
- 导出摘要显示图片数量；缺图时导出前拦截。

### 8.4 历史作业

打开历史作业时恢复图片清单与页绑定；旧作业无图不影响流程。

## 9. 安全与限制

- 仅接受位图，magic bytes 校验，拒绝 SVG 与脚本。
- 只允许 `<job>/project/images/<safe-name>` 引用。
- 拒绝 `..`、绝对路径、`http(s)`、`data:`（预览内联除外）。
- 预览使用降采样副本，原图仅用于导出。
- EXIF 方向暂按原图处理。

## 10. 验收

1. 步骤 0 添加 2 张图片并绑定到不同页。
2. 程序化生成后，对应 SVG 含 `<image href="../images/<hash>.<ext>">`。
3. 前端预览可见图片。
4. 导出 pptx 解包后 `ppt/media/` 含对应图片。
5. 替换图片后，页级草稿状态变为需重新生成。
6. 模板兜底页的 picture 占位被图片替换。
7. `cargo test`、`tsc --noEmit`、`vitest run`、`vite build` 通过。

## 11. P1 实施记录（2026-11-29）

已落地：

- `services/ppt_images.rs`：导入校验、内容哈希命名、清单、页绑定、草稿失效、预览内联。
- `PptImageAsset` / `PptImagePreview` 模型；`PptJobInput.imagePaths` / `imageAssignments`。
- Commands：`ppt_extension_image_preview`、`import_images`、`list_images`、
  `remove_image`、`assign_image`、`set_slide_images`，已在 `lib.rs` 注册。
- `create_job` 导入配图并在 AI 规划后恢复页绑定；重新规划、重试作业保留配图。
- 页级 AI prompt 注入【本页配图】；QA 只放行 `../images/` 白名单并校验文件分配。
- 程序化渲染新增 `image-hero` / `image-split` / `image-grid` 三种图文布局。
- 草稿页与候选读取时内联降采样预览；渲染/导出前同步 `project/images`。
- `entry.py`：复制作业配图、保留 `images` 字段、填充 picture 占位槽、
  无图片槽时使用内置图片版式；扩展版本 1.2.9。
- 前端：步骤 0 配图卡片、步骤 1 本页配图、页列表标记、导出摘要。
- 内置扩展 zip 已就地更新为 1.2.9（保留 embedded Python 运行时）。

验证：

- `cargo test services::ppt_`：68 passed / 2 ignored。
- `cargo check` 通过。
- `npx tsc --noEmit` 通过。
- `npx vitest run`：70 文件 / 718 测试通过。
- `npm run build` 通过。
- `python -m unittest discover -s extensions/ppt-master/tests`：26 passed。

已知限制：

- 已安装的旧扩展需由启动时的 bundled 升级或手动重装切换到 1.2.9。
- 同一张图可在多页复用，但清单只记录最后一次绑定页（仅作提示）。
- EXIF 方向暂不自动旋转；动图未支持。

## 12. P2 实施记录（2026-11-29）

已落地：

- `PptImageAsset.originalName` 保留原始文件名，用于自动分配与界面展示。
- 图注更新 Command：`ppt_extension_update_image_caption`。
- 自动分配 Command：`ppt_extension_auto_assign_images(jobId, useAi)`：
  - 优先让文本模型按图注/原名/页标题/主题输出 `{assignments:[{id,page}]}`；
  - 模型不可用或结果为空时回退启发式：词面 token + CJK bigram 匹配，
    封面最多 1 张、普通页最多 4 张，已有手动绑定不覆盖。
- 单次规划与两阶段逐页扩展 prompt 注入【可用配图】清单，
  AI 可在 `slides[].images` 引用清单内文件；大纲修复 prompt 要求保留 images。
- 规划/用户编辑后清洗未知文件名，并用大纲实际引用回写清单页绑定
  （`sync_plan_bindings`），避免 AI 分配后界面仍显示“未分配”。
- 前端配图卡片：原名展示、图注输入、自动分配按钮；分配后刷新 plan 并清理对应页缓存。
- 配图卡片标题新增 ? 图标，点击打开「配图素材使用说明」弹窗（流程、准确率建议、常见情况）。

验证：

- `cargo test services::ppt_`：73 passed / 2 ignored（含启发式、容量、同步、AI JSON 解析）。
- `npx tsc --noEmit` 通过。

## 13. P3 实施记录（2026-11-29）

已落地：

- DOCX 抽图：
  - `DocExtractService::extract_word_images` 解析 `word/document.xml`、rels 与 `word/media`；
  - 按段落/alt 文本生成图注候选，过滤小于 64×64 或 1KB 的图标，按内容哈希去重；
  - 创建作业时自动抽取本地 Word 素材中的图片；作业内可手动「从 Word 抽图」。
- 视觉读图：
  - `AiService::complete_once_multimodal` 支持 OpenAI `image_url` content parts；
  - Anthropic 协议新增 `image_url → image(base64)` 转换；
  - `ppt_extension_analyze_images` 生成图注、标签与建议页并写回清单；
  - 仅 `supports_vision` 模型可用，不支持时明确报错。
- AI 生图：
  - 新增 `services/ppt_python.rs`：定位扩展脚本、寻找系统 Python 3.10+、受控执行；
  - `ppt_extension_generate_image` 调用 `image_gen.py`，生成后导入清单并可绑定页面。
- 网络搜图：
  - `ppt_extension_search_images` 调用 `image_search.py --save-candidates`，返回缩略图与许可信息；
  - 只展示 `no-attribution` / `attribution-required`；
  - `ppt_extension_import_search_image` 通过 `--promote` 下载原图，写入来源/作者/许可/署名。
- 清单扩展：`source`、`sourceUrl`、`author`、`licenseName`、`attributionText`、`tags`、`suggestedPage`。
- UI：配图卡片显示来源/标签；「更多操作」菜单提供 Word 抽图、AI 识别、AI 生图、网络搜图、自动分配；生图与搜图弹窗。

配置要求：

- AI 生图 / 网络搜图需要系统 Python 3.10+（`PPT_MASTER_PYTHON` 可覆盖）；
- 生图需要 `OPENAI_API_KEY` / `GEMINI_API_KEY` 等；
- 搜图默认 Openverse / Wikimedia 无需 Key，Pexels / Pixabay 需要对应 Key；
- 网络受限时脚本会失败并回传错误信息。

验证：

- `cargo test services::ppt_`：75 passed / 2 ignored。
- `cargo test services::doc_extract`：8 passed。
- `cargo test openai_vision_block_maps` 通过。
- `npx tsc --noEmit`、`npx vitest run`、`npm run build` 通过。
- 手工冒烟：`image_search.py` 搜索、候选 JSON、`--promote` 下载与 `image_sources.json` 均正常；`image_gen.py` 参数与完整性校验通过（当前环境网络代理阻断外部 API）。
