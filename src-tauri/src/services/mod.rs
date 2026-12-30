pub mod agent;
pub mod ai;
pub mod ai_approval;
pub mod ai_compaction;
pub mod ai_import;
pub mod ai_metrics;
pub mod ai_spill;
pub mod ai_tool_pipeline;
pub mod app_lock;
pub mod archify_analysis;
pub mod archify_diagram;
pub mod asr;
pub mod asset_path;
pub mod cards;
pub mod chunker;
pub mod claude_agent;
pub mod attachment;
pub mod config;
pub mod converter;
pub mod crypto;
pub mod daily;
pub mod daily_import;
pub mod data_dir;
pub mod diagnostics;
pub mod edit_log;
pub mod font_metrics;
pub mod dataset;
pub mod db_recovery;
// DeepSeek Harness 一键接入：读写 ~/.dsh/cordis.patch.yml 里本应用那段带标记的块（与 reeve 同一份实现）
pub mod dsh_patch;
pub mod dataset_detect;
pub mod dataview;
// EPUB 导入：zip + OPF/spine 解析，XHTML 转 Tiptap HTML（含 MathML → LaTeX）
pub mod epub;
pub mod excel_import;
// 问题反馈：Gitee OpenAPI 代理 + 令牌加密存储
pub mod feedback;
// 紧急待办全屏窗口仅桌面端（移动端无多窗口概念）
#[cfg(desktop)]
pub mod emergency_window;
// 向量 RAG：远程 embedding 客户端（OpenAI 兼容 /v1/embeddings）
pub mod embedding;
// LLM 文档图谱：实体/关系抽取（P1）
pub mod llm_graph;
// Excel 解析仅桌面端：calamine 在 Android target 编译失败
// （T-M013 移动端导入改单文件模式后再决定是否引入）
#[cfg(desktop)]
pub mod excel_parser;
#[cfg(desktop)]
pub mod component;
pub mod citations;
pub mod export;
pub mod extraction;
pub mod export_epub;
pub mod export_html;
// 功能扩展包（Engine Pack）：安装、校验、启停、运行
pub mod extension;
pub mod extension_runner;
pub mod ppt_draft_manifest;
pub mod ppt_extension;
pub mod ppt_images;
pub mod ppt_plan;
pub mod ppt_programmatic_renderer;
pub mod ppt_python;
pub mod ppt_web;
pub mod export_merge;
// Word 导出仅桌面端：docx_rs 在 Android target 编译失败
pub mod doc_extract;
pub mod doc_conversion;
pub mod doc_import;
pub mod doc_indexer;
pub mod doc_text;
pub mod chunk_search;
pub mod file_watch;
#[cfg(desktop)]
pub mod export_word;
#[cfg(desktop)]
pub mod export_word_json;
pub mod folder;
pub mod folder_encrypt;
pub mod hash;
pub mod hidden_pin;
pub mod http_client;
pub mod image;
pub mod image_download;
pub mod import;
pub mod import_attachments;
pub mod import_video_attachments;
pub mod index_queue;
pub mod legacy_api_url;
pub mod links;
pub mod mac_ocr;
// Android 应用自有 Kotlin 类的公共 JNI 桥（APK 安装 / mDNS 组播锁）
#[cfg(target_os = "android")]
pub mod android_jni;
// 局域网同步：协议常量在 sync_v1::lan_protocol；这里是 mDNS / HTTPS 服务端 / 主机编排
pub mod lan_discovery;
pub mod lan_server;
pub mod lan_sync;
pub mod markdown;
pub mod mount;
pub mod ocr;
// 外部 MCP server 子进程管理仅桌面端：rmcp transport-child-process 在桌面端 dependencies
// 移动端 fork/spawn 受限，砍掉外部 MCP，仅保留 in-memory 内置 server（kb-core）
#[cfg(desktop)]
pub mod mcp_client;
pub mod mcp_http;
pub mod model_service;
pub mod note;
pub mod note_excerpt;
// 笔记任务：汇总笔记里的 Markdown 任务框，勾选写回笔记和外部 md
pub mod note_tasks;
pub mod orphan_scan;
pub mod pdf;
// PDF 结构化抽取（文本段 + 图片坐标）仅桌面端：依赖 PDFium
#[cfg(desktop)]
pub mod pdf_layout;
pub mod plugin;
pub mod plugin_http;
// 插件目录完整性：整目录哈希，用于安装双校验与激活校验
pub mod plugin_integrity;
pub mod plugin_token;
pub mod plugin_rate_limit;
pub mod package;
// 插件系统：元数据管理、manifest 校验、安装/卸载
pub mod plugins;
// 文档 pop-out 窗口仅桌面端（移动端改 Modal）
#[cfg(desktop)]
pub mod popout_window;
pub mod project;
pub mod prompt;
pub mod provider_registry;
pub mod push;
pub mod quick_capture;
pub mod reminder_sound;
pub mod office_backup;
pub mod office_preview;
pub mod ppt_template;
pub mod ppt_template_import;
pub mod pptx_spike;
pub mod research;
pub mod research_search;
pub mod safe_archive;
pub mod zip_guard;
pub mod safe_filename;
pub mod search;
pub mod session_manager;
pub mod session_plan;
// 全局快捷键仅桌面端可用
#[cfg(desktop)]
pub mod shortcut;
pub mod skills;
// Agent-Reach 零依赖原生实现：按渠道/动作只读访问公开互联网平台
pub mod web_reach;
pub mod web_search;
pub mod snapshot;
pub mod source_file;
pub mod source_writeback;
pub mod sync;
pub mod sync_scheduler;
pub mod sync_v1;
pub mod sync_v1_scheduler;
pub mod tag;
pub mod task_attachment;
pub mod task_reminder;
// 待办桌面便签：多窗口仅桌面端
#[cfg(desktop)]
pub mod task_widget;
// 便签置顶时贴边自动隐藏（后台轮询光标），仅桌面端
#[cfg(desktop)]
pub mod task_widget_dock;
pub mod tasks;
pub mod template;
pub mod trash;
pub mod updater_download;
pub mod url_safety;
pub mod vault;
pub mod video;
// 视频编码探测（读 MP4 box，判断是否 HEVC）
pub mod video_probe;
// HEVC → H.264 转码（Windows：按需下载 ffmpeg）
pub mod video_transcode;
pub mod web_clip;
pub mod webdav;
pub mod whiteboard;
pub mod window_size;
// Windows 专属：无边框窗口 Alt 系统菜单死锁防护
#[cfg(windows)]
pub mod win_msg_guard;
