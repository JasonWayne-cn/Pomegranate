use tauri::State;

use crate::models::{DingTalkConfig, FeedbackChannels, FeedbackInput};
use crate::services::feedback::FeedbackService;
use crate::state::AppState;

/// 当前可用的反馈渠道（钉钉）
#[tauri::command]
pub fn feedback_get_channels(state: State<'_, AppState>) -> Result<FeedbackChannels, String> {
    FeedbackService::channels(&state.db).map_err(Into::into)
}

/// 读取钉钉通道配置（Webhook 只返回掩码）
#[tauri::command]
pub fn feedback_get_dingtalk_config(
    state: State<'_, AppState>,
) -> Result<DingTalkConfig, String> {
    FeedbackService::dingtalk_config(&state.db).map_err(Into::into)
}

/// 保存钉钉 Webhook / 加签密钥（加密落库）
#[tauri::command]
pub fn feedback_save_dingtalk(
    state: State<'_, AppState>,
    webhook: String,
    secret: String,
) -> Result<(), String> {
    FeedbackService::save_dingtalk(&state.db, &webhook, &secret).map_err(Into::into)
}

/// 清除钉钉通道配置
#[tauri::command]
pub fn feedback_clear_dingtalk(state: State<'_, AppState>) -> Result<(), String> {
    FeedbackService::clear_dingtalk(&state.db).map_err(Into::into)
}

/// 提交反馈到钉钉群（无需用户配置令牌）
#[tauri::command]
pub async fn feedback_submit_dingtalk(
    state: State<'_, AppState>,
    input: FeedbackInput,
) -> Result<(), String> {
    let db = state.db.clone();
    FeedbackService::submit_dingtalk(&db, input)
        .await
        .map_err(Into::into)
}
