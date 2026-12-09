use crate::error::AppError;
use crate::models::{AiConversation, AiMessage, AiModel, AiModelInput};

use super::Database;

/// 把一行 ai_models 查询结果转成 AiModel
///
/// 列顺序约定（v41 起 13 列）：
///   id, name, provider, protocol, api_url, api_key, model_id, is_default,
///   max_context, supports_tools, supports_vision, max_output_tokens, created_at
fn row_to_ai_model(row: &rusqlite::Row) -> rusqlite::Result<AiModel> {
    Ok(AiModel {
        id: row.get(0)?,
        name: row.get(1)?,
        provider: row.get(2)?,
        protocol: row.get(3)?,
        api_url: row.get(4)?,
        api_key: row.get(5)?,
        model_id: row.get(6)?,
        is_default: row.get::<_, i32>(7)? != 0,
        max_context: row.get(8)?,
        supports_tools: row.get::<_, i32>(9)? != 0,
        supports_vision: row.get::<_, i32>(10)? != 0,
        max_output_tokens: row.get(11)?,
        created_at: row.get(12)?,
    })
}

/// 标准 ai_models 查询列表达式（与 row_to_ai_model 对齐）
const AI_MODEL_COLS: &str =
    "id, name, provider, protocol, api_url, api_key, model_id, is_default, max_context, supports_tools, supports_vision, max_output_tokens, created_at";

/// 把一行 ai_conversations 查询结果转成 AiConversation
///
/// 列顺序约定（13 列）：
///   id, title, model_id, attached_note_ids, created_at, updated_at,
///   agent_max_rounds, agent_tool_timeout, agent_mcp_enabled, is_pinned,
///   scope_folder_id, preset_id, scope_folder_ids
fn row_to_ai_conversation(row: &rusqlite::Row) -> rusqlite::Result<AiConversation> {
    let attached_json: String = row.get(3)?;
    // 反序列化失败回退空数组（防御性：旧数据 / 手动改坏的情况下不让查询炸）
    let attached_note_ids: Vec<i64> = serde_json::from_str(&attached_json).unwrap_or_default();
    let scope_json: String = row.get(12)?;
    let scope_folder_ids: Vec<i64> =
        serde_json::from_str(&scope_json).unwrap_or_default();
    let plan_json: Option<String> = row.get(15)?;
    let agent_plan: Vec<crate::models::AgentPlanItem> = plan_json
        .as_deref()
        .and_then(|raw| serde_json::from_str(raw).ok())
        .unwrap_or_default();
    Ok(AiConversation {
        id: row.get(0)?,
        title: row.get(1)?,
        model_id: row.get(2)?,
        attached_note_ids,
        created_at: row.get(4)?,
        updated_at: row.get(5)?,
        agent_max_rounds: row.get(6)?,
        agent_tool_timeout: row.get(7)?,
        agent_mcp_enabled: row.get::<_, i32>(8)? != 0,
        is_pinned: row.get::<_, i32>(9)? != 0,
        scope_folder_id: row.get(10)?,
        preset_id: row.get(11)?,
        scope_folder_ids,
        agent_approval_mode: row
            .get::<_, String>(13)
            .unwrap_or_else(|_| "ask".to_string()),
        agent_plan_mode: row.get::<_, i32>(14).unwrap_or(0) != 0,
        agent_plan,
    })
}

const AI_CONV_COLS: &str = "id, title, model_id, attached_note_ids, created_at, updated_at, agent_max_rounds, agent_tool_timeout, agent_mcp_enabled, is_pinned, scope_folder_id, preset_id, scope_folder_ids, agent_approval_mode, agent_plan_mode, agent_plan_json";

#[cfg(test)]
mod tests {
    use super::*;

