use rusqlite::{Connection, OptionalExtension};

use crate::error::AppError;

/// 当前 Schema 版本
pub const SCHEMA_VERSION: i32 = 116;

/// v51 之前的 ai_models.max_context 默认值；KB v51 起抬到 128000。
pub const LEGACY_DEFAULT_MAX_CONTEXT: i64 = 128_000;

/// 获取数据库版本
pub fn get_version(conn: &Connection) -> Result<i32, AppError> {
    let version: i32 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
    Ok(version)
}

/// 设置数据库版本
pub fn set_version(conn: &Connection, version: i32) -> Result<(), AppError> {
    conn.pragma_update(None, "user_version", version)?;
    Ok(())
}

/// 执行数据库迁移
pub fn migrate(conn: &Connection) -> Result<(), AppError> {
    // 字数触发器调用的 kb_word_count()（v90 起）是连接级函数，每次打开都要重新注册。
    // 放在这里是因为主连接的 init / reopen 都必经 migrate，不会漏。
    kb_core::plain_text::register_sql_functions(conn)?;

    let mut version = get_version(conn)?;

    if version > SCHEMA_VERSION {
        return Err(AppError::Custom(format!(
            "数据库版本({})高于应用支持的版本({}), 请升级应用",
            version, SCHEMA_VERSION
        )));
    }

    while version < SCHEMA_VERSION {
        match version {
            0 => migrate_v0_to_v1(conn)?,
            1 => migrate_v1_to_v2(conn)?,
            2 => migrate_v2_to_v3(conn)?,
            3 => migrate_v3_to_v4(conn)?,
            4 => migrate_v4_to_v5(conn)?,
            5 => migrate_v5_to_v6(conn)?,
            6 => migrate_v6_to_v7(conn)?,
            7 => migrate_v7_to_v8(conn)?,
            8 => migrate_v8_to_v9(conn)?,
            9 => migrate_v9_to_v10(conn)?,
            10 => migrate_v10_to_v11(conn)?,
            11 => migrate_v11_to_v12(conn)?,
            12 => migrate_v12_to_v13(conn)?,
            13 => migrate_v13_to_v14(conn)?,
            14 => migrate_v14_to_v15(conn)?,
            15 => migrate_v15_to_v16(conn)?,
            16 => migrate_v16_to_v17(conn)?,
            17 => migrate_v17_to_v18(conn)?,
            18 => migrate_v18_to_v19(conn)?,
            19 => migrate_v19_to_v20(conn)?,
            20 => migrate_v20_to_v21(conn)?,
            21 => migrate_v21_to_v22(conn)?,
            22 => migrate_v22_to_v23(conn)?,
            23 => migrate_v23_to_v24(conn)?,
            24 => migrate_v24_to_v25(conn)?,
            25 => migrate_v25_to_v26(conn)?,
            26 => migrate_v26_to_v27(conn)?,
            27 => migrate_v27_to_v28(conn)?,
            28 => migrate_v28_to_v29(conn)?,
            29 => migrate_v29_to_v30(conn)?,
            30 => migrate_v30_to_v31(conn)?,
            31 => migrate_v31_to_v32(conn)?,
            32 => migrate_v32_to_v33(conn)?,
            33 => migrate_v33_to_v34(conn)?,
            34 => migrate_v34_to_v35(conn)?,
            35 => migrate_v35_to_v36(conn)?,
            36 => migrate_v36_to_v37(conn)?,
            37 => migrate_v37_to_v38(conn)?,
            38 => migrate_v38_to_v39(conn)?,
            39 => migrate_v39_to_v40(conn)?,
            40 => migrate_v40_to_v41(conn)?,
            41 => migrate_v41_to_v42(conn)?,
            42 => migrate_v42_to_v43(conn)?,
            43 => migrate_v43_to_v44(conn)?,
            44 => migrate_v44_to_v45(conn)?,
            45 => migrate_v45_to_v46(conn)?,
            46 => migrate_v46_to_v47(conn)?,
            47 => migrate_v47_to_v48(conn)?,
            48 => migrate_v48_to_v49(conn)?,
            49 => migrate_v49_to_v50(conn)?,
            50 => migrate_v50_to_v51(conn)?,
            51 => migrate_v51_to_v52(conn)?,
            52 => migrate_v52_to_v53(conn)?,
            53 => migrate_v53_to_v54(conn)?,
            54 => migrate_v54_to_v55(conn)?,
            55 => migrate_v55_to_v56(conn)?,
            56 => migrate_v56_to_v57(conn)?,
            57 => migrate_v57_to_v58(conn)?,
            58 => migrate_v58_to_v59(conn)?,
            59 => migrate_v59_to_v60(conn)?,
            60 => migrate_v60_to_v61(conn)?,
            61 => migrate_v61_to_v62(conn)?,
            62 => migrate_v62_to_v63(conn)?,
            63 => migrate_v63_to_v64(conn)?,
            64 => migrate_v64_to_v65(conn)?,
            65 => migrate_v65_to_v66(conn)?,
            66 => migrate_v66_to_v67(conn)?,
            67 => migrate_v67_to_v68(conn)?,
            68 => migrate_v68_to_v69(conn)?,
            69 => migrate_v69_to_v70(conn)?,
            70 => migrate_v70_to_v71(conn)?,
            71 => migrate_v71_to_v72(conn)?,
            72 => migrate_v72_to_v73(conn)?,
            73 => migrate_v73_to_v74(conn)?,
            74 => migrate_v74_to_v75(conn)?,
            75 => migrate_v75_to_v76(conn)?,
            76 => migrate_v76_to_v77(conn)?,
            77 => migrate_v77_to_v78(conn)?,
            78 => migrate_v78_to_v79(conn)?,
            79 => migrate_v79_to_v80(conn)?,
            80 => migrate_v80_to_v81(conn)?,
            81 => migrate_v81_to_v82(conn)?,
            82 => migrate_v82_to_v83(conn)?,
            83 => migrate_v83_to_v84(conn)?,
            84 => migrate_v84_to_v85(conn)?,
            85 => migrate_v85_to_v86(conn)?,
            86 => migrate_v86_to_v87(conn)?,
            87 => migrate_v87_to_v88(conn)?,
            88 => migrate_v88_to_v89(conn)?,
            89 => migrate_v89_to_v90(conn)?,
            90 => migrate_v90_to_v91(conn)?,
            91 => migrate_v91_to_v92(conn)?,
            92 => migrate_v92_to_v93(conn)?,
            93 => migrate_v93_to_v94(conn)?,
            94 => migrate_v94_to_v95(conn)?,
            95 => migrate_v95_to_v96(conn)?,
            96 => migrate_v96_to_v97(conn)?,
            97 => migrate_v97_to_v98(conn)?,
            98 => migrate_v98_to_v99(conn)?,
            99 => migrate_v99_to_v100(conn)?,
            100 => migrate_v100_to_v101(conn)?,
            101 => migrate_v101_to_v102(conn)?,
            102 => migrate_v102_to_v103(conn)?,
            103 => migrate_v103_to_v104(conn)?,
            104 => migrate_v104_to_v105(conn)?,
            105 => migrate_v105_to_v106(conn)?,
            106 => migrate_v106_to_v107(conn)?,
            107 => migrate_v107_to_v108(conn)?,
            108 => migrate_v108_to_v109(conn)?,
            109 => migrate_v109_to_v110(conn)?,
            110 => migrate_v110_to_v111(conn)?,
            111 => migrate_v111_to_v112(conn)?,
            112 => migrate_v112_to_v113(conn)?,
            113 => migrate_v113_to_v114(conn)?,
            114 => migrate_v114_to_v115(conn)?,
            115 => migrate_v115_to_v116(conn)?,
            _ => {
                return Err(AppError::Custom(format!("未知的数据库版本: {}", version)));
            }
        }
        version = get_version(conn)?;
    }

    log::info!("数据库迁移完成, 当前版本: {}", version);
    Ok(())
}

/// v0 -> v1: 初始化表结构
fn migrate_v0_to_v1(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v0 -> v1");

    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS app_config (
            key         TEXT PRIMARY KEY,
            value       TEXT NOT NULL,
            created_at  TEXT NOT NULL DEFAULT (datetime('now', 'localtime')),
            updated_at  TEXT NOT NULL DEFAULT (datetime('now', 'localtime'))
        );

        -- 插入默认配置
        INSERT OR IGNORE INTO app_config (key, value) VALUES ('theme', 'light');
        INSERT OR IGNORE INTO app_config (key, value) VALUES ('language', 'zh-CN');
        INSERT OR IGNORE INTO app_config (key, value) VALUES ('sidebar_collapsed', 'false');
        ",
    )?;

    set_version(conn, 1)?;
    Ok(())
}

/// v1 -> v2: 创建 folders 表和 notes 表
fn migrate_v1_to_v2(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v1 -> v2");

    conn.execute_batch(
        "
        -- 文件夹表（树形结构）
        CREATE TABLE IF NOT EXISTS folders (
            id          INTEGER PRIMARY KEY AUTOINCREMENT,
            name        TEXT NOT NULL,
            parent_id   INTEGER REFERENCES folders(id) ON DELETE SET NULL,
            sort_order  INTEGER NOT NULL DEFAULT 0,
            created_at  TEXT NOT NULL DEFAULT (datetime('now', 'localtime'))
        );

        -- 文档表
        CREATE TABLE IF NOT EXISTS notes (
            id          INTEGER PRIMARY KEY AUTOINCREMENT,
            title       TEXT NOT NULL,
            content     TEXT NOT NULL DEFAULT '',
            folder_id   INTEGER REFERENCES folders(id) ON DELETE SET NULL,
            is_daily    INTEGER NOT NULL DEFAULT 0,
            daily_date  TEXT,
            created_at  TEXT NOT NULL DEFAULT (datetime('now', 'localtime')),
            updated_at  TEXT NOT NULL DEFAULT (datetime('now', 'localtime'))
        );

        -- 索引
        CREATE INDEX IF NOT EXISTS idx_notes_folder  ON notes(folder_id);
        CREATE INDEX IF NOT EXISTS idx_notes_updated ON notes(updated_at DESC);
        CREATE INDEX IF NOT EXISTS idx_notes_daily   ON notes(is_daily, daily_date);
        ",
    )?;

    set_version(conn, 2)?;
    Ok(())
}

/// v2 -> v3: 添加标签、双向链接、FTS5 全文搜索、回收站等功能
fn migrate_v2_to_v3(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v2 -> v3");

    conn.execute_batch(
        "
        -- 给 notes 表添加新字段
        ALTER TABLE notes ADD COLUMN is_pinned INTEGER NOT NULL DEFAULT 0;
        ALTER TABLE notes ADD COLUMN is_deleted INTEGER NOT NULL DEFAULT 0;
        ALTER TABLE notes ADD COLUMN deleted_at TEXT;
        ALTER TABLE notes ADD COLUMN word_count INTEGER NOT NULL DEFAULT 0;

        -- 标签表
        CREATE TABLE IF NOT EXISTS tags (
            id          INTEGER PRIMARY KEY AUTOINCREMENT,
            name        TEXT NOT NULL UNIQUE,
            color       TEXT,
            created_at  TEXT NOT NULL DEFAULT (datetime('now', 'localtime'))
        );

        -- 文档-标签关联表
        CREATE TABLE IF NOT EXISTS note_tags (
            note_id INTEGER NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
            tag_id  INTEGER NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
            PRIMARY KEY (note_id, tag_id)
        );

        -- 双向链接表
        CREATE TABLE IF NOT EXISTS note_links (
            source_id   INTEGER NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
            target_id   INTEGER NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
            context     TEXT,
            PRIMARY KEY (source_id, target_id)
        );

        -- FTS5 全文搜索虚拟表
        CREATE VIRTUAL TABLE IF NOT EXISTS notes_fts USING fts5(
            title, content, content=notes, content_rowid=id,
            tokenize='unicode61'
        );

        -- FTS5 同步触发器
        CREATE TRIGGER IF NOT EXISTS notes_fts_insert AFTER INSERT ON notes BEGIN
            INSERT INTO notes_fts(rowid, title, content) VALUES (new.id, new.title, new.content);
        END;

        CREATE TRIGGER IF NOT EXISTS notes_fts_update AFTER UPDATE ON notes BEGIN
            INSERT INTO notes_fts(notes_fts, rowid, title, content) VALUES('delete', old.id, old.title, old.content);
            INSERT INTO notes_fts(rowid, title, content) VALUES (new.id, new.title, new.content);
        END;

        CREATE TRIGGER IF NOT EXISTS notes_fts_delete AFTER DELETE ON notes BEGIN
            INSERT INTO notes_fts(notes_fts, rowid, title, content) VALUES('delete', old.id, old.title, old.content);
        END;

        -- 索引
        CREATE INDEX IF NOT EXISTS idx_notes_deleted ON notes(is_deleted, deleted_at);
        CREATE INDEX IF NOT EXISTS idx_notes_pinned ON notes(is_pinned, updated_at DESC) WHERE is_deleted = 0;
        CREATE INDEX IF NOT EXISTS idx_note_tags_tag ON note_tags(tag_id);
        CREATE INDEX IF NOT EXISTS idx_note_links_target ON note_links(target_id);

        -- 将已有文档数据同步到 FTS5
        INSERT INTO notes_fts(rowid, title, content) SELECT id, title, content FROM notes;
        ",
    )?;

    set_version(conn, 3)?;
    Ok(())
}

/// v3 -> v4: AI 知识问答（模型配置、对话、消息）
fn migrate_v3_to_v4(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v3 -> v4");

    conn.execute_batch(
        "
        -- AI 模型配置表
        CREATE TABLE IF NOT EXISTS ai_models (
            id          INTEGER PRIMARY KEY AUTOINCREMENT,
            name        TEXT NOT NULL,
            provider    TEXT NOT NULL,
            api_url     TEXT NOT NULL,
            api_key     TEXT,
            model_id    TEXT NOT NULL,
            is_default  INTEGER NOT NULL DEFAULT 0,
            created_at  TEXT NOT NULL DEFAULT (datetime('now', 'localtime'))
        );

        -- AI 对话表
        CREATE TABLE IF NOT EXISTS ai_conversations (
            id          INTEGER PRIMARY KEY AUTOINCREMENT,
            title       TEXT NOT NULL DEFAULT '新对话',
            model_id    INTEGER NOT NULL REFERENCES ai_models(id) ON DELETE CASCADE,
            created_at  TEXT NOT NULL DEFAULT (datetime('now', 'localtime')),
            updated_at  TEXT NOT NULL DEFAULT (datetime('now', 'localtime'))
        );

        -- AI 消息表
        CREATE TABLE IF NOT EXISTS ai_messages (
            id              INTEGER PRIMARY KEY AUTOINCREMENT,
            conversation_id INTEGER NOT NULL REFERENCES ai_conversations(id) ON DELETE CASCADE,
            role            TEXT NOT NULL,
            content         TEXT NOT NULL,
            references_json TEXT,
            created_at      TEXT NOT NULL DEFAULT (datetime('now', 'localtime'))
        );

        -- 索引
        CREATE INDEX IF NOT EXISTS idx_ai_conv_updated ON ai_conversations(updated_at DESC);
        CREATE INDEX IF NOT EXISTS idx_ai_msg_conv ON ai_messages(conversation_id, created_at);

        -- 默认 Ollama 本地模型
        INSERT INTO ai_models (name, provider, api_url, api_key, model_id, is_default)
        VALUES ('Ollama Llama3', 'ollama', 'http://localhost:11434', NULL, 'llama3', 1);
        ",
    )?;

    set_version(conn, 4)?;
    Ok(())
}

/// v4 -> v5: 性能优化索引 + 字数统计触发器
fn migrate_v4_to_v5(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v4 -> v5");

    conn.execute_batch(
        "
        -- 文档标题索引（加速搜索）
        CREATE INDEX IF NOT EXISTS idx_notes_title ON notes(title) WHERE is_deleted = 0;

        -- 文档创建时间索引
        CREATE INDEX IF NOT EXISTS idx_notes_created ON notes(created_at DESC) WHERE is_deleted = 0;

        -- 字数统计触发器：插入时自动计算
        CREATE TRIGGER IF NOT EXISTS notes_word_count_insert AFTER INSERT ON notes BEGIN
            UPDATE notes SET word_count = LENGTH(REPLACE(new.content, ' ', ''))
            WHERE id = new.id;
        END;

        -- 字数统计触发器：更新时自动计算
        CREATE TRIGGER IF NOT EXISTS notes_word_count_update AFTER UPDATE OF content ON notes BEGIN
            UPDATE notes SET word_count = LENGTH(REPLACE(new.content, ' ', ''))
            WHERE id = new.id;
        END;

        -- 优化现有数据字数
        UPDATE notes SET word_count = LENGTH(REPLACE(content, ' ', ''))
        WHERE word_count = 0 AND LENGTH(content) > 0;

        -- ANALYZE 更新统计信息
        ANALYZE;
        ",
    )?;

    set_version(conn, 5)?;
    Ok(())
}

/// v5 -> v6: 修复 FTS5 触发器级联导致的索引损坏
///
/// 问题根因：notes_fts_update 监听 AFTER UPDATE ON notes（全列），
/// 当 word_count 触发器更新 word_count 列时，也会触发 FTS 更新，
/// 导致 FTS 索引被反复 DELETE+INSERT，最终损坏 → "database disk image is malformed"
///
/// 修复：将 FTS 更新触发器限定为 AFTER UPDATE OF title, content
fn migrate_v5_to_v6(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v5 -> v6 (修复 FTS 触发器级联)");

    conn.execute_batch(
        "
        -- 1. 删除有问题的 FTS 更新触发器（监听全列）
        DROP TRIGGER IF EXISTS notes_fts_update;

        -- 2. 重建：只在 title 或 content 变更时触发
        CREATE TRIGGER IF NOT EXISTS notes_fts_update AFTER UPDATE OF title, content ON notes BEGIN
            INSERT INTO notes_fts(notes_fts, rowid, title, content) VALUES('delete', old.id, old.title, old.content);
            INSERT INTO notes_fts(rowid, title, content) VALUES (new.id, new.title, new.content);
        END;

        -- 3. 重建 FTS 索引，清除可能已损坏的数据
        INSERT INTO notes_fts(notes_fts) VALUES('rebuild');
        ",
    )?;

    set_version(conn, 6)?;
    Ok(())
}

/// v6 -> v7: 文档模板表
fn migrate_v6_to_v7(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v6 -> v7 (文档模板)");

    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS note_templates (
            id          INTEGER PRIMARY KEY AUTOINCREMENT,
            name        TEXT NOT NULL,
            description TEXT NOT NULL DEFAULT '',
            content     TEXT NOT NULL DEFAULT '',
            created_at  TEXT NOT NULL DEFAULT (datetime('now', 'localtime'))
        );

        -- 预置常用模板
        INSERT INTO note_templates (name, description, content) VALUES
        ('会议记录', '记录会议要点、决策和待办事项', '<h2>会议信息</h2><p><strong>日期：</strong></p><p><strong>参与人：</strong></p><p><strong>主题：</strong></p><h2>议题与讨论</h2><ol><li><p></p></li></ol><h2>决策事项</h2><ul><li><p></p></li></ul><h2>待办事项</h2><ul data-type=\"taskList\"><li data-type=\"taskItem\" data-checked=\"false\"><label><input type=\"checkbox\"><span></span></label><div><p></p></div></li></ul>'),
        ('读书文档', '记录书籍要点、摘抄和感想', '<h2>书籍信息</h2><p><strong>书名：</strong></p><p><strong>作者：</strong></p><p><strong>阅读日期：</strong></p><h2>核心观点</h2><ol><li><p></p></li></ol><h2>精彩摘录</h2><blockquote><p></p></blockquote><h2>我的思考</h2><p></p>'),
        ('周报', '总结本周工作和下周计划', '<h2>本周完成</h2><ul data-type=\"taskList\"><li data-type=\"taskItem\" data-checked=\"true\"><label><input type=\"checkbox\"><span></span></label><div><p></p></div></li></ul><h2>进行中</h2><ul data-type=\"taskList\"><li data-type=\"taskItem\" data-checked=\"false\"><label><input type=\"checkbox\"><span></span></label><div><p></p></div></li></ul><h2>下周计划</h2><ol><li><p></p></li></ol><h2>问题与风险</h2><p></p>'),
        ('项目文档', '记录项目背景、方案和进展', '<h2>项目概述</h2><p></p><h2>背景与目标</h2><p></p><h2>技术方案</h2><p></p><h2>里程碑</h2><ul data-type=\"taskList\"><li data-type=\"taskItem\" data-checked=\"false\"><label><input type=\"checkbox\"><span></span></label><div><p></p></div></li></ul><h2>参考资料</h2><ul><li><p></p></li></ul>');
        ",
    )?;

    set_version(conn, 7)?;
    Ok(())
}

/// v7 -> v8: notes 表加 pdf_path 字段，用于关联导入的 PDF 原文件
fn migrate_v7_to_v8(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v7 -> v8 (notes.pdf_path)");

    conn.execute_batch(
        "
        -- 存相对路径 pdfs/<note_id>.pdf，拼 app_data_dir 得到绝对路径
        ALTER TABLE notes ADD COLUMN pdf_path TEXT;
        ",
    )?;

    set_version(conn, 8)?;
    Ok(())
}

/// 列出表的所有列名（用 PRAGMA table_info）
fn list_columns(conn: &Connection, table: &str) -> Result<Vec<String>, AppError> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({})", table))?;
    let names = stmt
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(names)
}

/// v8 -> v9: 把 pdf_path 升级为通用源文件路径
///
/// - 新增 source_file_type 列，区分 pdf/docx/doc 等
/// - pdf_path 列重命名为 source_file_path（SQLite 3.25+ 支持 RENAME COLUMN）
/// - 旧 pdf_path 不为空的行回填 source_file_type='pdf'
fn migrate_v8_to_v9(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v8 -> v9 (pdf_path → source_file_path + source_file_type)");

    conn.execute_batch(
        "
        ALTER TABLE notes ADD COLUMN source_file_type TEXT;
        ALTER TABLE notes RENAME COLUMN pdf_path TO source_file_path;
        UPDATE notes SET source_file_type = 'pdf' WHERE source_file_path IS NOT NULL;
        ",
    )?;

    set_version(conn, 9)?;
    Ok(())
}

/// v9 -> v10: 自愈迁移
///
/// 修复 v9 在某些环境下未完整执行的问题（user_version 已推到 9 但列没补齐）。
/// 通过 PRAGMA table_info 探测当前列状态，缺啥补啥，幂等可重跑。
///
/// 目标终态：notes 表必有 source_file_path 与 source_file_type 两列。
fn migrate_v9_to_v10(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v9 -> v10 (自愈 source_file_path / source_file_type)");

    let cols = list_columns(conn, "notes")?;
    let has_path = cols.iter().any(|c| c == "source_file_path");
    let has_type = cols.iter().any(|c| c == "source_file_type");
    let has_pdf = cols.iter().any(|c| c == "pdf_path");

    // 处理 source_file_path
    if !has_path {
        if has_pdf {
            log::info!("[v10 自愈] RENAME COLUMN pdf_path -> source_file_path");
            conn.execute_batch("ALTER TABLE notes RENAME COLUMN pdf_path TO source_file_path;")?;
        } else {
            log::info!("[v10 自愈] ADD COLUMN source_file_path");
            conn.execute_batch("ALTER TABLE notes ADD COLUMN source_file_path TEXT;")?;
        }
    } else if has_pdf {
        // 极端情况：两列都存在，把 pdf_path 残留数据合并过去
        log::info!("[v10 自愈] 合并残留 pdf_path 数据到 source_file_path");
        conn.execute_batch(
            "UPDATE notes SET source_file_path = pdf_path
             WHERE source_file_path IS NULL AND pdf_path IS NOT NULL;",
        )?;
        // 不 DROP COLUMN pdf_path，避免触发 FTS 触发器引用问题；不影响功能
    }

    // 处理 source_file_type
    if !has_type {
        log::info!("[v10 自愈] ADD COLUMN source_file_type");
        conn.execute_batch("ALTER TABLE notes ADD COLUMN source_file_type TEXT;")?;
    }

    // 回填类型（只填还没值的行）
    conn.execute_batch(
        "UPDATE notes SET source_file_type = 'pdf'
         WHERE source_file_path IS NOT NULL AND source_file_type IS NULL;",
    )?;

    set_version(conn, 10)?;
    Ok(())
}

/// v10 -> v11: 新增同步历史表（sync_history）
fn migrate_v10_to_v11(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v10 -> v11（同步历史表）");

    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS sync_history (
            id           INTEGER PRIMARY KEY AUTOINCREMENT,
            direction    TEXT NOT NULL,      -- 'export' / 'import' / 'push' / 'pull'
            started_at   TEXT NOT NULL,
            finished_at  TEXT,
            success      INTEGER NOT NULL DEFAULT 0,
            error        TEXT,
            stats_json   TEXT NOT NULL DEFAULT '{}'
        );

        CREATE INDEX IF NOT EXISTS idx_sync_history_started ON sync_history(started_at DESC);
        ",
    )?;

    set_version(conn, 11)?;
    Ok(())
}

/// v11 -> v12: 新增待办任务表 + 任务关联表
fn migrate_v11_to_v12(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v11 -> v12（待办任务）");

    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS tasks (
            id           INTEGER PRIMARY KEY AUTOINCREMENT,
            title        TEXT NOT NULL,
            description  TEXT,
            priority     INTEGER NOT NULL DEFAULT 1,  -- 0=urgent / 1=normal / 2=low
            important    INTEGER NOT NULL DEFAULT 0,  -- 0/1 艾森豪威尔重要性维度
            status       INTEGER NOT NULL DEFAULT 0,  -- 0=todo / 1=done
            due_date     TEXT,                        -- 'YYYY-MM-DD'，NULL 表示无截止
            completed_at TEXT,                        -- 完成时间（ISO）
            created_at   TEXT NOT NULL DEFAULT (datetime('now','localtime')),
            updated_at   TEXT NOT NULL DEFAULT (datetime('now','localtime'))
        );
        CREATE INDEX IF NOT EXISTS idx_tasks_status    ON tasks(status);
        CREATE INDEX IF NOT EXISTS idx_tasks_due_date  ON tasks(due_date);
        CREATE INDEX IF NOT EXISTS idx_tasks_priority  ON tasks(priority);

        -- 任务关联（多态）：一个任务可以挂多个文档 / 路径 / URL
        CREATE TABLE IF NOT EXISTS task_links (
            id         INTEGER PRIMARY KEY AUTOINCREMENT,
            task_id    INTEGER NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
            kind       TEXT NOT NULL,          -- 'note' / 'path' / 'url'
            target     TEXT NOT NULL,          -- note_id 字符串 / 绝对路径 / URL
            label      TEXT,                   -- 展示文案（如文档标题）
            created_at TEXT NOT NULL DEFAULT (datetime('now','localtime'))
        );
        CREATE INDEX IF NOT EXISTS idx_task_links_task ON task_links(task_id);
        ",
    )?;

    set_version(conn, 12)?;
    Ok(())
}

/// v12 -> v13: 为 HTML → Markdown 迁移做准备
///
/// 思路：文档存储最终要切到 Markdown，但现存 content 全是 HTML。
/// 本次迁移只做**一次性备份**，不动任何代码逻辑：
///   1. notes 表新增 content_html 字段（幂等）
///   2. 把现有 content（HTML）整段拷贝到 content_html 做兜底
///
/// 后续阶段：
///   · 阶段 2：接入 tiptap-markdown，编辑器切 MD I/O
///   · 阶段 3：批量把 content_html → Markdown 写回 content
///   · 阶段 4：清理 strip_html 等遗留逻辑
///
/// 即便后续翻车，content_html 始终保留原始 HTML，可以随时回滚。
fn migrate_v12_to_v13(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v12 -> v13 (notes 新增 content_html 备份字段)");

    let cols = list_columns(conn, "notes")?;
    if !cols.iter().any(|c| c == "content_html") {
        conn.execute_batch("ALTER TABLE notes ADD COLUMN content_html TEXT;")?;
    }

    // 幂等回填：仅对尚未备份的行执行
    conn.execute_batch(
        "UPDATE notes
            SET content_html = content
          WHERE content_html IS NULL AND content IS NOT NULL;",
    )?;

    set_version(conn, 13)?;
    Ok(())
}

