//! pome-mcp · Knowledge Base MCP Server (stdio binary)
//!
//! 极薄的 stdio MCP server 入口：
//! 1. CLI 解析 db_path / writable
//! 2. 委托给 kb_core::KbServer 跑 stdio
//!
//! 业务（KbDb / KbServer / 12 工具 / SQL）全部在 kb-core crate，
//! 主应用 (knowledge_base) 也通过同一份 kb-core 跑 in-memory MCP server。

use std::path::PathBuf;

#[cfg(all(target_os = "windows", feature = "win7-compat"))]
#[path = "../../win7-shims/src/lib.rs"]
mod win7_shims;
#[cfg(all(target_os = "windows", feature = "win7-compat"))]
#[path = "../../win7-shims/src/imp.rs"]
mod win7_imp;

use anyhow::{Context, Result};
use clap::Parser;
use kb_core::{KbDb, KbServer};
use rmcp::model::{
    CallToolRequestParams, CallToolResult, Content, ListToolsResult, PaginatedRequestParams, ServerInfo,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, ServerHandler, ServiceExt};
use serde_json::Value;

mod stdio_compat;
mod surface;
use surface::ToolSurface;

#[derive(Debug, Parser)]
#[command(
    name = "pome-mcp",
    version,
    about = "Knowledge Base MCP Server - 把本地知识库以 MCP 协议暴露给 LLM 客户端"
)]
struct Cli {
    /// 知识库 SQLite 文件路径（必填）。通常是主应用的 app.db。
    /// 例：Windows 下 C:\Users\<name>\AppData\Roaming\edu.bit.inb\app.db
    #[arg(long, env = "KB_MCP_DB_PATH")]
    db_path: PathBuf,

    /// 启用写工具（create_note / update_note / add_tag_to_note）。
    /// 默认关闭 = 完全只读，更安全；显式打开后 LLM 可创建/修改你的笔记。
    #[arg(long, default_value_t = false)]
    writable: bool,
}

/// stdio 对外的 server：包一层 KbServer，只在混合工具面时改 tools/list、instructions 与三个元工具（见 surface.rs）。
/// 平铺模式下三个方法都原样转给 KbServer，行为与改动前一致。kb-core 不动：主应用也在用它。
#[derive(Clone)]
struct KbMcp {
    inner: KbServer,
    surface: ToolSurface,
    writable: bool,
}

impl ServerHandler for KbMcp {
    fn get_info(&self) -> ServerInfo {
        let mut info = self.inner.get_info();
        if self.surface == ToolSurface::Hybrid {
            info.instructions = Some(surface::hybrid_instructions(self.writable));
        }
        info
    }

    async fn list_tools(
        &self,
        request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let mut res = self.inner.list_tools(request, context).await?;
        if self.surface == ToolSurface::Hybrid {
            res.tools = surface::hybrid_tools(std::mem::take(&mut res.tools));
        }
        Ok(res)
    }

    async fn call_tool(
        &self,
        mut request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        if self.surface != ToolSurface::Hybrid || !surface::is_meta_tool(&request.name) {
            return self.inner.call_tool(request, context).await;
        }
        // 工具表取自 KbServer 本身：已按用户的白名单裁剪，裁掉的搜不到也调不到
        let all = self.inner.list_tools(None, context.clone()).await?.tools;
        let err = |msg: String| Ok(CallToolResult::error(vec![Content::text(msg)]));
        let args = request.arguments.take().unwrap_or_default();
        match request.name.as_ref() {
            surface::SEARCH_TOOL => {
                let query = args.get("query").and_then(Value::as_str).unwrap_or("");
                let limit = args.get("limit").and_then(Value::as_u64);
                Ok(CallToolResult::success(vec![Content::text(surface::search(&all, query, limit))]))
            }
            surface::DESCRIBE_TOOL => {
                let name = args.get("name").and_then(Value::as_str).unwrap_or("");
                match surface::describe(&all, name) {
                    Some(def) => Ok(CallToolResult::success(vec![Content::text(
                        serde_json::to_string_pretty(&def).unwrap_or_default(),
                    )])),
                    None => err(format!("没有名为「{name}」的知识库能力，先用 {} 按关键词搜", surface::SEARCH_TOOL)),
                }
            }
            _ => match surface::parse_invoke(&args) {
                Ok((name, arguments)) => {
                    if !all.iter().any(|t| t.name == name) {
                        return err(format!("没有名为「{name}」的知识库能力，先用 {} 按关键词搜", surface::SEARCH_TOOL));
                    }
                    request.name = name.into();
                    request.arguments = Some(arguments);
                    self.inner.call_tool(request, context).await
                }
                Err(msg) => err(msg),
            },
        }
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    // Win7 兼容：引用 `__imp_*` IAT 覆盖符号，消除 Win8+ 导入。
    #[cfg(all(target_os = "windows", feature = "win7-compat"))]
    win7_imp::force_link();

    // clap 自己处理 --help / --version（写 stdout 后 exit），先解析再打日志
    let cli = Cli::parse();

    let tool_surface = ToolSurface::from_env();

    // 关键：日志走 stderr，stdout 是 JSON-RPC 通道，绝对不能污染
    eprintln!(
        "[pome-mcp] starting v{}, db = {}, mode = {}, surface = {}",
        env!("CARGO_PKG_VERSION"),
        cli.db_path.display(),
        if cli.writable {
            "READ-WRITE"
        } else {
            "READ-ONLY"
        },
        tool_surface.as_str()
    );

    if !cli.db_path.exists() {
        anyhow::bail!("db 文件不存在: {}", cli.db_path.display());
    }

    let db = KbDb::open(&cli.db_path, cli.writable)?;
    let server = KbMcp {
        inner: KbServer::new(db, cli.writable),
        surface: tool_surface,
        writable: cli.writable,
    };

    // 接管 stdin/stdout，按 JSON-RPC 帧收发。不直接用 rmcp 的 stdio()：反重力等新客户端握手前先发
    // server/discover，rmcp 1.x 会直接断开（见 stdio_compat）
    let service = server
        .serve(stdio_compat::stdio())
        .await
        .with_context(|| "rmcp serve(stdio) 启动失败")?;

    eprintln!("[pome-mcp] ready");
    service.waiting().await?;
    eprintln!("[pome-mcp] shutdown");
    Ok(())
}