    /// 在临时文件里初始化一个空库，用来跑 DAO 单测
    ///
    /// 1. 用全局原子计数器保证不同测试拿不同 db 路径（nano 时戳并发会撞，导致 SQLite locked）
    /// 2. schema v4 会预置一条 "Ollama Llama3" 默认模型（生产场景给新用户兜底用），
    ///    测试里为了精确控制状态，先清空 ai_models 表再返回
    fn temp_db() -> Database {
        use std::sync::atomic::{AtomicU64, Ordering};
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("kb_test_{}_{}", std::process::id(), n));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("test.db");
        let db = Database::init(path.to_str().unwrap()).expect("init test db");
        // 清掉 schema seed 出来的默认 Ollama 行，给测试一个干净的起点
        {
            let conn = db.conn.lock().expect("lock test db");
            conn.execute("DELETE FROM ai_models", [])
                .expect("clear ai_models");
        }
        db
    }

    fn input(name: &str) -> AiModelInput {
        AiModelInput {
            name: name.into(),
            provider: "custom".into(),
            protocol: Some("openai_compatible".into()),
            api_url: "http://localhost".into(),
            api_key: None,
            model_id: "test-model".into(),
            max_context: None,
            supports_tools: Some(true),
            supports_vision: Some(false),
            max_output_tokens: None,
        }
    }

    #[test]
    fn delete_default_picks_next_as_default() {
        let db = temp_db();
        let m1 = db.create_ai_model(&input("first")).unwrap();
        let m2 = db.create_ai_model(&input("second")).unwrap();
        // 把 m1 设为默认
        db.set_default_ai_model(m1.id).unwrap();

        // 删默认 → m2 应自动成为新默认
        db.delete_ai_model(m1.id).unwrap();
        let after = db.list_ai_models().unwrap();
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].id, m2.id);
        assert!(
            after[0].is_default,
            "删除默认后剩下的那条应自动被标为 default"
        );
        // get_default 不应再返回 NotFound
        let d = db.get_default_ai_model().expect("应能拿到新默认");
        assert_eq!(d.id, m2.id);
    }

    #[test]
    fn delete_non_default_leaves_default_intact() {
        let db = temp_db();
        let m1 = db.create_ai_model(&input("first")).unwrap();
        let m2 = db.create_ai_model(&input("second")).unwrap();
        db.set_default_ai_model(m1.id).unwrap();

        // 删非默认（m2）→ m1 仍是默认
        db.delete_ai_model(m2.id).unwrap();
        let d = db.get_default_ai_model().unwrap();
        assert_eq!(d.id, m1.id);
    }

    #[test]
    fn delete_only_model_does_not_panic() {
        let db = temp_db();
        let m1 = db.create_ai_model(&input("only")).unwrap();
        db.set_default_ai_model(m1.id).unwrap();

        // 删完一条不剩；不应 panic / 不应留 is_default=0 的孤儿
        db.delete_ai_model(m1.id).unwrap();
        let after = db.list_ai_models().unwrap();
        assert_eq!(after.len(), 0);
        // get_default 这时应该是 NotFound（前端会显示"请先添加 AI 模型"）
        assert!(db.get_default_ai_model().is_err());
    }

    #[test]
    fn delete_nonexistent_id_is_idempotent() {
        let db = temp_db();
        // 库里没东西；删一个不存在的 id 不应报错
        db.delete_ai_model(999).unwrap();
    }

    #[test]
    fn pinned_conversations_sort_first() {
        let db = temp_db();
        let m = db.create_ai_model(&input("m")).unwrap();
        let a = db.create_ai_conversation("A", m.id, None).unwrap();
        let b = db.create_ai_conversation("B", m.id, None).unwrap();

        // 置顶较旧的 b 后，它应该排在 a 前面
        db.set_ai_conversation_pinned(b.id, true).unwrap();
        let list = db.list_ai_conversations().unwrap();
        assert_eq!(list[0].id, b.id);
        assert!(list[0].is_pinned);
        assert!(!list.iter().find(|c| c.id == a.id).unwrap().is_pinned);

        // 取消置顶后恢复普通排序
        db.set_ai_conversation_pinned(b.id, false).unwrap();
        let list = db.list_ai_conversations().unwrap();
        assert!(list.iter().all(|c| !c.is_pinned));
    }

    #[test]
    fn clone_copies_all_messages_and_config() {
        let db = temp_db();
        let m = db.create_ai_model(&input("m")).unwrap();
        let a = db.create_ai_conversation("原标题", m.id, None).unwrap();
        db.add_ai_message(a.id, "user", "q1", None).unwrap();
        db.add_ai_message(a.id, "assistant", "a1", None).unwrap();
        db.set_ai_conversation_pinned(a.id, true).unwrap();

        let cloned = db.clone_ai_conversation(a.id).unwrap();
        assert_ne!(cloned.id, a.id);
        assert_eq!(cloned.title, "原标题");
        assert!(!cloned.is_pinned, "克隆不继承置顶");

        let msgs = db.list_ai_messages(cloned.id).unwrap();
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[0].content, "q1");
        assert_eq!(msgs[1].content, "a1");
        // 原会话不受影响
        assert_eq!(db.list_ai_messages(a.id).unwrap().len(), 2);
    }

    #[test]
    fn fork_copies_messages_up_to_boundary() {
        let db = temp_db();
        let m = db.create_ai_model(&input("m")).unwrap();
        let a = db.create_ai_conversation("对话", m.id, None).unwrap();
        db.add_ai_message(a.id, "user", "q1", None).unwrap();
        let mid = db.add_ai_message(a.id, "assistant", "a1", None).unwrap();
        db.add_ai_message(a.id, "user", "q2", None).unwrap();
        db.add_ai_message(a.id, "assistant", "a2", None).unwrap();

        let forked = db.fork_ai_conversation(a.id, Some(mid.id)).unwrap();
        let msgs = db.list_ai_messages(forked.id).unwrap();
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[0].content, "q1");
        assert_eq!(msgs[1].content, "a1");

        // 全部消息分叉
        let all = db.fork_ai_conversation(a.id, None).unwrap();
        assert_eq!(db.list_ai_messages(all.id).unwrap().len(), 4);
    }

    #[test]
    fn fork_rejects_message_from_other_conversation() {
        let db = temp_db();
        let m = db.create_ai_model(&input("m")).unwrap();
        let a = db.create_ai_conversation("A", m.id, None).unwrap();
        let b = db.create_ai_conversation("B", m.id, None).unwrap();
        let foreign = db.add_ai_message(b.id, "user", "x", None).unwrap();

        assert!(db.fork_ai_conversation(a.id, Some(foreign.id)).is_err());
    }

    #[test]
    fn approval_and_plan_fields_roundtrip() {
        let db = temp_db();
        let m = db.create_ai_model(&input("m")).unwrap();
        let conv = db.create_ai_conversation("c", m.id, None).unwrap();
        assert_eq!(conv.agent_approval_mode, "ask");
        assert!(!conv.agent_plan_mode);
        assert!(conv.agent_plan.is_empty());

        db.update_ai_conversation_agent_settings(conv.id, 20, 30, true, Some("auto"))
            .unwrap();
        db.set_ai_conversation_plan_mode(conv.id, true).unwrap();
        db.set_ai_conversation_plan(
            conv.id,
            r#"[{"content":"查资料","status":"in_progress"}]"#,
            None,
        )
        .unwrap();
        db.record_ai_approval(conv.id, "call-1", "update_note", "{}", "allowed_once")
            .unwrap();

        let c = db.get_ai_conversation(conv.id).unwrap();
        assert_eq!(c.agent_approval_mode, "auto");
        assert!(c.agent_plan_mode);
        assert_eq!(c.agent_plan.len(), 1);
        assert_eq!(c.agent_plan[0].content, "查资料");
        assert_eq!(c.agent_plan[0].status, "in_progress");

        {
            let conn = db.conn.lock().unwrap();
            let count: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM ai_approval_audit WHERE conversation_id = ?1",
                    [conv.id],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(count, 1);
        }

        // 退出计划模式但保留清单
        db.set_ai_conversation_plan_mode(conv.id, false).unwrap();
        let c = db.get_ai_conversation(conv.id).unwrap();
        assert!(!c.agent_plan_mode);
        assert_eq!(c.agent_plan.len(), 1);
    }
}

impl Database {
    // ─── AI 模型 DAO ─────────────────────────────