/// v13 -> v14: 批量把 notes.content 从 HTML 转成 Markdown
///
/// 配合前端 Tiptap 切换到 Markdown I/O 模式，数据库内容格式也从 HTML 切到 MD。
/// 依赖 v13 已经把原 HTML 备份到 content_html，本步骤可随时回滚。
///
/// 回滚 SQL（仅开发者手动执行）：
///   UPDATE notes SET content = content_html WHERE content_html IS NOT NULL;
fn migrate_v13_to_v14(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v13 -> v14 (notes.content HTML → Markdown)");

    // 1) 取出所有待转换的文档（content 非空且未被清空的）
    let mut stmt =
        conn.prepare("SELECT id, content FROM notes WHERE content IS NOT NULL AND content != ''")?;
    let rows: Vec<(i64, String)> = stmt
        .query_map([], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })?
        .filter_map(|r| r.ok())
        .collect();
    drop(stmt);

    log::info!("[v14] 准备转换 {} 条文档", rows.len());

    // 2) 一次事务内批量更新
    let tx = conn.unchecked_transaction()?;
    for (id, html) in &rows {
        let md = crate::services::markdown::html_to_markdown(html);
        tx.execute(
            "UPDATE notes SET content = ?1 WHERE id = ?2",
            rusqlite::params![md, id],
        )?;
    }
    tx.commit()?;

    log::info!("[v14] 转换完成");
    set_version(conn, 14)?;
    Ok(())
}

/// v14 -> v15: 待办任务增加定时提醒字段
///
/// due_date 字段保留原名，但字符串格式从仅 'YYYY-MM-DD' 扩展为可选带时分
/// ('YYYY-MM-DD HH:MM:SS')。旧数据不迁移，继续视作全天截止。
///
/// 新增两列：
///   · remind_before_minutes：提前 N 分钟提醒，NULL = 不提醒
///   · reminded_at：上次触发提醒的时刻（ISO），用于去重
fn migrate_v14_to_v15(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v14 -> v15 (tasks 定时提醒字段)");

    let cols = list_columns(conn, "tasks")?;
    if !cols.iter().any(|c| c == "remind_before_minutes") {
        conn.execute_batch("ALTER TABLE tasks ADD COLUMN remind_before_minutes INTEGER;")?;
    }
    if !cols.iter().any(|c| c == "reminded_at") {
        conn.execute_batch("ALTER TABLE tasks ADD COLUMN reminded_at TEXT;")?;
    }

    set_version(conn, 15)?;
    Ok(())
}

/// v15 -> v16: 补 note_links.source_id 索引
///
/// 原先只建了 idx_note_links_target（反向链接查询走这条），
/// 但保存文档时 `DELETE FROM note_links WHERE source_id = ?1` 没有 source_id 单列索引可用。
/// 文档数量大时该 DELETE 会退化为全表扫描，导致保存明显变慢。
fn migrate_v15_to_v16(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v15 -> v16 (补 note_links.source_id 索引)");

    conn.execute_batch(
        "CREATE INDEX IF NOT EXISTS idx_note_links_source ON note_links(source_id);",
    )?;

    set_version(conn, 16)?;
    Ok(())
}

/// v16 -> v17: notes 新增 title_normalized 列 + 索引，解除 wiki 链接匹配的全表扫
///
/// 背景：`find_note_id_by_title_loose` 是 [[wiki-link]] 编辑器自动补全、保存时链接同步
/// 的热路径。老实现 `SELECT id, title FROM notes WHERE is_deleted = 0` 全表拉回来，
/// 再在 Rust 侧对每行 title 做 `normalize_title`（去转义 + 空白折叠 + lowercase）再比较。
/// 10k 文档时每次调用要几十毫秒，打字时卡顿肉眼可见。
///
/// 本迁移：
/// 1) ALTER TABLE 新增 title_normalized 列（幂等）
/// 2) 用 Rust 侧 `normalize_title` 批量回填（保证和运行时比较使用同一套规则）
/// 3) 建部分索引 `idx_notes_title_normalized WHERE is_deleted = 0`
///
/// 之后 `find_note_id_by_title_loose` 直接 `WHERE title_normalized = ?`，走 O(log n) 索引。
///
/// **DAO 协议**：`create_note` / `update_note` / `get_or_create_daily` 写入时必须同步
/// 维护 `title_normalized`。老数据一次性回填后不再需要运行时 fallback。
fn migrate_v16_to_v17(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v16 -> v17 (notes.title_normalized + 索引)");

    let cols = list_columns(conn, "notes")?;
    if !cols.iter().any(|c| c == "title_normalized") {
        conn.execute_batch("ALTER TABLE notes ADD COLUMN title_normalized TEXT;")?;
    }

    // 回填：仅对 title_normalized IS NULL 的行（幂等可重跑）
    let mut stmt = conn.prepare("SELECT id, title FROM notes WHERE title_normalized IS NULL")?;
    let rows: Vec<(i64, String)> = stmt
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
        .filter_map(|r| r.ok())
        .collect();
    drop(stmt);

    log::info!("[v17] 准备回填 {} 条文档的 title_normalized", rows.len());

    let tx = conn.unchecked_transaction()?;
    for (id, title) in &rows {
        let norm = crate::database::links::normalize_title(title);
        tx.execute(
            "UPDATE notes SET title_normalized = ?1 WHERE id = ?2",
            rusqlite::params![norm, id],
        )?;
    }
    tx.commit()?;

    // 部分索引：只对活跃文档建索引，更紧凑
    conn.execute_batch(
        "CREATE INDEX IF NOT EXISTS idx_notes_title_normalized
         ON notes(title_normalized) WHERE is_deleted = 0;",
    )?;

    set_version(conn, 17)?;
    Ok(())
}

/// v17 -> v18: tasks 新增循环提醒字段
///
/// 原 v15 给任务加了"提前 N 分钟提醒 + reminded_at 去重"，只能提醒一次。
/// 本迁移补上循环规则，让待办可按"每天/每周某几天/每月/每 N 天"反复提醒。
///
/// 新增列：
///   · repeat_kind        'none'/'daily'/'weekly'/'monthly'，默认 'none'
///   · repeat_interval    每 N 个单位（默认 1）
///   · repeat_weekdays    '1,2,3,4,5'（1=Mon..7=Sun），仅 weekly 有效；NULL 表示按 interval 周
///   · repeat_until       'YYYY-MM-DD'，循环终止日期；NULL 表示无上限
///   · repeat_count       总触发次数上限（含首次）；NULL 表示无上限
///   · repeat_done_count  已触发次数，默认 0
fn migrate_v17_to_v18(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v17 -> v18 (tasks 循环提醒字段)");

    let cols = list_columns(conn, "tasks")?;
    if !cols.iter().any(|c| c == "repeat_kind") {
        conn.execute_batch(
            "ALTER TABLE tasks ADD COLUMN repeat_kind TEXT NOT NULL DEFAULT 'none';",
        )?;
    }
    if !cols.iter().any(|c| c == "repeat_interval") {
        conn.execute_batch(
            "ALTER TABLE tasks ADD COLUMN repeat_interval INTEGER NOT NULL DEFAULT 1;",
        )?;
    }
    if !cols.iter().any(|c| c == "repeat_weekdays") {
        conn.execute_batch("ALTER TABLE tasks ADD COLUMN repeat_weekdays TEXT;")?;
    }
    if !cols.iter().any(|c| c == "repeat_until") {
        conn.execute_batch("ALTER TABLE tasks ADD COLUMN repeat_until TEXT;")?;
    }
    if !cols.iter().any(|c| c == "repeat_count") {
        conn.execute_batch("ALTER TABLE tasks ADD COLUMN repeat_count INTEGER;")?;
    }
    if !cols.iter().any(|c| c == "repeat_done_count") {
        conn.execute_batch(
            "ALTER TABLE tasks ADD COLUMN repeat_done_count INTEGER NOT NULL DEFAULT 0;",
        )?;
    }

    set_version(conn, 18)?;
    Ok(())
}

/// v18 -> v19: AI 提示词库（prompt_templates）+ 7 条内置模板
///
/// 背景：编辑器 AI 菜单原本硬编码了 7 个 action（续写/总结/改写/扩展/精简/译英/译中），
/// 用户没法加自己的 Prompt，也没法改内置文案。本迁移把模板迁移到 DB：
///   · is_builtin=1 + builtin_code=xxx 的行是内置，首次安装写入；
///   · 用户自定义模板 is_builtin=0；
///   · 菜单改为读 DB 列表，点击时走 `ai_write_assist` 的 `prompt:{id}` 分支。
///
/// 字段说明：
///   · output_mode: 'replace'（替换选区，默认） / 'append'（追加到选区末尾，续写场景） / 'popup'（仅展示，如总结）
///   · builtin_code: 和旧硬编码 action 保持一致，万一前端旧版本传入也能映射到 DB
///   · sort_order: 越小越靠前，内置占 10/20/30… 让用户插队有空间
fn migrate_v18_to_v19(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v18 -> v19 (prompt_templates + 内置模板)");

    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS prompt_templates (
            id            INTEGER PRIMARY KEY AUTOINCREMENT,
            title         TEXT NOT NULL,
            description   TEXT NOT NULL DEFAULT '',
            prompt        TEXT NOT NULL,
            output_mode   TEXT NOT NULL DEFAULT 'replace',
            icon          TEXT,
            is_builtin    INTEGER NOT NULL DEFAULT 0,
            builtin_code  TEXT UNIQUE,
            sort_order    INTEGER NOT NULL DEFAULT 0,
            enabled       INTEGER NOT NULL DEFAULT 1,
            created_at    TEXT NOT NULL DEFAULT (datetime('now','localtime')),
            updated_at    TEXT NOT NULL DEFAULT (datetime('now','localtime'))
        );
        CREATE INDEX IF NOT EXISTS idx_prompt_templates_sort
            ON prompt_templates(sort_order, id);
        ",
    )?;

    // 内置模板（首次插入，INSERT OR IGNORE 保证再跑不覆盖用户修改）
    //
    // 所有 prompt 用 {{selection}} / {{context}} / {{title}} 三个占位符，
    // services/prompt.rs 的 render 函数会在调用 AI 前做字符串替换。
    //
    // 短模板为主，长指令保留给用户自行 fork，避免内置"太啰嗦"。
    let builtins: &[(&str, &str, &str, &str, &str, i32)] = &[
        ("续写", "根据上下文自然地续写", "你是一个写作助手。请根据下面的上下文和已有内容，自然地续写下去。只输出续写的新内容，不要重复已有内容。使用中文。\n\n【上下文】\n{{context}}\n\n【已有内容】\n{{selection}}",
         "append", "ArrowRight", 10),
        ("总结", "提炼关键信息", "你是一个写作助手。请对以下文本进行简洁的总结概括，突出关键信息和核心观点。使用中文。\n\n【原文】\n{{selection}}",
         "popup", "FileText", 20),
        ("改写", "优化表达让文本更流畅", "你是一个写作助手。请改写以下文本，使其表达更加流畅、专业。保持原意不变。只输出改写后的内容，不要解释。使用中文。\n\n【原文】\n{{selection}}",
         "replace", "RefreshCw", 30),
        ("扩展", "补充细节和论述", "你是一个写作助手。请对以下文本进行扩展，补充更多细节、论据或例子。保持原有观点不变。使用中文。\n\n【原文】\n{{selection}}",
         "replace", "Expand", 40),
        ("精简", "去掉冗余保留核心", "你是一个写作助手。请精简以下文本，保留核心信息，去除冗余表达。只输出精简后的内容。使用中文。\n\n【原文】\n{{selection}}",
         "replace", "Shrink", 50),
        ("译英", "翻译成地道英文", "你是一个翻译助手。请将以下文本翻译成地道的英文。只输出翻译结果，不要解释。\n\n【原文】\n{{selection}}",
         "replace", "Languages", 60),
        ("译中", "翻译成准确中文", "你是一个翻译助手。请将以下文本翻译成准确、通顺的中文。只输出翻译结果，不要解释。\n\n【原文】\n{{selection}}",
         "replace", "Languages", 70),
    ];

    // builtin_code 对应旧硬编码 action
    let codes = [
        "continue",
        "summarize",
        "rewrite",
        "expand",
        "shorten",
        "translate_en",
        "translate_zh",
    ];

    for (i, (title, desc, prompt, mode, icon, sort)) in builtins.iter().enumerate() {
        conn.execute(
            "INSERT OR IGNORE INTO prompt_templates
                (title, description, prompt, output_mode, icon, is_builtin, builtin_code, sort_order)
             VALUES (?1, ?2, ?3, ?4, ?5, 1, ?6, ?7)",
            rusqlite::params![title, desc, prompt, mode, icon, codes[i], sort],
        )?;
    }

    set_version(conn, 19)?;
    Ok(())
}

/// v19 -> v20: ai_messages 加 skill_calls_json 字段
///
/// 用途：T-004 Skills 框架下，assistant 消息里可能发生一次或多次 tool_call
/// （`search_notes` / `get_note` 等）。把每次调用（name + args + result + status）
/// 序列化成 JSON 数组存到这一列，便于：
///   1. 重开对话时重绘 SkillCall 折叠卡片
///   2. 诊断问题（AI 为啥调了这个工具、返回啥）
///
/// 为什么新增独立列而不是塞进 references_json：
///   - references_json 是纯 note id 数组（给 UI 标"引用的文档"用）
///   - skill_calls_json 结构复杂（包含 args/result/status），语义完全不同
fn migrate_v19_to_v20(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v19 -> v20 (ai_messages.skill_calls_json)");

    let cols = list_columns(conn, "ai_messages")?;
    if !cols.iter().any(|c| c == "skill_calls_json") {
        conn.execute_batch("ALTER TABLE ai_messages ADD COLUMN skill_calls_json TEXT;")?;
    }

    set_version(conn, 20)?;
    Ok(())
}

/// v20 -> v21: notes 新增 is_hidden 字段（T-003 文档"隐藏"标记）
///
/// 语义是"弱隐藏"：默认视图（文档列表 / 搜索 / 反链 / 图谱 / RAG）完全看不见；
/// 但 wiki link [[...]] 点击跳转仍允许打开，保证链接不失效。
///
/// 这不是加密——数据库文件打开还是能看到内容。加密放 T-007。
///
/// 部分索引只建在"活跃文档"上（is_deleted=0），避免回收站的 hidden 条目
/// 干扰热路径查询。
fn migrate_v20_to_v21(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v20 -> v21 (notes.is_hidden)");

    let cols = list_columns(conn, "notes")?;
    if !cols.iter().any(|c| c == "is_hidden") {
        conn.execute_batch("ALTER TABLE notes ADD COLUMN is_hidden INTEGER NOT NULL DEFAULT 0;")?;
    }

    // is_hidden 出现在 WHERE 条件里很频繁（所有主路径查询都加 is_hidden=0），
    // 建部分索引帮助过滤；索引只覆盖"活跃"文档，和现有 idx_notes_pinned 的思路一致
    conn.execute_batch(
        "CREATE INDEX IF NOT EXISTS idx_notes_hidden
         ON notes(is_hidden, updated_at DESC) WHERE is_deleted = 0;",
    )?;

    set_version(conn, 21)?;
    Ok(())
}

/// v21 -> v22: notes 新增 content_hash 字段 + 索引 + 存量回填
///
/// 背景：导入 Markdown 文件夹时，原实现不做去重，同一批文件反复导入会产生重复文档。
/// 本迁移把"内容指纹"持久化到 notes.content_hash（SHA-256 十六进制串），
/// 后续扫描外部 md 时按 (title, content_hash) 做兜底匹配（source_file_path 为主判）。
///
/// DAO 协议：`create_note` / `update_note` / `update_note_content` / `get_or_create_daily`
/// 写入正文时必须同步维护 content_hash。存量文档由本迁移一次性回填。
///
/// 部分索引只覆盖活跃文档（is_deleted=0），和 idx_notes_pinned / idx_notes_hidden 的思路一致。
fn migrate_v21_to_v22(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v21 -> v22 (notes.content_hash)");

    let cols = list_columns(conn, "notes")?;
    if !cols.iter().any(|c| c == "content_hash") {
        conn.execute_batch("ALTER TABLE notes ADD COLUMN content_hash TEXT;")?;
    }

    // 回填：仅对 content_hash IS NULL 的行（幂等可重跑）
    let mut stmt = conn.prepare("SELECT id, content FROM notes WHERE content_hash IS NULL")?;
    let rows: Vec<(i64, String)> = stmt
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
        .filter_map(|r| r.ok())
        .collect();
    drop(stmt);

    log::info!("[v22] 准备回填 {} 条文档的 content_hash", rows.len());

    let tx = conn.unchecked_transaction()?;
    for (id, content) in &rows {
        let hash = crate::services::hash::sha256_hex(content);
        tx.execute(
            "UPDATE notes SET content_hash = ?1 WHERE id = ?2",
            rusqlite::params![hash, id],
        )?;
    }
    tx.commit()?;

    // 部分索引：只对活跃文档建索引
    conn.execute_batch(
        "CREATE INDEX IF NOT EXISTS idx_notes_content_hash
         ON notes(content_hash) WHERE is_deleted = 0;",
    )?;

    set_version(conn, 22)?;
    Ok(())
}

/// v22 -> v23: 文档加密基础字段（T-007 文档加密保险库）
///
/// - `notes.is_encrypted` 0/1：是否处于加密态
/// - `notes.encrypted_blob` BLOB：密文全量包（nonce ‖ ciphertext ‖ tag）
/// - vault 主密码相关写 app_config：
///   - `vault.salt`       16 字节 base64（派生 key 用的盐）
///   - `vault.verifier`   加密后的常量字符串（用于解锁时校验密码对不对，不泄露 key）
///
/// 设计取舍：
/// 1. **App 层加密**（B1 方案）：密文存在现有 notes 表的新 BLOB 列里，不换 SQLCipher
/// 2. **加密文档的 content 列保留"🔒 已加密"占位**：这样老代码读取 content 时不会看到乱码；
///    FTS5 索引到的也是这个占位，自然过滤掉加密文档的搜索命中
/// 3. 忘记主密码 = 数据丢失（T-007 决策 ④）：verifier 不是 key，靠解密校验密码
fn migrate_v22_to_v23(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v22 -> v23 (notes 加密字段 + vault 基础)");

    let cols = list_columns(conn, "notes")?;
    if !cols.iter().any(|c| c == "is_encrypted") {
        conn.execute_batch(
            "ALTER TABLE notes ADD COLUMN is_encrypted INTEGER NOT NULL DEFAULT 0;",
        )?;
    }
    if !cols.iter().any(|c| c == "encrypted_blob") {
        conn.execute_batch("ALTER TABLE notes ADD COLUMN encrypted_blob BLOB;")?;
    }

    // 部分索引，过滤/定位加密文档的常用热路径
    conn.execute_batch(
        "CREATE INDEX IF NOT EXISTS idx_notes_encrypted
         ON notes(is_encrypted) WHERE is_deleted = 0;",
    )?;

    // vault 相关配置是可选的——不预置，在首次 setup 时由代码写入

    set_version(conn, 23)?;
    Ok(())
}

/// v23 → v24: T-024 同步架构 V1
///
/// 新表 `sync_backends`：用户配置的同步后端列表（可同时挂多个）
///   - `id` 自增主键
///   - `kind`：local / webdav / s3 / git
///   - `name`：用户起的名字（如"我的坚果云"）
///   - `config_json`：backend 专属配置（路径 / endpoint / bucket / 凭据等，凭据已用 vault 加密）
///   - `enabled` / `auto_sync` / `created_at`
///
/// 新表 `sync_remote_state`：每条文档 × 每个 backend 的同步状态
///   - 唯一键 (backend_id, note_id)
///   - `last_synced_hash`：上次同步时的文档内容 SHA-256（供 diff 用）
///   - `last_synced_ts`：上次同步成功时间（last-write-wins 的依据之一）
///   - `remote_path`：在 backend 上的相对路径（如 "notes/<uuid>.md"）
///   - `tombstone`：本地已删除标记（同步后告诉远端也删，远端确认后才能从表里移除）
///
/// 设计要点：
/// 1. **不动 notes 表本身**：所有同步元数据放独立表，未启用同步的用户零成本
/// 2. **per-backend 状态独立**：用户可以同时配 LocalPath + WebDAV + S3，互不干扰
/// 3. **soft delete 走 tombstone**：硬删文档时同步表保留 tombstone 行，下次 sync 推出删除
fn migrate_v23_to_v24(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v23 -> v24 (T-024 同步 V1: sync_backends + sync_remote_state)");

    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS sync_backends (
            id           INTEGER PRIMARY KEY AUTOINCREMENT,
            kind         TEXT    NOT NULL,             -- 'local' | 'webdav' | 's3' | 'git'
            name         TEXT    NOT NULL,
            config_json  TEXT    NOT NULL DEFAULT '{}',
            enabled      INTEGER NOT NULL DEFAULT 1,
            auto_sync    INTEGER NOT NULL DEFAULT 0,
            sync_interval_min INTEGER NOT NULL DEFAULT 30,
            last_push_ts TEXT,
            last_pull_ts TEXT,
            created_at   DATETIME NOT NULL DEFAULT (datetime('now', 'localtime')),
            updated_at   DATETIME NOT NULL DEFAULT (datetime('now', 'localtime'))
        );

        CREATE TABLE IF NOT EXISTS sync_remote_state (
            id                 INTEGER PRIMARY KEY AUTOINCREMENT,
            backend_id         INTEGER NOT NULL,
            note_id            INTEGER NOT NULL,
            remote_path        TEXT    NOT NULL,
            last_synced_hash   TEXT    NOT NULL,
            last_synced_ts     TEXT    NOT NULL,
            tombstone          INTEGER NOT NULL DEFAULT 0,
            UNIQUE (backend_id, note_id),
            FOREIGN KEY (backend_id) REFERENCES sync_backends(id) ON DELETE CASCADE
        );

        CREATE INDEX IF NOT EXISTS idx_sync_remote_state_backend
            ON sync_remote_state(backend_id);
        CREATE INDEX IF NOT EXISTS idx_sync_remote_state_note
            ON sync_remote_state(note_id);
        "#,
    )?;

    set_version(conn, 24)?;
    Ok(())
}

/// v24 -> v25: AI 双向打通文档
///   1. ai_models 加 max_context（用户可在设置页填模型上下文窗口大小，
///      默认 32000，给前端动态计算附加文档的截断阈值用）
///   2. ai_conversations 加 attached_note_ids（JSON 数组字符串，挂在对话级，
///      整个对话共享一组附加文档，类比 ChatGPT 项目）
///   3. notes 加 from_ai_conversation_id（归档来源追溯，给 B 方向"AI → 文档"用）
fn migrate_v24_to_v25(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v24 -> v25");

    conn.execute_batch(
        r#"
        ALTER TABLE ai_models
            ADD COLUMN max_context INTEGER NOT NULL DEFAULT 32000;

        ALTER TABLE ai_conversations
            ADD COLUMN attached_note_ids TEXT NOT NULL DEFAULT '[]';

        ALTER TABLE notes
            ADD COLUMN from_ai_conversation_id INTEGER REFERENCES ai_conversations(id) ON DELETE SET NULL;

        CREATE INDEX IF NOT EXISTS idx_notes_from_ai_conv
            ON notes(from_ai_conversation_id)
            WHERE from_ai_conversation_id IS NOT NULL;
        "#,
    )?;

    set_version(conn, 25)?;
    Ok(())
}

/// v25 -> v26: 文档伴生 AI 对话
///
/// `companion_conversation_id` 给"在编辑器右侧抽屉里问 AI"功能用：
/// 每篇文档懒创建一个独立 AI 对话，下次打开同文档自动复用对话历史。
/// 删除文档时如果对话还在，对话不会被强制删（用户可能想保留聊天记录），
/// 这里 ON DELETE SET NULL 让对话自由存在。
fn migrate_v25_to_v26(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v25 -> v26");
    conn.execute_batch(
        r#"
        ALTER TABLE notes
            ADD COLUMN companion_conversation_id INTEGER
            REFERENCES ai_conversations(id) ON DELETE SET NULL;

        CREATE INDEX IF NOT EXISTS idx_notes_companion_conv
            ON notes(companion_conversation_id)
            WHERE companion_conversation_id IS NOT NULL;
        "#,
    )?;
    set_version(conn, 26)?;
    Ok(())
}

/// v26 -> v27: tasks 表加 source_batch_id（AI 批量导入用，支持一键撤销整批）
///
/// 当用户用「AI 智能规划」一次生成 N 条待办时，所有同批次任务共享一个 batch_id，
/// 后续可以按 batch_id 批量删除/撤销，避免用户手动一条条清理。
/// 老数据 source_batch_id 为 NULL，自然不参与批次操作。
fn migrate_v26_to_v27(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v26 -> v27 (tasks 新增 source_batch_id)");

    let cols = list_columns(conn, "tasks")?;
    if !cols.iter().any(|c| c == "source_batch_id") {
        conn.execute_batch("ALTER TABLE tasks ADD COLUMN source_batch_id TEXT;")?;
    }

    conn.execute_batch(
        "CREATE INDEX IF NOT EXISTS idx_tasks_source_batch
            ON tasks(source_batch_id)
            WHERE source_batch_id IS NOT NULL;",
    )?;

    set_version(conn, 27)?;
    Ok(())
}

/// v27 -> v28: 外部 .md 双向同步基础设施
///
/// 1. 新表 `note_url_mapping`：记录文档里每张图的"内部 URL ↔ 原始 URL"映射
///    - 打开 .md 时：原始链接（./images/foo.png 或 https://...）→ 内部 asset.localhost URL
///      在收集替换的同时把这一对落库；
///    - 写回 .md 时：扫文档 content 的所有 URL，命中映射就反查替换回原始 URL
///      → 原文件链接保持原样，不污染用户的图床/相对路径写法。
///    - 用户在编辑器里新插的图（不在映射表）按"复制到 <basename>.assets/"策略处理。
///    UNIQUE (note_id, internal_url) 保证同一张图不会被反复写多条。
///
/// 2. notes 表新增 `last_writeback_mtime`：上次成功写回原 .md 时该文件的 mtime（秒级时间戳）。
///    每次写回前比对：若磁盘当前 mtime ≠ 此值，说明外部编辑器（VSCode 等）改过文件，
///    弹冲突 Modal 让用户选「覆盖外部 / 保留外部 / 取消」。
fn migrate_v27_to_v28(conn: &Connection) -> Result<(), AppError> {
    log::info!(
        "数据库迁移: v27 -> v28 (外部 .md 双向同步: note_url_mapping + last_writeback_mtime)"
    );

    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS note_url_mapping (
            id            INTEGER PRIMARY KEY AUTOINCREMENT,
            note_id       INTEGER NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
            internal_url  TEXT    NOT NULL,
            original_url  TEXT    NOT NULL,
            created_at    TEXT    NOT NULL DEFAULT (datetime('now', 'localtime')),
            UNIQUE (note_id, internal_url)
        );

        CREATE INDEX IF NOT EXISTS idx_url_mapping_note ON note_url_mapping(note_id);
        ",
    )?;

    let cols = list_columns(conn, "notes")?;
    if !cols.iter().any(|c| c == "last_writeback_mtime") {
        conn.execute_batch("ALTER TABLE notes ADD COLUMN last_writeback_mtime INTEGER;")?;
    }

    set_version(conn, 28)?;
    Ok(())
}

