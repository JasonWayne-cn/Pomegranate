# 问题反馈：钉钉群通道

> 状态：已实现（桌面端）。用户点击「发送到钉钉群」即可把反馈以 Markdown 消息发到开发者群，**无需用户配置任何令牌**。

---

## 1\. 方案概览

```
React 反馈弹窗
  └─ invoke("feedback_submit_dingtalk")
        └─ Rust Command → FeedbackService::submit_dingtalk
              ├─ 字段校验（类型/标题/描述/联系方式/环境信息）
              ├─ 本地限流（60 秒）
              ├─ 读取配置（app_config 优先，其次构建期常量）
              ├─ 加签 URL（可选）
              └─ POST https://oapi.dingtalk.com/robot/send
```

- **凭据不进前端**：Webhook 与加签密钥只在 Rust 侧读取，前端只能拿到「可用 / 不可用」与 Webhook 掩码。
- **固定域名**：只允许 `https://oapi.dingtalk.com/robot/send`，防止把请求引导到内网（SSRF）。
- **双重来源**：本机 `app_config` 优先；没有时使用构建期 `option_env!` 注入。
- **不混用**：本地配置存在时，只读本地 secret，避免「本地 URL + 构建期 secret」导致签名错误。

---

## 2\. 钉钉机器人操作步骤

1. 打开钉钉，进入目标群 → 群设置 → **智能群助手** → **添加机器人** → **自定义** → 添加。
2. 设置机器人名称（如 `Pomegranate 反馈`）。
3. **安全设置**（至少选一项，推荐两项都开）：
   - **加签**：复制生成的 `SEC...` 密钥；
   - **自定义关键词**：填写 `PomeFB`（本应用发送的消息标题固定包含该词）。
4. 完成添加，复制 **Webhook 地址**：

   ```
   https://oapi.dingtalk.com/robot/send?access_token=xxxxxxxx
   ```
5. 在群里 @ 机器人或等待应用发送测试消息，确认机器人未被停用。

> 若只开关键词模式，加签密钥可留空；若只开加签模式，关键词不必填。

---

## 3\. 配置方式

### 方式 A：构建时注入（推荐用于正式发布）

在构建环境中设置环境变量，`option_env!` 会在编译期写入二进制：

```powershell
$env:POMEGRANATE_DINGTALK_WEBHOOK = "https://oapi.dingtalk.com/robot/send?access_token=..."
$env:POMEGRANATE_DINGTALK_SECRET  = "SEC..."
# option_env! 不会因环境变量变化自动重编译，需清理该 crate 缓存
cargo clean -p pomegranate
pnpm tauri build
```

注意：

- 环境变量只影响**编译期**；运行中的旧二进制不会更新。
- Webhook 与 secret 会进入二进制，安装包可被提取。影响范围仅限「往该群发消息」，泄露后重置机器人即可。
- 不要把真实值写进源码、`.env` 或提交到 Git。

### 方式 B：本机配置（开发调试）

打开 **设置 → 社区&支持 → 问题反馈 → 钉钉群通道（开发者配置）**：

- Webhook URL（必填）
- 加签密钥（关键词模式可留空）
- 保存后立即生效，值以 `enc:v1:` 加密存入 `app_config`：
  - `feedback.dingtalk_webhook`
  - `feedback.dingtalk_secret`

> 本机配置优先于构建期配置；清除后回退到构建期注入。

---

## 4\. 发送的消息格式

```markdown
### PomeFB｜Pomegranate 反馈｜[Bug]

**标题**：同步到 WebDAV 时提示 401

**描述**：……

**联系方式**：QQ 123456

**运行环境**：v2.2.1 / windows / x86_64

---
来自 Pomegranate 内置反馈
```

- `@`、`<`、`>` 会被替换为全角字符，避免误 @ 群成员或触发 HTML 解析。
- 标题固定含 `PomeFB`（`DINGTALK_KEYWORD` 常量），兼容「自定义关键词」安全模式；改关键词时钉钉后台与代码需同步修改。
- 超过 60 秒的重复提交会被本地拒绝（提示剩余秒数）。

---

## 5\. 代码位置

| 层级 | 文件 | 说明 |
| --- | --- | --- |
| Service | `src-tauri/src/services/feedback.rs` | 配置解析、加签、消息组装、HTTP 提交、限流 |
| Command | `src-tauri/src/commands/feedback.rs` | `feedback_submit_dingtalk` 等 5 个命令 |
| 注册 | `src-tauri/src/lib.rs` | `generate_handler!` 中注册 |
| 模型 | `src-tauri/src/models/mod.rs` | `FeedbackChannels` / `DingTalkConfig` |
| 前端类型 | `src/types/index.ts` | 与 Rust 对齐 |
| 前端 API | `src/lib/api/index.ts` | `feedbackApi.getChannels / submitDingtalk / ...` |
| 弹窗 UI | `src/components/feedback/FeedbackModal.tsx` | 渠道按钮与成功态 |
| 设置 UI | `src/components/feedback/FeedbackSection.tsx` | 开发者配置面板 |
| 依赖 | `src-tauri/Cargo.toml` | `hmac = "0.12"`（复用已有 `sha2` / `base64`） |

相关命令：

| Command | 作用 |
| --- | --- |
| `feedback_get_channels` | 返回 `{ gitee, dingtalk }` 可用状态 |
| `feedback_get_dingtalk_config` | 返回是否配置、Webhook 掩码、是否加签 |
| `feedback_save_dingtalk` | 保存 Webhook / secret（加密落库） |
| `feedback_clear_dingtalk` | 清除钉钉配置 |
| `feedback_submit_dingtalk` | 发送反馈到群 |

---

## 6\. 故障排查

| 现象 | 原因 | 处理 |
| --- | --- | --- |
| 弹窗里看不到「发送到钉钉群」 | 未配置 Webhook | 构建时注入，或在设置页保存 |
| `errcode 310000` | 加签错误 / 消息缺少关键词 | 核对 secret；关键词需为 `PomeFB` |
| `errcode 300001` | Webhook 无效或机器人已删除 | 重新添加机器人，更新 URL |
| `errcode 130101` | 钉钉限流 | 稍后再试；避免频繁点击 |
| `Webhook 地址格式不正确` | 填了非官方域名 | 使用 `https://oapi.dingtalk.com/robot/send?...` |
| 本机配置保存后仍不可用 | URL 被加密后换了机器 / 主机名 | 重新保存一次 |

验证命令：

```bash
cd src-tauri
cargo test --lib feedback
```

---

## 7\. 安全与维护

- **最小影响**：Webhook 泄露只能往该群发消息，不能读历史、不能操作仓库。
- **降低滥用**：加签 + 关键词 + 本地 60 秒限流；必要时在钉钉侧关注机器人频率。
- **泄露止损**：删除并重建机器人，旧 URL 立即失效；重新注入新的 Webhook。
- **保密**：真实 URL/secret 不写进仓库；CI 使用平台 Secret 注入环境变量。
- **构建缓存**：`option_env!` 变化不会自动触发重编译，发布前执行 `cargo clean -p pomegranate`。

<p></p>