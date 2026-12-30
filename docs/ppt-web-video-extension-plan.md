# PPT × web-video-presentation 扩展方案

> 状态：P0–P5 已实现（含 A 方案 SVG 直出、方案 B 视频导出），已通过人工验收（2026-12-29）
> 日期：2026-11-29
> 上游参考：`D:\AI\ALL-Agent_Skills\garden-skills-main\skills\web-video-presentation`
> 关联文档：`docs/ppt-extension.md`、`docs/ppt-generation-progress.md`、`docs/ppt-image-support.md`

---

## 1. 背景与目标

现有 PPT 链路是**确定性流水线**：

```
素材(input/sources/) → 素材理解(understanding.md) → 页级大纲(plan.json)
→ 逐页 SVG 草稿 → 扩展引擎导出 PPTX
```

`web-video-presentation` 提供的是**方法论 + 协作流程**：

```
article.md → script.md + outline.md → 用户一次对齐 → Vite+React 章节
→ narrations.ts（step + 音频唯一真相源）→ 可选 TTS → 录屏 mp4
```

本方案目标：在不破坏现有 PPTX 交付的前提下，把上游技能的**节拍模型、双源原则、主题 token、自检清单**接入当前链路，形成第二种交付形态：**可播放、可配音、可录屏的网页演示**。

---

## 2. 对齐上游 ppt-master 的容量结论

上游 `ppt-master` 的事实来源是 `sources/` 原文，摘要/digest 只做导航、不当作内容（`workflows/generate-pptx.md` 的 Fact channels 规则）；它没有固定字符截断，依赖 agent 按需阅读。

本项目已从"固定截断"改为"理解阶段定容 + 显式警示"：

- `understanding_budget_chars()`：按规划/草稿模型的 `max_context`、`max_output_tokens` 推导字符预算，夹在 12k–120k。
- 分块大小按素材长度动态放大，保证 ≤ `UNDERSTANDING_MAX_CHUNKS` 块覆盖全部素材（素材上限 200k），不再静默丢弃尾部。
- 每块与合并输出都带字符上限指令，避免合并输入二次截断。
- 写出 `input/understanding_meta.json`：记录预算、实际长度、分块使用/跳过、是否截断、警告列表。
- 新增 `ppt_extension_job_warnings` 命令，前端以 Alert 明确提示：素材被截断、分块超时/失败、理解超预算、理解回退素材节选。

**原则：任何内容损失必须可见、可定位、可恢复，不允许静默截断。**

---

## 3. 设计原则

1. **双源**：`script.md` 定节拍与顺序；`input/sources/*.md` 定画面细节与证据密度。
2. **单一真相源**：`plan.json` 仍是写入源；`outline.md` / `script.md` / `narrations` 是派生视图，P1 再做双向编辑。
3. **不破坏现有产物**：页级 SVG、PPTX 导出、草稿指纹全部保留；网页演示是并列产物。
4. **主题与模板并存**：版式模板提供视觉骨架，主题 token 提供颜色/字体契约；二者通过映射衔接。
5. **节拍优先**：页面内允许 1..N 个 step，逐步揭示；不使用定时器驱动内容。
6. **截断可见**：素材、理解、节拍、时长四类容量问题都进入 `warnings` 与 UI。

---

## 4. 产物与目录

```text
workspace/
├── input/
│   ├── sources/*.md              # 原始素材（article.md 的等价物）
│   ├── source_manifest.json
│   ├── understanding.md
│   └── understanding_meta.json   # 容量预算、截断与警告
├── plan.json                     # 页级大纲（唯一写入源）
├── project/
│   ├── svg_output/               # 现有页级草稿
│   └── web/                      # 本方案新增（派生 + 网页工程）
│       ├── article.md            # 素材索引/节选（含来源标注）
│       ├── script.md             # 口播稿（按章/节拍、带 ~估时）
│       ├── outline.md            # 开发计划（章 / step / 信息池 / 素材清单）
│       ├── meta.json             # 切分参数、容量、警告
│       ├── narrations.json       # P1：章节 → steps 的唯一真相源
│       ├── preview.html          # P1：自包含 16:9 网页预览
│       ├── theme.json            # P2：从 spec_lock 推导的主题
│       ├── tokens.css            # P2：颜色/字体 token
│       ├── chapters.json         # P2：章节布局数据
│       ├── site/                 # P2：可运行 Vite + React 工程
│       └── audio/<id>/<N>.wav    # P3：按 step 的口播音频
```