/// v28 -> v29: 把文档 content 里的素材绝对路径替换成相对协议 `kb-asset://`
///
/// 历史背景：旧版前端用 `convertFileSrc(absolute)` 直接把 `http://asset.localhost/<URL编码的绝对路径>`
/// 写进文档 content。这导致一旦用户改变数据目录（指针文件 / KB_DATA_DIR），
/// 文档里 src 仍指向旧位置，文件读不到 → 全裂图。
///
/// 治本方案：content 里只存 `kb-asset://<相对 data_dir 的 POSIX 路径>`，
/// 渲染时由前端 MutationObserver 实时拼当前 data_dir 解析。
///
/// 本迁移 = 一次性数据清洗：
/// 1. 正则扫每条文档 content，匹配 `http://asset.localhost/<encoded>` 与 `asset://localhost/<encoded>`
/// 2. URL-decode 拿到原始绝对路径
/// 3. 用 `services::asset_path::abs_to_rel` 把绝对路径转相对（支持 fallback 找已知子目录段，
///    解决"绝对路径来自旧机器/旧 data_dir、当前 data_dir 不是其前缀"的场景）
/// 4. 替换为 `kb-asset://<rel>` 写回
///
/// 失败兜底：路径既不在 data_dir 下也找不到已知段名时保留原样（极少见，迁移日志会告警）。
/// 跑完后 content 里出现的 `http://asset.localhost/...` 全部应为 0；遗留的视为外链。
fn migrate_v28_to_v29(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v28 -> v29 (文档 content 绝对资产路径 → kb-asset://)");

    use regex::Regex;

    // 匹配两种 asset 协议前缀，捕获后面的 URL 编码部分（直到引号/空格/<>/换行/反引号）
    let re = Regex::new(
        r#"(?P<scheme>(?:http://asset\.localhost/|asset://localhost/))(?P<path>[^"'\s<>`]+)"#,
    )
    .expect("正则字面量恒定，编译失败属于代码 BUG");

    let mut stmt =
        conn.prepare("SELECT id, content FROM notes WHERE content IS NOT NULL AND content != ''")?;
    let rows: Vec<(i64, String)> = stmt
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
        .filter_map(|r| r.ok())
        .collect();
    drop(stmt);

    log::info!("[v29] 扫描 {} 条文档里的 asset URL", rows.len());

    // 临时拿一个 dummy data_dir：abs_to_rel 在 fallback 路径里只用 known segments 切，
    // 不实际依赖 data_dir。准确 strip_prefix 走不通时 fallback 即可。
    let dummy_data_dir = std::path::Path::new("");

    let mut replaced_notes = 0usize;
    let mut replaced_urls = 0usize;
    let mut unresolved = 0usize;

    let tx = conn.unchecked_transaction()?;
    for (id, content) in &rows {
        let mut changed_in_this_note = false;
        let new_content = re.replace_all(content, |caps: &regex::Captures<'_>| -> String {
            let encoded = caps.name("path").map(|m| m.as_str()).unwrap_or("");
            let decoded = match urlencoding::decode(encoded) {
                Ok(s) => s.into_owned(),
                Err(_) => return caps.get(0).map(|m| m.as_str()).unwrap_or("").to_string(),
            };
            let abs = std::path::Path::new(&decoded);
            match crate::services::asset_path::abs_to_rel(abs, dummy_data_dir) {
                Some(rel) => {
                    replaced_urls += 1;
                    changed_in_this_note = true;
                    format!("kb-asset://{}", rel)
                }
                None => {
                    unresolved += 1;
                    log::warn!(
                        "[v29] 文档 {} 中 asset 路径无法解析为相对路径，保留原样: {}",
                        id,
                        decoded
                    );
                    caps.get(0).map(|m| m.as_str()).unwrap_or("").to_string()
                }
            }
        });

        if changed_in_this_note {
            tx.execute(
                "UPDATE notes SET content = ?1 WHERE id = ?2",
                rusqlite::params![new_content.as_ref(), id],
            )?;
            replaced_notes += 1;
        }
    }
    tx.commit()?;

    log::info!(
        "[v29] 迁移完成：触达 {} 条文档，替换 {} 个 asset URL，{} 个无法解析（已保留）",
        replaced_notes,
        replaced_urls,
        unresolved
    );

    set_version(conn, 29)?;
    Ok(())
}

/// v29 → v30: 待办任务一级分类
///
/// 新表 `task_categories`：用户自定义分类（彩色圆点 + 名称 + 排序）
/// `tasks.category_id`：外键，NULL = 未分类（虚拟分类）
///
/// 设计：
/// - `ON DELETE SET NULL`：删分类时任务回落到未分类，不级联删任务
/// - 不预置种子数据，让用户首次进设置页自己建（避免清理负担）
fn migrate_v29_to_v30(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v29 -> v30 (待办分类: task_categories + tasks.category_id)");

    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS task_categories (
            id         INTEGER PRIMARY KEY AUTOINCREMENT,
            name       TEXT NOT NULL UNIQUE,
            color      TEXT NOT NULL DEFAULT '#1677ff',
            icon       TEXT,
            sort_order INTEGER NOT NULL DEFAULT 0,
            created_at TEXT NOT NULL DEFAULT (datetime('now','localtime'))
        );
        ",
    )?;

    let cols = list_columns(conn, "tasks")?;
    if !cols.iter().any(|c| c == "category_id") {
        conn.execute_batch(
            "ALTER TABLE tasks ADD COLUMN category_id INTEGER
                REFERENCES task_categories(id) ON DELETE SET NULL;",
        )?;
    }
    conn.execute_batch(
        "CREATE INDEX IF NOT EXISTS idx_tasks_category
            ON tasks(category_id) WHERE category_id IS NOT NULL;",
    )?;

    set_version(conn, 30)?;
    Ok(())
}

/// v30 -> v31: notes 加 sort_order 字段（文档自定义排序）
///
/// 设计：
/// - INTEGER NOT NULL DEFAULT 0；越小越靠前；同 folder 内按 1000 间隔留空隙
///   留给未来插队（同 folders.sort_order 一致的模式）
/// - 初始化：每个 folder_id 分组内按 (updated_at DESC, id ASC) 给序号 *1000
///   未分类（folder_id IS NULL）的文档按 -1 单独分组
/// - 索引 idx_notes_folder_sort 覆盖 (folder_id, sort_order)，is_deleted=0
///   的部分索引，与 idx_notes_folder / idx_notes_pinned 思路一致
fn migrate_v30_to_v31(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v30 -> v31 (notes.sort_order 自定义排序)");

    let cols = list_columns(conn, "notes")?;
    if !cols.iter().any(|c| c == "sort_order") {
        conn.execute_batch("ALTER TABLE notes ADD COLUMN sort_order INTEGER NOT NULL DEFAULT 0;")?;
    }

    // 初始化已有数据：同一 folder 内按修改时间倒序分配 0/1000/2000...
    // ROW_NUMBER 在 SQLite 3.25+ 提供，rusqlite bundled 自带的版本远高于此
    conn.execute_batch(
        "
        WITH ranked AS (
            SELECT id,
                   (ROW_NUMBER() OVER (
                        PARTITION BY COALESCE(folder_id, -1)
                        ORDER BY updated_at DESC, id ASC
                   ) - 1) * 1000 AS new_order
            FROM notes
            WHERE is_deleted = 0
        )
        UPDATE notes
        SET sort_order = (SELECT new_order FROM ranked WHERE ranked.id = notes.id)
        WHERE id IN (SELECT id FROM ranked);
        ",
    )?;

    conn.execute_batch(
        "CREATE INDEX IF NOT EXISTS idx_notes_folder_sort
            ON notes(folder_id, sort_order) WHERE is_deleted = 0;",
    )?;

    set_version(conn, 31)?;
    Ok(())
}

/// v31 -> v32: tasks 加 parent_task_id（子任务支持）
///
/// 设计：
/// - parent_task_id NULL → 主任务（出现在主列表）
/// - parent_task_id 非 NULL → 子任务（在主任务详情下显示）
/// - ON DELETE CASCADE：删主任务自动删所有子任务，避免孤儿
/// - 部分索引只覆盖子任务（非 NULL），节省空间
///
/// 不限制嵌套层级（DB 层允许多层），但前端 UI 默认只展示 1 层 —— 与
/// Microsoft To Do / Things 一致的"步骤"模型，足够个人使用。
fn migrate_v31_to_v32(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v31 -> v32 (tasks.parent_task_id 子任务)");

    let cols = list_columns(conn, "tasks")?;
    if !cols.iter().any(|c| c == "parent_task_id") {
        conn.execute_batch(
            "ALTER TABLE tasks ADD COLUMN parent_task_id INTEGER
                REFERENCES tasks(id) ON DELETE CASCADE;",
        )?;
    }

    conn.execute_batch(
        "CREATE INDEX IF NOT EXISTS idx_tasks_parent
            ON tasks(parent_task_id) WHERE parent_task_id IS NOT NULL;",
    )?;

    set_version(conn, 32)?;
    Ok(())
}

/// v32 -> v33: 外部 MCP server 注册表（M5-2）
///
/// 让用户可以在主应用里加任意 MCP server（GitHub / Filesystem / 高德地图…），
/// 自家 AI 对话页通过 services::mcp_client::McpClientManager 统一调用。
///
/// 字段说明：
/// - transport: 目前只支持 "stdio"（streamable-http 留给后续）
/// - command: 可执行文件路径或命令名（如 "npx" / 绝对路径）
/// - args: JSON array of strings，命令行参数
/// - env: JSON object，环境变量（OAuth token 等敏感配置走这里）
/// - enabled: 0/1，禁用时不会被 spawn
fn migrate_v32_to_v33(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v32 -> v33 (mcp_servers 外部 MCP 注册表)");

    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS mcp_servers (
            id          INTEGER PRIMARY KEY AUTOINCREMENT,
            name        TEXT NOT NULL UNIQUE,
            transport   TEXT NOT NULL DEFAULT 'stdio',
            command     TEXT NOT NULL,
            args        TEXT NOT NULL DEFAULT '[]',
            env         TEXT NOT NULL DEFAULT '{}',
            enabled     INTEGER NOT NULL DEFAULT 1,
            created_at  TEXT NOT NULL DEFAULT (datetime('now', 'localtime')),
            updated_at  TEXT NOT NULL DEFAULT (datetime('now', 'localtime'))
        );
        CREATE INDEX IF NOT EXISTS idx_mcp_servers_enabled ON mcp_servers(enabled);",
    )?;

    set_version(conn, 33)?;
    Ok(())
}

/// v33 -> v34: 闪卡 + FSRS 复习
///
/// `cards` 存卡片正反面 + FSRS 调度状态（下次到期/稳定度/难度等）。
/// `card_review_logs` 每次复习写一条历史，可用于参数优化（FSRS optimizer）和统计图表。
///
/// SRS 算法（FSRS）跑在前端 ts-fsrs，后端只负责持久化。前端复习时算出
/// 新的 (due/stability/difficulty/...) 一起传回 review_card 命令更新。
fn migrate_v33_to_v34(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v33 -> v34 (闪卡 + FSRS 复习)");

    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS cards (
            id              INTEGER PRIMARY KEY AUTOINCREMENT,
            note_id         INTEGER REFERENCES notes(id) ON DELETE SET NULL,
            front           TEXT NOT NULL,
            back            TEXT NOT NULL,
            deck            TEXT NOT NULL DEFAULT 'default',

            -- FSRS 调度状态（默认值对应『新卡』）
            due             TEXT NOT NULL DEFAULT (datetime('now', 'localtime')),
            stability       REAL NOT NULL DEFAULT 0,
            difficulty      REAL NOT NULL DEFAULT 0,
            elapsed_days    INTEGER NOT NULL DEFAULT 0,
            scheduled_days  INTEGER NOT NULL DEFAULT 0,
            reps            INTEGER NOT NULL DEFAULT 0,
            lapses          INTEGER NOT NULL DEFAULT 0,
            -- FSRS state: 0=New, 1=Learning, 2=Review, 3=Relearning
            state           INTEGER NOT NULL DEFAULT 0,
            last_review     TEXT,

            -- 软删除（与 notes 一致的回收站语义）
            is_deleted      INTEGER NOT NULL DEFAULT 0,

            created_at      TEXT NOT NULL DEFAULT (datetime('now', 'localtime')),
            updated_at      TEXT NOT NULL DEFAULT (datetime('now', 'localtime'))
        );

        CREATE INDEX IF NOT EXISTS idx_cards_due ON cards(due) WHERE is_deleted = 0;
        CREATE INDEX IF NOT EXISTS idx_cards_deck ON cards(deck) WHERE is_deleted = 0;
        CREATE INDEX IF NOT EXISTS idx_cards_note ON cards(note_id) WHERE is_deleted = 0;

        CREATE TABLE IF NOT EXISTS card_review_logs (
            id                  INTEGER PRIMARY KEY AUTOINCREMENT,
            card_id             INTEGER NOT NULL REFERENCES cards(id) ON DELETE CASCADE,
            -- 用户评分: 1=Again, 2=Hard, 3=Good, 4=Easy（与 ts-fsrs Rating 枚举一致）
            rating              INTEGER NOT NULL,
            state               INTEGER NOT NULL,
            due                 TEXT NOT NULL,
            stability           REAL NOT NULL,
            difficulty          REAL NOT NULL,
            elapsed_days        INTEGER NOT NULL,
            last_elapsed_days   INTEGER NOT NULL DEFAULT 0,
            scheduled_days      INTEGER NOT NULL,
            review              TEXT NOT NULL DEFAULT (datetime('now', 'localtime'))
        );

        CREATE INDEX IF NOT EXISTS idx_card_logs_card ON card_review_logs(card_id);
        CREATE INDEX IF NOT EXISTS idx_card_logs_review ON card_review_logs(review);
        ",
    )?;

    set_version(conn, 34)?;
    Ok(())
}

/// v34 -> v35: Obsidian 风格插件管理 MVP
///
/// 只落地插件元数据、启用状态、权限授权与插件设置持久化。
/// 第三方 JS 插件执行留给后续沙箱阶段，本迁移不引入代码执行能力。
fn migrate_v34_to_v35(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v34 -> v35 (插件系统 MVP)");

    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS plugins (
            id              TEXT PRIMARY KEY,
            name            TEXT NOT NULL,
            version         TEXT NOT NULL,
            description     TEXT,
            author          TEXT,
            path            TEXT NOT NULL,
            main            TEXT NOT NULL,
            styles          TEXT,
            min_app_version TEXT,
            manifest_json   TEXT NOT NULL,
            enabled         INTEGER NOT NULL DEFAULT 0,
            status          TEXT NOT NULL DEFAULT 'installed',
            installed_at    TEXT NOT NULL DEFAULT (datetime('now', 'localtime')),
            updated_at      TEXT NOT NULL DEFAULT (datetime('now', 'localtime'))
        );

        CREATE INDEX IF NOT EXISTS idx_plugins_enabled ON plugins(enabled);

        CREATE TABLE IF NOT EXISTS plugin_permissions (
            plugin_id   TEXT NOT NULL REFERENCES plugins(id) ON DELETE CASCADE,
            permission  TEXT NOT NULL,
            granted     INTEGER NOT NULL DEFAULT 0,
            created_at  TEXT NOT NULL DEFAULT (datetime('now', 'localtime')),
            updated_at  TEXT NOT NULL DEFAULT (datetime('now', 'localtime')),
            PRIMARY KEY (plugin_id, permission)
        );

        CREATE TABLE IF NOT EXISTS plugin_settings (
            plugin_id   TEXT NOT NULL REFERENCES plugins(id) ON DELETE CASCADE,
            key         TEXT NOT NULL,
            value       TEXT NOT NULL,
            updated_at  TEXT NOT NULL DEFAULT (datetime('now', 'localtime')),
            PRIMARY KEY (plugin_id, key)
        );
        ",
    )?;

    set_version(conn, 35)?;
    Ok(())
}

/// v35 → v36: 插件设置键名前缀隔离 — 给已有 key 加 plugin:<id>: 前缀
fn migrate_v35_to_v36(conn: &Connection) -> Result<(), AppError> {
    conn.execute_batch(
        "UPDATE plugin_settings
           SET key = 'plugin:' || plugin_id || ':' || key
         WHERE key NOT LIKE 'plugin:%';",
    )?;
    set_version(conn, 36)?;
    Ok(())
}

/// v36 → v37: 插件审计日志表
fn migrate_v36_to_v37(conn: &Connection) -> Result<(), AppError> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS plugin_audit_log (
            id          INTEGER PRIMARY KEY AUTOINCREMENT,
            plugin_id   TEXT NOT NULL,
            operation   TEXT NOT NULL,
            target      TEXT,
            timestamp   TEXT NOT NULL DEFAULT (datetime('now', 'localtime'))
        );
        CREATE INDEX IF NOT EXISTS idx_plugin_audit_plugin_id ON plugin_audit_log(plugin_id);
        CREATE INDEX IF NOT EXISTS idx_plugin_audit_ts ON plugin_audit_log(timestamp);",
    )?;
    set_version(conn, 37)?;
    Ok(())
}

/// v37 → v38: 插件完整性校验 — plugins 表加 content_hash 列
fn migrate_v37_to_v38(conn: &Connection) -> Result<(), AppError> {
    conn.execute_batch(
        "ALTER TABLE plugins ADD COLUMN content_hash TEXT NOT NULL DEFAULT '';",
    )?;
    set_version(conn, 38)?;
    Ok(())
}

/// v38 → v39: 任务执行会话 — 会话表 + 阶段表 + 执行日志表
fn migrate_v38_to_v39(conn: &Connection) -> Result<(), AppError> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS task_sessions (
            id              TEXT PRIMARY KEY NOT NULL,
            plan_path       TEXT NOT NULL,
            plan_name       TEXT NOT NULL DEFAULT '',
            status          TEXT NOT NULL DEFAULT 'idle',
            current_phase_index INTEGER NOT NULL DEFAULT 0,
            total_phases    INTEGER NOT NULL DEFAULT 0,
            created_at      TEXT NOT NULL DEFAULT (datetime('now', 'localtime')),
            updated_at      TEXT NOT NULL DEFAULT (datetime('now', 'localtime'))
        );

        CREATE TABLE IF NOT EXISTS execution_phases (
            id              TEXT PRIMARY KEY NOT NULL,
            session_id      TEXT NOT NULL,
            index_num       INTEGER NOT NULL DEFAULT 0,
            name            TEXT NOT NULL DEFAULT '',
            description     TEXT NOT NULL DEFAULT '',
            status          TEXT NOT NULL DEFAULT 'pending',
            files_modified  TEXT,
            result_summary  TEXT,
            started_at      TEXT,
            finished_at     TEXT,
            FOREIGN KEY (session_id) REFERENCES task_sessions(id) ON DELETE CASCADE
        );
        CREATE INDEX IF NOT EXISTS idx_phases_session ON execution_phases(session_id);

        CREATE TABLE IF NOT EXISTS execution_logs (
            id          INTEGER PRIMARY KEY AUTOINCREMENT,
            session_id  TEXT NOT NULL,
            phase_id    TEXT,
            level       TEXT NOT NULL DEFAULT 'info',
            message     TEXT NOT NULL DEFAULT '',
            created_at  TEXT NOT NULL DEFAULT (datetime('now', 'localtime')),
            FOREIGN KEY (session_id) REFERENCES task_sessions(id) ON DELETE CASCADE
        );
        CREATE INDEX IF NOT EXISTS idx_logs_session ON execution_logs(session_id);
        CREATE INDEX IF NOT EXISTS idx_logs_phase ON execution_logs(phase_id);",
    )?;
    set_version(conn, 39)?;
    Ok(())
}

/// v39 → v40: 项目文件夹会话（Tab 化管理）
fn migrate_v39_to_v40(conn: &Connection) -> Result<(), AppError> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS project_sessions (
            id              TEXT PRIMARY KEY NOT NULL,
            project_name    TEXT NOT NULL,
            project_path    TEXT NOT NULL UNIQUE,
            status          TEXT NOT NULL DEFAULT 'idle',
            git_branch      TEXT,
            is_open         INTEGER NOT NULL DEFAULT 0,
            last_active_at  TEXT NOT NULL DEFAULT (datetime('now', 'localtime')),
            created_at      TEXT NOT NULL DEFAULT (datetime('now', 'localtime'))
        );

        CREATE INDEX IF NOT EXISTS idx_project_sessions_open
            ON project_sessions(is_open);

        CREATE TABLE IF NOT EXISTS project_session_contexts (
            session_id          TEXT PRIMARY KEY NOT NULL,
            project_path        TEXT NOT NULL,
            git_branch          TEXT,
            changed_files_json  TEXT NOT NULL DEFAULT '[]',
            pinned_files_json   TEXT NOT NULL DEFAULT '[]',
            recent_files_json   TEXT NOT NULL DEFAULT '[]',
            current_task        TEXT,
            updated_at          TEXT NOT NULL DEFAULT (datetime('now', 'localtime')),
            FOREIGN KEY (session_id) REFERENCES project_sessions(id) ON DELETE CASCADE
        );

        CREATE TABLE IF NOT EXISTS project_session_messages (
            id          TEXT PRIMARY KEY NOT NULL,
            session_id  TEXT NOT NULL,
            role        TEXT NOT NULL,
            content     TEXT NOT NULL,
            created_at  TEXT NOT NULL DEFAULT (datetime('now', 'localtime')),
            FOREIGN KEY (session_id) REFERENCES project_sessions(id) ON DELETE CASCADE
        );

        CREATE INDEX IF NOT EXISTS idx_project_session_msgs
            ON project_session_messages(session_id, created_at);",
    )?;
    set_version(conn, 40)?;
    Ok(())
}

/// v40 -> v41: AI 模型能力字段 — 协议类型 + 工具调用/视觉/最大输出 token
fn migrate_v40_to_v41(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v40 -> v41");

    conn.execute_batch(
        r#"
        ALTER TABLE ai_models ADD COLUMN protocol TEXT NOT NULL DEFAULT 'openai_compatible';
        ALTER TABLE ai_models ADD COLUMN supports_tools INTEGER NOT NULL DEFAULT 1;
        ALTER TABLE ai_models ADD COLUMN supports_vision INTEGER NOT NULL DEFAULT 0;
        ALTER TABLE ai_models ADD COLUMN max_output_tokens INTEGER;

        -- 存量 deepseek 模型自动标协议（deepseek 走 OpenAI 兼容，无需改）
        "#,
    )?;

    set_version(conn, 41)?;
    Ok(())
}

/// v41 -> v42: Claude Code Agent Runner — agent 会话 + 事件日志表
fn migrate_v41_to_v42(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v41 -> v42");

    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS claude_agent_sessions (
            id          TEXT PRIMARY KEY NOT NULL,
            project_path TEXT NOT NULL,
            prompt      TEXT NOT NULL,
            session_name TEXT,
            permission_mode TEXT NOT NULL DEFAULT 'readonly',
            status      TEXT NOT NULL DEFAULT 'pending',
            pid         INTEGER,
            exit_code   INTEGER,
            error_message TEXT,
            created_at  TEXT NOT NULL DEFAULT (datetime('now', 'localtime')),
            updated_at  TEXT NOT NULL DEFAULT (datetime('now', 'localtime')),
            started_at  TEXT,
            finished_at TEXT
        );

        CREATE INDEX IF NOT EXISTS idx_cas_project ON claude_agent_sessions(project_path);

        CREATE TABLE IF NOT EXISTS claude_agent_events (
            id          INTEGER PRIMARY KEY AUTOINCREMENT,
            session_id  TEXT NOT NULL,
            kind        TEXT NOT NULL,
            content     TEXT NOT NULL,
            created_at  TEXT NOT NULL DEFAULT (datetime('now', 'localtime')),
            FOREIGN KEY (session_id) REFERENCES claude_agent_sessions(id) ON DELETE CASCADE
        );

        CREATE INDEX IF NOT EXISTS idx_cae_session ON claude_agent_events(session_id);
        ",
    )?;

    set_version(conn, 42)?;
    Ok(())
}

// ═══════════════════════════════════════════════════════════════
// KB 2.0 合并迁移（原 KB v35–v67，重编号为 v43–v75）
// 基准：KB v1.8.0 (schema 34) 与本项目 v34 完全一致
// ═══════════════════════════════════════════════════════════════

fn migrate_v42_to_v43(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v34 -> v35 (folders.color 自定义颜色)");

    let cols = list_columns(conn, "folders")?;
    if !cols.iter().any(|c| c == "color") {
        conn.execute_batch("ALTER TABLE folders ADD COLUMN color TEXT;")?;
    }

    set_version(conn, 43)?;
    Ok(())
}


fn migrate_v43_to_v44(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v35 -> v36 (notes.stable_uuid 多端稳定标识)");

    let cols = list_columns(conn, "notes")?;
    if !cols.iter().any(|c| c == "stable_uuid") {
        conn.execute_batch("ALTER TABLE notes ADD COLUMN stable_uuid TEXT;")?;
    }

    // backfill：对 stable_uuid IS NULL 的行（幂等可重跑）生成 UUID v4
    let mut stmt = conn.prepare("SELECT id FROM notes WHERE stable_uuid IS NULL")?;
    let ids: Vec<i64> = stmt
        .query_map([], |r| r.get::<_, i64>(0))?
        .filter_map(|r| r.ok())
        .collect();
    drop(stmt);

    log::info!("[v36] 准备回填 {} 条文档的 stable_uuid", ids.len());
    let tx = conn.unchecked_transaction()?;
    for id in &ids {
        let uuid = uuid::Uuid::new_v4().to_string();
        tx.execute(
            "UPDATE notes SET stable_uuid = ?1 WHERE id = ?2",
            rusqlite::params![uuid, id],
        )?;
    }
    tx.commit()?;

    // 部分唯一索引：只对非 NULL 行强制唯一（NULL 行被排除，防御性的，正常路径不会出现）
    conn.execute_batch(
        "CREATE UNIQUE INDEX IF NOT EXISTS idx_notes_stable_uuid
         ON notes(stable_uuid) WHERE stable_uuid IS NOT NULL;",
    )?;

    set_version(conn, 44)?;
    Ok(())
}


fn migrate_v44_to_v45(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v36 -> v37 (note_attachments 索引表 - sidecar CAS)");

    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS note_attachments (
            note_id        INTEGER NOT NULL,
            local_rel_path TEXT NOT NULL,
            sha256_hex     TEXT NOT NULL,
            size           INTEGER NOT NULL DEFAULT 0,
            mime           TEXT,
            created_at     TEXT NOT NULL DEFAULT (datetime('now', 'localtime')),
            PRIMARY KEY (note_id, local_rel_path),
            FOREIGN KEY (note_id) REFERENCES notes(id) ON DELETE CASCADE
        );

        CREATE INDEX IF NOT EXISTS idx_note_attachments_hash
            ON note_attachments(sha256_hex);

        CREATE INDEX IF NOT EXISTS idx_note_attachments_note
            ON note_attachments(note_id);",
    )?;

    set_version(conn, 45)?;
    Ok(())
}


fn migrate_v45_to_v46(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v37 -> v38 (notes.attachment_scan_at 增量扫描标记)");

    let cols: Vec<String> = conn
        .prepare("PRAGMA table_info(notes)")?
        .query_map([], |r| r.get::<_, String>(1))?
        .filter_map(|r| r.ok())
        .collect();
    if !cols.iter().any(|c| c == "attachment_scan_at") {
        conn.execute_batch("ALTER TABLE notes ADD COLUMN attachment_scan_at TEXT;")?;
    }

    set_version(conn, 46)?;
    Ok(())
}


fn migrate_v46_to_v47(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v38 -> v39 (tags.parent_id 树形结构支持)");

    let cols: Vec<String> = conn
        .prepare("PRAGMA table_info(tags)")?
        .query_map([], |r| r.get::<_, String>(1))?
        .filter_map(|r| r.ok())
        .collect();
    if !cols.iter().any(|c| c == "parent_id") {
        conn.execute_batch(
            "ALTER TABLE tags ADD COLUMN parent_id INTEGER;
             CREATE INDEX IF NOT EXISTS idx_tags_parent ON tags(parent_id);",
        )?;
    }

    set_version(conn, 47)?;
    Ok(())
}


