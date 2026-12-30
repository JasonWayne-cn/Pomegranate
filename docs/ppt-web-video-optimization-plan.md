# web-video 视频导出与口播编辑优化方案

> 状态：已实施（P1–P4），已通过人工验收（2026-12-29）
> 日期：2026-11-30
> 关联：`docs/ppt-web-video-extension-plan.md`

## 1. 黑边修复

- 根因：preview.html 直接把 1280×720 的 SVG 放入舞台，未强制铺满 1920×1080。
- 修复：`#stage.stage-svg > svg { width:100%; height:100%; display:block }`；capture 模式固定 scale(1)。
- 截帧后校验 PNG 尺寸与边缘，失败即报错。

## 2. 视频导出体验

- `ppt_web_video_estimate`：按 wav 实际时长预估总时长。
- 事件 `ppt-web://video-progress`：prepare / frames / encode / copy / done，含 percent 与状态文字。
- `ppt_web_cancel_video`：取消导出，清理临时文件。
- 原子写入：先写 `deck.tmp.mp4`，成功后重命名为 `deck.mp4`。
- 复制到导出目录（复用导出步骤所选目录），返回 `exportedPath`。

## 3. 口播编辑

- 入口：**制定大纲页**（plan.json 为唯一内容源）。
- 每页增加「口播稿」：
  - `speakerNote` 文本域
  - 按句拆分 / 合并为 `narrations[]`
  - 每步估时与总时长
- 保存后写入 plan，并标记网页脚本过期（`narrationsHash`）。
- 预览/草稿页只读展示，不直接编辑，避免双源。

## 4. 多音色

- `ppt_web_tts_voices`：枚举 Windows SAPI 已安装音色。
- `ppt_web_synthesize_audio(jobId, voiceName?, rate?)`：选择音色与语速。
- 作业选项持久化：`ttsVoice`、`ttsRate`；重启/恢复作业后保留。
- 变更音色/语速后标记音频失效，需重新合成，再导出视频。
- Provider 预留：`system-sapi` 优先，后续可接 edge-tts / openai。

## 5. 实施阶段

| 阶段 | 内容 |
|---|---|
| P1 | 黑边修复、原子写入、导出目录复制、时长预估 |
| P2 | 进度事件、取消、UI 进度 |
| P3 | 大纲页口播编辑、过期检测 |
| P4 | 多音色、语速、试听、持久化 |

## 6. 验收

- 截帧四边无黑边；视频时长与音频一致。
- 帧/编码阶段有百分比与状态；取消后无残留 tmp。
- 视频出现在导出目录。
- 修改口播后网页/音频/视频提示重新生成；PPT 备注同步。
- 重启后音色选择与口播内容保留。