> `web/` 下的 markdown 是**派生视图**，用于人工审阅、被上游 skill 消费；P0 不反向写 `plan.json`。

---

## 5. 数据映射

| 上游概念 | 当前来源 | 映射规则 |
|---|---|---|
| `article.md` | `input/sources/*.md` + `manual.md` | 原文索引；**不要**用 `understanding.md` 替代 |
| `script.md` | `plan.slides[].speakerNote` + `understanding.md` | 逐页扩写为口播稿，按章/节拍切分，标注 `(~Ts)` |
| `outline.md` | `plan.slides[]` | 章 = 页（默认）；每页 step 数默认 1，可配置拆分 |
| 章节信息池 | `slide.evidence` + `contentBlocks` + `sources` | 每条带来源标注（页号 / 素材 id） |
| 素材清单 | `slide.images` + 配图资产 | 与 `ppt-image-support` 的 `image_assignments` 衔接 |
| `theme` | `templateId` / `spec_lock` / 模板颜色字体 | 生成 `theme.json` + `tokens.css` |
| `chapters` | `svg_output/<page>.svg` | P0/P1 直接包装为网页帧；P2 再生成 React 章节 |
| `narrations` | `speakerNote` | P1 起写入 `plan.slides[].narrations[]`，与 step 对齐 |

**关键约束**：`outline.md` 只规划节奏、内容密度和信息池，**不写动画实现**；动画在章节生成时按内容驱动设计。

---

## 6. 分阶段计划

### P0 · 方法论落地（✅ 已实现）

- 新增导出器 `services/ppt_web.rs`：从作业生成 `project/web/article.md`、`script.md`、`outline.md`、`meta.json`。
- `script.md`：优先使用 `speakerNote`；缺失时用 `coreMessage + bullets` 拼接（P0 不做 AI 扩写）。按页切分，中文 ~4 字/秒估算时长，并写入 `<!-- page:N step:1 -->` 标记。
- `outline.md`：按 `plan.slides` 生成章/step 骨架；章 id 为 `page-NN`；每页默认 1 step；信息池取 `evidence` 并标注 `来源 plan Pxx`，配图取 `images_manifest`。
- `article.md`：索引 `input/sources/*.md`，每条素材附前 4k 字符节选与完整路径。
- 纯文本校验：缺标题、缺 `speakerNote`、缺 `evidence` 均写入 `warnings`；理解阶段的截断/降级警告一并汇总。
- Commands：`ppt_web_prepare(jobId)`、`ppt_web_read_asset(jobId, file)`；`read_asset` 只允许 `project/web/` 内相对路径，单文件 ≤2MB。
- UI：导出步骤新增"网页演示脚本"卡片与 Drawer，可预览三件套、打开目录。
- 测试：`services::ppt_web` 9 个单测覆盖章 id、估时、口播回退、校验、outline/script 产物、路径穿越。
- 验收：历史作业可导出三件套；现有 PPTX 流程零变化。

### P1 · 节拍模型与网页预览（✅ 核心已实现）

- `PptSlide` 增加 `narrations: string[]`（可选，空时按 `speakerNote` 句子自动切分，最多 6 步）。
- 章节/脚本/大纲改为多 step：每步独立估时，`<!-- page:N step:K -->` 标记，outline 逐步揭示内容。
- 新增 `narrations.json`：章节 → steps 的唯一真相源。
- 新增 `preview.html`：自包含 16:9 网页预览，点击/方向键推进，逐步揭示，隐藏进度条，无需 npm/Vite。
- 预览与 PPTX 共用 `plan.json`，互不阻塞；导出步骤新增「打开网页预览」。
- 草稿指纹目前仍为**页级**：`narrations` 变化会使该页大纲哈希变化并失效；step 级指纹留待 P2。
- 验收：历史作业可生成并打开网页预览；导出 PPTX 正常。