fn migrate_v47_to_v48(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v39 -> v40 (tasks.kanban_stage 工作流看板)");

    let cols: Vec<String> = conn
        .prepare("PRAGMA table_info(tasks)")?
        .query_map([], |r| r.get::<_, String>(1))?
        .filter_map(|r| r.ok())
        .collect();
    if !cols.iter().any(|c| c == "kanban_stage") {
        conn.execute_batch(
            "ALTER TABLE tasks ADD COLUMN kanban_stage TEXT NOT NULL DEFAULT 'todo';
             CREATE INDEX IF NOT EXISTS idx_tasks_kanban_stage ON tasks(kanban_stage);",
        )?;
        // 老的已完成任务回填到 done 列
        conn.execute_batch(
            "UPDATE tasks SET kanban_stage = 'done' WHERE status = 1;",
        )?;
    }

    set_version(conn, 48)?;
    Ok(())
}


fn migrate_v48_to_v49(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v40 -> v41 (projects 表 + tasks.project_id / start_date)");

    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS projects (
            id          INTEGER PRIMARY KEY AUTOINCREMENT,
            name        TEXT NOT NULL,
            description TEXT,
            color       TEXT NOT NULL DEFAULT '#1677ff',
            start_date  TEXT,
            end_date    TEXT,
            archived    INTEGER NOT NULL DEFAULT 0,
            sort_order  INTEGER NOT NULL DEFAULT 0,
            created_at  TEXT NOT NULL DEFAULT (datetime('now','localtime')),
            updated_at  TEXT NOT NULL DEFAULT (datetime('now','localtime'))
        );
        CREATE INDEX IF NOT EXISTS idx_projects_archived ON projects(archived, sort_order);
        ",
    )?;

    let task_cols = list_columns(conn, "tasks")?;
    if !task_cols.iter().any(|c| c == "project_id") {
        conn.execute_batch(
            "ALTER TABLE tasks ADD COLUMN project_id INTEGER
                REFERENCES projects(id) ON DELETE SET NULL;
             CREATE INDEX IF NOT EXISTS idx_tasks_project ON tasks(project_id)
                WHERE project_id IS NOT NULL;",
        )?;
    }
    if !task_cols.iter().any(|c| c == "start_date") {
        conn.execute_batch("ALTER TABLE tasks ADD COLUMN start_date TEXT;")?;
    }

    set_version(conn, 49)?;
    Ok(())
}


fn migrate_v49_to_v50(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v41 -> v42 (projects 跨端同步：stable_uuid + is_deleted + sync_remote_state_project)");

    let cols = list_columns(conn, "projects")?;
    if !cols.iter().any(|c| c == "stable_uuid") {
        conn.execute_batch("ALTER TABLE projects ADD COLUMN stable_uuid TEXT;")?;
    }
    if !cols.iter().any(|c| c == "is_deleted") {
        conn.execute_batch(
            "ALTER TABLE projects ADD COLUMN is_deleted INTEGER NOT NULL DEFAULT 0;",
        )?;
    }

    // backfill：对 stable_uuid IS NULL 的项目（幂等可重跑）生成 UUID v4
    let mut stmt = conn.prepare("SELECT id FROM projects WHERE stable_uuid IS NULL")?;
    let ids: Vec<i64> = stmt
        .query_map([], |r| r.get::<_, i64>(0))?
        .filter_map(|r| r.ok())
        .collect();
    drop(stmt);
    log::info!("[v42] 准备回填 {} 个项目的 stable_uuid", ids.len());
    let tx = conn.unchecked_transaction()?;
    for id in &ids {
        let uuid = uuid::Uuid::new_v4().to_string();
        tx.execute(
            "UPDATE projects SET stable_uuid = ?1 WHERE id = ?2",
            rusqlite::params![uuid, id],
        )?;
    }
    tx.commit()?;

    conn.execute_batch(
        "CREATE UNIQUE INDEX IF NOT EXISTS idx_projects_stable_uuid
            ON projects(stable_uuid) WHERE stable_uuid IS NOT NULL;
         CREATE INDEX IF NOT EXISTS idx_projects_is_deleted
            ON projects(is_deleted);

         CREATE TABLE IF NOT EXISTS sync_remote_state_project (
            backend_id        INTEGER NOT NULL,
            project_id        INTEGER NOT NULL,
            remote_path       TEXT NOT NULL,
            last_synced_hash  TEXT NOT NULL,
            last_synced_at    TEXT NOT NULL,
            last_synced_tombstone INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (backend_id, project_id)
         );",
    )?;

    set_version(conn, 50)?;
    Ok(())
}


fn migrate_v50_to_v51(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v42 -> v43 (tasks 跨端同步：stable_uuid + is_deleted + sync_remote_state_task)");

    let cols = list_columns(conn, "tasks")?;
    if !cols.iter().any(|c| c == "stable_uuid") {
        conn.execute_batch("ALTER TABLE tasks ADD COLUMN stable_uuid TEXT;")?;
    }
    if !cols.iter().any(|c| c == "is_deleted") {
        conn.execute_batch(
            "ALTER TABLE tasks ADD COLUMN is_deleted INTEGER NOT NULL DEFAULT 0;",
        )?;
    }

    let mut stmt = conn.prepare("SELECT id FROM tasks WHERE stable_uuid IS NULL")?;
    let ids: Vec<i64> = stmt
        .query_map([], |r| r.get::<_, i64>(0))?
        .filter_map(|r| r.ok())
        .collect();
    drop(stmt);
    log::info!("[v43] 准备回填 {} 个任务的 stable_uuid", ids.len());
    let tx = conn.unchecked_transaction()?;
    for id in &ids {
        let uuid = uuid::Uuid::new_v4().to_string();
        tx.execute(
            "UPDATE tasks SET stable_uuid = ?1 WHERE id = ?2",
            rusqlite::params![uuid, id],
        )?;
    }
    tx.commit()?;

    conn.execute_batch(
        "CREATE UNIQUE INDEX IF NOT EXISTS idx_tasks_stable_uuid
            ON tasks(stable_uuid) WHERE stable_uuid IS NOT NULL;
         CREATE INDEX IF NOT EXISTS idx_tasks_is_deleted
            ON tasks(is_deleted);

         CREATE TABLE IF NOT EXISTS sync_remote_state_task (
            backend_id        INTEGER NOT NULL,
            task_id           INTEGER NOT NULL,
            remote_path       TEXT NOT NULL,
            last_synced_hash  TEXT NOT NULL,
            last_synced_at    TEXT NOT NULL,
            last_synced_tombstone INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (backend_id, task_id)
         );",
    )?;

    set_version(conn, 51)?;
    Ok(())
}


fn migrate_v51_to_v52(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v43 -> v44 (task_categories.stable_uuid 跨端识别)");

    let cols = list_columns(conn, "task_categories")?;
    if !cols.iter().any(|c| c == "stable_uuid") {
        conn.execute_batch("ALTER TABLE task_categories ADD COLUMN stable_uuid TEXT;")?;
    }

    let mut stmt = conn.prepare("SELECT id FROM task_categories WHERE stable_uuid IS NULL")?;
    let ids: Vec<i64> = stmt
        .query_map([], |r| r.get::<_, i64>(0))?
        .filter_map(|r| r.ok())
        .collect();
    drop(stmt);
    log::info!("[v44] 准备回填 {} 个任务分类的 stable_uuid", ids.len());
    let tx = conn.unchecked_transaction()?;
    for id in &ids {
        let uuid = uuid::Uuid::new_v4().to_string();
        tx.execute(
            "UPDATE task_categories SET stable_uuid = ?1 WHERE id = ?2",
            rusqlite::params![uuid, id],
        )?;
    }
    tx.commit()?;

    conn.execute_batch(
        "CREATE UNIQUE INDEX IF NOT EXISTS idx_task_categories_stable_uuid
            ON task_categories(stable_uuid) WHERE stable_uuid IS NOT NULL;",
    )?;

    set_version(conn, 52)?;
    Ok(())
}


fn migrate_v52_to_v53(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v44 -> v45 (tags.sort_order 自定义排序)");

    let cols = list_columns(conn, "tags")?;
    if !cols.iter().any(|c| c == "sort_order") {
        conn.execute_batch("ALTER TABLE tags ADD COLUMN sort_order INTEGER NOT NULL DEFAULT 0;")?;
    }

    // 已有数据初始化：同一 parent 内按 name COLLATE NOCASE 升序分配 0/1000/2000...
    conn.execute_batch(
        "
        WITH ranked AS (
            SELECT id,
                   (ROW_NUMBER() OVER (
                        PARTITION BY COALESCE(parent_id, -1)
                        ORDER BY name COLLATE NOCASE ASC, id ASC
                   ) - 1) * 1000 AS new_order
            FROM tags
        )
        UPDATE tags
        SET sort_order = (SELECT new_order FROM ranked WHERE ranked.id = tags.id)
        WHERE id IN (SELECT id FROM ranked);
        ",
    )?;

    conn.execute_batch(
        "CREATE INDEX IF NOT EXISTS idx_tags_parent_sort
            ON tags(parent_id, sort_order);",
    )?;

    set_version(conn, 53)?;
    Ok(())
}


fn migrate_v53_to_v54(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v45 -> v46 (ai_conversations.scope_folder_id 文件夹范围问答)");

    // scope_folder_id：对话级 RAG 范围限定。
    // NULL = 全库检索（默认旧行为）；有值 = RAG 只在该文件夹及其所有子孙文件夹内检索。
    // 存文件夹 id 而非展开后的 id 列表：文件夹结构/文档归属变化后范围能自动跟上。
    let cols = list_columns(conn, "ai_conversations")?;
    if !cols.iter().any(|c| c == "scope_folder_id") {
        conn.execute_batch(
            "ALTER TABLE ai_conversations ADD COLUMN scope_folder_id INTEGER;",
        )?;
    }

    set_version(conn, 54)?;
    Ok(())
}


fn migrate_v54_to_v55(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v46 -> v47 (定时推送 push_jobs / push_run_logs)");

    // 定时推送独立子系统。push_jobs 存订阅本体，push_run_logs 存每次执行快照。
    // next_run_at 物化存表（而非每次算）：调度器只需 SELECT MIN(next_run_at) 即知下次该睡到几点，
    // 空闲时零计算。建 (enabled, next_run_at) 复合索引让 peek/list_due 走索引。
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS push_jobs (
            id              INTEGER PRIMARY KEY AUTOINCREMENT,
            name            TEXT NOT NULL,
            prompt          TEXT NOT NULL,
            model_id        INTEGER,
            source_kind     TEXT NOT NULL DEFAULT 'none',
            source_config   TEXT NOT NULL DEFAULT '{}',
            schedule_time   TEXT NOT NULL,
            repeat_kind     TEXT NOT NULL DEFAULT 'daily',
            repeat_weekdays TEXT,
            channels        TEXT NOT NULL DEFAULT '[\"notification\"]',
            enabled         INTEGER NOT NULL DEFAULT 1,
            last_run_at     TEXT,
            next_run_at     TEXT,
            created_at      DATETIME DEFAULT (datetime('now','localtime')),
            updated_at      DATETIME DEFAULT (datetime('now','localtime'))
        );
        CREATE INDEX IF NOT EXISTS idx_push_jobs_next ON push_jobs(enabled, next_run_at);
        CREATE TABLE IF NOT EXISTS push_run_logs (
            id          INTEGER PRIMARY KEY AUTOINCREMENT,
            job_id      INTEGER NOT NULL,
            run_at      TEXT NOT NULL,
            status      TEXT NOT NULL,
            item_count  INTEGER NOT NULL DEFAULT 0,
            payload     TEXT,
            error       TEXT,
            FOREIGN KEY(job_id) REFERENCES push_jobs(id) ON DELETE CASCADE
        );
        CREATE INDEX IF NOT EXISTS idx_push_run_logs_job ON push_run_logs(job_id, run_at);",
    )?;

    set_version(conn, 55)?;
    Ok(())
}


fn migrate_v55_to_v56(conn: &Connection) -> Result<(), AppError> {
    // v48 原为「Rhai 脚本插件 scripts 表」，该功能已撤销（与内置 AI 文本转换重叠、
    // 价值边际）。版本号**保留 48 不回退**——否则装过 dev v48 的库会「版本高于应用」报错。
    // 空迁移即可：装过旧 dev 版的库里残留的 scripts 表无害（不再被任何代码引用），新库不建表。
    log::info!("数据库迁移: v47 -> v48 (脚本插件已撤销，空迁移占位)");

    set_version(conn, 56)?;
    Ok(())
}


fn migrate_v56_to_v57(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v48 -> v49 (修复附件链接 kb-asset:// URL 裸空格)");

    let mut stmt = conn
        .prepare("SELECT id, content FROM notes WHERE content IS NOT NULL AND content != ''")?;
    let rows: Vec<(i64, String)> = stmt
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
        .filter_map(|r| r.ok())
        .collect();
    drop(stmt);

    log::info!("[v49] 扫描 {} 条文档里的 kb-asset:// URL", rows.len());

    let mut touched = 0usize;
    let tx = conn.unchecked_transaction()?;
    for (id, content) in &rows {
        let (new_content, changed) = encode_kb_asset_whitespace(content);
        if changed {
            tx.execute(
                "UPDATE notes SET content = ?1, attachment_scan_at = NULL WHERE id = ?2",
                rusqlite::params![new_content, id],
            )?;
            touched += 1;
        }
    }
    tx.commit()?;

    log::info!("[v49] 修复完成：{} 条文档的附件链接 URL 空格已编码", touched);

    set_version(conn, 57)?;
    Ok(())
}


fn migrate_v57_to_v58(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v49 -> v50 (AI 对话角色预设)");

    let has_col = conn
        .prepare("SELECT preset_id FROM ai_conversations LIMIT 1")
        .is_ok();
    if !has_col {
        conn.execute_batch("ALTER TABLE ai_conversations ADD COLUMN preset_id INTEGER;")?;
    }

    set_version(conn, 58)?;
    Ok(())
}


fn migrate_v58_to_v59(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v50 -> v51 (max_context 默认值 32000 -> 128000，Ollama 除外)");

    conn.execute_batch(
        "UPDATE ai_models SET max_context = 128000
         WHERE max_context = 32000 AND provider <> 'ollama';",
    )?;

    set_version(conn, 59)?;
    Ok(())
}


fn migrate_v59_to_v60(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v51 -> v52 (notes.note_type + search_text — 白板文档)");

    conn.execute_batch(
        "ALTER TABLE notes ADD COLUMN note_type TEXT NOT NULL DEFAULT 'markdown';

         -- 白板专用的「可搜索文本」；普通文档恒为 NULL
         ALTER TABLE notes ADD COLUMN search_text TEXT;

         -- 列表页要按类型过滤/加图标，未删文档量大时全表扫不划算
         CREATE INDEX IF NOT EXISTS idx_notes_type ON notes(note_type);

         -- FTS 触发器改喂 COALESCE(search_text, content)。
         -- 三个触发器必须同批改：delete 端用的键要和 insert 端写进去的值**逐字一致**，
         -- 否则 fts5 的 'delete' 命令删不掉旧行，索引会越积越脏（v6 踩过这个坑）。
         DROP TRIGGER IF EXISTS notes_fts_insert;
         DROP TRIGGER IF EXISTS notes_fts_update;
         DROP TRIGGER IF EXISTS notes_fts_delete;

         CREATE TRIGGER notes_fts_insert AFTER INSERT ON notes BEGIN
             INSERT INTO notes_fts(rowid, title, content)
             VALUES (new.id, new.title, COALESCE(new.search_text, new.content));
         END;

         -- 监听列表要带上 search_text：白板保存时变的是它，不带的话索引不会刷新
         CREATE TRIGGER notes_fts_update AFTER UPDATE OF title, content, search_text ON notes BEGIN
             INSERT INTO notes_fts(notes_fts, rowid, title, content)
             VALUES('delete', old.id, old.title, COALESCE(old.search_text, old.content));
             INSERT INTO notes_fts(rowid, title, content)
             VALUES (new.id, new.title, COALESCE(new.search_text, new.content));
         END;

         CREATE TRIGGER notes_fts_delete AFTER DELETE ON notes BEGIN
             INSERT INTO notes_fts(notes_fts, rowid, title, content)
             VALUES('delete', old.id, old.title, COALESCE(old.search_text, old.content));
         END;",
    )?;

    set_version(conn, 60)?;
    Ok(())
}


fn migrate_v60_to_v61(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v52 -> v53 (FTS external-content 一致性：fts_body 生成列)");

    conn.execute_batch(
        "-- 1) 生成列：fts5 回读的就是它，与触发器写入的表达式逐字相同
         ALTER TABLE notes ADD COLUMN fts_body TEXT
             GENERATED ALWAYS AS (COALESCE(search_text, content)) VIRTUAL;

         -- 2) 重建 fts5 表，把第二列绑到 fts_body。
         --    列的**位置**不变（0=title, 1=正文），所以 search.rs 里的
         --    snippet(notes_fts, 1, ...) 和 bm25(notes_fts, 5.0, 1.0) 都不用改。
         DROP TRIGGER IF EXISTS notes_fts_insert;
         DROP TRIGGER IF EXISTS notes_fts_update;
         DROP TRIGGER IF EXISTS notes_fts_delete;
         DROP TABLE IF EXISTS notes_fts;

         CREATE VIRTUAL TABLE notes_fts USING fts5(
             title, fts_body, content=notes, content_rowid=id,
             tokenize='unicode61'
         );

         -- 3) 触发器写入同一个表达式。三个必须同批改：delete 端的键要和
         --    insert 端写的值逐字一致，否则删不掉旧行（v6 踩过这个坑）。
         CREATE TRIGGER notes_fts_insert AFTER INSERT ON notes BEGIN
             INSERT INTO notes_fts(rowid, title, fts_body)
             VALUES (new.id, new.title, COALESCE(new.search_text, new.content));
         END;

         CREATE TRIGGER notes_fts_update AFTER UPDATE OF title, content, search_text ON notes BEGIN
             INSERT INTO notes_fts(notes_fts, rowid, title, fts_body)
             VALUES('delete', old.id, old.title, COALESCE(old.search_text, old.content));
             INSERT INTO notes_fts(rowid, title, fts_body)
             VALUES (new.id, new.title, COALESCE(new.search_text, new.content));
         END;

         CREATE TRIGGER notes_fts_delete AFTER DELETE ON notes BEGIN
             INSERT INTO notes_fts(notes_fts, rowid, title, fts_body)
             VALUES('delete', old.id, old.title, COALESCE(old.search_text, old.content));
         END;

         -- 4) 从原表重建索引。现在 rebuild 读的是 fts_body，白板拿到的是画布文字，
         --    与触发器口径一致 —— 这一步以后再跑多少次都是安全的。
         INSERT INTO notes_fts(notes_fts) VALUES('rebuild');",
    )?;

    set_version(conn, 61)?;
    Ok(())
}


fn migrate_v61_to_v62(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v53 -> v54 (文档素材路径全量归一化 → kb-asset://<相对路径>)");

    let mut stmt =
        conn.prepare("SELECT id, content FROM notes WHERE content IS NOT NULL AND content != ''")?;
    let rows: Vec<(i64, String)> = stmt
        .query_map([], |r| {
            // 降级读：坏库不该让迁移整体失败（见 database::text_health）
            Ok((
                r.get::<_, i64>(0)?,
                crate::database::text_health::get_text_lossy(r, 1, "notes.content")?,
            ))
        })?
        .filter_map(|r| r.ok())
        .collect();
    drop(stmt);

    log::info!("[v54] 扫描 {} 条文档的素材路径", rows.len());

    let mut touched_notes = 0usize;
    let mut rewritten_urls = 0usize;

    let tx = conn.unchecked_transaction()?;
    for (id, content) in &rows {
        let (new_content, n) = normalize_asset_urls_in_content(content);
        if n == 0 {
            continue;
        }
        tx.execute(
            "UPDATE notes SET content = ?1 WHERE id = ?2",
            rusqlite::params![new_content, id],
        )?;
        // content 变了，content_hash 必须跟着重算，否则同步 diff 会与远端永久对不上
        tx.execute(
            "UPDATE notes SET content_hash = ?1 WHERE id = ?2",
            rusqlite::params![crate::services::hash::sha256_hex(&new_content), id],
        )?;
        touched_notes += 1;
        rewritten_urls += n;
    }
    tx.commit()?;

    // 清空增量附件扫描标记，强制下次 push 前全库重扫一遍。
    //
    // **必须做**，否则本次修复对存量数据无效：
    // - 同批修复给 `attachment_scan::KNOWN_PREFIXES` 补了 `attachments/`（此前整个目录
    //   从未参与同步）。但增量扫描只挑 `attachment_scan_at <> updated_at` 的文档，
    //   老文档的标记早已对齐 → 新前缀永远不会被应用到它们身上。
    // - 上面的 URL 归一化只改 `content`，不动 `updated_at`，同样不会触发重扫。
    //
    // 代价：升级后第一次 push 会全库扫一遍附件（1 万条文档约几秒），之后恢复增量。
    let cleared = conn.execute("UPDATE notes SET attachment_scan_at = NULL", [])?;

    log::info!(
        "[v54] 归一化完成：触达 {} 条文档，改写 {} 个素材 URL；已清空 {} 条文档的附件扫描标记（下次 push 全库重扫）",
        touched_notes,
        rewritten_urls,
        cleared
    );

    set_version(conn, 62)?;
    Ok(())
}


fn migrate_v62_to_v63(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v54 -> v55 (日记脱离日期文件夹，修「看着空、删了却带走日记」)");

    let detached = conn.execute(
        "UPDATE notes SET folder_id = NULL WHERE is_daily = 1 AND folder_id IS NOT NULL",
        [],
    )?;

    if detached > 0 {
        log::info!(
            "[v55] {} 篇日记已移出所在文件夹（内容与日期不变）；空掉的文件夹可在文档侧栏「清理空文件夹」里批量删除",
            detached
        );
    }

    set_version(conn, 63)?;
    Ok(())
}


fn migrate_v63_to_v64(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v55 -> v56 (notes.is_scratch 临时编辑标记)");

    let cols = list_columns(conn, "notes")?;
    if !cols.iter().any(|c| c == "is_scratch") {
        conn.execute_batch("ALTER TABLE notes ADD COLUMN is_scratch INTEGER NOT NULL DEFAULT 0;")?;
    }

    conn.execute_batch(
        "CREATE INDEX IF NOT EXISTS idx_notes_scratch
         ON notes(is_scratch, updated_at DESC) WHERE is_deleted = 0;",
    )?;

    set_version(conn, 64)?;
    Ok(())
}


fn migrate_v64_to_v65(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v56 -> v57 (note_snapshots 内容快照)");

    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS note_snapshots (
            id           INTEGER PRIMARY KEY AUTOINCREMENT,
            note_id      INTEGER NOT NULL,
            content      TEXT NOT NULL,
            content_hash TEXT NOT NULL,
            byte_size    INTEGER NOT NULL,
            reason       TEXT NOT NULL DEFAULT 'auto',
            created_at   DATETIME DEFAULT (datetime('now', 'localtime')),
            FOREIGN KEY(note_id) REFERENCES notes(id) ON DELETE CASCADE
        );
         CREATE INDEX IF NOT EXISTS idx_note_snapshots_note
         ON note_snapshots(note_id, created_at DESC);",
    )?;

    set_version(conn, 65)?;
    Ok(())
}


fn migrate_v65_to_v66(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v57 -> v58 (note_snapshots.target_path 内嵌白板)");

    let cols = list_columns(conn, "note_snapshots")?;
    if !cols.iter().any(|c| c == "target_path") {
        conn.execute_batch("ALTER TABLE note_snapshots ADD COLUMN target_path TEXT;")?;
    }

    // 查询一律带 target_path 条件，索引跟着带上，否则一条文档有多块白板时会全表扫
    conn.execute_batch(
        "CREATE INDEX IF NOT EXISTS idx_note_snapshots_target
         ON note_snapshots(note_id, target_path, created_at DESC);",
    )?;

    set_version(conn, 66)?;
    Ok(())
}


fn migrate_v66_to_v67(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v58 -> v59 (API Key 加密入库)");

    // ── ai_models.api_key ──
    let models: Vec<(i64, String)> = {
        let mut stmt = conn.prepare(
            "SELECT id, api_key FROM ai_models
             WHERE api_key IS NOT NULL AND TRIM(api_key) <> ''",
        )?;
        let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };

    let mut done = 0usize;
    for (id, stored) in models {
        if crate::crypto::is_encrypted_field(&stored) {
            continue; // 幂等：已加密
        }
        match crate::crypto::encrypt_field(stored.trim()) {
            Ok(enc) => {
                conn.execute(
                    "UPDATE ai_models SET api_key = ?1 WHERE id = ?2",
                    rusqlite::params![enc, id],
                )?;
                done += 1;
            }
            Err(e) => {
                log::warn!("[migrate v59] AI 模型 #{} 的 Key 加密失败，保持明文: {}", id, e);
            }
        }
    }

    // ── app_config['asr.api_key'] ──
    let asr_key: Option<String> = conn
        .query_row(
            "SELECT value FROM app_config WHERE key = 'asr.api_key'",
            [],
            |row| row.get(0),
        )
        .ok();
    if let Some(stored) = asr_key {
        let trimmed = stored.trim();
        if !trimmed.is_empty() && !crate::crypto::is_encrypted_field(trimmed) {
            match crate::crypto::encrypt_field(trimmed) {
                Ok(enc) => {
                    conn.execute(
                        "UPDATE app_config SET value = ?1 WHERE key = 'asr.api_key'",
                        rusqlite::params![enc],
                    )?;
                    done += 1;
                }
                Err(e) => log::warn!("[migrate v59] ASR Key 加密失败，保持明文: {}", e),
            }
        }
    }

    log::info!("数据库迁移: v58 -> v59 完成，已加密 {} 条 Key", done);
    set_version(conn, 67)?;
    Ok(())
}


fn migrate_v67_to_v68(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v59 -> v60 (Excel 二维数据集)");

    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS datasets (
            id            INTEGER PRIMARY KEY AUTOINCREMENT,
            -- 相对 data_dir 的附件路径（kb-asset:// 后那段），附件本身没有 DB 表
            source_path   TEXT    NOT NULL,
            sheet_name    TEXT    NOT NULL,
            region_index  INTEGER NOT NULL,
            -- 表头在原始行数组里的下标；无表头为 NULL（列名回退 A列/B列）
            header_row    INTEGER,
            row_count     INTEGER NOT NULL,
            col_count     INTEGER NOT NULL,
            -- 源文件内容哈希：变了就重建，防止库里留着旧数据
            source_hash   TEXT    NOT NULL,
            created_at    TEXT    NOT NULL DEFAULT (datetime('now', 'localtime')),
            UNIQUE (source_path, sheet_name, region_index)
        );

        CREATE TABLE IF NOT EXISTS dataset_fields (
            dataset_id     INTEGER NOT NULL REFERENCES datasets(id) ON DELETE CASCADE,
            col_index      INTEGER NOT NULL,
            name           TEXT    NOT NULL,
            -- number / date / boolean / text（90% 投票推断）
            inferred_type  TEXT    NOT NULL,
            -- time / measure / identifier / status / category，可为 NULL
            semantic_role  TEXT,
            -- 非空率 0.0~1.0
            completeness   REAL    NOT NULL,
            distinct_count INTEGER NOT NULL,
            PRIMARY KEY (dataset_id, col_index)
        );

        CREATE TABLE IF NOT EXISTS dataset_rows (
            dataset_id INTEGER NOT NULL REFERENCES datasets(id) ON DELETE CASCADE,
            row_index  INTEGER NOT NULL,
            -- JSON1 对象：{\"列名\": \"值\"}
            data_json  TEXT    NOT NULL,
            PRIMARY KEY (dataset_id, row_index)
        );

        -- 按源文件查/删是最高频操作（重新导入时先清后建）
        CREATE INDEX IF NOT EXISTS idx_datasets_source ON datasets(source_path);",
    )?;

    set_version(conn, 68)?;
    Ok(())
}


fn migrate_v68_to_v69(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v60 -> v61 (ai_models.max_tokens)");

    conn.execute_batch(
        "ALTER TABLE ai_models ADD COLUMN max_tokens INTEGER;",
    )?;

    // Ollama 存量模型统一给 -1（无限生成）—— 本地推理零成本，
    // 且这是消除"默认 128 截断"那个坑最直接的办法
    let n = conn.execute(
        "UPDATE ai_models SET max_tokens = -1 WHERE provider = 'ollama'",
        [],
    )?;
    log::info!("数据库迁移: v60 -> v61 完成，{} 个 Ollama 模型设为无限输出", n);

    set_version(conn, 69)?;
    Ok(())
}


