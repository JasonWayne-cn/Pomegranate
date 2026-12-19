//! 回合中消息注入（steer inbox）。
//!
//! 用户在生成过程中追加的消息进入会话级 inbox，回合循环在下一轮
//! 模型请求前取走并作为 user 消息插入上下文。

use crate::error::AppError;
use crate::state::AppState;

/// 追加一条待注入消息
pub fn push_steer(state: &AppState, conversation_id: i64, text: &str) -> Result<(), AppError> {
    let text = text.trim();
    if text.is_empty() {
        return Err(AppError::InvalidInput("消息不能为空".into()));
    }
    let mut map = state
        .ai_steer_inbox
        .lock()
        .map_err(|e| AppError::Custom(e.to_string()))?;
    map.entry(conversation_id)
        .or_default()
        .push(text.to_string());
    Ok(())
}

/// 取走某会话全部待注入消息（按加入顺序）
pub fn take_steer(state: &AppState, conversation_id: i64) -> Vec<String> {
    let mut map = match state.ai_steer_inbox.lock() {
        Ok(m) => m,
        Err(_) => return Vec::new(),
    };
    map.remove(&conversation_id).unwrap_or_default()
}

/// 清空某会话待注入消息（取消生成时调用）
pub fn clear_steer(state: &AppState, conversation_id: i64) {
    if let Ok(mut map) = state.ai_steer_inbox.lock() {
        map.remove(&conversation_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    // 直接验证 inbox 数据结构语义（不构造完整 AppState）
    fn push(map: &Mutex<HashMap<i64, Vec<String>>>, conv: i64, text: &str) {
        map.lock()
            .unwrap()
            .entry(conv)
            .or_default()
            .push(text.to_string());
    }

    #[test]
    fn inbox_keeps_order_and_isolates_conversations() {
        let map = Mutex::new(HashMap::new());
        push(&map, 1, "a");
        push(&map, 1, "b");
        push(&map, 2, "c");
        let taken1 = map.lock().unwrap().remove(&1).unwrap_or_default();
        assert_eq!(taken1, vec!["a".to_string(), "b".to_string()]);
        let taken2 = map.lock().unwrap().remove(&2).unwrap_or_default();
        assert_eq!(taken2, vec!["c".to_string()]);
        assert!(map.lock().unwrap().remove(&1).is_none());
    }
}
