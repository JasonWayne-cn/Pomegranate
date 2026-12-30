pub mod ai;
pub mod ai_provider;
pub mod archify_analysis;
pub mod archify_diagram;
pub mod automations;
pub mod app_lock;
pub mod asr;
pub mod attachment;
pub mod cards;
pub mod claude_agent;
pub mod config;
pub mod web_reach;
pub mod control;
pub mod daily;
pub mod data_dir;
pub mod dataset;
pub mod edit_log;
pub mod embedding;
#[cfg(desktop)]
pub mod component;
pub mod dataview;
pub mod diagnostics;
pub mod epub;
pub mod excel_import;
pub mod export;
pub mod extension;
pub mod feedback;
pub mod folders;
pub mod font;
pub mod fs;
pub mod hidden_pin;
pub mod image;
pub mod import;
pub mod lan_sync;
pub mod links;
pub mod llm_graph;
pub mod mcp;
pub mod mount;
// 桌面端更新（Rust 单路下载 / 续传 / 验签）
#[cfg(desktop)]
pub mod updater;
// 移动端检查更新（仅 Android/iOS）
#[cfg(mobile)]
pub mod mobile_update;
// 笔记任务：汇总笔记里的 - [ ] 到待办，勾选写回
pub mod note_tasks;
pub mod notes;
pub mod ocr;
pub mod orphan;
pub mod package;
pub mod pdf;
pub mod plugin_proxy;
pub mod plugin_runtime;
pub mod plugins;
pub mod ppt_extension;
pub mod ppt_template;
pub mod ppt_web;
pub mod pptx_spike;
pub mod print;
pub mod projects;
pub mod prompt;
pub mod push;
pub mod reminder_sound;
pub mod research;
pub mod research_search;
pub mod search;
pub mod session;
// 全局快捷键仅桌面端可用（移动端无此概念）
#[cfg(desktop)]
pub mod shortcut;
pub mod snapshot;
pub mod source_file;
pub mod source_writeback;
pub mod sync;
pub mod sync_v1;
pub mod system;
pub mod tags;
pub mod task_attachment;
// 待办桌面便签：多窗口仅桌面端
#[cfg(desktop)]
pub mod task_widget;
pub mod tasks;
pub mod template;
pub mod trash;
pub mod vault;
pub mod videos;
pub mod whiteboard;
// 主窗口尺寸相关命令（仅桌面端）
#[cfg(desktop)]
pub mod window;