fn migrate_v69_to_v70(conn: &Connection) -> Result<(), AppError> {
    use crate::services::legacy_api_url::{legacy_provider_key, normalize_legacy_api_url};

    log::info!("数据库迁移: v61 -> v62 (模型服务接入 ai-profile)");
    // drop 未 commit 的 tx 会自动回滚
    let tx = conn.unchecked_transaction()?;
    let conn: &Connection = &tx;

    conn.execute_batch(
        "ALTER TABLE ai_models ADD COLUMN limits_source TEXT;
         ALTER TABLE ai_models ADD COLUMN max_output INTEGER;",
    )?;

    let rows: Vec<(i64, String, String, i64)> = {
        let mut stmt = conn.prepare("SELECT id, provider, api_url, max_context FROM ai_models")?;
        let it = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
        it.collect::<Result<_, _>>()?
    };

    for (id, provider, api_url, max_context) in &rows {
        let (context, source): (i64, Option<&str>) =
            if *max_context <= 0 || *max_context == LEGACY_DEFAULT_MAX_CONTEXT {
                (0, None)
            } else {
                (*max_context, Some("user"))
            };
        conn.execute(
            "UPDATE ai_models SET provider = ?1, api_url = ?2, max_context = ?3, limits_source = ?4
             WHERE id = ?5",
            rusqlite::params![
                legacy_provider_key(provider),
                normalize_legacy_api_url(api_url),
                context,
                source,
                id
            ],
        )?;
    }

    set_version(conn, 70)?;
    tx.commit()?;
    log::info!("数据库迁移: v61 -> v62 完成，修正 {} 个模型配置", rows.len());
    Ok(())
}


fn migrate_v70_to_v71(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v62 -> v63 (ai_messages.turn_meta_json)");

    let cols = list_columns(conn, "ai_messages")?;
    if !cols.iter().any(|c| c == "turn_meta_json") {
        conn.execute_batch("ALTER TABLE ai_messages ADD COLUMN turn_meta_json TEXT;")?;
    }

    set_version(conn, 71)?;
    Ok(())
}


fn migrate_v71_to_v72(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v63 -> v64 (回填 notes / tasks 缺失的 stable_uuid)");

    let tx = conn.unchecked_transaction()?;
    // 表名只来自这里的字面量，不会有外部输入拼进 SQL
    for table in ["notes", "tasks"] {
        let ids: Vec<i64> = {
            let mut stmt =
                tx.prepare(&format!("SELECT id FROM {table} WHERE stable_uuid IS NULL"))?;
            let rows = stmt.query_map([], |r| r.get::<_, i64>(0))?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        if !ids.is_empty() {
            log::info!("[v64] 回填 {} 行 {}.stable_uuid", ids.len(), table);
        }
        let mut update = tx.prepare(&format!("UPDATE {table} SET stable_uuid = ?1 WHERE id = ?2"))?;
        for id in ids {
            update.execute(rusqlite::params![uuid::Uuid::new_v4().to_string(), id])?;
        }
    }
    tx.commit()?;

    set_version(conn, 72)?;
    Ok(())
}


fn migrate_v72_to_v73(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v64 -> v65 (task_attachments)");

    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS task_attachments (
            id          INTEGER PRIMARY KEY AUTOINCREMENT,
            task_id     INTEGER NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
            rel_path    TEXT NOT NULL,
            file_name   TEXT NOT NULL,
            mime        TEXT NOT NULL DEFAULT 'application/octet-stream',
            size        INTEGER NOT NULL DEFAULT 0,
            sort_order  INTEGER NOT NULL DEFAULT 0,
            created_at  TEXT NOT NULL DEFAULT (datetime('now','localtime'))
        );
        CREATE INDEX IF NOT EXISTS idx_task_attachments_task
            ON task_attachments(task_id, sort_order);
        ",
    )?;

    set_version(conn, 73)?;
    Ok(())
}


fn migrate_v73_to_v74(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v65 -> v66 (task_categories.parent_id 多级分类)");

    let cols = list_columns(conn, "task_categories")?;
    if !cols.iter().any(|c| c == "parent_id") {
        conn.execute_batch("ALTER TABLE task_categories ADD COLUMN parent_id INTEGER;")?;
    }
    conn.execute_batch(
        "CREATE INDEX IF NOT EXISTS idx_task_categories_parent
            ON task_categories(parent_id) WHERE parent_id IS NOT NULL;",
    )?;

    set_version(conn, 74)?;
    Ok(())
}


fn migrate_v74_to_v75(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v66 -> v67 (tasks.snooze_until 稍后提醒)");

    let cols = list_columns(conn, "tasks")?;
    if !cols.iter().any(|c| c == "snooze_until") {
        conn.execute_batch("ALTER TABLE tasks ADD COLUMN snooze_until TEXT;")?;
    }

    set_version(conn, 75)?;
    Ok(())
}


/// v75 -> v76: 外部目录挂载（多目录 + 影子文档索引）
///
/// 外部文件仍在磁盘上作为唯一数据源；这里只为它们建立 `notes` 影子行，
/// 让 FTS / note_tags / note_links 等既有能力直接复用。
fn migrate_v75_to_v76(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v75 -> v76 (外部目录挂载)");

    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS external_mounts (
            id              INTEGER PRIMARY KEY AUTOINCREMENT,
            name            TEXT NOT NULL,
            root_path       TEXT NOT NULL UNIQUE,
            root_folder_id  INTEGER REFERENCES folders(id) ON DELETE SET NULL,
            read_only       INTEGER NOT NULL DEFAULT 0,
            index_enabled   INTEGER NOT NULL DEFAULT 1,
            daily_mode      INTEGER NOT NULL DEFAULT 0,
            scan_interval   INTEGER NOT NULL DEFAULT 600,
            created_at      TEXT NOT NULL DEFAULT (datetime('now', 'localtime')),
            last_scan_at    TEXT
        );",
    )?;

    let note_cols = list_columns(conn, "notes")?;
    if !note_cols.iter().any(|c| c == "storage_kind") {
        conn.execute_batch(
            "ALTER TABLE notes ADD COLUMN storage_kind TEXT NOT NULL DEFAULT 'db';",
        )?;
    }
    if !note_cols.iter().any(|c| c == "mount_id") {
        conn.execute_batch(
            "ALTER TABLE notes ADD COLUMN mount_id INTEGER REFERENCES external_mounts(id) ON DELETE CASCADE;",
        )?;
    }
    if !note_cols.iter().any(|c| c == "ext_rel_path") {
        conn.execute_batch("ALTER TABLE notes ADD COLUMN ext_rel_path TEXT;")?;
    }
    if !note_cols.iter().any(|c| c == "ext_mtime") {
        conn.execute_batch("ALTER TABLE notes ADD COLUMN ext_mtime INTEGER;")?;
    }
    if !note_cols.iter().any(|c| c == "ext_size") {
        conn.execute_batch("ALTER TABLE notes ADD COLUMN ext_size INTEGER;")?;
    }
    if !note_cols.iter().any(|c| c == "ext_hash") {
        conn.execute_batch("ALTER TABLE notes ADD COLUMN ext_hash TEXT;")?;
    }
    if !note_cols.iter().any(|c| c == "ext_missing") {
        conn.execute_batch(
            "ALTER TABLE notes ADD COLUMN ext_missing INTEGER NOT NULL DEFAULT 0;",
        )?;
    }

    let folder_cols = list_columns(conn, "folders")?;
    if !folder_cols.iter().any(|c| c == "mount_id") {
        conn.execute_batch(
            "ALTER TABLE folders ADD COLUMN mount_id INTEGER REFERENCES external_mounts(id) ON DELETE CASCADE;",
        )?;
    }
    if !folder_cols.iter().any(|c| c == "ext_rel_path") {
        conn.execute_batch("ALTER TABLE folders ADD COLUMN ext_rel_path TEXT;")?;
    }

    conn.execute_batch(
        "CREATE UNIQUE INDEX IF NOT EXISTS idx_notes_mount_rel
            ON notes(mount_id, ext_rel_path)
            WHERE mount_id IS NOT NULL AND is_deleted = 0;
         CREATE INDEX IF NOT EXISTS idx_notes_storage_kind
            ON notes(storage_kind);
         CREATE UNIQUE INDEX IF NOT EXISTS idx_folders_mount_rel
            ON folders(mount_id, ext_rel_path)
            WHERE mount_id IS NOT NULL;",
    )?;

    set_version(conn, 76)?;
    Ok(())
}


/// v76 -> v77: 外部挂载影子文档的抽取基线与陈旧状态
///
/// - `ext_hash`：原文件指纹（二进制文件是二进制哈希，文本文件是内容哈希）
/// - `content_hash`：当前影子文档正文哈希（用户编辑后会变）
/// - `ext_indexed_hash`：上次抽取写入正文时的哈希，用于判断“用户是否编辑过”
fn migrate_v76_to_v77(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v76 -> v77 (外部挂载抽取基线与陈旧状态)");

    let cols = list_columns(conn, "notes")?;
    let additions: &[(&str, &str)] = &[
        ("ext_indexed_hash", "ALTER TABLE notes ADD COLUMN ext_indexed_hash TEXT;"),
        ("ext_indexed_at", "ALTER TABLE notes ADD COLUMN ext_indexed_at TEXT;"),
        (
            "ext_stale",
            "ALTER TABLE notes ADD COLUMN ext_stale INTEGER NOT NULL DEFAULT 0;",
        ),
        (
            "ext_index_status",
            "ALTER TABLE notes ADD COLUMN ext_index_status TEXT;",
        ),
        (
            "ext_index_error",
            "ALTER TABLE notes ADD COLUMN ext_index_error TEXT;",
        ),
    ];
    for (name, ddl) in additions {
        if !cols.iter().any(|c| c == name) {
            conn.execute_batch(ddl)?;
        }
    }

    set_version(conn, 77)?;
    Ok(())
}


/// v77 -> v78: 外部挂载按文件类别开关同步
fn migrate_v77_to_v78(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v77 -> v78 (外部挂载类型同步开关)");

    let cols = list_columns(conn, "external_mounts")?;
    if !cols.iter().any(|c| c == "sync_types") {
        conn.execute_batch(
            "ALTER TABLE external_mounts ADD COLUMN sync_types TEXT NOT NULL
             DEFAULT '{\"text\":true,\"pdf\":true,\"word\":true,\"sheet\":true}';",
        )?;
    }

    set_version(conn, 78)?;
    Ok(())
}

/// v78 -> v79: 向量检索（note_embeddings + ai_embedding_config）
///
/// - `note_embeddings`：文档向量，float32 小端序 BLOB，检索用 sqlite-vec 的
///   `vec_distance_cosine` 标量函数（维度不固定，切换 embedding 模型只需按 model/dim 过滤）
/// - `ai_embedding_config`：embedding 配置单行表（id 恒为 1）
fn migrate_v78_to_v79(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v78 -> v79 (向量检索)");

    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS note_embeddings (
            id          INTEGER PRIMARY KEY AUTOINCREMENT,
            note_id     INTEGER NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
            chunk_index INTEGER NOT NULL DEFAULT 0,
            content     TEXT NOT NULL,
            vector      BLOB NOT NULL,
            model       TEXT NOT NULL,
            dim         INTEGER NOT NULL,
            created_at  TEXT NOT NULL DEFAULT (datetime('now', 'localtime')),
            UNIQUE(note_id, chunk_index)
        );
        CREATE INDEX IF NOT EXISTS idx_note_emb_note ON note_embeddings(note_id);
        CREATE INDEX IF NOT EXISTS idx_note_emb_model_dim ON note_embeddings(model, dim);

        CREATE TABLE IF NOT EXISTS ai_embedding_config (
            id           INTEGER PRIMARY KEY CHECK (id = 1),
            api_url      TEXT NOT NULL,
            api_key      TEXT,
            model_id     TEXT NOT NULL,
            dim          INTEGER NOT NULL DEFAULT 0,
            is_enabled   INTEGER NOT NULL DEFAULT 0,
            updated_at   TEXT NOT NULL DEFAULT (datetime('now', 'localtime'))
        );
        ",
    )?;

    set_version(conn, 79)?;
    Ok(())
}

/// v79 -> v80: AI 会话级 Agent 配置（工具轮数 / 超时 / MCP 开关）
fn migrate_v79_to_v80(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v79 -> v80 (AI 会话 Agent 配置)");

    conn.execute_batch(
        "
        ALTER TABLE ai_conversations ADD COLUMN agent_max_rounds INTEGER NOT NULL DEFAULT 20;
        ALTER TABLE ai_conversations ADD COLUMN agent_tool_timeout INTEGER NOT NULL DEFAULT 30;
        ALTER TABLE ai_conversations ADD COLUMN agent_mcp_enabled INTEGER NOT NULL DEFAULT 1;
        ",
    )?;

    set_version(conn, 80)?;
    Ok(())
}

/// v80 -> v81: 功能扩展包（Engine Pack）与 PPT 作业
fn migrate_v80_to_v81(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v80 -> v81 (扩展包 / PPT 作业)");

    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS extensions (
            id                TEXT PRIMARY KEY,
            name              TEXT NOT NULL,
            version           TEXT NOT NULL,
            kind              TEXT NOT NULL DEFAULT 'engine',
            path              TEXT NOT NULL,
            enabled           INTEGER NOT NULL DEFAULT 1,
            status            TEXT NOT NULL DEFAULT 'installed',
            content_hash      TEXT NOT NULL,
            permissions_json  TEXT NOT NULL DEFAULT '[]',
            supports_ppt      INTEGER NOT NULL DEFAULT 0,
            manifest_json     TEXT NOT NULL,
            installed_at      TEXT NOT NULL DEFAULT (datetime('now','localtime')),
            updated_at        TEXT NOT NULL DEFAULT (datetime('now','localtime'))
        );

        CREATE TABLE IF NOT EXISTS extension_versions (
            id              INTEGER PRIMARY KEY AUTOINCREMENT,
            extension_id    TEXT NOT NULL,
            version         TEXT NOT NULL,
            path            TEXT NOT NULL,
            content_hash    TEXT NOT NULL,
            is_current      INTEGER NOT NULL DEFAULT 0,
            installed_at    TEXT NOT NULL DEFAULT (datetime('now','localtime')),
            UNIQUE(extension_id, version)
        );

        CREATE INDEX IF NOT EXISTS idx_extension_versions_current
            ON extension_versions(extension_id, is_current);

        CREATE TABLE IF NOT EXISTS ppt_jobs (
            id               TEXT PRIMARY KEY,
            extension_id     TEXT NOT NULL,
            status           TEXT NOT NULL,
            title            TEXT NOT NULL,
            template_id      TEXT,
            workspace_path   TEXT NOT NULL,
            project_path     TEXT,
            pptx_path        TEXT,
            final_pptx_path  TEXT,
            error_code       TEXT,
            error_message    TEXT,
            log_tail         TEXT,
            created_at       TEXT NOT NULL DEFAULT (datetime('now','localtime')),
            started_at       TEXT,
            finished_at      TEXT
        );

        CREATE INDEX IF NOT EXISTS idx_ppt_jobs_created
            ON ppt_jobs(created_at DESC);
        CREATE INDEX IF NOT EXISTS idx_ppt_jobs_status
            ON ppt_jobs(status);
        ",
    )?;

    set_version(conn, 81)?;
    Ok(())
}

/// v81 -> v82: 助研模块（课题 / 文献 / 产出）
fn migrate_v81_to_v82(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v81 -> v82 (助研模块)");

    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS research_projects (
            id           INTEGER PRIMARY KEY AUTOINCREMENT,
            title        TEXT NOT NULL,
            field        TEXT NOT NULL DEFAULT '',
            description  TEXT NOT NULL DEFAULT '',
            keywords     TEXT NOT NULL DEFAULT '',
            status       TEXT NOT NULL DEFAULT 'active',
            created_at   TEXT NOT NULL DEFAULT (datetime('now','localtime')),
            updated_at   TEXT NOT NULL DEFAULT (datetime('now','localtime'))
        );

        CREATE TABLE IF NOT EXISTS research_literature (
            id             INTEGER PRIMARY KEY AUTOINCREMENT,
            project_id     INTEGER NOT NULL REFERENCES research_projects(id) ON DELETE CASCADE,
            title          TEXT NOT NULL,
            authors        TEXT NOT NULL DEFAULT '',
            year           INTEGER,
            venue          TEXT NOT NULL DEFAULT '',
            abstract_text  TEXT NOT NULL DEFAULT '',
            url            TEXT NOT NULL DEFAULT '',
            file_path      TEXT NOT NULL DEFAULT '',
            notes          TEXT NOT NULL DEFAULT '',
            tags           TEXT NOT NULL DEFAULT '',
            status         TEXT NOT NULL DEFAULT 'to_read',
            created_at     TEXT NOT NULL DEFAULT (datetime('now','localtime')),
            updated_at     TEXT NOT NULL DEFAULT (datetime('now','localtime'))
        );

        CREATE INDEX IF NOT EXISTS idx_research_literature_project
            ON research_literature(project_id, updated_at DESC);

        CREATE TABLE IF NOT EXISTS research_outputs (
            id           INTEGER PRIMARY KEY AUTOINCREMENT,
            project_id   INTEGER NOT NULL REFERENCES research_projects(id) ON DELETE CASCADE,
            kind         TEXT NOT NULL,
            title        TEXT NOT NULL,
            content      TEXT NOT NULL,
            source_ref   TEXT NOT NULL DEFAULT '',
            created_at   TEXT NOT NULL DEFAULT (datetime('now','localtime')),
            updated_at   TEXT NOT NULL DEFAULT (datetime('now','localtime'))
        );

        CREATE INDEX IF NOT EXISTS idx_research_outputs_project
            ON research_outputs(project_id, updated_at DESC);
        ",
    )?;

    set_version(conn, 82)?;
    Ok(())
}

/// v82 -> v83: PPT 多阶段流程（作业 stage）
fn migrate_v82_to_v83(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v82 -> v83 (PPT 作业阶段)");

    conn.execute_batch(
        "
        ALTER TABLE ppt_jobs ADD COLUMN stage TEXT NOT NULL DEFAULT 'outline_ready';
        UPDATE ppt_jobs
           SET stage = CASE WHEN status = 'succeeded' THEN 'done' ELSE 'outline_ready' END;
        ",
    )?;

    set_version(conn, 83)?;
    Ok(())
}

/// v83 -> v84: 用户 PPT 模板导入
fn migrate_v83_to_v84(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v83 -> v84 (用户 PPT 模板)");

    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS ppt_user_templates (
            id                  TEXT PRIMARY KEY NOT NULL,
            display_name        TEXT NOT NULL,
            description         TEXT,
            dir_path            TEXT NOT NULL,
            source_kind         TEXT NOT NULL DEFAULT 'layout',
            source_pack         TEXT,
            canvas_format       TEXT NOT NULL DEFAULT 'ppt169',
            canvas_width        INTEGER NOT NULL DEFAULT 1280,
            canvas_height       INTEGER NOT NULL DEFAULT 720,
            page_count          INTEGER NOT NULL DEFAULT 0,
            page_types_json     TEXT NOT NULL DEFAULT '[]',
            supports_structured INTEGER NOT NULL DEFAULT 0,
            supports_legacy     INTEGER NOT NULL DEFAULT 0,
            cover_file          TEXT,
            content_hash        TEXT,
            enabled             INTEGER NOT NULL DEFAULT 1,
            status              TEXT NOT NULL DEFAULT 'ok',
            created_at          TEXT NOT NULL DEFAULT (datetime('now','localtime')),
            updated_at          TEXT NOT NULL DEFAULT (datetime('now','localtime'))
        );

        CREATE INDEX IF NOT EXISTS idx_ppt_user_templates_status
            ON ppt_user_templates(status, updated_at DESC);
        ",
    )?;

    set_version(conn, 84)?;
    Ok(())
}

fn migrate_v84_to_v85(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v84 -> v85 (Office 编辑操作日志)");

    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS edit_ops (
            id          INTEGER PRIMARY KEY AUTOINCREMENT,
            domain      TEXT NOT NULL,
            target      TEXT NOT NULL,
            source      TEXT NOT NULL DEFAULT 'user',
            op_json     TEXT NOT NULL,
            created_at  TEXT NOT NULL DEFAULT (datetime('now','localtime'))
        );

        CREATE INDEX IF NOT EXISTS idx_edit_ops_target
            ON edit_ops(target, id DESC);
        ",
    )?;

    set_version(conn, 85)?;
    Ok(())
}


/// v85 -> v86: 外部二进制文档降级为“仅索引行”
///
/// PDF / Word / Excel 的影子文档正文只是抽取结果，不应作为文档本体出现在列表里。
/// `ext_index_only = 1` 的行继续参与 FTS / RAG / 标签，但被主列表、文件夹计数和
/// 仪表盘统计排除；打开入口改走 Office 工作台读取磁盘原文件。
fn migrate_v85_to_v86(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v85 -> v86 (外部二进制文档仅索引)");

    let cols = list_columns(conn, "notes")?;
    if !cols.iter().any(|c| c == "ext_index_only") {
        conn.execute_batch(
            "ALTER TABLE notes ADD COLUMN ext_index_only INTEGER NOT NULL DEFAULT 0;",
        )?;
    }

    // 回填：只处理外部挂载的二进制文档，文本类（md/txt）保持 0。
    conn.execute_batch(
        "UPDATE notes SET ext_index_only = 1
         WHERE storage_kind = 'external'
           AND mount_id IS NOT NULL
           AND (
               lower(ext_rel_path) LIKE '%.pdf'
            OR lower(ext_rel_path) LIKE '%.doc'
            OR lower(ext_rel_path) LIKE '%.docx'
            OR lower(ext_rel_path) LIKE '%.xls'
            OR lower(ext_rel_path) LIKE '%.xlsx'
            OR lower(ext_rel_path) LIKE '%.xlsm'
            OR lower(ext_rel_path) LIKE '%.xlsb'
            OR lower(ext_rel_path) LIKE '%.ods'
            OR lower(ext_rel_path) LIKE '%.csv'
            OR lower(ext_rel_path) LIKE '%.tsv'
           );",
    )?;

    set_version(conn, 86)?;
    Ok(())
}

/// v86 -> v87: 提示词分组（prompt_groups + prompt_templates.group_id）
///
/// 划词快捷框按组渲染折叠下拉，组与组内模板均可排序。
/// - 内置组：`快捷指令`(quick, 10)、`翻译`(translate, 20)
/// - 内置模板按 builtin_code 回填到对应组；用户自建模板回落到「快捷指令」
/// - 组内排序继续复用 prompt_templates.sort_order
fn migrate_v86_to_v87(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v86 -> v87 (提示词分组)");

    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS prompt_groups (
            id           INTEGER PRIMARY KEY AUTOINCREMENT,
            name         TEXT NOT NULL,
            is_builtin   INTEGER NOT NULL DEFAULT 0,
            builtin_code TEXT UNIQUE,
            sort_order   INTEGER NOT NULL DEFAULT 0,
            created_at   TEXT NOT NULL DEFAULT (datetime('now','localtime')),
            updated_at   TEXT NOT NULL DEFAULT (datetime('now','localtime'))
        );
        CREATE INDEX IF NOT EXISTS idx_prompt_groups_sort
            ON prompt_groups(sort_order, id);

        INSERT OR IGNORE INTO prompt_groups (name, is_builtin, builtin_code, sort_order)
        VALUES ('快捷指令', 1, 'quick', 10),
               ('翻译', 1, 'translate', 20);
        ",
    )?;

    // group_id 用普通 INTEGER 列（不走外键）：删除组时由 DAO 把模板迁回默认组
    let cols = list_columns(conn, "prompt_templates")?;
    if !cols.iter().any(|c| c == "group_id") {
        conn.execute_batch("ALTER TABLE prompt_templates ADD COLUMN group_id INTEGER;")?;
    }

    // 先归翻译组，再把剩余（写作类 + 用户自建）全部落到快捷指令组
    conn.execute_batch(
        "UPDATE prompt_templates SET group_id =
             (SELECT id FROM prompt_groups WHERE builtin_code = 'translate')
         WHERE builtin_code IN ('translate_en', 'translate_zh');

         UPDATE prompt_templates SET group_id =
             (SELECT id FROM prompt_groups WHERE builtin_code = 'quick')
         WHERE group_id IS NULL;",
    )?;

    set_version(conn, 87)?;
    Ok(())
}

/// v87 -> v88: LLM 文档图谱（抽取结果缓存）
///
/// - `llm_graph_runs`：每篇文档的抽取状态与内容 hash，用于跳过未变化文档
/// - `llm_graph_entities` / `llm_graph_relations`：按文档存储的实体与关系，
///   查询时按规范化名称跨文档聚合；`norm_name` 为聚合键
fn migrate_v87_to_v88(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v87 -> v88 (LLM 文档图谱)");

    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS llm_graph_runs (
            note_id        INTEGER PRIMARY KEY REFERENCES notes(id) ON DELETE CASCADE,
            content_hash   TEXT NOT NULL,
            model_id       TEXT NOT NULL,
            prompt_version INTEGER NOT NULL DEFAULT 1,
            status         TEXT NOT NULL DEFAULT 'done',
            entity_count   INTEGER NOT NULL DEFAULT 0,
            relation_count INTEGER NOT NULL DEFAULT 0,
            error          TEXT,
            updated_at     TEXT NOT NULL DEFAULT (datetime('now','localtime'))
        );

        CREATE TABLE IF NOT EXISTS llm_graph_entities (
            id          INTEGER PRIMARY KEY AUTOINCREMENT,
            note_id     INTEGER NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
            norm_name   TEXT NOT NULL,
            name        TEXT NOT NULL,
            entity_type TEXT NOT NULL,
            description TEXT NOT NULL,
            confidence  REAL,
            created_at  TEXT NOT NULL DEFAULT (datetime('now','localtime')),
            UNIQUE(note_id, norm_name)
        );
        CREATE INDEX IF NOT EXISTS idx_llm_ent_note ON llm_graph_entities(note_id);
        CREATE INDEX IF NOT EXISTS idx_llm_ent_norm ON llm_graph_entities(norm_name);

        CREATE TABLE IF NOT EXISTS llm_graph_relations (
            id           INTEGER PRIMARY KEY AUTOINCREMENT,
            note_id      INTEGER NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
            source_norm  TEXT NOT NULL,
            target_norm  TEXT NOT NULL,
            description  TEXT NOT NULL,
            keywords     TEXT NOT NULL DEFAULT '',
            confidence   REAL,
            created_at   TEXT NOT NULL DEFAULT (datetime('now','localtime')),
            UNIQUE(note_id, source_norm, target_norm, description)
        );
        CREATE INDEX IF NOT EXISTS idx_llm_rel_note ON llm_graph_relations(note_id);
        CREATE INDEX IF NOT EXISTS idx_llm_rel_source ON llm_graph_relations(source_norm);
        CREATE INDEX IF NOT EXISTS idx_llm_rel_target ON llm_graph_relations(target_norm);
        ",
    )?;

    set_version(conn, 88)?;
    Ok(())
}

/// v88 -> v89：外部目录挂载的默认同步间隔从 10 秒提升到 10 分钟。
///
/// 轮询式扫描在文件量大、含二进制解析时开销明显，默认节奏改为 10 分钟。
/// 只迁移仍为旧默认值 10 秒的挂载点，用户显式设置过的其他间隔保持不变。
fn migrate_v88_to_v89(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v88 -> v89 (挂载同步默认间隔 10 秒 -> 10 分钟)");

    conn.execute(
        "UPDATE external_mounts SET scan_interval = 600 WHERE scan_interval = 10",
        [],
    )?;

    set_version(conn, 89)?;
    Ok(())
}

