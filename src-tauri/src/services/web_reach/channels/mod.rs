//! 首期零依赖渠道实现（全部只读公开接口）。

pub mod bilibili;
pub mod github;
pub mod v2ex;
pub mod web;
pub mod xueqiu;
pub mod youtube;

use std::time::Duration;

use serde_json::{Map, Value};

use super::model::{ChannelSpec, ErrorCode, ReachError, ReachItem};
use crate::database::Database;

/// 静态渠道规格（顺序与展示一致）。
pub fn all_specs() -> Vec<ChannelSpec> {
    vec![
        github::spec(),
        v2ex::spec(),
        bilibili::spec(),
        youtube::spec(),
        xueqiu::spec(),
        web::spec(),
    ]
}

pub fn find_spec(channel: &str) -> Option<ChannelSpec> {
    all_specs().into_iter().find(|spec| spec.name == channel)
}

/// 按渠道分发（`backend` 已在编排层筛选；public-web 由编排层直接调用）。
pub async fn run(
    db: &Database,
    channel: &str,
    _backend: &str,
    action: &str,
    args: &Map<String, Value>,
    timeout: Duration,
) -> Result<Vec<ReachItem>, ReachError> {
    match channel {
        "github" => github::run(action, args, timeout).await,
        "v2ex" => v2ex::run(action, args, timeout).await,
        "bilibili" => bilibili::run(action, args, timeout).await,
        "youtube" => youtube::run(action, args, timeout).await,
        "xueqiu" => xueqiu::run(action, args, timeout).await,
        "web" => web::run(db, action, args, timeout).await,
        other => Err(ReachError::new(
            ErrorCode::BadInput,
            format!("未知渠道：{other}"),
        )),
    }
}