    /// 获取所有 AI 模型
    pub fn list_ai_models(&self) -> Result<Vec<AiModel>, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let sql = format!(
            "SELECT {} FROM ai_models ORDER BY is_default DESC, created_at",
            AI_MODEL_COLS
        );
        let mut stmt = conn.prepare(&sql)?;
        let models = stmt
            .query_map([], row_to_ai_model)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(models)
    }

    /// 获取单个 AI 模型
    pub fn get_ai_model(&self, id: i64) -> Result<AiModel, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let sql = format!("SELECT {} FROM ai_models WHERE id = ?1", AI_MODEL_COLS);
        let model = conn.query_row(&sql, [id], row_to_ai_model)?;
        Ok(model)
    }

    /// 获取默认 AI 模型
    pub fn get_default_ai_model(&self) -> Result<AiModel, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        // 1) 优先查 is_default=1
        let sql_default = format!(
            "SELECT {} FROM ai_models WHERE is_default = 1 LIMIT 1",
            AI_MODEL_COLS
        );
        let primary = conn.query_row(&sql_default, [], row_to_ai_model);
        if let Ok(m) = primary {
            return Ok(m);
        }

        // 2) T-B02 兜底：库里有模型但没有任何默认（历史脏数据 / 多端同步遗留），
        //    取最早一条做默认 + 顺手 promote 它，避免下次再走兜底
        let sql_fallback = format!(
            "SELECT {} FROM ai_models ORDER BY created_at ASC, id ASC LIMIT 1",
            AI_MODEL_COLS
        );
        let fallback: AiModel = conn
            .query_row(&sql_fallback, [], row_to_ai_model)
            .map_err(|_| AppError::NotFound("尚未配置任何 AI 模型，请到设置页添加".into()))?;
        let _ = conn.execute(
            "UPDATE ai_models SET is_default = 1 WHERE id = ?1",
            [fallback.id],
        );
        log::info!(
            "[ai] 库内无默认标记，自动 promote #{} 为默认（兜底 T-B02）",
            fallback.id
        );
        Ok(AiModel {
            is_default: true,
            ..fallback
        })
    }

    /// 创建 AI 模型
    pub fn create_ai_model(&self, input: &AiModelInput) -> Result<AiModel, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let max_ctx = input.max_context.unwrap_or(32000).max(1000);
        let protocol = input.protocol.as_deref().unwrap_or("openai_compatible");
        let supports_tools = input.supports_tools.unwrap_or(true);
        let supports_vision = input.supports_vision.unwrap_or(false);
        conn.execute(
            "INSERT INTO ai_models (name, provider, protocol, api_url, api_key, model_id, max_context, supports_tools, supports_vision, max_output_tokens)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            rusqlite::params![
                input.name,
                input.provider,
                protocol,
                input.api_url,
                input.api_key,
                input.model_id,
                max_ctx,
                supports_tools as i32,
                supports_vision as i32,
                input.max_output_tokens,
            ],
        )?;
        let id = conn.last_insert_rowid();

        let has_default: bool = conn
            .query_row(
                "SELECT COUNT(*) FROM ai_models WHERE is_default = 1",
                [],
                |row| row.get::<_, i64>(0).map(|c| c > 0),
            )
            .unwrap_or(false);
        if !has_default {
            conn.execute("UPDATE ai_models SET is_default = 1 WHERE id = ?1", [id])?;
            log::info!(
                "[ai] 库内无默认模型，已自动把新建 #{} 设为默认（修 T-B02）",
                id
            );
        }

        drop(conn);
        self.get_ai_model(id)
    }

    /// 更新 AI 模型
    ///
    /// api_key = None → 保留旧值；"" → 清空；其他 → 更新。
    pub fn update_ai_model(&self, id: i64, input: &AiModelInput) -> Result<AiModel, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let max_ctx = input.max_context.unwrap_or(32000).max(1000);
        conn.execute(
            "UPDATE ai_models SET name = ?1, provider = ?2, api_url = ?3,
                 api_key = COALESCE(?4, api_key),
                 model_id = ?5, max_context = ?6,
                 protocol = COALESCE(?7, protocol),
                 supports_tools = COALESCE(?8, supports_tools),
                 supports_vision = COALESCE(?9, supports_vision),
                 max_output_tokens = CASE WHEN ?10 IS NULL THEN max_output_tokens ELSE ?10 END
             WHERE id = ?11",
            rusqlite::params![
                input.name,
                input.provider,
                input.api_url,
                input.api_key,
                input.model_id,
                max_ctx,
                input.protocol,
                input.supports_tools.map(|v| v as i32),
                input.supports_vision.map(|v| v as i32),
                input.max_output_tokens,
                id
            ],
        )?;
        drop(conn);
        self.get_ai_model(id)
    }

    /// 删除 AI 模型
    ///
    /// T-B02 修复：删除的是默认配置时，自动把剩下的第一条标为默认；
    /// 否则用户在 /ai 页问问题会因 `get_default_ai_model` 返回 NotFound 而整个 AI 模块崩溃。
    /// 如果删完一条不剩，就什么都不做（前端会显示"请先添加 AI 模型"）。
    ///
    /// 全程在一个事务里跑：删 + 选下一个 + UPDATE 是原子的，
    /// 中途失败不会留下"全部 is_default=0"的状态。
    pub fn delete_ai_model(&self, id: i64) -> Result<(), AppError> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let tx = conn.transaction()?;

        // 先看待删的是不是当前默认
        let was_default: bool = tx
            .query_row(
                "SELECT is_default FROM ai_models WHERE id = ?1",
                [id],
                |row| row.get::<_, i32>(0).map(|v| v != 0),
            )
            .unwrap_or(false);

        let affected = tx.execute("DELETE FROM ai_models WHERE id = ?1", [id])?;
        if affected == 0 {
            // 本来就不存在；幂等返回
            tx.commit()?;
            return Ok(());
        }

        if was_default {
            // 选剩下最早创建的一条作为新默认
            let next_id: Option<i64> = tx
                .query_row(
                    "SELECT id FROM ai_models ORDER BY created_at ASC, id ASC LIMIT 1",
                    [],
                    |row| row.get::<_, i64>(0),
                )
                .ok();
            if let Some(next) = next_id {
                tx.execute("UPDATE ai_models SET is_default = 1 WHERE id = ?1", [next])?;
                log::info!("[ai] 删除默认模型 #{} 后，自动把 #{} 设为新默认", id, next);
            } else {
                log::info!("[ai] 删除最后一条 AI 模型 #{}，已无可用模型", id);
            }
        }

        tx.commit()?;
        Ok(())
    }

    /// 设置默认 AI 模型
    pub fn set_default_ai_model(&self, id: i64) -> Result<(), AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        conn.execute("UPDATE ai_models SET is_default = 0", [])?;
        conn.execute("UPDATE ai_models SET is_default = 1 WHERE id = ?1", [id])?;
        Ok(())
    }

    // ─── AI 对话 DAO ─────────────────────────────

    /// 获取所有对话列表
    pub fn list_ai_conversations(&self) -> Result<Vec<AiConversation>, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let sql = format!(
            "SELECT {} FROM ai_conversations ORDER BY is_pinned DESC, updated_at DESC",
            AI_CONV_COLS
        );
        let mut stmt = conn.prepare(&sql)?;
        let convs = stmt
            .query_map([], row_to_ai_conversation)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(convs)
    }

    /// 单条对话查询（给"挂载文档"等需要读取附加列表的场景）
    pub fn get_ai_conversation(&self, id: i64) -> Result<AiConversation, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let sql = format!(
            "SELECT {} FROM ai_conversations WHERE id = ?1",
            AI_CONV_COLS
        );
        let conv = conn.query_row(&sql, [id], row_to_ai_conversation)?;
        Ok(conv)
    }

    /// 创建对话
    ///
    /// `scope_folder_id`：可选文件夹范围（"对此文件夹问 AI"），None = 全库。
    pub fn create_ai_conversation(
        &self,
        title: &str,
        model_id: i64,
        scope_folder_id: Option<i64>,
    ) -> Result<AiConversation, AppError> {
        let scope_ids: Vec<i64> = scope_folder_id.into_iter().collect();
        let scope_json = serde_json::to_string(&scope_ids)
            .map_err(|e| AppError::Custom(format!("序列化范围文件夹失败: {}", e)))?;
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        conn.execute(
            "INSERT INTO ai_conversations (title, model_id, scope_folder_id, scope_folder_ids)
             VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![title, model_id, scope_folder_id, scope_json],
        )?;
        let id = conn.last_insert_rowid();
        let sql = format!(
            "SELECT {} FROM ai_conversations WHERE id = ?1",
            AI_CONV_COLS
        );
        let conv = conn.query_row(&sql, [id], row_to_ai_conversation)?;
        Ok(conv)
    }

    /// 更新对话的附加文档列表（A 方向：文档 → AI 上下文）
    ///
    /// note_ids 序列化成 JSON 字符串存 attached_note_ids 列；同时 touch updated_at
    /// 让前端会话列表重排到顶部。
    pub fn set_conversation_attached_notes(
        &self,
        conversation_id: i64,
        note_ids: &[i64],
    ) -> Result<(), AppError> {
        let json = serde_json::to_string(note_ids)
            .map_err(|e| AppError::Custom(format!("序列化 note_ids 失败: {}", e)))?;
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let affected = conn.execute(
            "UPDATE ai_conversations
                 SET attached_note_ids = ?1,
                     updated_at = datetime('now', 'localtime')
             WHERE id = ?2",
            rusqlite::params![json, conversation_id],
        )?;
        if affected == 0 {
            return Err(AppError::NotFound(format!(
                "对话 {} 不存在",
                conversation_id
            )));
        }
        Ok(())
    }

    /// 设置对话的 RAG 文件夹范围（支持多个文件夹，每个含所有子孙）。
    ///
    /// 空数组表示清除范围（恢复全库检索）。旧字段 `scope_folder_id` 同步写首项，
    /// 供尚未升级的读取路径兼容。
    pub fn set_conversation_scope_folders(
        &self,
        conversation_id: i64,
        folder_ids: &[i64],
    ) -> Result<(), AppError> {
        // 去重且保持用户选择顺序
        let mut unique: Vec<i64> = Vec::with_capacity(folder_ids.len());
        for id in folder_ids {
            if !unique.contains(id) {
                unique.push(*id);
            }
        }
        let json = serde_json::to_string(&unique)
            .map_err(|e| AppError::Custom(format!("序列化范围文件夹失败: {}", e)))?;
        let first = unique.first().copied();
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let affected = conn.execute(
            "UPDATE ai_conversations
                 SET scope_folder_ids = ?1,
                     scope_folder_id = ?2,
                     updated_at = datetime('now', 'localtime')
             WHERE id = ?3",
            rusqlite::params![json, first, conversation_id],
        )?;
        if affected == 0 {
            return Err(AppError::NotFound(format!(
                "对话 {} 不存在",
                conversation_id
            )));
        }
        Ok(())
    }

    /// 设置对话的角色预设（提示词库里的一条）；None = 取消角色。
    pub fn set_conversation_preset(
        &self,
        conversation_id: i64,
        preset_id: Option<i64>,
    ) -> Result<(), AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let affected = conn.execute(
            "UPDATE ai_conversations
                 SET preset_id = ?1,
                     updated_at = datetime('now', 'localtime')
             WHERE id = ?2",
            rusqlite::params![preset_id, conversation_id],
        )?;
        if affected == 0 {
            return Err(AppError::NotFound(format!(
                "对话 {} 不存在",
                conversation_id
            )));
        }
        Ok(())
    }

    /// 取会话角色预设正文（仅启用的提示词）；未设置 / 已禁用 / 已删除时返回 None。
    pub fn get_conversation_preset_prompt(
        &self,
        conversation_id: i64,
    ) -> Result<Option<String>, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let mut stmt = conn.prepare(
            "SELECT p.prompt
               FROM ai_conversations c
               JOIN prompt_templates p ON p.id = c.preset_id
              WHERE c.id = ?1 AND p.enabled = 1",
        )?;
        let found = stmt
            .query_row(rusqlite::params![conversation_id], |r| {
                r.get::<_, String>(0)
            })
            .ok()
            .filter(|s| !s.trim().is_empty());
        Ok(found)
    }

    /// 从某条消息（含）截断会话：删除该消息及之后的所有消息。返回删除条数。
    pub fn delete_ai_messages_from(
        &self,
        conversation_id: i64,
        from_id: i64,
    ) -> Result<usize, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let n = conn.execute(
            "DELETE FROM ai_messages WHERE conversation_id = ?1 AND id >= ?2",
            rusqlite::params![conversation_id, from_id],
        )?;
        Ok(n)
    }

    /// 删除对话
    pub fn delete_ai_conversation(&self, id: i64) -> Result<(), AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        conn.execute("DELETE FROM ai_conversations WHERE id = ?1", [id])?;
        Ok(())
    }

    /// 设置 / 取消会话置顶
    pub fn set_ai_conversation_pinned(&self, id: i64, pinned: bool) -> Result<(), AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let affected = conn.execute(
            "UPDATE ai_conversations SET is_pinned = ?1 WHERE id = ?2",
            rusqlite::params![pinned as i32, id],
        )?;
        if affected == 0 {
            return Err(AppError::NotFound(format!("对话 {} 不存在", id)));
        }
        Ok(())
    }

    /// 克隆会话：事务内复制会话配置 + 全部消息，返回新会话
    ///
    /// 消息保留原始 `created_at`（顺序与内容一致），主键由 SQLite 重新生成。
    /// 新会话不继承置顶状态。
    pub fn clone_ai_conversation(&self, id: i64) -> Result<AiConversation, AppError> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let tx = conn.transaction()?;

        let affected = tx.execute(
            "INSERT INTO ai_conversations
                 (title, model_id, attached_note_ids, agent_max_rounds,
                  agent_tool_timeout, agent_mcp_enabled, scope_folder_id, preset_id,
                  scope_folder_ids, agent_approval_mode, agent_plan_mode, agent_plan_json)
             SELECT title, model_id, attached_note_ids, agent_max_rounds,
                    agent_tool_timeout, agent_mcp_enabled, scope_folder_id, preset_id,
                    scope_folder_ids, agent_approval_mode, agent_plan_mode, agent_plan_json
             FROM ai_conversations WHERE id = ?1",
            [id],
        )?;
        if affected == 0 {
            return Err(AppError::NotFound(format!("对话 {} 不存在", id)));
        }
        let new_id = tx.last_insert_rowid();

        tx.execute(
            "INSERT INTO ai_messages
                 (conversation_id, role, content, references_json,
                  skill_calls_json, turn_meta_json, created_at)
             SELECT ?1, role, content, references_json,
                    skill_calls_json, turn_meta_json, created_at
             FROM ai_messages WHERE conversation_id = ?2
             ORDER BY created_at, id",
            rusqlite::params![new_id, id],
        )?;

        let sql = format!(
            "SELECT {} FROM ai_conversations WHERE id = ?1",
            AI_CONV_COLS
        );
        let conv = tx.query_row(&sql, [new_id], row_to_ai_conversation)?;
        tx.commit()?;
        Ok(conv)
    }

    /// 从指定消息（含）分叉为新会话
    ///
    /// `up_to_message_id = None` 等价于克隆全部消息（但仍走分叉语义，供调用方区分）。
    /// 若给定消息不属于该会话则返回 NotFound。
    pub fn fork_ai_conversation(
        &self,
        id: i64,
        up_to_message_id: Option<i64>,
    ) -> Result<AiConversation, AppError> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let tx = conn.transaction()?;

        if let Some(up) = up_to_message_id {
            let belongs: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM ai_messages WHERE id = ?1 AND conversation_id = ?2)",
                rusqlite::params![up, id],
                |row| row.get(0),
            )?;
            if !belongs {
                return Err(AppError::NotFound(format!(
                    "消息 {} 不属于对话 {}",
                    up, id
                )));
            }
        }

        let affected = tx.execute(
            "INSERT INTO ai_conversations
                 (title, model_id, attached_note_ids, agent_max_rounds,
                  agent_tool_timeout, agent_mcp_enabled, scope_folder_id, preset_id,
                  scope_folder_ids, agent_approval_mode, agent_plan_mode, agent_plan_json)
             SELECT title, model_id, attached_note_ids, agent_max_rounds,
                    agent_tool_timeout, agent_mcp_enabled, scope_folder_id, preset_id,
                    scope_folder_ids, agent_approval_mode, agent_plan_mode, agent_plan_json
             FROM ai_conversations WHERE id = ?1",
            [id],
        )?;
        if affected == 0 {
            return Err(AppError::NotFound(format!("对话 {} 不存在", id)));
        }
        let new_id = tx.last_insert_rowid();

        match up_to_message_id {
            Some(up) => {
                tx.execute(
                    "INSERT INTO ai_messages
                         (conversation_id, role, content, references_json,
                          skill_calls_json, turn_meta_json, created_at)
                     SELECT ?1, role, content, references_json,
                            skill_calls_json, turn_meta_json, created_at
                     FROM ai_messages
                     WHERE conversation_id = ?2 AND id <= ?3
                     ORDER BY created_at, id",
                    rusqlite::params![new_id, id, up],
                )?;
            }
            None => {
                tx.execute(
                    "INSERT INTO ai_messages
                         (conversation_id, role, content, references_json,
                          skill_calls_json, turn_meta_json, created_at)
                     SELECT ?1, role, content, references_json,
                            skill_calls_json, turn_meta_json, created_at
                     FROM ai_messages WHERE conversation_id = ?2
                     ORDER BY created_at, id",
                    rusqlite::params![new_id, id],
                )?;
            }
        }

        let sql = format!(
            "SELECT {} FROM ai_conversations WHERE id = ?1",
            AI_CONV_COLS
        );
        let conv = tx.query_row(&sql, [new_id], row_to_ai_conversation)?;
        tx.commit()?;
        Ok(conv)
    }

    /// 批量清理对话：older_than_days = None 时清空全部；
    /// = Some(N) 时删除 updated_at 早于 N 天前的对话。返回被删除的行数。
    /// Why: 让前端给一个"清理全部 / 清理 7 天前 / 清理 30 天前"快捷入口，
    ///      不用做复选框管理态。靠 SQL datetime('now', '-N days') 比较更准。
    pub fn delete_ai_conversations_before(
        &self,
        older_than_days: Option<i64>,
    ) -> Result<usize, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let affected = match older_than_days {
            None => conn.execute("DELETE FROM ai_conversations", [])?,
            Some(days) if days >= 0 => conn.execute(
                "DELETE FROM ai_conversations
                 WHERE updated_at < datetime('now', 'localtime', ?1)",
                [format!("-{} days", days)],
            )?,
            Some(_) => 0,
        };
        Ok(affected)
    }

    /// 重命名对话
    pub fn rename_ai_conversation(&self, id: i64, title: &str) -> Result<(), AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        conn.execute(
            "UPDATE ai_conversations SET title = ?1, updated_at = datetime('now', 'localtime') WHERE id = ?2",
            rusqlite::params![title, id],
        )?;
        Ok(())
    }

    /// 仅当对话标题仍为默认值时才重命名（首条消息后自动改标题用）
    ///
    /// 返回是否真的改了名，方便调用方决定要不要 emit 事件。
    pub fn rename_ai_conversation_if_default(
        &self,
        id: i64,
        new_title: &str,
    ) -> Result<bool, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let affected = conn.execute(
            "UPDATE ai_conversations
             SET title = ?1, updated_at = datetime('now', 'localtime')
             WHERE id = ?2 AND title = '新对话'",
            rusqlite::params![new_title, id],
        )?;
        Ok(affected > 0)
    }

    /// 切换对话使用的 AI 模型
    pub fn update_ai_conversation_model(&self, id: i64, model_id: i64) -> Result<(), AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let affected = conn.execute(
            "UPDATE ai_conversations SET model_id = ?1, updated_at = datetime('now', 'localtime') WHERE id = ?2",
            rusqlite::params![model_id, id],
        )?;
        if affected == 0 {
            return Err(AppError::Custom(format!("对话 {} 不存在", id)));
        }
        Ok(())
    }

    /// 更新会话级 Agent 配置（工具轮数 / 超时 / MCP 开关）
    ///
    /// 做边界收敛：轮数 1-30、超时 5-300 秒，避免前端传入极端值拖垮请求。
    pub fn update_ai_conversation_agent_settings(
        &self,
        id: i64,
        max_rounds: i64,
        tool_timeout: i64,
        mcp_enabled: bool,
        approval_mode: Option<&str>,
    ) -> Result<(), AppError> {
        let approval_mode = approval_mode
            .map(|m| m.trim().to_ascii_lowercase())
            .filter(|m| matches!(m.as_str(), "ask" | "auto" | "never"));
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let affected = conn.execute(
            "UPDATE ai_conversations
                SET agent_max_rounds = ?1,
                    agent_tool_timeout = ?2,
                    agent_mcp_enabled = ?3,
                    agent_approval_mode = COALESCE(?5, agent_approval_mode),
                    updated_at = datetime('now', 'localtime')
              WHERE id = ?4",
            rusqlite::params![
                max_rounds.clamp(1, 30),
                tool_timeout.clamp(5, 300),
                mcp_enabled as i64,
                id,
                approval_mode
            ],
        )?;
        if affected == 0 {
            return Err(AppError::NotFound(format!("对话 {} 不存在", id)));
        }
        Ok(())
    }

    /// 仅更新写工具审批策略（用于「本会话自动允许」）
    pub fn set_ai_conversation_approval_mode(&self, id: i64, mode: &str) -> Result<(), AppError> {
        let mode = mode.trim().to_ascii_lowercase();
        if !matches!(mode.as_str(), "ask" | "auto" | "never") {
            return Err(AppError::InvalidInput(format!("未知审批模式: {mode}")));
        }
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let affected = conn.execute(
            "UPDATE ai_conversations
                SET agent_approval_mode = ?1,
                    updated_at = datetime('now', 'localtime')
              WHERE id = ?2",
            rusqlite::params![mode, id],
        )?;
        if affected == 0 {
            return Err(AppError::NotFound(format!("对话 {} 不存在", id)));
        }
        Ok(())
    }

    /// 切换会话的计划模式
    pub fn set_ai_conversation_plan_mode(&self, id: i64, active: bool) -> Result<(), AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let affected = conn.execute(
            "UPDATE ai_conversations
                SET agent_plan_mode = ?1,
                    updated_at = datetime('now', 'localtime')
              WHERE id = ?2",
            rusqlite::params![active as i64, id],
        )?;
        if affected == 0 {
            return Err(AppError::NotFound(format!("对话 {} 不存在", id)));
        }
        Ok(())
    }

    /// 覆盖会话的计划/待办清单（同时可用于退出计划模式）
    pub fn set_ai_conversation_plan(
        &self,
        id: i64,
        items_json: &str,
        plan_mode: Option<bool>,
    ) -> Result<(), AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let affected = conn.execute(
            "UPDATE ai_conversations
                SET agent_plan_json = ?1,
                    agent_plan_mode = COALESCE(?3, agent_plan_mode),
                    updated_at = datetime('now', 'localtime')
              WHERE id = ?2",
            rusqlite::params![items_json, id, plan_mode.map(|b| b as i64)],
        )?;
        if affected == 0 {
            return Err(AppError::NotFound(format!("对话 {} 不存在", id)));
        }
        Ok(())
    }

    /// 记录一次写工具审批结果
    pub fn record_ai_approval(
        &self,
        conversation_id: i64,
        tool_call_id: &str,
        tool_name: &str,
        args_json: &str,
        decision: &str,
    ) -> Result<(), AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        conn.execute(
            "INSERT INTO ai_approval_audit
                (conversation_id, tool_call_id, tool_name, args_json, decision)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            rusqlite::params![conversation_id, tool_call_id, tool_name, args_json, decision],
        )?;
        Ok(())
    }

    /// 更新对话的 updated_at
    pub fn touch_ai_conversation(&self, id: i64) -> Result<(), AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        conn.execute(
            "UPDATE ai_conversations SET updated_at = datetime('now', 'localtime') WHERE id = ?1",
            [id],
        )?;
        Ok(())
    }

    // ─── AI 消息 DAO ─────────────────────────────

    /// 获取对话的所有消息
    pub fn list_ai_messages(&self, conversation_id: i64) -> Result<Vec<AiMessage>, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let mut stmt = conn.prepare(
            "SELECT id, conversation_id, role, content, references_json, skill_calls_json, turn_meta_json, created_at
             FROM ai_messages WHERE conversation_id = ?1 ORDER BY created_at",
        )?;
        let messages = stmt
            .query_map([conversation_id], |row| {
                Ok(AiMessage {
                    id: row.get(0)?,
                    conversation_id: row.get(1)?,
                    role: row.get(2)?,
                    content: row.get(3)?,
                    references: row.get(4)?,
                    skill_calls: row.get(5)?,
                    turn_meta: row.get(6)?,
                    created_at: row.get(7)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(messages)
    }

    /// 添加消息（不带 skill_calls；普通对话走这条路径）
    pub fn add_ai_message(
        &self,
        conversation_id: i64,
        role: &str,
        content: &str,
        references: Option<&str>,
    ) -> Result<AiMessage, AppError> {
        self.add_ai_message_full(conversation_id, role, content, references, None, None)
    }

    /// 添加消息（含 skill_calls_json / turn_meta_json）
    ///
    /// 启用 Skills 的 assistant 消息会把 SkillCall 数组 JSON 后经此持久化，
    /// 前端重绘对话历史时据此还原 "🔧 调用了 xxx" 折叠卡片；
    /// turn_meta_json 记录思考过程、各轮插话和耗时，让历史卡片和流式期间长得一样。
    pub fn add_ai_message_full(
        &self,
        conversation_id: i64,
        role: &str,
        content: &str,
        references: Option<&str>,
        skill_calls: Option<&str>,
        turn_meta: Option<&str>,
    ) -> Result<AiMessage, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        conn.execute(
            "INSERT INTO ai_messages (conversation_id, role, content, references_json, skill_calls_json, turn_meta_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            rusqlite::params![conversation_id, role, content, references, skill_calls, turn_meta],
        )?;
        let id = conn.last_insert_rowid();
        let msg = conn.query_row(
            "SELECT id, conversation_id, role, content, references_json, skill_calls_json, turn_meta_json, created_at
             FROM ai_messages WHERE id = ?1",
            [id],
            |row| {
                Ok(AiMessage {
                    id: row.get(0)?,
                    conversation_id: row.get(1)?,
                    role: row.get(2)?,
                    content: row.get(3)?,
                    references: row.get(4)?,
                    skill_calls: row.get(5)?,
                    turn_meta: row.get(6)?,
                    created_at: row.get(7)?,
                })
            },
        )?;
        Ok(msg)
    }

    /// 删除单条消息（用于 API 失败时回滚）
    pub fn delete_ai_message(&self, id: i64) -> Result<(), AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        conn.execute("DELETE FROM ai_messages WHERE id = ?1", [id])?;
        Ok(())
    }

    // ─── RAG 搜索 DAO ───────────────────────────

    /// 判断字符是否属于 CJK 区段（中日韩统一表意文字）
    ///
    /// Rust 的 `char::is_alphanumeric()` 对中文也返回 true，无法用来切分中英文。
    fn is_cjk(ch: char) -> bool {
        let c = ch as u32;
        (0x4E00..=0x9FFF).contains(&c)   // CJK Unified Ideographs
            || (0x3400..=0x4DBF).contains(&c) // CJK Extension A
            || (0x3040..=0x30FF).contains(&c) // Hiragana + Katakana
    }

    /// 从用户输入中提取有意义的关键词（过滤停用词和标点）
    ///
    /// 策略：
    /// - ASCII 字母数字：按空格/标点切分为整词（如 "Claude API"）
    /// - CJK 字符：按 bigram（2-gram）切分（"合同内容" → ["合同", "同内", "内容"]）
    ///   之所以不整串保留，是因为中文没有空格，整串几乎无法与文档内容精确匹配；
    ///   bigram 对 LIKE '%xx%' 的召回足够好。
    pub(crate) fn extract_keywords(query: &str) -> Vec<String> {
        // 中文停用词（含常见疑问词、代词、虚词，避免 bigram 噪声）
        const STOP_WORDS: &[&str] = &[
            "的",
            "了",
            "在",
            "是",
            "我",
            "有",
            "和",
            "就",
            "不",
            "人",
            "都",
            "一",
            "一个",
            "上",
            "也",
            "很",
            "到",
            "说",
            "要",
            "去",
            "你",
            "会",
            "着",
            "没有",
            "看",
            "好",
            "自己",
            "这",
            "他",
            "她",
            "它",
            "吗",
            "什么",
            "怎么",
            "哪",
            "那",
            "里",
            "面",
            "里面",
            "这个",
            "那个",
            "还",
            "能",
            "可以",
            "被",
            "把",
            "给",
            "让",
            "用",
            "从",
            "写",
            "中",
            "吧",
            "呢",
            "啊",
            "哦",
            "嗯",
            "请",
            "帮",
            "关于",
            "介绍",
            "描述",
            "内容",
            "告诉",
            "解释",
            "如何",
            "为什么",
            "哪些",
            "什么样",
            // 高噪声 bigram（常与其他词粘连产生）
            "看看",
            "帮我",
            "一下",
            "有没",
            "没有",
            "里的",
            "里面",
            "那些",
        ];

        let mut keywords: Vec<String> = Vec::new();
        let mut ascii_buf = String::new();
        let mut cjk_buf: Vec<char> = Vec::new();

        fn flush_cjk(cjk: &mut Vec<char>, out: &mut Vec<String>) {
            match cjk.len() {
                0 => {}
                1 => out.push(cjk[0].to_string()),
                _ => {
                    for w in cjk.windows(2) {
                        out.push(w.iter().collect());
                    }
                }
            }
            cjk.clear();
        }

        for ch in query.chars() {
            if Self::is_cjk(ch) {
                if !ascii_buf.is_empty() {
                    keywords.push(std::mem::take(&mut ascii_buf));
                }
                cjk_buf.push(ch);
            } else if ch.is_alphanumeric() || ch == '_' {
                flush_cjk(&mut cjk_buf, &mut keywords);
                ascii_buf.push(ch);
            } else {
                flush_cjk(&mut cjk_buf, &mut keywords);
                if !ascii_buf.is_empty() {
                    keywords.push(std::mem::take(&mut ascii_buf));
                }
            }
        }
        flush_cjk(&mut cjk_buf, &mut keywords);
        if !ascii_buf.is_empty() {
            keywords.push(ascii_buf);
        }

        // 过滤停用词 + 去重，保留顺序
        let mut seen = std::collections::HashSet::new();
        keywords
            .into_iter()
            .filter(|w| !w.is_empty() && !STOP_WORDS.contains(&w.as_str()))
            .filter(|w| seen.insert(w.clone()))
            .collect()
    }

    /// 转义 FTS5 特殊字符
    fn escape_fts5(term: &str) -> String {
        // 用双引号包裹以转义特殊字符
        format!("\"{}\"", term.replace('"', "\"\""))
    }

    /// 搜索相关文档用于 RAG 上下文
    ///
    /// 策略（中文友好 + 命中数排序）：
    /// 1. LIKE 按每条文档 **命中不同关键词的数量** 降序排（含"合同"+"内容"的文档高于只含"合同"的）
    /// 2. 若 query 里有 ASCII 单词，额外跑 FTS5 补充（英文 unicode61 可正确 tokenize）
    /// 3. 合并去重：LIKE 命中数高的优先，FTS5 用来填补 LIKE 漏掉的
    ///
    /// 为何不用 FTS5 为主：SQLite 默认 `unicode61` tokenizer 对中文按
    /// 连续 CJK 段切分（"合同内容" 是一个 token），bigram 关键词根本匹不上；
    /// 反而会因为"总结"/"句话"这类噪声 bigram 误召回无关文档。
    pub fn search_notes_for_rag(
        &self,
        query: &str,
        limit: usize,
        folder_ids: Option<&[i64]>,
    ) -> Result<Vec<(i64, String, String)>, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;

        let keywords = Self::extract_keywords(query);

        // 文件夹范围限定（"对此文件夹问 AI"）：folder_ids 已是该文件夹 + 所有子孙文件夹的 id。
        // i64 直接内联进 SQL（整数无注入风险），免去与 LIKE 占位符的编号冲突。
        // None / 空 → 不加约束（全库检索，旧行为）。
        let folder_clause = match folder_ids {
            Some(ids) if !ids.is_empty() => {
                let list = ids
                    .iter()
                    .map(|id| id.to_string())
                    .collect::<Vec<_>>()
                    .join(",");
                format!(" AND n.folder_id IN ({})", list)
            }
            _ => String::new(),
        };

        // 收集 LIKE 检索用的模式（%xx%）
        let like_keywords: Vec<String> = if keywords.is_empty() {
            query
                .split(|c: char| !c.is_alphanumeric())
                .filter(|s| s.len() >= 2)
                .map(|s| format!("%{}%", s))
                .collect()
        } else {
            keywords.iter().map(|k| format!("%{}%", k)).collect()
        };

        let mut combined: Vec<(i64, String, String)> = Vec::new();
        let mut seen = std::collections::HashSet::new();

        // ─── 主通道：LIKE + 标题加权命中数排序 ────────────────────
        if !like_keywords.is_empty() {
            // 加权打分：title 命中 ×5，content 命中 ×1
            //
            // 历史教训（2026-04-30 用户反馈）：
            // 平权打分（title 与 content 等权）会让"语义噪声"压过"主题命中"。
            // 例：用户问华为，bigram 拆出 20+ 关键词（华为/政府/关系/发展/历程/...）。
            // 政治学论文（《中县干部》《做官》）内容含一堆"政府/关系/发展/历程"
            // 但完全没提华为 → hits ≈ 10；《小聊华为》title 含华为 + content 含
            // 政府/关系 → hits ≈ 5 → 反而被挤出 top 5。
            //
            // 加权后《小聊华为》: title.华为(5) + content.政府(1) + content.关系(1) = 7
            // 《中县干部》: content.政府(1) + content.关系(1) + ... = 10 但每项只 1 分
            // 真正命中主题词的文档（专有名词进 title）会显著上升。
            //
            // 业界做法：BM25 / TF-IDF 中 title 字段一般给 boost 系数 3-5。
            let title_exprs: Vec<String> = like_keywords
                .iter()
                .enumerate()
                .map(|(i, _)| format!("(CASE WHEN n.title LIKE ?{0} THEN 5 ELSE 0 END)", i + 1))
                .collect();
            let content_exprs: Vec<String> = like_keywords
                .iter()
                .enumerate()
                .map(|(i, _)| format!("(CASE WHEN n.content LIKE ?{0} THEN 1 ELSE 0 END)", i + 1))
                .collect();
            let score_sum = format!(
                "({}) + ({})",
                title_exprs.join(" + "),
                content_exprs.join(" + "),
            );
            let where_clauses: Vec<String> = like_keywords
                .iter()
                .enumerate()
                .map(|(i, _)| format!("(n.title LIKE ?{0} OR n.content LIKE ?{0})", i + 1))
                .collect();

            // T-003: RAG 检索结果不包含隐藏文档（否则 AI 对话会泄露隐藏内容到历史）
            let sql = format!(
                "SELECT n.id, n.title, n.content, ({score}) AS score
                 FROM notes n
                 WHERE n.is_deleted = 0 AND n.is_hidden = 0 AND ({where_}){folder}
                 ORDER BY score DESC, n.updated_at DESC
                 LIMIT ?{limit_param}",
                score = score_sum,
                where_ = where_clauses.join(" OR "),
                folder = folder_clause,
                limit_param = like_keywords.len() + 1,
            );

            let mut stmt = conn.prepare(&sql)?;
            let mut params: Vec<Box<dyn rusqlite::types::ToSql>> = like_keywords
                .iter()
                .map(|k| Box::new(k.clone()) as Box<dyn rusqlite::types::ToSql>)
                .collect();
            params.push(Box::new(limit as i64));

            let rows = stmt
                .query_map(
                    rusqlite::params_from_iter(params.iter().map(|p| p.as_ref())),
                    |row| {
                        Ok((
                            row.get::<_, i64>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, String>(2)?,
                        ))
                    },
                )?
                .filter_map(|r| r.ok());

            for r in rows {
                if seen.insert(r.0) {
                    combined.push(r);
                }
            }
        }

        // ─── 补充通道：有 ASCII 词才跑 FTS5 ────────────────
        let has_ascii_kw = keywords.iter().any(|k| k.is_ascii());
        if has_ascii_kw && combined.len() < limit {
            let fts_query = keywords
                .iter()
                .map(|k| Self::escape_fts5(k))
                .collect::<Vec<_>>()
                .join(" OR ");
            let fts_sql = format!(
                "SELECT n.id, n.title, n.content
                 FROM notes_fts fts
                 JOIN notes n ON n.id = fts.rowid
                 WHERE notes_fts MATCH ?1
                   AND n.is_deleted = 0{folder}
                 ORDER BY rank
                 LIMIT ?2",
                folder = folder_clause,
            );
            if let Ok(mut stmt) = conn.prepare(&fts_sql) {
                let rows = stmt
                    .query_map(rusqlite::params![fts_query, limit as i64], |row| {
                        Ok((
                            row.get::<_, i64>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, String>(2)?,
                        ))
                    })
                    .ok()
                    .map(|rs| rs.filter_map(|r| r.ok()).collect::<Vec<_>>())
                    .unwrap_or_default();
                for r in rows {
                    if combined.len() >= limit {
                        break;
                    }
                    if seen.insert(r.0) {
                        combined.push(r);
                    }
                }
            }
        }

        combined.truncate(limit);
        Ok(combined)
    }
}