### P2 · 主题 token 与章节生成（✅ 已实现）

- 从 `project/spec_lock.md` 提取 hex 调色板与字体，按亮度/饱和度推导 shell/surface/text/accent，生成 `theme.json` + `tokens.css`；找不到时回退内置深色主题。
- 生成 `chapters.json`：每章包含 `layout`（cover/closing/media/timeline/compare/process/cards/list）、blocks、evidence、配图、steps、stepSeconds、narrations。
- 生成可运行 Vite + React 工程 `site/`：数据驱动章节播放器，使用 tokens 变量与布局变体；配图/音频同步到 `site/public/`。
- `preview.html` 同步改为引用 `tokens.css` 并使用布局变体。
- 验收：换主题只需覆盖 `tokens.css`；`npm install && npm run dev` 可预览。

### P3 · TTS 与录屏（✅ 已实现）

- 新增 `ppt_web_synthesize_audio`：用 Windows `System.Speech` 按 step 合成 `audio/<chapter>/<N>.wav`；已存在文件跳过，单步 60s 超时，失败记录警告。
- `preview.html` 与 React 工程支持自动播放：`?auto=1` 或按 `A` 切换；音频 `ended` 后推进，加载失败按 `stepSeconds` 估时兜底。
- 录屏采用方案 B：打开独立网页（预览或 React 工程），开启自动播放后使用系统/OBS 录屏，无需应用内录制。
- 注意：系统 TTS 需 Windows 已安装对应中文语音包；缺失时合成可能失败或音色不符，结果会返回失败数。
- 验收：合成后可自动一镜到底；无音频仍可手动点击推进。

### P4 · 页内动画与 web 对齐（✅ 首版）

- PPT 侧：导出前写 `animations.json`（`auto`，0.4s/元素，0.4s 间隔）；AI 页生成提示词要求顶层 `<g id="blk-N">`；程序化页将背景外内容包为一个分组。
- Web 侧：读取每页 `svg_output`（回退 `svg_preview`），清洗后内联；按顶层 `<g id>` 顺序生成 `stepGroups`；播放器按 step 切换分组显隐，时长/间隔取自同一份 `animations.json`。
- 无分组/无 SVG 时回退通用排版并给出警告；旧草稿需重新生成才能获得页内动画。
- 节点：`ppt_web.rs` 的 `load_visual_slides` / `reveal_step_groups` / `sanitize_inline_svg`；导出侧 `prepare_animation_config`。
- 状态恢复：`ppt_web_meta` 读取已有 `web/meta.json`，重启/恢复历史作业时直接恢复“已生成脚本”状态。

### P5 · 视频导出（方案 B，✅ 已实现）

- `ppt_web_export_video`：Edge/Chrome 无头浏览器按 `?capture=1&frame=c,s` 逐 step 截取 1920×1080 画面，再用 PyAV 按 wav 实际时长合成 `project/web/video/deck.mp4`。
- 不依赖 ffmpeg CLI；依赖系统 Edge/Chrome + Python 3 的 `av`、`Pillow`。
- 旧版 `preview.html`（不含 capture 参数）会在导出前自动刷新一次。
- UI：网页演示脚本卡片新增「导出视频」，完成后可打开视频或在目录中显示。
- 已知限制：必须已合成全部 step 的 wav；逐帧编码耗时随页数/时长线性增长。

---

## 7. 技术接口（拟新增）

### Commands

```text
ppt_web_prepare(job_id, options)      -> WebDeckMeta    # 生成 web/ 派生文件
ppt_web_read_asset(job_id, relative)  -> String         # 受控读取（仅 web/ 内）
ppt_web_export_engine(job_id, dir)    -> String         # P2：导出独立 Vite 工程
ppt_web_render_chapter(job_id, chapter_id, mode) -> ... # P2：章节生成
ppt_web_narrations(job_id)            -> WebNarration[] # P1：step/音频源
```