/// v89 -> v90：字数改成与编辑器状态栏同一口径。
///
/// v5 的触发器按「原文去空格长度」算 word_count：`#` `**` HTML 标签全计入，
/// 空日记 `<p><br></p>` 也有 11，首页写作活力 / 热力图 / 笔记列表字数都虚高几倍。
/// 改为调 `kb_word_count()`（kb-core plain_text::count_words：中日文按字、其余按词）：
/// - 白板数 search_text（画布上的文字），content 是 Excalidraw JSON
/// - 加密笔记记 0（正文是密文）
/// - 除 content 外，is_encrypted / search_text / note_type 变化也要重算
///
/// 重建两个触发器 + 全量重算一次。只写 word_count 一列：FTS 触发器只监听
/// title / content / search_text，不会被连带触发。
/// v91 -> v92：闪卡 / 复习记录 / 提示词 / 笔记模板加入多端同步。
///
/// - 四张表加 `stable_uuid`（跨端识别），回填存量，INSERT 触发器给新行自动填
/// - 内置提示词 = `builtin:<code>`、预置笔记模板 = `preset:<名称>`：各端各自插入的同一份内置数据能对上
/// - `note_templates` 补 `updated_at`（多端谁新用谁），存量回填为 created_at
/// - 提示词 / 笔记模板是物理删除，靠 DELETE 触发器把删除记进 `sync_tombstones`；
///   闪卡本来就是软删（is_deleted），不需要墓碑
fn migrate_v91_to_v92(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v91 -> v92 (闪卡 / 提示词 / 笔记模板加入多端同步)");

    const SQL_UUID_V4: &str = "lower(hex(randomblob(4))) || '-' || lower(hex(randomblob(2))) || '-4' || \
        substr(lower(hex(randomblob(2))), 2) || '-' || substr('89ab', 1 + (abs(random()) % 4), 1) || \
        substr(lower(hex(randomblob(2))), 2) || '-' || lower(hex(randomblob(6)))";
    const PRESET_NOTE_TEMPLATES: &[&str] = &["会议记录", "读书文档", "周报", "项目文档"];

    for table in ["cards", "card_review_logs", "prompt_templates", "note_templates"] {
        let cols = list_columns(conn, table)?;
        if !cols.iter().any(|c| c == "stable_uuid") {
            conn.execute_batch(&format!("ALTER TABLE {} ADD COLUMN stable_uuid TEXT;", table))?;
        }
    }
    let cols = list_columns(conn, "note_templates")?;
    if !cols.iter().any(|c| c == "updated_at") {
        // ADD COLUMN 不允许非常量默认值，所以不带 DEFAULT，靠回填 + 触发器 + DAO 维护
        conn.execute_batch("ALTER TABLE note_templates ADD COLUMN updated_at TEXT;")?;
    }

    let tx = conn.unchecked_transaction()?;
    tx.execute(
        "UPDATE prompt_templates SET stable_uuid = 'builtin:' || builtin_code
         WHERE stable_uuid IS NULL AND builtin_code IS NOT NULL",
        [],
    )?;
    for name in PRESET_NOTE_TEMPLATES {
        let stable = format!("preset:{}", name);
        tx.execute(
            "UPDATE note_templates SET stable_uuid = ?1
             WHERE id = (SELECT MIN(id) FROM note_templates WHERE name = ?2 AND stable_uuid IS NULL)
               AND NOT EXISTS (SELECT 1 FROM note_templates WHERE stable_uuid = ?1)",
            rusqlite::params![stable, name],
        )?;
    }
    tx.execute(
        "UPDATE note_templates SET updated_at = created_at WHERE updated_at IS NULL",
        [],
    )?;
    let mut filled = 0usize;
    for table in ["cards", "card_review_logs", "prompt_templates", "note_templates"] {
        let ids: Vec<i64> = {
            let mut stmt =
                tx.prepare(&format!("SELECT id FROM {} WHERE stable_uuid IS NULL", table))?;
            let rows = stmt.query_map([], |r| r.get::<_, i64>(0))?;
            rows.filter_map(|r| r.ok()).collect()
        };
        for id in ids {
            tx.execute(
                &format!("UPDATE {} SET stable_uuid = ?1 WHERE id = ?2", table),
                rusqlite::params![uuid::Uuid::new_v4().to_string(), id],
            )?;
            filled += 1;
        }
    }
    tx.commit()?;
    log::info!("[v92] 回填 {} 行 stable_uuid", filled);

    conn.execute_batch(&format!(
        "CREATE UNIQUE INDEX IF NOT EXISTS idx_cards_stable_uuid
            ON cards(stable_uuid) WHERE stable_uuid IS NOT NULL;
         CREATE UNIQUE INDEX IF NOT EXISTS idx_card_logs_stable_uuid
            ON card_review_logs(stable_uuid) WHERE stable_uuid IS NOT NULL;
         CREATE UNIQUE INDEX IF NOT EXISTS idx_prompt_templates_stable_uuid
            ON prompt_templates(stable_uuid) WHERE stable_uuid IS NOT NULL;
         CREATE UNIQUE INDEX IF NOT EXISTS idx_note_templates_stable_uuid
            ON note_templates(stable_uuid) WHERE stable_uuid IS NOT NULL;

         CREATE TRIGGER IF NOT EXISTS cards_fill_stable_uuid
         AFTER INSERT ON cards WHEN NEW.stable_uuid IS NULL
         BEGIN
             UPDATE cards SET stable_uuid = {uuid} WHERE id = NEW.id;
         END;
         CREATE TRIGGER IF NOT EXISTS card_logs_fill_stable_uuid
         AFTER INSERT ON card_review_logs WHEN NEW.stable_uuid IS NULL
         BEGIN
             UPDATE card_review_logs SET stable_uuid = {uuid} WHERE id = NEW.id;
         END;
         CREATE TRIGGER IF NOT EXISTS prompt_templates_fill_stable_uuid
         AFTER INSERT ON prompt_templates WHEN NEW.stable_uuid IS NULL
         BEGIN
             UPDATE prompt_templates SET stable_uuid = CASE
                 WHEN NEW.builtin_code IS NOT NULL THEN 'builtin:' || NEW.builtin_code
                 ELSE {uuid} END
             WHERE id = NEW.id;
         END;
         CREATE TRIGGER IF NOT EXISTS note_templates_fill_sync_cols
         AFTER INSERT ON note_templates WHEN NEW.stable_uuid IS NULL OR NEW.updated_at IS NULL
         BEGIN
             UPDATE note_templates SET
                 stable_uuid = COALESCE(NEW.stable_uuid, {uuid}),
                 updated_at = COALESCE(NEW.updated_at, NEW.created_at)
             WHERE id = NEW.id;
         END;

         CREATE TRIGGER IF NOT EXISTS prompt_templates_tombstone
         AFTER DELETE ON prompt_templates WHEN OLD.stable_uuid IS NOT NULL
         BEGIN
             INSERT OR REPLACE INTO sync_tombstones (kind, stable_uuid, deleted_at)
             VALUES ('prompt', OLD.stable_uuid, datetime('now', 'localtime'));
         END;
         CREATE TRIGGER IF NOT EXISTS note_templates_tombstone
         AFTER DELETE ON note_templates WHEN OLD.stable_uuid IS NOT NULL
         BEGIN
             INSERT OR REPLACE INTO sync_tombstones (kind, stable_uuid, deleted_at)
             VALUES ('note_template', OLD.stable_uuid, datetime('now', 'localtime'));
         END;",
        uuid = SQL_UUID_V4
    ))?;

    set_version(conn, 92)?;
    Ok(())
}

/// v92 -> v93：AI 会话置顶（`ai_conversations.is_pinned` + 排序索引）。
///
/// 只加列不建新表；克隆/分叉复用现有会话与消息表。
/// 索引按 `(is_pinned DESC, updated_at DESC)`，与 `list_ai_conversations` 的排序一致。
fn migrate_v92_to_v93(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v92 -> v93 (AI 会话置顶)");

    let cols = list_columns(conn, "ai_conversations")?;
    if !cols.iter().any(|c| c == "is_pinned") {
        conn.execute_batch(
            "ALTER TABLE ai_conversations ADD COLUMN is_pinned INTEGER NOT NULL DEFAULT 0;",
        )?;
    }

    conn.execute_batch(
        "CREATE INDEX IF NOT EXISTS idx_ai_conv_pinned
         ON ai_conversations(is_pinned DESC, updated_at DESC);",
    )?;

    set_version(conn, 93)?;
    Ok(())
}

/// v93 -> v94：语音识别术语词表（识别后纠错使用）。
///
/// `aliases` 存 JSON 数组文本；`term` 用 `COLLATE NOCASE` 唯一，
/// 避免 "Tauri" / "tauri" 重复录入。
fn migrate_v93_to_v94(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v93 -> v94 (ASR 术语词表)");

    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS asr_vocabulary (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            term TEXT NOT NULL COLLATE NOCASE,
            aliases TEXT NOT NULL DEFAULT '[]',
            created_at TEXT NOT NULL
        );
        CREATE UNIQUE INDEX IF NOT EXISTS idx_asr_vocabulary_term
            ON asr_vocabulary(term COLLATE NOCASE);",
    )?;

    set_version(conn, 94)?;
    Ok(())
}

/// v94 -> v95：同步后端 `last_error` + 凭据加密（局域网同步前置）。
///
/// - 补 `last_error / last_error_at`（同步失败持久化展示，LAN 主机状态也依赖）
/// - 遍历 webdav / s3，把凭据字段密封为 `enc:v1:`；失败只 warn，保持明文
///   （换机器 / 改主机名解不开时，DAO 会置空并打 `_secretUnreadable` 让用户重填）
fn migrate_v94_to_v95(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v94 -> v95 (同步后端 last_error + 凭据加密)");

    let cols = list_columns(conn, "sync_backends")?;
    if !cols.iter().any(|c| c == "last_error") {
        conn.execute_batch("ALTER TABLE sync_backends ADD COLUMN last_error TEXT;")?;
    }
    if !cols.iter().any(|c| c == "last_error_at") {
        conn.execute_batch("ALTER TABLE sync_backends ADD COLUMN last_error_at TEXT;")?;
    }

    let rows: Vec<(i64, String, String)> = {
        let mut stmt = conn.prepare(
            "SELECT id, kind, config_json FROM sync_backends WHERE kind IN ('webdav', 's3')",
        )?;
        let mapped = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
        mapped.collect::<rusqlite::Result<Vec<_>>>()?
    };
    let mut sealed_count = 0usize;
    for (id, kind, config) in rows {
        match super::sync_v1::seal_config_json(&kind, &config) {
            Ok(sealed) if sealed != config => {
                conn.execute(
                    "UPDATE sync_backends SET config_json = ?1 WHERE id = ?2",
                    rusqlite::params![sealed, id],
                )?;
                sealed_count += 1;
            }
            Ok(_) => {}
            Err(e) => {
                log::warn!(
                    "[migrate v95] 同步后端 #{} 凭据加密失败，保持明文: {}",
                    id,
                    e
                );
            }
        }
    }
    if sealed_count > 0 {
        log::info!("[migrate v95] 已加密 {} 个同步后端的凭据", sealed_count);
    }

    set_version(conn, 95)?;
    Ok(())
}

/// v95 -> v96：插件运行时生命周期、授权事实、卸载隔离。
///
/// - `plugins` 增加来源与完整性列：`install_source` / `package_hash` / `approved_hash`
///   （`content_hash` 仍保留入口文件哈希，向后兼容）
/// - `plugin_activation_generations`：每次启用递增代际，旧会话全部失效
/// - `plugin_authorizations`：授权事实绑定「安装 + 版本 + 能力 + 作用域」
/// - `plugin_uninstall_quarantine`：卸载先隔离再删除，支持恢复
fn migrate_v95_to_v96(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v95 -> v96 (插件生命周期/授权事实/卸载隔离)");

    conn.execute_batch(
        "-- plugins 来源与完整性
         ALTER TABLE plugins ADD COLUMN install_source TEXT NOT NULL DEFAULT 'local-dir';
         ALTER TABLE plugins ADD COLUMN package_hash TEXT NOT NULL DEFAULT '';
         ALTER TABLE plugins ADD COLUMN approved_hash TEXT NOT NULL DEFAULT '';

         -- 运行代际：启用时 +1，旧代际令牌一律失效
         CREATE TABLE IF NOT EXISTS plugin_activation_generations (
             plugin_id    TEXT PRIMARY KEY REFERENCES plugins(id) ON DELETE CASCADE,
             generation   INTEGER NOT NULL DEFAULT 0,
             activated_at TEXT,
             deactivated_at TEXT
         );

         -- 授权事实：能力 + 版本 + 作用域；升级时新增能力默认无授权
         CREATE TABLE IF NOT EXISTS plugin_authorizations (
             id          INTEGER PRIMARY KEY AUTOINCREMENT,
             plugin_id   TEXT NOT NULL REFERENCES plugins(id) ON DELETE CASCADE,
             version     TEXT NOT NULL,
             capability  TEXT NOT NULL,
             scope       TEXT NOT NULL DEFAULT '*',
             granted_at  TEXT NOT NULL DEFAULT (datetime('now','localtime')),
             UNIQUE(plugin_id, capability)
         );
         CREATE INDEX IF NOT EXISTS idx_plugin_authorizations_plugin
             ON plugin_authorizations(plugin_id);

         -- 卸载隔离区：先移动到隔离目录，再删数据库记录；可恢复
         CREATE TABLE IF NOT EXISTS plugin_uninstall_quarantine (
             id              INTEGER PRIMARY KEY AUTOINCREMENT,
             plugin_id       TEXT NOT NULL,
             version         TEXT NOT NULL,
             original_path   TEXT NOT NULL,
             quarantine_path TEXT NOT NULL,
             package_hash    TEXT NOT NULL DEFAULT '',
             quarantined_at  TEXT NOT NULL DEFAULT (datetime('now','localtime')),
             restored_at     TEXT
         );
         CREATE INDEX IF NOT EXISTS idx_plugin_quarantine_plugin
             ON plugin_uninstall_quarantine(plugin_id, restored_at);

         -- 已有授权回填为授权事实（版本取当前安装版本），避免升级后全部失效
         INSERT OR IGNORE INTO plugin_authorizations (plugin_id, version, capability, scope)
         SELECT pp.plugin_id, p.version, pp.permission, '*'
         FROM plugin_permissions pp
         JOIN plugins p ON p.id = pp.plugin_id
         WHERE pp.granted = 1;",
    )?;

    set_version(conn, 96)?;
    Ok(())
}

/// v96 -> v97：学术文献检索缓存。
///
/// 缓存开放学术 API（OpenAlex / Crossref / arXiv / Semantic Scholar）的分页结果，
/// 24h 内同源同查询复用，降低请求量、遵守平台的速率约定。
fn migrate_v96_to_v97(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v96 -> v97 (学术检索缓存)");

    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS reference_cache (
            source     TEXT NOT NULL,
            query_hash TEXT NOT NULL,
            page       INTEGER NOT NULL DEFAULT 1,
            payload    TEXT NOT NULL,
            fetched_at INTEGER NOT NULL,
            PRIMARY KEY (source, query_hash, page)
        );
        CREATE INDEX IF NOT EXISTS idx_reference_cache_fetched
            ON reference_cache(fetched_at);",
    )?;

    set_version(conn, 97)?;
    Ok(())
}

/// v97 -> v98：外部目录挂载支持子文件夹同步范围。
fn migrate_v97_to_v98(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v97 -> v98 (外部挂载子文件夹同步范围)");

    let cols = list_columns(conn, "external_mounts")?;
    if !cols.iter().any(|c| c == "sync_scope") {
        conn.execute_batch(
            "ALTER TABLE external_mounts ADD COLUMN sync_scope TEXT NOT NULL
             DEFAULT '{\"mode\":\"all\",\"paths\":[],\"rootFiles\":true}';",
        )?;
    }

    set_version(conn, 98)?;
    Ok(())
}

/// v98 -> v99：AI 对话的检索范围支持多文件夹。
///
/// 保留旧的 `scope_folder_id`（首项，兼容旧代码/旧数据），
/// 新增 `scope_folder_ids` 存 JSON 数组；迁移时把旧单值回填成单元素数组。
fn migrate_v98_to_v99(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v98 -> v99 (ai_conversations.scope_folder_ids 多文件夹范围)");

    let cols = list_columns(conn, "ai_conversations")?;
    if !cols.iter().any(|c| c == "scope_folder_ids") {
        conn.execute_batch(
            "ALTER TABLE ai_conversations ADD COLUMN scope_folder_ids TEXT NOT NULL DEFAULT '[]';",
        )?;
    }
    conn.execute(
        "UPDATE ai_conversations
            SET scope_folder_ids = '[' || scope_folder_id || ']'
          WHERE scope_folder_id IS NOT NULL
            AND (scope_folder_ids IS NULL OR scope_folder_ids = '' OR scope_folder_ids = '[]')",
        [],
    )?;

    set_version(conn, 99)?;
    Ok(())
}

/// v99 -> v100：Harness 借鉴——逐次写审批、审计、计划模式。
///
/// - `agent_approval_mode`：ask / auto / never，控制写工具是否逐次征求用户同意
/// - `agent_plan_mode` + `agent_plan_json`：会话级计划模式与待办清单
/// - `ai_approval_audit`：每次写工具审批的决策留痕（ask/auto/never 均记录）
fn migrate_v99_to_v100(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v99 -> v100 (AI 写审批 / 审计 / 计划模式)");

    let cols = list_columns(conn, "ai_conversations")?;
    if !cols.iter().any(|c| c == "agent_approval_mode") {
        conn.execute_batch(
            "ALTER TABLE ai_conversations ADD COLUMN agent_approval_mode TEXT NOT NULL DEFAULT 'ask';",
        )?;
    }
    if !cols.iter().any(|c| c == "agent_plan_mode") {
        conn.execute_batch(
            "ALTER TABLE ai_conversations ADD COLUMN agent_plan_mode INTEGER NOT NULL DEFAULT 0;",
        )?;
    }
    if !cols.iter().any(|c| c == "agent_plan_json") {
        conn.execute_batch("ALTER TABLE ai_conversations ADD COLUMN agent_plan_json TEXT;")?;
    }

    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS ai_approval_audit (
            id              INTEGER PRIMARY KEY AUTOINCREMENT,
            conversation_id INTEGER NOT NULL,
            tool_call_id    TEXT NOT NULL,
            tool_name       TEXT NOT NULL,
            args_json       TEXT NOT NULL DEFAULT '',
            decision        TEXT NOT NULL,
            created_at      TEXT NOT NULL DEFAULT (datetime('now', 'localtime'))
        );
        CREATE INDEX IF NOT EXISTS idx_ai_approval_conv
            ON ai_approval_audit(conversation_id, created_at DESC);",
    )?;

    set_version(conn, 100)?;
    Ok(())
}

/// v100 -> v101：加密文件夹
///
/// `folders.is_encrypted = 1`：这个文件夹（含子文件夹）里的文档一律加密，
/// 新建 / 移入的自动加密（见 services::folder_encrypt）。
/// 只是标记，不另设密码：加解密共用单篇文档的保险库主密码。
fn migrate_v100_to_v101(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v100 -> v101 (folders.is_encrypted 加密文件夹)");

    let cols = list_columns(conn, "folders")?;
    if !cols.iter().any(|c| c == "is_encrypted") {
        conn.execute_batch(
            "ALTER TABLE folders ADD COLUMN is_encrypted INTEGER NOT NULL DEFAULT 0;",
        )?;
    }
    set_version(conn, 101)?;
    Ok(())
}

/// v101 -> v102：Agent 工具授权持久化表
///
/// scope：session（本会话此类）/ shape（本会话参数指纹）/ project / global。
/// context_hash 为规范化参数 SHA-256；expires_at 可空（NULL = 不过期）。
fn migrate_v101_to_v102(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v101 -> v102 (ai_tool_permissions)");
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS ai_tool_permissions (
            id              INTEGER PRIMARY KEY AUTOINCREMENT,
            tool_name       TEXT NOT NULL,
            scope           TEXT NOT NULL,
            conversation_id INTEGER,
            context_hash    TEXT,
            allowed         INTEGER NOT NULL DEFAULT 1,
            expires_at      TEXT,
            created_at      TEXT NOT NULL DEFAULT (datetime('now', 'localtime'))
        );
        CREATE INDEX IF NOT EXISTS idx_ai_tool_permissions_lookup
            ON ai_tool_permissions(tool_name, scope, conversation_id, context_hash);",
    )?;
    set_version(conn, 102)?;
    Ok(())
}

/// v102 -> v103：Agent 回合检查点 + 会话持久化摘要
fn migrate_v102_to_v103(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v102 -> v103 (ai_turn_checkpoints / ai_conversation_summaries)");
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS ai_turn_checkpoints (
            id              INTEGER PRIMARY KEY AUTOINCREMENT,
            conversation_id INTEGER NOT NULL,
            turn_id         TEXT NOT NULL,
            state_json      TEXT NOT NULL,
            created_at      TEXT NOT NULL DEFAULT (datetime('now', 'localtime'))
        );
        CREATE INDEX IF NOT EXISTS idx_ai_turn_checkpoints_conv
            ON ai_turn_checkpoints(conversation_id, id DESC);

        CREATE TABLE IF NOT EXISTS ai_conversation_summaries (
            conversation_id     INTEGER PRIMARY KEY,
            summary             TEXT NOT NULL,
            through_message_id  INTEGER NOT NULL,
            updated_at          TEXT NOT NULL DEFAULT (datetime('now', 'localtime'))
        );",
    )?;
    set_version(conn, 103)?;
    Ok(())
}

/// v103 -> v104：Automations（定时 Agent 任务）
fn migrate_v103_to_v104(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v103 -> v104 (ai_automations)");
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS ai_automations (
            id              INTEGER PRIMARY KEY AUTOINCREMENT,
            name            TEXT NOT NULL,
            prompt          TEXT NOT NULL,
            schedule        TEXT NOT NULL,
            conversation_id INTEGER,
            model_id        INTEGER,
            enabled         INTEGER NOT NULL DEFAULT 1,
            last_run_at     TEXT,
            next_run_at     TEXT,
            created_at      TEXT NOT NULL DEFAULT (datetime('now', 'localtime')),
            updated_at      TEXT NOT NULL DEFAULT (datetime('now', 'localtime'))
        );
        CREATE INDEX IF NOT EXISTS idx_ai_automations_due
            ON ai_automations(enabled, next_run_at);",
    )?;
    set_version(conn, 104)?;
    Ok(())
}

/// v104 -> v105：文档 Archify 适用性分析结果缓存
///
/// - 每篇文档一行，主键 note_id 跟随 notes 级联删除
/// - content_hash + engine_version 用于复用 / 过期判定
fn migrate_v104_to_v105(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v104 -> v105 (note_archify_analysis)");
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS note_archify_analysis (
            note_id             INTEGER PRIMARY KEY REFERENCES notes(id) ON DELETE CASCADE,
            content_hash        TEXT NOT NULL,
            engine_version      TEXT NOT NULL DEFAULT 'rules-v1',
            has_archify         INTEGER NOT NULL DEFAULT 0,
            archify_block_count INTEGER NOT NULL DEFAULT 0,
            suitability         TEXT NOT NULL DEFAULT 'not_suitable',
            score               INTEGER NOT NULL DEFAULT 0,
            suggested_types     TEXT NOT NULL DEFAULT '[]',
            reasons             TEXT NOT NULL DEFAULT '[]',
            analyzed_at         TEXT NOT NULL DEFAULT (datetime('now','localtime'))
        );",
    )?;
    set_version(conn, 105)?;
    Ok(())
}

/// v105 -> v106：LLM 图谱分层抽取元数据 + 分块缓存
fn migrate_v105_to_v106(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v105 -> v106 (llm_graph hybrid extraction meta)");
    let run_cols = list_columns(conn, "llm_graph_runs")?;
    let alters: [(&str, &str); 4] = [
        ("extractor", "ALTER TABLE llm_graph_runs ADD COLUMN extractor TEXT NOT NULL DEFAULT 'llm';"),
        ("local_model_id", "ALTER TABLE llm_graph_runs ADD COLUMN local_model_id TEXT;"),
        ("escalated_chunks", "ALTER TABLE llm_graph_runs ADD COLUMN escalated_chunks INTEGER NOT NULL DEFAULT 0;"),
        ("total_chunks", "ALTER TABLE llm_graph_runs ADD COLUMN total_chunks INTEGER NOT NULL DEFAULT 0;"),
    ];
    for (name, sql) in alters {
        if !run_cols.iter().any(|c| c == name) {
            conn.execute_batch(sql)?;
        }
    }
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS llm_graph_chunk_cache (
            note_id        INTEGER NOT NULL,
            chunk_hash     TEXT NOT NULL,
            extractor      TEXT NOT NULL,
            model_id       TEXT NOT NULL,
            prompt_version INTEGER NOT NULL,
            payload_json   TEXT NOT NULL,
            updated_at     TEXT NOT NULL DEFAULT (datetime('now','localtime')),
            PRIMARY KEY (note_id, chunk_hash, extractor, model_id, prompt_version)
        );",
    )?;
    set_version(conn, 106)?;
    Ok(())
}

/// v106 -> v107：Archify 独立保存的框图（不写入原文档正文）
///
/// - 按 note_id 关联文档，跟随 notes 级联删除
/// - status: saved（已保存）/ draft（生成后自动落草的候选，每篇文档最多 1 条）
/// - ir_json: 规范化后的 architecture IR JSON
fn migrate_v106_to_v107(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v106 -> v107 (note_archify_diagrams)");
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS note_archify_diagrams (
            id           INTEGER PRIMARY KEY AUTOINCREMENT,
            note_id      INTEGER NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
            title        TEXT NOT NULL DEFAULT '',
            diagram_type TEXT NOT NULL DEFAULT 'architecture',
            ir_json      TEXT NOT NULL,
            status       TEXT NOT NULL DEFAULT 'saved',
            created_at   TEXT NOT NULL DEFAULT (datetime('now','localtime')),
            updated_at   TEXT NOT NULL DEFAULT (datetime('now','localtime'))
        );
        CREATE INDEX IF NOT EXISTS idx_note_archify_diagrams_note
            ON note_archify_diagrams(note_id, updated_at DESC);
        CREATE UNIQUE INDEX IF NOT EXISTS idx_note_archify_diagrams_single_draft
            ON note_archify_diagrams(note_id) WHERE status = 'draft';",
    )?;
    set_version(conn, 107)?;
    Ok(())
}

