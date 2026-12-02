//! 多端同步范围（全部 / 白名单 / 黑名单）模型。

use serde::{Deserialize, Serialize};

/// 同步范围模式。三种模式互斥，同一时间只有一个生效。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum SyncScopeMode {
    /// 全部同步（默认）
    #[default]
    All,
    /// 仅同步选中文件夹（白名单）
    Include,
    /// 排除选中文件夹（黑名单）
    Exclude,
}

impl SyncScopeMode {
    pub fn parse(raw: Option<&str>) -> Self {
        match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
            Some("include") => Self::Include,
            Some("exclude") => Self::Exclude,
            _ => Self::All,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Include => "include",
            Self::Exclude => "exclude",
        }
    }
}

/// 同步范围设置页的文件夹节点。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncScopeNode {
    pub id: i64,
    /// 跨端稳定 ID；None = 不会参与同步（外部挂载 / 未分配）
    pub stable_uuid: Option<String>,
    pub name: String,
    pub parent_id: Option<i64>,
    /// 子树内（含自身）的活跃文档数
    pub note_count: usize,
    /// 是否可被选中参与同步
    pub syncable: bool,
    /// 外部目录挂载 ID；非空表示镜像文件夹，不参与多端同步
    pub mount_id: Option<i64>,
    pub children: Vec<SyncScopeNode>,
}

/// 同步范围完整视图。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncScopeView {
    pub mode: SyncScopeMode,
    /// 归一化后的白名单 / 黑名单顶层节点；全部同步时为空
    pub roots: Vec<String>,
    pub uncategorized_allowed: bool,
    pub uncategorized_note_count: usize,
    /// 可参与同步的活跃文档总数（不含外部挂载）
    pub total_note_count: usize,
    pub tree: Vec<SyncScopeNode>,
}