### Types

```text
WebDeckMeta { jobId, chapters: WebChapterMeta[], warnings: string[], capacity: WebCapacity }
WebChapterMeta { id, title, page, steps, estimatedSeconds, theme, assets }
WebNarration { chapterId, step, text, audioFile? }
WebCapacity { understandingChars, understandingBudget, sourceChars, truncated }
```

### 事件

```text
ppt-web://progress { jobId, stage: "prepare"|"render"|"audio", current, total, message }
```

### 存储

- 文件驱动：全部落在 `workspace/project/web/`；
- 不新增数据库表；作业级元信息复用 `job.json` / `meta.json`。

---

## 8. 质量与警示

- **容量**：`understanding_meta.json` 为源头；`web/meta.json` 记录切分后的容量与警告。
- **截断类型**：素材超限、理解分块未覆盖、分块失败/超时、理解超预算、口播时长为 0/异常。
- **警示出口**：`ppt_extension_job_warnings`（现有）+ `ppt-web://progress` 的 warning 事件 + 页面 Alert。
- **自检清单**（移植上游 CHAPTER-CRAFT）：
  - 每章至少 1–2 处视觉演示，禁纯文字章；
  - 清单逐项揭示（1 项 = 1 step）；
  - 画面信息密度 ≥ 口播（回原文抽细节）；
  - 颜色/字体走 token；
  - 无紫粉渐变、圆角彩边、emoji 图标、假数据；
  - `narrations` 长度 = 最大 step + 1；
  - `npx tsc --noEmit` 通过。
- **评分**：现有 SVG 候选评分保留；网页章节以**清单式自检**为主，不引入新的数值评分。

---

## 9. 风险与开放问题

1. 上游脚手架依赖 bash / npm / 外部 TTS；产品化需内置或提供替代路径（尤其 Windows 与 Win7）。
2. AI 直接生成 React 章节的稳定性不及静态 SVG；优先确定性模板，AI 仅做增强。
3. 主题 token 与版式模板的语义可能冲突（模板已锁定颜色/字体）；需明确谁优先。
4. 页 → step 的自动拆分准确性有限；P0 默认 1 页 1 step，人工可调。
5. 录屏依赖 WebView/浏览器能力与系统权限；优先"导出网页由用户录屏"。
6. 与并行开发的配图能力（`image_paths` / `image_assignments`）需要在 outline 素材清单中统一。
7. 上游 `outline.md` 与现有 `plan.json` 双写风险：P0 坚持 JSON 为唯一写入源。

---

## 10. 里程碑与验收

| 阶段 | 交付 | 验收标准 |
|---|---|---|
| P0 | article/script/outline 三件套导出 | 历史作业可导出；三件套可被上游 skill 读取；PPTX 流程无回归 |
| P1 | step 模型 + 网页预览 | 点击逐步揭示；`plan.json` 变更只失效受影响页 |
| P2 | 主题 token + 章节生成 | 换主题不改章节代码；章节通过自检清单 |
| P3 | TTS + 录屏 | 音画同步一镜到底；无音频可手动录屏 |

**不在本方案范围**：替换 PPTX 交付、全自动无人值守录制、模型训练/微调、跨应用视频剪辑。

---

## 11. 参考

- 上游技能：`skills/web-video-presentation/SKILL.md`、`references/OUTLINE-FORMAT.md`、`references/CHAPTER-CRAFT.md`、`references/THEMES.md`、`references/AUDIO.md`、`references/RECORDING.md`
- 上游 PPT Master：`skills/ppt-master/workflows/generate-pptx.md`（事实通道与源文件边界）
- 本项目：`src-tauri/src/services/ppt_extension.rs`（理解/规划/草稿）、`src/pages/ppt/index.tsx`（五步向导）、`src/types/extension.ts`