/// v107 -> v108：待办「分类」与文档「标签」完全合并
///
/// - `tags` 补 `icon` 列（待办分类原有字段）
/// - 新增 `task_tags`（任务-标签多对多，跟随 tasks/tags 级联删除）
/// - `task_categories` 全部迁入 `tags`：同名标签复用（保留标签原色/层级），
///   其余按原 color/icon/sort_order/created_at 新建；父分类关系二次回填
/// - `tasks.category_id` 的归属迁入 `task_tags`（每条任务每个旧分类一条边）
/// - 旧列 `tasks.category_id` 与旧表 `task_categories` 清空后保留（外键占位，不再有读写方）
fn migrate_v107_to_v108(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v107 -> v108 (task_categories 合并进 tags)");

    if !list_columns(conn, "tags")?.iter().any(|c| c == "icon") {
        conn.execute_batch("ALTER TABLE tags ADD COLUMN icon TEXT;")?;
    }
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS task_tags (
            task_id INTEGER NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
            tag_id  INTEGER NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
            PRIMARY KEY (task_id, tag_id)
        );
        CREATE INDEX IF NOT EXISTS idx_task_tags_tag ON task_tags(tag_id);",
    )?;

    let has_old_table: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='task_categories')",
            [],
            |row| row.get(0),
        )
        .unwrap_or(false);
    if !has_old_table {
        set_version(conn, 108)?;
        return Ok(());
    }

    struct OldCat {
        id: i64,
        name: String,
        color: String,
        icon: Option<String>,
        sort_order: i32,
        created_at: String,
        parent_id: Option<i64>,
    }
    let mut cats: Vec<OldCat> = Vec::new();
    {
        let has_parent = list_columns(conn, "task_categories")?
            .iter()
            .any(|c| c == "parent_id");
        let sql = if has_parent {
            "SELECT id, name, color, icon, sort_order, created_at, parent_id FROM task_categories ORDER BY id"
        } else {
            "SELECT id, name, color, icon, sort_order, created_at, NULL FROM task_categories ORDER BY id"
        };
        let mut stmt = conn.prepare(sql)?;
        let rows = stmt.query_map([], |row| {
            Ok(OldCat {
                id: row.get(0)?,
                name: row.get::<_, Option<String>>(1)?.unwrap_or_default(),
                color: row.get::<_, Option<String>>(2)?.unwrap_or_default(),
                icon: row.get(3)?,
                sort_order: row.get::<_, Option<i32>>(4)?.unwrap_or(0),
                created_at: row.get::<_, Option<String>>(5)?.unwrap_or_default(),
                parent_id: row.get(6)?,
            })
        })?;
        for r in rows {
            cats.push(r?);
        }
    }

    // 第一轮：建标签 / 复用同名标签
    let mut id_map: std::collections::HashMap<i64, i64> = std::collections::HashMap::new();
    for c in &cats {
        let name = c.name.trim();
        if name.is_empty() {
            continue;
        }
        let existing: Option<i64> = conn
            .query_row("SELECT id FROM tags WHERE name = ?1", [name], |row| row.get(0))
            .optional()?;
        let tag_id = match existing {
            Some(id) => id,
            None => {
                let color: Option<&str> = {
                    let t = c.color.trim();
                    if t.is_empty() {
                        None
                    } else {
                        Some(t)
                    }
                };
                conn.execute(
                    "INSERT INTO tags (name, color, icon, sort_order, created_at)
                     VALUES (?1, ?2, ?3, ?4, COALESCE(NULLIF(?5, ''), datetime('now','localtime')))",
                    rusqlite::params![name, color, c.icon, c.sort_order, c.created_at],
                )?;
                conn.last_insert_rowid()
            }
        };
        id_map.insert(c.id, tag_id);
    }
    // 第二轮：回填父子关系（父分类可能排在子分类之后）
    for c in &cats {
        let (Some(old_parent), Some(tag_id)) = (c.parent_id, id_map.get(&c.id).copied()) else {
            continue;
        };
        let Some(parent_tag) = id_map.get(&old_parent).copied() else {
            continue;
        };
        if parent_tag != tag_id {
            conn.execute(
                "UPDATE tags SET parent_id = ?1 WHERE id = ?2",
                rusqlite::params![parent_tag, tag_id],
            )?;
        }
    }
    // 任务归属迁移到 task_tags
    {
        let mut stmt =
            conn.prepare("SELECT id, category_id FROM tasks WHERE category_id IS NOT NULL")?;
        let pairs = stmt
            .query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        for (task_id, old_cat) in pairs {
            if let Some(tag_id) = id_map.get(&old_cat).copied() {
                conn.execute(
                    "INSERT OR IGNORE INTO task_tags (task_id, tag_id) VALUES (?1, ?2)",
                    rusqlite::params![task_id, tag_id],
                )?;
            }
        }
    }
    // 旧列 tasks.category_id 有外键指向 task_categories：
    // - 不能 DROP COLUMN（SQLite 拒绝删除带外键定义的列）
    // - 也不能 DROP TABLE task_categories：tasks 表定义里的 REFERENCES 仍会解析父表，
    //   丢掉父表后对 tasks 的任何写入都会报 "no such table: main.task_categories"
    // 因此旧列清空后保留、旧表清空后保留（不再有任何代码读写，纯外键占位）；
    // 归属关系已完整迁入 task_tags。
    conn.execute_batch(
        "UPDATE tasks SET category_id = NULL;
         DELETE FROM task_categories;
         DROP INDEX IF EXISTS idx_tasks_category;",
    )?;
    set_version(conn, 108)?;
    Ok(())
}

/// v108 -> v109：待办「项目」并入统一标签（项目 = kind='project' 的标签）
///
/// - `tags` 扩展项目所需列：kind / description / start_date / end_date /
///   archived / is_deleted / updated_at / stable_uuid
/// - `projects` 全部迁入 `tags`（同名标签直接升级为 kind='project'，保留原标签颜色与
///   文档关联；否则按原项目字段新建）
/// - `tasks.project_id` 的值重映射为对应 tag id（任务仍单选项目）
/// - 重建 `tasks` 表：去掉 `project_id` 对 `projects(id)` 的外键（改为逻辑关联
///   tags.id，不再依赖旧表）；废弃的 `category_id` 列保持原样（仍有查询读取占位）
/// - 删除 `projects` 与 `task_categories` 旧表
fn migrate_v108_to_v109(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v108 -> v109 (projects 合并进 tags)");

    // 迁移期间关闭外键校验：tasks.project_id 要重映射到 tags.id（旧 FK 仍指向 projects），
    // 且随后要重建 tasks 表。全流程结束后恢复 ON。
    conn.pragma_update(None, "foreign_keys", "OFF")?;

    // 1) tags 扩展列（幂等）
    let tag_cols = list_columns(conn, "tags")?;
    for (col, ddl) in [
        ("kind", "ALTER TABLE tags ADD COLUMN kind TEXT NOT NULL DEFAULT 'tag';"),
        ("description", "ALTER TABLE tags ADD COLUMN description TEXT;"),
        ("start_date", "ALTER TABLE tags ADD COLUMN start_date TEXT;"),
        ("end_date", "ALTER TABLE tags ADD COLUMN end_date TEXT;"),
        ("archived", "ALTER TABLE tags ADD COLUMN archived INTEGER NOT NULL DEFAULT 0;"),
        ("is_deleted", "ALTER TABLE tags ADD COLUMN is_deleted INTEGER NOT NULL DEFAULT 0;"),
        ("updated_at", "ALTER TABLE tags ADD COLUMN updated_at TEXT;"),
        ("stable_uuid", "ALTER TABLE tags ADD COLUMN stable_uuid TEXT;"),
    ] {
        if !tag_cols.iter().any(|c| c == col) {
            conn.execute_batch(ddl)?;
        }
    }
    conn.execute_batch(
        "CREATE INDEX IF NOT EXISTS idx_tags_kind ON tags(kind);
         CREATE INDEX IF NOT EXISTS idx_tags_stable_uuid
            ON tags(stable_uuid) WHERE stable_uuid IS NOT NULL;",
    )?;

    // 2) projects → tags(kind='project')
    let has_projects: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='projects')",
            [],
            |row| row.get(0),
        )
        .unwrap_or(false);
    if has_projects {
        struct OldProj {
            id: i64,
            name: String,
            description: Option<String>,
            color: String,
            start_date: Option<String>,
            end_date: Option<String>,
            archived: i32,
            sort_order: i32,
            created_at: String,
            updated_at: String,
            stable_uuid: Option<String>,
            is_deleted: i32,
        }
        let mut projs: Vec<OldProj> = Vec::new();
        {
            let pcols = list_columns(conn, "projects")?;
            if pcols.iter().any(|c| c == "is_deleted") {
                let mut stmt = conn.prepare(
                    "SELECT id, name, description, color, start_date, end_date, archived,
                            sort_order, created_at, updated_at, stable_uuid, is_deleted
                     FROM projects ORDER BY id",
                )?;
                let rows = stmt.query_map([], |row| {
                    Ok(OldProj {
                        id: row.get(0)?,
                        name: row.get::<_, Option<String>>(1)?.unwrap_or_default(),
                        description: row.get(2)?,
                        color: row.get::<_, Option<String>>(3)?.unwrap_or_default(),
                        start_date: row.get(4)?,
                        end_date: row.get(5)?,
                        archived: row.get::<_, Option<i32>>(6)?.unwrap_or(0),
                        sort_order: row.get::<_, Option<i32>>(7)?.unwrap_or(0),
                        created_at: row.get::<_, Option<String>>(8)?.unwrap_or_default(),
                        updated_at: row.get::<_, Option<String>>(9)?.unwrap_or_default(),
                        stable_uuid: row.get(10)?,
                        is_deleted: row.get::<_, Option<i32>>(11)?.unwrap_or(0),
                    })
                })?;
                for r in rows {
                    projs.push(r?);
                }
            }
        }
        let mut id_map: std::collections::HashMap<i64, i64> = std::collections::HashMap::new();
        for p in &projs {
            let name = p.name.trim();
            if name.is_empty() {
                continue;
            }
            let existing: Option<(i64, Option<String>)> = conn
                .query_row(
                    "SELECT id, color FROM tags WHERE name = ?1",
                    [name],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            let color = {
                let t = p.color.trim();
                if t.is_empty() { "#1677ff" } else { t }
            };
            let updated_at = {
                let t = p.updated_at.trim();
                if t.is_empty() { None } else { Some(t.to_string()) }
            };
            let tag_id = match existing {
                Some((tid, tcolor)) => {
                    // 同名标签升级为项目：保留标签已有颜色/关联，补齐项目专属字段
                    conn.execute(
                        "UPDATE tags SET kind = 'project',
                            description = COALESCE(description, ?2),
                            start_date = ?3, end_date = ?4,
                            archived = ?5, is_deleted = ?6,
                            updated_at = COALESCE(?7, updated_at),
                            stable_uuid = COALESCE(stable_uuid, ?8),
                            color = COALESCE(color, ?9)
                         WHERE id = ?1",
                        rusqlite::params![
                            tid,
                            p.description,
                            p.start_date,
                            p.end_date,
                            p.archived,
                            p.is_deleted,
                            updated_at,
                            p.stable_uuid,
                            color,
                        ],
                    )?;
                    let _ = tcolor;
                    tid
                }
                None => {
                    conn.execute(
                        "INSERT INTO tags (name, color, icon, sort_order, created_at,
                                           kind, description, start_date, end_date, archived,
                                           is_deleted, updated_at, stable_uuid)
                         VALUES (?1, ?2, NULL, ?3,
                                 COALESCE(NULLIF(?4, ''), datetime('now','localtime')),
                                 'project', ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                        rusqlite::params![
                            name,
                            color,
                            p.sort_order,
                            p.created_at,
                            p.description,
                            p.start_date,
                            p.end_date,
                            p.archived,
                            p.is_deleted,
                            updated_at,
                            p.stable_uuid,
                        ],
                    )?;
                    conn.last_insert_rowid()
                }
            };
            id_map.insert(p.id, tag_id);
        }
        // 3) 任务归属：旧 project id → 新 tag id
        {
            let mut stmt =
                conn.prepare("SELECT id, project_id FROM tasks WHERE project_id IS NOT NULL")?;
            let pairs = stmt
                .query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)))?
                .collect::<Result<Vec<_>, _>>()?;
            for (task_id, old_pid) in pairs {
                match id_map.get(&old_pid).copied() {
                    Some(new_id) => {
                        conn.execute(
                            "UPDATE tasks SET project_id = ?1 WHERE id = ?2",
                            rusqlite::params![new_id, task_id],
                        )?;
                    }
                    None => {
                        conn.execute(
                            "UPDATE tasks SET project_id = NULL WHERE id = ?1",
                            rusqlite::params![task_id],
                        )?;
                    }
                }
            }
        }
    }

    // 4) 重建 tasks：去掉项目外键（逻辑指向 tags.id）
    let rebuild = conn.execute_batch(
        "CREATE TABLE tasks_new (
            id                    INTEGER PRIMARY KEY AUTOINCREMENT,
            title                 TEXT NOT NULL,
            description           TEXT,
            priority              INTEGER NOT NULL DEFAULT 1,
            important             INTEGER NOT NULL DEFAULT 0,
            status                INTEGER NOT NULL DEFAULT 0,
            due_date              TEXT,
            completed_at          TEXT,
            created_at            TEXT NOT NULL DEFAULT (datetime('now','localtime')),
            updated_at            TEXT NOT NULL DEFAULT (datetime('now','localtime')),
            remind_before_minutes INTEGER,
            reminded_at           TEXT,
            repeat_kind           TEXT NOT NULL DEFAULT 'none',
            repeat_interval       INTEGER NOT NULL DEFAULT 1,
            repeat_weekdays       TEXT,
            repeat_until          TEXT,
            repeat_count          INTEGER,
            repeat_done_count     INTEGER NOT NULL DEFAULT 0,
            source_batch_id       TEXT,
            category_id           INTEGER,
            parent_task_id        INTEGER REFERENCES tasks(id) ON DELETE CASCADE,
            kanban_stage          TEXT NOT NULL DEFAULT 'todo',
            project_id            INTEGER,
            start_date            TEXT,
            stable_uuid           TEXT,
            is_deleted            INTEGER NOT NULL DEFAULT 0,
            snooze_until          TEXT
        );
        INSERT INTO tasks_new (
            id, title, description, priority, important, status, due_date, completed_at,
            created_at, updated_at, remind_before_minutes, reminded_at, repeat_kind,
            repeat_interval, repeat_weekdays, repeat_until, repeat_count, repeat_done_count,
            source_batch_id, category_id, parent_task_id, kanban_stage, project_id, start_date,
            stable_uuid, is_deleted, snooze_until
        )
        SELECT id, title, description, priority, important, status, due_date, completed_at,
               created_at, updated_at, remind_before_minutes, reminded_at, repeat_kind,
               repeat_interval, repeat_weekdays, repeat_until, repeat_count, repeat_done_count,
               source_batch_id, category_id, parent_task_id, kanban_stage, project_id, start_date,
               stable_uuid, is_deleted, snooze_until
        FROM tasks;
        DROP TABLE tasks;
        ALTER TABLE tasks_new RENAME TO tasks;
        CREATE INDEX IF NOT EXISTS idx_tasks_status ON tasks(status);
        CREATE INDEX IF NOT EXISTS idx_tasks_due_date ON tasks(due_date);
        CREATE INDEX IF NOT EXISTS idx_tasks_priority ON tasks(priority);
        CREATE INDEX IF NOT EXISTS idx_tasks_source_batch
            ON tasks(source_batch_id) WHERE source_batch_id IS NOT NULL;
        CREATE INDEX IF NOT EXISTS idx_tasks_parent
            ON tasks(parent_task_id) WHERE parent_task_id IS NOT NULL;
        CREATE INDEX IF NOT EXISTS idx_tasks_kanban_stage ON tasks(kanban_stage);
        CREATE INDEX IF NOT EXISTS idx_tasks_project
            ON tasks(project_id) WHERE project_id IS NOT NULL;
        CREATE UNIQUE INDEX IF NOT EXISTS idx_tasks_stable_uuid
            ON tasks(stable_uuid) WHERE stable_uuid IS NOT NULL;
        CREATE INDEX IF NOT EXISTS idx_tasks_is_deleted ON tasks(is_deleted);
        DROP TABLE IF EXISTS projects;
        DROP TABLE IF EXISTS task_categories;",
    );
    // 无论重建成败都要恢复外键开关；失败则向上返回
    let restore = conn.pragma_update(None, "foreign_keys", "ON");
    rebuild?;
    restore?;

    set_version(conn, 109)?;
    Ok(())
}

/// v90 -> v91：文件夹加入多端同步（空文件夹、改名、移动、删除、排序、颜色）。
///
/// - `folders` 加 `stable_uuid` / `updated_at`，回填存量
/// - `notes` 加 `folder_moved_at`：只把笔记挪到别的文件夹时内容 hash 不变，
///   同步据它判断「谁移动得更晚」
/// - 新增 `sync_tombstones`（文件夹 / 提示词 / 模板共用）
/// - 挂载镜像文件夹（`folders.mount_id` 非空）不参与同步：墓碑触发器排除它们
fn migrate_v90_to_v91(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v90 -> v91 (文件夹加入多端同步)");

    const SQL_UUID_V4: &str = "lower(hex(randomblob(4))) || '-' || lower(hex(randomblob(2))) || '-4' || \
        substr(lower(hex(randomblob(2))), 2) || '-' || substr('89ab', 1 + (abs(random()) % 4), 1) || \
        substr(lower(hex(randomblob(2))), 2) || '-' || lower(hex(randomblob(6)))";

    let cols = list_columns(conn, "folders")?;
    if !cols.iter().any(|c| c == "stable_uuid") {
        conn.execute_batch("ALTER TABLE folders ADD COLUMN stable_uuid TEXT;")?;
    }
    if !cols.iter().any(|c| c == "updated_at") {
        conn.execute_batch("ALTER TABLE folders ADD COLUMN updated_at TEXT;")?;
    }
    let note_cols = list_columns(conn, "notes")?;
    if !note_cols.iter().any(|c| c == "folder_moved_at") {
        conn.execute_batch("ALTER TABLE notes ADD COLUMN folder_moved_at TEXT;")?;
    }

    let tx = conn.unchecked_transaction()?;
    tx.execute(
        "UPDATE folders SET updated_at = created_at WHERE updated_at IS NULL",
        [],
    )?;
    let ids: Vec<i64> = {
        let mut stmt = tx.prepare("SELECT id FROM folders WHERE stable_uuid IS NULL")?;
        let rows = stmt.query_map([], |r| r.get::<_, i64>(0))?;
        rows.filter_map(|r| r.ok()).collect()
    };
    for id in &ids {
        tx.execute(
            "UPDATE folders SET stable_uuid = ?1 WHERE id = ?2",
            rusqlite::params![uuid::Uuid::new_v4().to_string(), id],
        )?;
    }
    tx.commit()?;
    log::info!("[v91] 回填 {} 个文件夹的 stable_uuid", ids.len());

    conn.execute_batch(&format!(
        "CREATE TABLE IF NOT EXISTS sync_tombstones (
             kind        TEXT NOT NULL,
             stable_uuid TEXT NOT NULL,
             deleted_at  TEXT NOT NULL,
             PRIMARY KEY (kind, stable_uuid)
         );

         CREATE UNIQUE INDEX IF NOT EXISTS idx_folders_stable_uuid
             ON folders(stable_uuid) WHERE stable_uuid IS NOT NULL;

         CREATE TRIGGER IF NOT EXISTS folders_fill_sync_cols
         AFTER INSERT ON folders WHEN NEW.stable_uuid IS NULL OR NEW.updated_at IS NULL
         BEGIN
             UPDATE folders SET
                 stable_uuid = COALESCE(NEW.stable_uuid, {uuid}),
                 updated_at = COALESCE(NEW.updated_at, datetime('now', 'localtime'))
             WHERE id = NEW.id;
         END;

         CREATE TRIGGER IF NOT EXISTS folders_touch_updated_at
         AFTER UPDATE OF name, parent_id, sort_order, color ON folders
         WHEN NEW.updated_at IS OLD.updated_at
          AND (NEW.name IS NOT OLD.name OR NEW.parent_id IS NOT OLD.parent_id
               OR NEW.sort_order IS NOT OLD.sort_order OR NEW.color IS NOT OLD.color)
         BEGIN
             UPDATE folders SET updated_at = datetime('now', 'localtime') WHERE id = NEW.id;
         END;

         -- 挂载镜像文件夹从未参与同步，删除挂载点时不能把它们的墓碑推给别的设备
         CREATE TRIGGER IF NOT EXISTS folders_tombstone
         AFTER DELETE ON folders WHEN OLD.stable_uuid IS NOT NULL AND OLD.mount_id IS NULL
         BEGIN
             INSERT OR REPLACE INTO sync_tombstones (kind, stable_uuid, deleted_at)
             VALUES ('folder', OLD.stable_uuid, datetime('now', 'localtime'));
         END;

         CREATE TRIGGER IF NOT EXISTS notes_folder_moved
         AFTER UPDATE OF folder_id ON notes
         WHEN OLD.folder_id IS NOT NEW.folder_id
         BEGIN
             UPDATE notes SET folder_moved_at = datetime('now', 'localtime') WHERE id = NEW.id;
         END;",
        uuid = SQL_UUID_V4
    ))?;

    set_version(conn, 91)?;
    Ok(())
}

fn migrate_v89_to_v90(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v89 -> v90 (字数改为编辑器口径)");

    conn.execute_batch(
        "
        DROP TRIGGER IF EXISTS notes_word_count_insert;
        DROP TRIGGER IF EXISTS notes_word_count_update;

        CREATE TRIGGER notes_word_count_insert AFTER INSERT ON notes BEGIN
            UPDATE notes SET word_count = kb_word_count(
                CASE WHEN new.note_type = 'whiteboard' THEN COALESCE(new.search_text, '') ELSE new.content END,
                new.is_encrypted)
            WHERE id = new.id;
        END;

        CREATE TRIGGER notes_word_count_update
        AFTER UPDATE OF content, is_encrypted, search_text, note_type ON notes BEGIN
            UPDATE notes SET word_count = kb_word_count(
                CASE WHEN new.note_type = 'whiteboard' THEN COALESCE(new.search_text, '') ELSE new.content END,
                new.is_encrypted)
            WHERE id = new.id;
        END;

        UPDATE notes SET word_count = kb_word_count(
            CASE WHEN note_type = 'whiteboard' THEN COALESCE(search_text, '') ELSE content END,
            is_encrypted);
        ",
    )?;

    set_version(conn, 90)?;
    Ok(())
}


fn encode_kb_asset_whitespace(content: &str) -> (String, bool) {
    use regex::Regex;
    use std::sync::OnceLock;
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r#"kb-asset://[^"'`)\]<>\r\n]*"#)
            .expect("正则字面量恒定，编译失败属于代码 BUG")
    });

    let mut changed = false;
    let new = re.replace_all(content, |caps: &regex::Captures<'_>| -> String {
        let m = caps.get(0).map(|x| x.as_str()).unwrap_or("");
        if m.contains(' ') || m.contains('\t') {
            changed = true;
            m.replace(' ', "%20").replace('\t', "%09")
        } else {
            m.to_string()
        }
    });
    (new.into_owned(), changed)
}


fn normalize_asset_urls_in_content(content: &str) -> (String, usize) {
    use regex::Regex;
    use std::sync::OnceLock;

    // `src="…"` / `href='…'`：引号种类分两个正则，因为 Rust regex 不支持反向引用配对引号
    static RE_ATTR_DQ: OnceLock<Regex> = OnceLock::new();
    static RE_ATTR_SQ: OnceLock<Regex> = OnceLock::new();
    // markdown 链接 / 图片目标：`](url)` 或 `](url "title")`
    static RE_MD: OnceLock<Regex> = OnceLock::new();

    let re_attr_dq = RE_ATTR_DQ.get_or_init(|| {
        Regex::new(r#"((?:src|href)\s*=\s*")([^"]+)(")"#)
            .expect("正则字面量恒定，编译失败属于代码 BUG")
    });
    let re_attr_sq = RE_ATTR_SQ.get_or_init(|| {
        Regex::new(r#"((?:src|href)\s*=\s*')([^']+)(')"#)
            .expect("正则字面量恒定，编译失败属于代码 BUG")
    });
    let re_md = RE_MD.get_or_init(|| {
        Regex::new(r#"(\]\()([^)\s]+)((?:\s+"[^"]*")?\))"#)
            .expect("正则字面量恒定，编译失败属于代码 BUG")
    });

    let mut count = 0usize;
    let mut out = content.to_string();

    for re in [re_attr_dq, re_attr_sq, re_md] {
        out = re
            .replace_all(&out, |caps: &regex::Captures<'_>| {
                let whole = caps.get(0).map(|m| m.as_str()).unwrap_or("").to_string();
                let (pre, url, post) = match (caps.get(1), caps.get(2), caps.get(3)) {
                    (Some(a), Some(b), Some(c)) => (a.as_str(), b.as_str(), c.as_str()),
                    _ => return whole,
                };
                match normalize_one_asset_url(url) {
                    Some(fixed) => {
                        count += 1;
                        format!("{}{}{}", pre, fixed, post)
                    }
                    None => whole,
                }
            })
            .into_owned();
    }

    (out, count)
}


fn normalize_one_asset_url(url: &str) -> Option<String> {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return None;
    }

    // 已经是 kb-asset://：只在 rel 仍是**绝对路径**时才修（v29 遗留的坏数据）
    if let Some(rel) = trimmed.strip_prefix("kb-asset://") {
        let decoded = urlencoding::decode(rel)
            .map(|c| c.into_owned())
            .unwrap_or_else(|_| rel.to_string());
        if !looks_absolute_path(&decoded) {
            return None; // 干净的相对路径，不动
        }
        let fixed = crate::services::asset_path::abs_to_rel(
            std::path::Path::new(&decoded),
            std::path::Path::new(""),
        )?;
        // 收敛后没变化 → 不计入改写
        if fixed == decoded {
            return None;
        }
        return Some(format!("kb-asset://{}", fixed));
    }

    // 剥协议 → 拿到本地绝对路径。`resolve_content_url` 已覆盖
    // file:// / asset://localhost/ / http://asset.localhost/ / 裸路径，
    // 并对真外链 / data: / blob: / 锚点 / mailto: 返回 None（这些不该动）。
    //
    // 传空 data_dir：迁移期拿不到运行期数据目录，也不需要——真正要的是
    // 下一步 abs_to_rel 按已知资产段截取。
    let abs = crate::services::asset_path::resolve_content_url(trimmed, std::path::Path::new(""))?;
    let rel = crate::services::asset_path::abs_to_rel(&abs, std::path::Path::new(""))?;
    Some(format!("kb-asset://{}", rel))
}


fn looks_absolute_path(s: &str) -> bool {
    let b = s.as_bytes();
    let has_drive =
        b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'/' || b[2] == b'\\');
    has_drive || s.starts_with('/') || s.starts_with(r"\\")
}

/// v109 -> v110：性能优化索引 + ANALYZE。
///
/// 背景（见 docs/plans/2026-12-25-performance-optimization.md）：
/// - notes 从未在导入后重新 ANALYZE，优化器误选布尔列低选择性索引（如 idx_notes_scratch），
///   导致「今日任务」「文档列表」全表扫描；
/// - 写作活力按 DATE(updated_at)=? 过滤，列上套函数索引失效；
/// - 首页统计/趋势缺少可用的覆盖/范围索引。
///
/// 索引均带精确 WHERE 谓词，查询侧需复用同一组谓词（is_deleted / ext_index_only 等）。
fn migrate_v109_to_v110(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v109 -> v110 (性能优化索引 + ANALYZE)");

    conn.execute_batch(
        "
        -- 写作活力 / 写作趋势：按 updated_at 范围扫描 + word_count 覆盖
        CREATE INDEX IF NOT EXISTS idx_notes_written
            ON notes(updated_at, word_count)
            WHERE is_deleted = 0 AND ext_index_only = 0;

        -- 日记任务：按 daily_date 定位当天/月历可见范围，保留 updated_at 排序
        CREATE INDEX IF NOT EXISTS idx_notes_daily_active
            ON notes(daily_date, updated_at DESC)
            WHERE is_daily = 1 AND is_deleted = 0;

        -- 文档列表：活跃正式文档按「置顶 + 更新时间」有序，避免临时 B-Tree 排序
        CREATE INDEX IF NOT EXISTS idx_notes_active_pinned
            ON notes(is_pinned DESC, updated_at DESC, id DESC)
            WHERE is_deleted = 0 AND is_hidden = 0 AND is_scratch = 0
              AND is_daily = 0 AND ext_missing = 0;

        -- 首页 Dashboard 统计：覆盖索引（index-only scan）
        CREATE INDEX IF NOT EXISTS idx_notes_stats
            ON notes(is_hidden, is_scratch, is_daily, ext_missing, word_count, updated_at)
            WHERE is_deleted = 0 AND ext_index_only = 0;

        -- 补统计信息：修复优化器在 notes 上误选低选择性索引的问题
        ANALYZE notes;
        ",
    )?;

    set_version(conn, 110)?;
    Ok(())
}

/// v110 -> v111：移除已废弃的「临时编辑」字段 `is_scratch` 及相关索引。
///
/// SQLite `DROP COLUMN` 要求该列不被任何索引 / 触发器 / 视图引用：
/// 1) 先删引用 is_scratch 的三个索引（idx_notes_scratch / active_pinned / stats）
/// 2) DROP COLUMN is_scratch
/// 3) 按去掉 is_scratch 后的列集重建 v110 的两个性能索引，并刷新统计信息
fn migrate_v110_to_v111(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v110 -> v111 (移除 is_scratch 临时编辑字段)");

    let cols = list_columns(conn, "notes")?;
    conn.execute_batch(
        "
        DROP INDEX IF EXISTS idx_notes_scratch;
        DROP INDEX IF EXISTS idx_notes_active_pinned;
        DROP INDEX IF EXISTS idx_notes_stats;
        ",
    )?;
    if cols.iter().any(|c| c == "is_scratch") {
        conn.execute_batch("ALTER TABLE notes DROP COLUMN is_scratch;")?;
    }
    conn.execute_batch(
        "
        CREATE INDEX IF NOT EXISTS idx_notes_active_pinned
            ON notes(is_pinned DESC, updated_at DESC, id DESC)
            WHERE is_deleted = 0 AND is_hidden = 0 AND is_daily = 0 AND ext_missing = 0;

        CREATE INDEX IF NOT EXISTS idx_notes_stats
            ON notes(is_hidden, is_daily, ext_missing, word_count, updated_at)
            WHERE is_deleted = 0 AND ext_index_only = 0;

        ANALYZE notes;
        ",
    )?;

    set_version(conn, 111)?;
    Ok(())
}

/// v111 -> v112：SAG 双轨文档索引内核（见 docs/plans/2026-12-26-sag-wiki-reimplementation.md）
///
/// - 磁盘文件是外部文档的唯一真相；SQLite 只存元数据、定位与可重建索引。
/// - `notes.kind` 区分 internal / external（正文仅 internal 落 `notes.content`）。
/// - `documents`：1:1 关联 notes 的外部文档元数据（路径身份 + hash/mtime/size + 状态）。
/// - `note_chunks`：只存定位与内容指纹，不存正文。
/// - `chunk_fts`：contentless FTS5，只存倒排；rowid 对齐 `note_chunks.id`。
/// - `conversions`：二进制转换产物路径映射（产物落盘 `.converted/`）。
/// - `chunk_embeddings`：chunk 级向量（派生层，不存文本副本）。
/// - `external_mounts` 增加 `builtin`（内置托管根）与 `status`（active / partial / error）。
///
/// 旧外部数据不做迁移：索引可完全从磁盘重建。
fn migrate_v111_to_v112(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v111 -> v112 (SAG 双轨文档索引内核)");

    let note_cols = list_columns(conn, "notes")?;
    if !note_cols.iter().any(|c| c == "kind") {
        conn.execute_batch("ALTER TABLE notes ADD COLUMN kind TEXT NOT NULL DEFAULT 'internal';")?;
        // 轻量回填：已有外部影子行标记为 external（不是数据迁移，只是标签对齐）
        conn.execute_batch(
            "UPDATE notes SET kind = 'external' WHERE storage_kind = 'external';",
        )?;
    }

    let mount_cols = list_columns(conn, "external_mounts")?;
    if !mount_cols.iter().any(|c| c == "builtin") {
        conn.execute_batch(
            "ALTER TABLE external_mounts ADD COLUMN builtin INTEGER NOT NULL DEFAULT 0;",
        )?;
    }
    if !mount_cols.iter().any(|c| c == "status") {
        conn.execute_batch(
            "ALTER TABLE external_mounts ADD COLUMN status TEXT NOT NULL DEFAULT 'active';",
        )?;
    }

    conn.execute_batch(
        "
        -- 外部文档元数据：1:1 关联 notes（notes 保留业务字段与内部笔记正文）
        CREATE TABLE IF NOT EXISTS documents (
            note_id       INTEGER PRIMARY KEY REFERENCES notes(id) ON DELETE CASCADE,
            root_id       INTEGER REFERENCES external_mounts(id) ON DELETE CASCADE,
            rel_path      TEXT NOT NULL,
            source_path   TEXT NOT NULL,
            source_type   TEXT NOT NULL,
            source_hash   TEXT NOT NULL,
            mtime         INTEGER NOT NULL DEFAULT 0,
            size          INTEGER NOT NULL DEFAULT 0,
            status        TEXT NOT NULL DEFAULT 'ok',
            index_status  TEXT NOT NULL DEFAULT 'pending',
            index_error   TEXT,
            indexed_at    TEXT
        );
        CREATE UNIQUE INDEX IF NOT EXISTS idx_documents_root_rel
            ON documents(root_id, rel_path);
        CREATE INDEX IF NOT EXISTS idx_documents_source_path
            ON documents(source_path);
        CREATE INDEX IF NOT EXISTS idx_documents_source_hash
            ON documents(source_hash);

        -- 统一 chunk 表：只存定位与指纹，不存正文
        CREATE TABLE IF NOT EXISTS note_chunks (
            id           INTEGER PRIMARY KEY AUTOINCREMENT,
            note_id      INTEGER NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
            chunk_index  INTEGER NOT NULL,
            source_type  TEXT NOT NULL,
            heading      TEXT NOT NULL DEFAULT '',
            locator      TEXT NOT NULL,
            start_line   INTEGER,
            end_line     INTEGER,
            content_hash TEXT NOT NULL,
            UNIQUE(note_id, chunk_index)
        );
        CREATE INDEX IF NOT EXISTS idx_note_chunks_note ON note_chunks(note_id);

        -- contentless FTS5：只存倒排，rowid 对齐 note_chunks.id
        CREATE VIRTUAL TABLE IF NOT EXISTS chunk_fts USING fts5(
            title, heading, body,
            content='', contentless_delete=1
        );

        -- note_chunks 级联删除（notes 删除 / 文档清理）时同步清理 FTS 行
        CREATE TRIGGER IF NOT EXISTS note_chunks_fts_delete AFTER DELETE ON note_chunks BEGIN
            DELETE FROM chunk_fts WHERE rowid = old.id;
        END;

        -- 二进制转换产物映射（产物落盘 .converted/，正文不镜像进 SQLite）
        CREATE TABLE IF NOT EXISTS conversions (
            source       TEXT NOT NULL,
            source_hash  TEXT NOT NULL,
            output       TEXT NOT NULL,
            output_hash  TEXT NOT NULL,
            valid        INTEGER NOT NULL DEFAULT 1,
            mtime        INTEGER NOT NULL DEFAULT 0,
            size         INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (source, source_hash)
        );

        -- chunk 级向量（纯向量，不存文本，可清空重建）
        CREATE TABLE IF NOT EXISTS chunk_embeddings (
            chunk_id   INTEGER NOT NULL REFERENCES note_chunks(id) ON DELETE CASCADE,
            model      TEXT NOT NULL,
            dim        INTEGER NOT NULL,
            vector     BLOB NOT NULL,
            created_at TEXT NOT NULL DEFAULT (datetime('now','localtime')),
            PRIMARY KEY (chunk_id, model)
        );
        ",
    )?;

    set_version(conn, 112)?;
    Ok(())
}

/// v112 -> v113：移除旧 `note_embeddings` 向量表（向量已切 `chunk_embeddings`）
///
/// 若旧表仍有数据，写入 `app_config.sag_vectors_need_reindex = 1`，
/// 启动时在 embedding 已启用的情况下自动全量重建 chunk 向量（旧数据不做迁移）。
fn migrate_v112_to_v113(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v112 -> v113 (移除 note_embeddings，向量层切 chunk_embeddings)");
    let table_exists: i64 = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='note_embeddings')",
        [],
        |r| r.get(0),
    )?;
    if table_exists != 0 {
        let has_rows: i64 = conn
            .query_row("SELECT EXISTS(SELECT 1 FROM note_embeddings LIMIT 1)", [], |r| {
                r.get(0)
            })
            .unwrap_or(0);
        if has_rows != 0 {
            let _ = conn.execute(
                "INSERT INTO app_config (key, value) VALUES ('sag_vectors_need_reindex', '1')
                 ON CONFLICT(key) DO UPDATE SET value = '1', updated_at = datetime('now','localtime')",
                [],
            );
        }
        conn.execute_batch("DROP TABLE IF EXISTS note_embeddings;")?;
    }
    set_version(conn, 113)?;
    Ok(())
}

/// v113 -> v114：移除旧 `notes_fts` 全文索引表与触发器（检索已统一走 `chunk_fts`）
fn migrate_v113_to_v114(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v113 -> v114 (移除旧 notes_fts)");
    conn.execute_batch(
        "DROP TRIGGER IF EXISTS notes_fts_insert;
         DROP TRIGGER IF EXISTS notes_fts_update;
         DROP TRIGGER IF EXISTS notes_fts_delete;
         DROP TABLE IF EXISTS notes_fts;",
    )?;
    set_version(conn, 114)?;
    Ok(())
}

/// v114 -> v115：清理旧模型列与残留数据
///
/// 1. 为尚无 `documents` 行的 legacy 挂载影子文档回填元数据；
/// 2. 清空未编辑（`content_hash == ext_indexed_hash`）的正文镜像，cached hash 对齐
///    `documents.source_hash`；用户未写回的编辑（hash 偏离）保留；
/// 3. 删除仅服务旧同步模型的列（`ext_*` 同步字段、`storage_kind`）及引用它们的索引；
/// 4. 按新列集重建性能索引并 ANALYZE。
///
/// 保留 `mount_id` / `ext_rel_path`（旧挂载 UI 身份兼容）、`source_file_path` /
/// `source_file_type`（前端查看器/写回兼容）、`last_writeback_mtime`（打开外部 md 写回冲突基线）。
fn migrate_v114_to_v115(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v114 -> v115 (清理旧外部同步模型字段)");

    let cols = list_columns(conn, "notes")?;
    // 幂等：全部旧列都在时才做回填/清理（重复跑迁移或已升级库安全）
    let has_legacy_cols = [
        "ext_rel_path",
        "ext_hash",
        "ext_mtime",
        "ext_size",
        "ext_missing",
        "ext_index_status",
        "ext_index_error",
        "ext_indexed_at",
        "ext_indexed_hash",
    ]
    .iter()
    .all(|c| cols.iter().any(|x| x == c));

    // 1) 回填 legacy 影子文档的 documents 行
    if has_legacy_cols {
        conn.execute_batch(
            "INSERT OR IGNORE INTO documents
                (note_id, root_id, rel_path, source_path, source_type, source_hash,
                 mtime, size, status, index_status, index_error, indexed_at)
             SELECT n.id, n.mount_id, n.ext_rel_path,
                    COALESCE(
                        NULLIF(n.source_file_path, ''),
                        rtrim(m.root_path, '/') || '/' || n.ext_rel_path
                    ),
                    COALESCE(NULLIF(n.source_file_type, ''), 'md'),
                    COALESCE(n.ext_hash, n.content_hash, ''),
                    COALESCE(n.ext_mtime, 0),
                    COALESCE(n.ext_size, 0),
                    CASE WHEN COALESCE(n.ext_missing, 0) = 1 THEN 'missing' ELSE 'ok' END,
                    COALESCE(NULLIF(n.ext_index_status, ''), 'pending'),
                    n.ext_index_error,
                    n.ext_indexed_at
               FROM notes n
               JOIN external_mounts m ON m.id = n.mount_id
              WHERE n.mount_id IS NOT NULL
                AND n.ext_rel_path IS NOT NULL
                AND n.is_deleted = 0
                AND NOT EXISTS (SELECT 1 FROM documents d WHERE d.note_id = n.id);",
        )?;
    }

    // 2) 清空未编辑的正文镜像（用户未写回编辑保留）
    if has_legacy_cols {
        conn.execute(
            "UPDATE notes
                SET content = '',
                    content_hash = COALESCE(
                        (SELECT d.source_hash FROM documents d WHERE d.note_id = notes.id),
                        content_hash
                    )
              WHERE TRIM(COALESCE(content, '')) <> ''
                AND EXISTS (SELECT 1 FROM documents d WHERE d.note_id = notes.id)
                AND NOT (
                    content_hash IS NOT NULL AND content_hash <> ''
                    AND ext_indexed_hash IS NOT NULL AND ext_indexed_hash <> ''
                    AND content_hash <> ext_indexed_hash
                )",
            [],
        )?;
    }

    // 3) 删除引用废弃列的索引并 DROP COLUMN
    conn.execute_batch(
        "DROP INDEX IF EXISTS idx_notes_storage_kind;
         DROP INDEX IF EXISTS idx_notes_written;
         DROP INDEX IF EXISTS idx_notes_active_pinned;
         DROP INDEX IF EXISTS idx_notes_stats;",
    )?;
    for col in [
        "ext_hash",
        "ext_mtime",
        "ext_size",
        "ext_indexed_hash",
        "ext_indexed_at",
        "ext_stale",
        "ext_index_status",
        "ext_index_error",
        "ext_missing",
        "ext_index_only",
        "storage_kind",
    ] {
        if cols.iter().any(|c| c == col) {
            conn.execute_batch(&format!("ALTER TABLE notes DROP COLUMN {col};"))?;
        }
    }

    // 4) 重建去掉废弃列后的性能索引
    conn.execute_batch(
        "CREATE INDEX IF NOT EXISTS idx_notes_written
            ON notes(updated_at, word_count)
            WHERE is_deleted = 0;
         CREATE INDEX IF NOT EXISTS idx_notes_active_pinned
            ON notes(is_pinned DESC, updated_at DESC, id DESC)
            WHERE is_deleted = 0 AND is_hidden = 0 AND is_daily = 0;
         CREATE INDEX IF NOT EXISTS idx_notes_stats
            ON notes(is_hidden, is_daily, word_count, updated_at)
            WHERE is_deleted = 0;
         ANALYZE notes;",
    )?;

    set_version(conn, 115)?;
    Ok(())
}

/// v115 -> v116：外部文档字数待回填
///
/// v115 清空外部文档正文镜像后，字数触发器把 `word_count` 算成了 0（正文已不落 SQLite）。
/// 新内核在索引时用抽取文本直写 `notes.word_count`（DocIndexService::build_index）。
/// 这里把字数丢失的外部文档标为 `index_status = 'pending'`，下次挂载扫描/监听对账时
/// 自动重建一次并补回正确字数（真·空文档不会重复触发）。
fn migrate_v115_to_v116(conn: &Connection) -> Result<(), AppError> {
    log::info!("数据库迁移: v115 -> v116 (外部文档字数回填)");
    conn.execute_batch(
        "UPDATE documents
            SET index_status = 'pending'
          WHERE index_status = 'ok'
            AND size > 0
            AND note_id IN (
                SELECT id FROM notes
                 WHERE kind = 'external'
                   AND word_count = 0
                   AND is_encrypted = 0
                   AND is_deleted = 0
            );",
    )?;
    set_version(conn, 116)?;
    Ok(())
}

#[cfg(test)]
mod migrate_v113_to_v114_tests {
    use super::*;

    #[test]
    fn drops_notes_fts_table_and_triggers() {
        let conn = Connection::open(":memory:").unwrap();
        conn.execute_batch(
            "CREATE TABLE notes (id INTEGER PRIMARY KEY, title TEXT, content TEXT, fts_body TEXT);
             CREATE VIRTUAL TABLE notes_fts USING fts5(title, fts_body);
             CREATE TRIGGER notes_fts_insert AFTER INSERT ON notes BEGIN
               INSERT INTO notes_fts(rowid, title, fts_body) VALUES (new.id, new.title, new.fts_body);
             END;
             CREATE TRIGGER notes_fts_update AFTER UPDATE ON notes BEGIN
               INSERT INTO notes_fts(notes_fts) VALUES('delete-all');
             END;
             CREATE TRIGGER notes_fts_delete AFTER DELETE ON notes BEGIN
               INSERT INTO notes_fts(notes_fts) VALUES('delete-all');
             END;",
        )
        .unwrap();
        conn.pragma_update(None, "user_version", 113).unwrap();

        migrate_v113_to_v114(&conn).unwrap();

        let tables: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='notes_fts'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(tables, 0, "notes_fts 表应已删除");
        let triggers: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='trigger' AND name LIKE 'notes_fts_%'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(triggers, 0, "notes_fts 触发器应已删除");
        assert_eq!(get_version(&conn).unwrap(), 114);
    }
}

#[cfg(test)]
mod word_count_v90_tests {
    //! v90：notes.word_count 与编辑器状态栏同口径

    use crate::database::Database;
    use crate::models::NoteInput;

    fn wc(db: &Database, id: i64) -> i64 {
        let conn = db.conn_lock().unwrap();
        conn.query_row("SELECT word_count FROM notes WHERE id = ?1", [id], |r| r.get(0))
            .unwrap()
    }

    fn note(db: &Database, content: &str) -> i64 {
        db.create_note(&NoteInput {
            title: "t".into(),
            content: content.into(),
            folder_id: None,
        })
        .unwrap()
        .id
    }

    #[test]
    fn trigger_counts_like_editor() {
        let db = Database::init(":memory:").unwrap();
        assert_eq!(wc(&db, note(&db, "<p><br></p>")), 0, "空笔记不该有字数");
        let id = note(&db, "## 标题\n**你好** world");
        assert_eq!(wc(&db, id), 5, "标题 2 + 你好 2 + world 1");

        db.update_note(
            id,
            &NoteInput {
                title: "t".into(),
                content: "一二三".into(),
                folder_id: None,
            },
        )
        .unwrap();
        assert_eq!(wc(&db, id), 3, "改正文要重算");

        {
            let conn = db.conn_lock().unwrap();
            conn.execute("UPDATE notes SET is_encrypted = 1 WHERE id = ?1", [id])
                .unwrap();
        }
        assert_eq!(wc(&db, id), 0, "加密笔记正文是密文，记 0");
    }
}



#[cfg(test)]
mod migrate_v112_to_v113_tests {
    //! v113：移除旧 note_embeddings 向量表

    use super::*;

    fn conn_at_112(with_legacy_row: bool) -> Connection {
        let conn = Connection::open(":memory:").unwrap();
        conn.execute_batch(
            "CREATE TABLE app_config (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL,
                created_at TEXT NOT NULL DEFAULT (datetime('now','localtime')),
                updated_at TEXT NOT NULL DEFAULT (datetime('now','localtime'))
             );
             CREATE TABLE note_embeddings (
                note_id INTEGER NOT NULL,
                chunk_index INTEGER NOT NULL,
                content TEXT NOT NULL DEFAULT '',
                vector BLOB NOT NULL,
                model TEXT NOT NULL,
                dim INTEGER NOT NULL,
                PRIMARY KEY (note_id, chunk_index)
             );",
        )
        .unwrap();
        if with_legacy_row {
            conn.execute(
                "INSERT INTO note_embeddings (note_id, chunk_index, vector, model, dim)
                 VALUES (1, 0, X'00000000', 'm', 4)",
                [],
            )
            .unwrap();
        }
        conn.pragma_update(None, "user_version", 112).unwrap();
        conn
    }

    #[test]
    fn drops_table_and_marks_reindex_when_legacy_rows_exist() {
        let conn = conn_at_112(true);
        migrate_v112_to_v113(&conn).unwrap();
        let exists: i64 = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='note_embeddings')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(exists, 0, "旧 note_embeddings 表应已删除");
        let flag: String = conn
            .query_row(
                "SELECT value FROM app_config WHERE key = 'sag_vectors_need_reindex'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(flag, "1", "有旧向量时应标记启动后全量重建");
        assert_eq!(get_version(&conn).unwrap(), 113);
    }

    #[test]
    fn drops_table_without_flag_when_empty() {
        let conn = conn_at_112(false);
        migrate_v112_to_v113(&conn).unwrap();
        let exists: i64 = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='note_embeddings')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(exists, 0);
        let n: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM app_config WHERE key = 'sag_vectors_need_reindex'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 0, "无旧向量不应写重建标记");
        assert_eq!(get_version(&conn).unwrap(), 113);
    }
}

#[cfg(test)]
mod migrate_v114_to_v115_tests {
    //! v115：回填 legacy 影子 documents、清空未编辑正文镜像、删除废弃列

    use super::*;

    fn conn_at_114() -> Connection {
        let conn = Connection::open(":memory:").unwrap();
        conn.execute_batch(
            "CREATE TABLE notes (
                id INTEGER PRIMARY KEY,
                title TEXT NOT NULL DEFAULT '',
                content TEXT NOT NULL DEFAULT '',
                content_hash TEXT,
                is_deleted INTEGER NOT NULL DEFAULT 0,
                is_hidden INTEGER NOT NULL DEFAULT 0,
                is_daily INTEGER NOT NULL DEFAULT 0,
                is_pinned INTEGER NOT NULL DEFAULT 0,
                word_count INTEGER NOT NULL DEFAULT 0,
                updated_at TEXT NOT NULL DEFAULT '',
                mount_id INTEGER,
                ext_rel_path TEXT,
                source_file_path TEXT,
                source_file_type TEXT,
                ext_hash TEXT,
                ext_mtime INTEGER,
                ext_size INTEGER,
                ext_indexed_hash TEXT,
                ext_indexed_at TEXT,
                ext_stale INTEGER NOT NULL DEFAULT 0,
                ext_index_status TEXT,
                ext_index_error TEXT,
                ext_missing INTEGER NOT NULL DEFAULT 0,
                ext_index_only INTEGER NOT NULL DEFAULT 0,
                storage_kind TEXT NOT NULL DEFAULT 'db'
             );
             CREATE INDEX idx_notes_storage_kind ON notes(storage_kind);
             CREATE INDEX idx_notes_written ON notes(updated_at, word_count)
                WHERE is_deleted = 0 AND ext_index_only = 0;
             CREATE INDEX idx_notes_active_pinned ON notes(is_pinned DESC, updated_at DESC, id DESC)
                WHERE is_deleted = 0 AND is_hidden = 0 AND is_daily = 0 AND ext_missing = 0;
             CREATE INDEX idx_notes_stats ON notes(is_hidden, is_daily, ext_missing, word_count, updated_at)
                WHERE is_deleted = 0 AND ext_index_only = 0;
             CREATE TABLE external_mounts (
                id INTEGER PRIMARY KEY,
                root_path TEXT NOT NULL,
                builtin INTEGER NOT NULL DEFAULT 0
             );
             CREATE TABLE documents (
                note_id INTEGER PRIMARY KEY,
                root_id INTEGER,
                rel_path TEXT NOT NULL,
                source_path TEXT NOT NULL,
                source_type TEXT NOT NULL,
                source_hash TEXT NOT NULL,
                mtime INTEGER NOT NULL DEFAULT 0,
                size INTEGER NOT NULL DEFAULT 0,
                status TEXT NOT NULL DEFAULT 'ok',
                index_status TEXT NOT NULL DEFAULT 'pending',
                index_error TEXT,
                indexed_at TEXT
             );
             INSERT INTO external_mounts (id, root_path, builtin) VALUES (1, 'C:/vault', 0);
             INSERT INTO notes (id, title, content, content_hash, mount_id, ext_rel_path,
                                source_file_type, ext_hash, ext_mtime, ext_size,
                                ext_indexed_hash, ext_index_status, ext_index_only, storage_kind)
             VALUES
               (1, 'A', 'mirror A', 'sha-a', 1, 'sub/a.md', 'md', 'sha-a', 10, 20,
                'sha-a', 'ok', 0, 'external'),
               (2, 'B', 'edited B', 'edited-hash', 1, 'b.md', 'md', 'base-hash', 11, 30,
                'base-hash', 'ok', 0, 'external'),
               (3, 'C', 'mirror C', 'sha-c', NULL, NULL, NULL, NULL, NULL, NULL,
                NULL, NULL, 0, 'db');",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO documents (note_id, root_id, rel_path, source_path, source_type,
                                    source_hash, mtime, size, status, index_status)
             VALUES (3, NULL, 'internal.md', '/x/internal.md', 'md', 'sha-c', 1, 2, 'ok', 'ok')",
            [],
        )
        .unwrap();
        conn.pragma_update(None, "user_version", 114).unwrap();
        conn
    }

    #[test]
    fn backfills_documents_clears_unedited_mirror_and_drops_columns() {
        let conn = conn_at_114();
        migrate_v114_to_v115(&conn).unwrap();

        // 1) legacy 影子回填 documents
        let doc_a: (i64, String, String, String, i64, i64, String) = conn
            .query_row(
                "SELECT root_id, rel_path, source_path, source_type, mtime, size, status
                   FROM documents WHERE note_id = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)),
            )
            .unwrap();
        assert_eq!(doc_a.0, 1);
        assert_eq!(doc_a.1, "sub/a.md");
        assert_eq!(doc_a.2, "C:/vault/sub/a.md");
        assert_eq!(doc_a.3, "md");
        assert_eq!(doc_a.4, 10);
        assert_eq!(doc_a.5, 20);
        assert_eq!(doc_a.6, "ok");
        let doc_b_count: i64 = conn
            .query_row("SELECT COUNT(*) FROM documents WHERE note_id = 2", [], |r| r.get(0))
            .unwrap();
        assert_eq!(doc_b_count, 1);

        // 2) 未编辑镜像清空并同步 cached hash；用户未写回编辑保留
        let (content_a, hash_a): (String, String) = conn
            .query_row(
                "SELECT content, content_hash FROM notes WHERE id = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(content_a, "", "未编辑影子正文镜像应清空");
        assert_eq!(hash_a, "sha-a");
        let (content_b, hash_b): (String, String) = conn
            .query_row(
                "SELECT content, content_hash FROM notes WHERE id = 2",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(content_b, "edited B", "用户编辑过的镜像应保留");
        assert_eq!(hash_b, "edited-hash");
        let content_c: String = conn
            .query_row("SELECT content FROM notes WHERE id = 3", [], |r| r.get(0))
            .unwrap();
        assert_eq!(content_c, "", "documents 内未编辑镜像也应清空");

        // 3) 废弃列已删除
        let cols = list_columns(&conn, "notes").unwrap();
        for col in [
            "ext_hash",
            "ext_mtime",
            "ext_size",
            "ext_indexed_hash",
            "ext_indexed_at",
            "ext_stale",
            "ext_index_status",
            "ext_index_error",
            "ext_missing",
            "ext_index_only",
            "storage_kind",
        ] {
            assert!(!cols.iter().any(|c| c == col), "列 {col} 应已删除");
        }
        assert!(cols.iter().any(|c| c == "mount_id"));
        assert!(cols.iter().any(|c| c == "ext_rel_path"));
        assert_eq!(get_version(&conn).unwrap(), 115);
    }
}

#[cfg(test)]
mod migrate_v115_to_v116_tests {
    //! v116：外部文档字数待回填 → documents.index_status 置 pending

    use super::*;

    fn conn_at_115() -> Connection {
        let conn = Connection::open(":memory:").unwrap();
        conn.execute_batch(
            "CREATE TABLE notes (
                id INTEGER PRIMARY KEY,
                kind TEXT NOT NULL DEFAULT 'internal',
                word_count INTEGER NOT NULL DEFAULT 0,
                is_encrypted INTEGER NOT NULL DEFAULT 0,
                is_deleted INTEGER NOT NULL DEFAULT 0
             );
             CREATE TABLE documents (
                note_id INTEGER PRIMARY KEY,
                size INTEGER NOT NULL DEFAULT 0,
                index_status TEXT NOT NULL DEFAULT 'pending'
             );
             INSERT INTO notes (id, kind, word_count, is_deleted) VALUES
               (1, 'external', 0, 0),
               (2, 'external', 123, 0),
               (3, 'internal', 0, 0),
               (4, 'external', 0, 1);
             INSERT INTO documents (note_id, size, index_status) VALUES
               (1, 100, 'ok'),
               (2, 100, 'ok'),
               (3, 100, 'ok'),
               (4, 100, 'ok');",
        )
        .unwrap();
        conn.pragma_update(None, "user_version", 115).unwrap();
        conn
    }

    #[test]
    fn marks_zero_word_external_docs_pending() {
        let conn = conn_at_115();
        migrate_v115_to_v116(&conn).unwrap();

        let status: Vec<(i64, String)> = conn
            .prepare("SELECT note_id, index_status FROM documents ORDER BY note_id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(status[0], (1, "pending".into()), "字数丢失的外部文档应标 pending");
        assert_eq!(status[1], (2, "ok".into()), "已有字数的文档不动");
        assert_eq!(status[2], (3, "ok".into()), "内部笔记不动");
        assert_eq!(status[3], (4, "ok".into()), "已删除文档不动");
        assert_eq!(get_version(&conn).unwrap(), 116);
    }
}
