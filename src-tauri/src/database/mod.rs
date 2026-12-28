pub mod agent;
pub mod ai;
pub mod archify_analysis;
pub mod archify_diagram;
pub mod asr;
pub mod automations;
pub mod cards;
pub mod cjk;
pub mod claude_agent;
pub mod chunks;
pub mod dataset;
pub mod dataset_query;
#[cfg(test)]
mod dataset_query_tests;
pub mod dataview;
pub mod documents;
pub mod edit_ops;
pub mod embedding;
pub mod extensions;
pub mod folders;
pub mod links;
pub mod llm_graph;
pub mod mcp_servers;
pub mod mounts;
pub mod note_attachments;
// 「笔记任务」：找正文含 Markdown 任务框的笔记
pub mod note_tasks;
pub mod notes;
pub mod plugins;
pub mod ppt_templates;
pub mod projects;
pub mod prompt;
pub mod push;
pub mod reference_cache;
pub mod research;
pub mod schema;
pub mod search;
pub mod session;
pub mod snapshots;
pub mod sync;
pub mod sync_content;
pub mod sync_v1;
pub mod tags;
pub mod task_attachments;
pub mod tasks;
pub mod templates;
pub mod text_health;
pub mod url_mapping;
pub mod whiteboard;

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use rusqlite::Connection;

use crate::error::AppError;
use crate::models::AppConfig;

/// 数据库封装，线程安全
pub struct Database {
    conn: Mutex<Connection>,
    /// 当前连接对应的磁盘文件路径（内存库 / 释放期间为 None）。
    path: Mutex<Option<String>>,
    /// 只读连接池（仅磁盘库；内存库为空，读回退主连接）。
    read_pool: Mutex<Vec<Arc<Mutex<Connection>>>>,
    /// 读连接轮询游标
    read_rr: AtomicUsize,
}

/// 只读连接池大小（与写连接分离，缓解扫描/索引期间读 IPC 被单连接锁阻塞）
const READ_POOL_SIZE: usize = 4;

/// 打开只读连接池：WAL 下多读连接并发；`query_only=ON` 防止任何写入。
fn open_read_pool(db_path: &str) -> Vec<Arc<Mutex<Connection>>> {
    let mut pool = Vec::with_capacity(READ_POOL_SIZE);
    for _ in 0..READ_POOL_SIZE {
        match Connection::open(db_path) {
            Ok(conn) => {
                let _ = conn.busy_timeout(std::time::Duration::from_secs(5));
                let _ = conn.pragma_update(None, "query_only", "ON");
                let _ = conn.pragma_update(None, "cache_size", -32000i64);
                let _ = conn.pragma_update(None, "mmap_size", 33_554_432i64);
                let _ = conn.pragma_update(None, "temp_store", "MEMORY");
                let _ = kb_core::plain_text::register_sql_functions(&conn);
                pool.push(Arc::new(Mutex::new(conn)));
            }
            Err(e) => log::warn!("[db] 打开只读连接失败（读池降级）: {}", e),
        }
    }
    pool
}

/// 外部二进制挂载文档判定 SQL（旧 `ext_index_only = 1` 语义）：
/// `documents` 属于非内置挂载根且源类型不是文本类。
pub(crate) fn external_index_only_sql(note_id_expr: &str) -> String {
    format!(
        "EXISTS (SELECT 1 FROM documents d JOIN external_mounts m ON m.id = d.root_id \
         WHERE d.note_id = {note_id_expr} AND m.builtin = 0 \
           AND d.source_type NOT IN ('md','markdown','txt','text'))"
    )
}

/// 外部文档缺失判定 SQL（旧 `ext_missing = 1` 语义）。
pub(crate) fn external_missing_sql(note_id_expr: &str) -> String {
    format!(
        "EXISTS (SELECT 1 FROM documents d WHERE d.note_id = {note_id_expr} AND d.status = 'missing')"
    )
}

fn file_backed(db_path: &str) -> Option<String> {
    if db_path.is_empty() || db_path == ":memory:" || db_path.starts_with("file::memory:") {
        None
    } else {
        Some(db_path.to_string())
    }
}

/// 升级前备份的文件名中缀：`app.db.before-upgrade-<时间戳>-v<旧版本>`
const BEFORE_UPGRADE_INFIX: &str = ".before-upgrade-";
/// 升级前备份保留份数（每份都是整库，多了占盘）
const BEFORE_UPGRADE_KEEP: usize = 2;

/// 用 `VACUUM INTO` 把库导出成一份完整单文件（绕开 WAL）。
/// 失败直接中止升级：本次启动会报错退出，但用户的库一个字节都没被改写。
fn backup_before_upgrade(
    conn: &Connection,
    db_path: &str,
    old_version: i32,
) -> Result<(), AppError> {
    let path = std::path::Path::new(db_path);
    let file_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| AppError::Custom("数据库路径异常，无法生成升级前备份名".into()))?;
    let dir = path
        .parent()
        .ok_or_else(|| AppError::Custom("数据库路径异常，无法定位所在目录".into()))?;

    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
    let target = dir.join(format!(
        "{}{}{}-v{}",
        file_name, BEFORE_UPGRADE_INFIX, stamp, old_version
    ));
    let _ = std::fs::remove_file(&target);
    let target_str = target.to_string_lossy().replace('\'', "''");
    conn.execute_batch(&format!("VACUUM INTO '{}'", target_str))
        .map_err(|e| {
            AppError::Custom(format!(
                "升级前备份数据库失败，已取消升级（原库未改动）: {}",
                e
            ))
        })?;
    log::info!("[db] 升级前已备份: {}", target.display());

    // 只留最近 N 份
    let prefix = format!("{}{}", file_name, BEFORE_UPGRADE_INFIX);
    let mut backups: Vec<std::path::PathBuf> = match std::fs::read_dir(dir) {
        Ok(entries) => entries
            .flatten()
            .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|s| s.to_str())
                    .map(|n| n.starts_with(&prefix))
                    .unwrap_or(false)
            })
            .collect(),
        Err(e) => {
            log::warn!("[db] 清理旧升级备份：读取目录失败 {}", e);
            return Ok(());
        }
    };
    if backups.len() <= BEFORE_UPGRADE_KEEP {
        return Ok(());
    }
    backups.sort();
    let drop_count = backups.len() - BEFORE_UPGRADE_KEEP;
    for old in backups.into_iter().take(drop_count) {
        if let Err(e) = std::fs::remove_file(&old) {
            log::warn!("[db] 清理旧升级备份 {} 失败: {}", old.display(), e);
        }
    }
    Ok(())
}

impl Database {
    /// 初始化数据库（创建或打开 + 自动迁移）
    pub fn init(db_path: &str) -> Result<Self, AppError> {
        // 必须先注册 sqlite-vec 扩展再打开连接，否则扩展不会自动加载到新连接。
        // 进程级一次性注册（Once 保证只执行一次），纯 C 静态编译，无 VC++ 运行时绑定。
        {
            use std::sync::Once;
            static REGISTER_VEC: Once = Once::new();
            REGISTER_VEC.call_once(|| unsafe {
                rusqlite::ffi::sqlite3_auto_extension(Some(std::mem::transmute(
                    sqlite_vec::sqlite3_vec_init as *const (),
                )));
            });
        }
        let conn = Connection::open(db_path)?;

        // 启用 WAL 模式提升并发性能
        conn.pragma_update(None, "journal_mode", "WAL")?;

        // 启用外键约束（SQLite 默认关闭，不开则 ON DELETE CASCADE 不生效）
        conn.pragma_update(None, "foreign_keys", "ON")?;

        // WAL 下 NORMAL 足够安全（只有断电可能丢最后一次事务），比 FULL 快 2~5 倍
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        // 负数表示 KB，-64000 = 64MB 内存页缓存，减少磁盘读取（默认 2MB 远远不够）
        conn.pragma_update(None, "cache_size", -64000)?;
        // 32MB 内存映射，加速大范围顺序读（例如文档列表、图谱）
        conn.pragma_update(None, "mmap_size", 33_554_432_i64)?;
        // 排序/临时表走内存，避免磁盘 I/O
        conn.pragma_update(None, "temp_store", "MEMORY")?;
        // 并发锁等待 5 秒再报 SQLITE_BUSY，避免瞬时冲突立即失败
        conn.busy_timeout(std::time::Duration::from_secs(5))?;

        // 升级前先留一份完整备份：迁移脚本有 bug 时这是唯一能原样回退的东西。
        // 备份失败就不升级 —— 宁可这次打不开并说清原因，也不在没有退路时改写用户的库。
        let old_version: i32 =
            conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if db_path != ":memory:" && old_version > 0 && old_version < schema::SCHEMA_VERSION {
            backup_before_upgrade(&conn, db_path, old_version)?;
        }

        // 执行 Schema 迁移
        schema::migrate(&conn)?;

        let read_pool = if file_backed(db_path).is_some() {
            open_read_pool(db_path)
        } else {
            Vec::new()
        };
        Ok(Self {
            conn: Mutex::new(conn),
            path: Mutex::new(file_backed(db_path)),
            read_pool: Mutex::new(read_pool),
            read_rr: AtomicUsize::new(0),
        })
    }

    /// 当前连接对应的磁盘文件路径。
    pub fn file_path(&self) -> Option<String> {
        self.path.lock().ok().and_then(|g| g.clone())
    }

    /// 获取数据库连接锁（供 Service 层复杂操作使用）
    pub fn conn_lock(&self) -> Result<std::sync::MutexGuard<'_, Connection>, AppError> {
        self.conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))
    }

    /// 通过只读连接池执行读查询；内存库或池为空时回退主连接。
    pub(crate) fn with_read_conn<T>(
        &self,
        f: impl FnOnce(&Connection) -> Result<T, AppError>,
    ) -> Result<T, AppError> {
        let arc = {
            let pool = self
                .read_pool
                .lock()
                .map_err(|e| AppError::Custom(e.to_string()))?;
            if pool.is_empty() {
                None
            } else {
                let idx = self.read_rr.fetch_add(1, Ordering::Relaxed) % pool.len();
                Some(pool[idx].clone())
            }
        };
        match arc {
            Some(arc) => {
                let conn = arc.lock().map_err(|e| AppError::Custom(e.to_string()))?;
                f(&conn)
            }
            None => {
                let conn = self.conn_lock()?;
                f(&conn)
            }
        }
    }

    /// 临时释放对 db 文件的所有占用：把 Connection 切到 `:memory:`，
    /// 让旧 connection（含 mmap + 文件句柄）被 drop。
    ///
    /// **使用场景**：Windows 上 SQLite 默认 mmap 持有 app.db 文件，
    /// 想用 `fs::File::create` 覆盖该文件会撞 `ERROR_USER_MAPPED_FILE` (1224)。
    /// 同步从 zip / WebDAV 拉取时必须先调本方法释放，覆盖完再 reopen 回真实路径。
    ///
    /// **重要**：调用方必须保证之后会调 `reopen()` 恢复真实 db；
    /// 否则后续所有 db 查询都会落到 `:memory:` 这个空库上。
    pub fn release(&self) -> Result<(), AppError> {
        let mut guard = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        // 切到 :memory: → 旧 connection 被 drop → 旧文件 mmap + handle 释放
        *guard = Connection::open_in_memory()?;
        if let Ok(mut p) = self.path.lock() {
            *p = None;
        }
        if let Ok(mut pool) = self.read_pool.lock() {
            pool.clear();
        }
        log::info!("[db] 临时释放真实 db 连接（已切到 :memory:）");
        Ok(())
    }

    /// 热重载数据库连接：drop 旧 Connection → 重新打开新文件。
    ///
    /// **使用场景**：从云端 / 本地 zip 导入快照时，`app.db` 文件被外部覆盖，
    /// 当前进程持有的旧 Connection 仍指向旧 inode（含 page cache + WAL 状态），
    /// 后续查询会拿到旧数据。导入完后调本方法热替换连接，无需重启应用。
    ///
    /// 实现要点：
    /// - 整个过程持有 Mutex，序列化所有读写，保证导入瞬间不会有并发查询拿到不一致数据
    /// - 重建后必须重跑 PRAGMA（init 里那一套）；不跑会丢 WAL/foreign_keys 等设置
    /// - 不跑 schema::migrate：导入的 db 已经是同版本/更高版本，跑 migrate 反而可能改坏
    pub fn reopen(&self, db_path: &str) -> Result<(), AppError> {
        let mut guard = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;

        // drop 旧连接（替换前手动 drop 让 OS 释放文件句柄；Mutex 替换语义本身也会 drop）
        let new_conn = Connection::open(db_path)?;

        // 重跑 PRAGMA（与 init 保持一致）
        new_conn.pragma_update(None, "journal_mode", "WAL")?;
        new_conn.pragma_update(None, "foreign_keys", "ON")?;
        new_conn.pragma_update(None, "synchronous", "NORMAL")?;
        new_conn.pragma_update(None, "cache_size", -64000)?;
        new_conn.pragma_update(None, "mmap_size", 33_554_432_i64)?;
        new_conn.pragma_update(None, "temp_store", "MEMORY")?;
        new_conn.busy_timeout(std::time::Duration::from_secs(5))?;
        // reopen 不跑 migrate（导入的库已是同版本），但字数触发器调用的 kb_word_count()
        // 是连接级函数，必须在这里补注册，否则导入后第一次写 notes 会报 no such function
        kb_core::plain_text::register_sql_functions(&new_conn)?;

        *guard = new_conn;
        if let Ok(mut p) = self.path.lock() {
            *p = file_backed(db_path);
        }
        if let Ok(mut pool) = self.read_pool.lock() {
            *pool = file_backed(db_path)
                .map(|p| open_read_pool(&p))
                .unwrap_or_default();
        }
        log::info!("[db] 已热重载数据库连接: {}", db_path);
        Ok(())
    }

    // ─── 配置 DAO ────────────────────────────────────

    /// 获取所有配置
    pub fn get_all_config(&self) -> Result<Vec<AppConfig>, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let mut stmt = conn.prepare("SELECT key, value FROM app_config ORDER BY key")?;
        let configs = stmt
            .query_map([], |row| {
                Ok(AppConfig {
                    key: row.get(0)?,
                    value: row.get(1)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(configs)
    }

    /// 获取单个配置
    pub fn get_config(&self, key: &str) -> Result<Option<String>, AppError> {
        self.with_read_conn(|conn| {
        let mut stmt = conn.prepare("SELECT value FROM app_config WHERE key = ?1")?;
        let result = stmt.query_row([key], |row| row.get::<_, String>(0)).ok();
        Ok(result)
        })
    }

    /// 批量获取配置（仅返回已存在的键）
    ///
    /// 模块配置抽屉一次需要读取多个 key，逐条 IPC 太碎；
    /// 这里用单条 IN 查询把往返次数压到 1 次。
    pub fn get_configs(&self, keys: &[String]) -> Result<HashMap<String, String>, AppError> {
        if keys.is_empty() {
            return Ok(HashMap::new());
        }

        self.with_read_conn(|conn| {

        let placeholders = std::iter::repeat("?")
            .take(keys.len())
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!(
            "SELECT key, value FROM app_config WHERE key IN ({placeholders})"
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(keys.iter()), |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;

        let mut result = HashMap::with_capacity(keys.len());
        for row in rows {
            let (key, value) = row?;
            result.insert(key, value);
        }
        Ok(result)
        })
    }

    /// 设置配置（upsert）
    pub fn set_config(&self, key: &str, value: &str) -> Result<(), AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        conn.execute(
            "INSERT INTO app_config (key, value, updated_at)
             VALUES (?1, ?2, datetime('now', 'localtime'))
             ON CONFLICT(key) DO UPDATE SET
               value = excluded.value,
               updated_at = excluded.updated_at",
            [key, value],
        )?;
        Ok(())
    }

    /// 批量写入配置（事务，全部成功或全部回滚）
    pub fn set_configs(&self, entries: &[AppConfig]) -> Result<(), AppError> {
        if entries.is_empty() {
            return Ok(());
        }

        let mut conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO app_config (key, value, updated_at)
                 VALUES (?1, ?2, datetime('now', 'localtime'))
                 ON CONFLICT(key) DO UPDATE SET
                   value = excluded.value,
                   updated_at = excluded.updated_at",
            )?;
            for entry in entries {
                stmt.execute([&entry.key, &entry.value])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    // ─── 统计 DAO ─────────────────────────────────────

    /// 获取首页统计数据
    ///
    /// 合并成 2 条 SQL：一次算 notes 相关（4 项），一次算 folders/tags/links 行数。
    /// 旧实现 6 次 query_row + `updated_at LIKE '2026-04-22%'` 会走全表扫描（字符串前缀匹配
    /// 不能命中 idx_notes_updated 索引），合并后锁持有时间显著降低。
    pub fn get_dashboard_stats(&self) -> Result<crate::models::DashboardStats, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;

        let today = chrono::Local::now().format("%Y-%m-%d").to_string();

        // 对 notes 的 4 个聚合用一次扫描完成。
        // total_notes / today_updated 与笔记列表（list_notes）同口径：排除隐藏 / 临时 / 日记 /
        // 外部索引文档，否则只点过「今日日记」的新用户首页显示「总数 1」而列表里一篇都没有。
        // 今日字数仍计入日记（属手写内容），只排除回收站 / 外部索引文档。
        // 四个聚合都要求 is_deleted=0 且 ext_index_only=0，把公共条件下推到 WHERE，
        // 才能命中部分覆盖索引 idx_notes_stats（index-only scan，不再全表回表）。
        let missing_sql = external_missing_sql("notes.id");
        let ext_only_sql = external_index_only_sql("notes.id");
        let stats_sql = format!(
            "SELECT
                COUNT(*) FILTER (WHERE is_hidden = 0 AND is_daily = 0 AND NOT {missing_sql}),
                COUNT(*) FILTER (WHERE is_hidden = 0 AND is_daily = 0 AND NOT {missing_sql}
                                 AND substr(updated_at, 1, 10) = ?1),
                COALESCE(SUM(word_count), 0),
                MAX(updated_at)
             FROM notes INDEXED BY idx_notes_stats
             WHERE is_deleted = 0 AND NOT {ext_only_sql}"
        );
        let (total_notes, today_updated, total_words, last_written_at): (
            usize,
            usize,
            usize,
            Option<String>,
        ) = conn.query_row(&stats_sql, [&today], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get::<_, i64>(2)? as usize,
                row.get(3)?,
            ))
        })?;

        let total_folders: usize =
            conn.query_row("SELECT COUNT(*) FROM folders", [], |row| row.get(0))?;
        let total_tags: usize =
            conn.query_row("SELECT COUNT(*) FROM tags", [], |row| row.get(0))?;
        let total_links: usize =
            conn.query_row("SELECT COUNT(*) FROM note_links", [], |row| row.get(0))?;

        Ok(crate::models::DashboardStats {
            total_notes,
            total_folders,
            total_tags,
            total_links,
            today_updated,
            total_words,
            last_written_at,
        })
    }

    /// 某天（本地日期 YYYY-MM-DD）编辑过的笔记。
    ///
    /// 口径和 [`get_writing_trend`](Self::get_writing_trend) 一致：按最后编辑日期算、含日记、
    /// 排除外部索引文档，这样点开热力图的格子，列出来的字数加起来就是格子上的数。
    pub fn list_notes_written_on(
        &self,
        date: &str,
    ) -> Result<crate::models::NotesOnDay, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        // 不用 DATE(updated_at)=?（列上套函数导致索引失效、全表扫描）；
        // 改为对原始 updated_at 的半开区间，命中 idx_notes_written。
        let start = format!("{} 00:00:00", date);
        let end = chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d")
            .ok()
            .and_then(|d| d.succ_opt())
            .map(|d| format!("{} 00:00:00", d.format("%Y-%m-%d")))
            .unwrap_or_else(|| format!("{} 23:59:59", date));
        let day_sql = format!(
            "SELECT id, title, word_count, is_daily, note_type, updated_at, is_hidden
             FROM notes INDEXED BY idx_notes_written
             WHERE is_deleted = 0
               AND NOT {}
               AND updated_at >= ?1
               AND updated_at < ?2
             ORDER BY updated_at DESC",
            external_index_only_sql("notes.id")
        );
        let mut stmt = conn.prepare(&day_sql)?;
        let rows = stmt
            .query_map([&start, &end], |row| {
                Ok((
                    crate::models::DayNoteItem {
                        id: row.get(0)?,
                        title: row.get(1)?,
                        word_count: row.get::<_, i64>(2)? as usize,
                        is_daily: row.get::<_, i32>(3)? != 0,
                        note_type: row.get(4)?,
                        updated_at: row.get(5)?,
                    },
                    row.get::<_, i32>(6)? != 0,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let hidden_count = rows.iter().filter(|(_, hidden)| *hidden).count();
        let notes = rows
            .into_iter()
            .filter(|(_, hidden)| !hidden)
            .map(|(n, _)| n)
            .collect();
        Ok(crate::models::NotesOnDay {
            notes,
            hidden_count,
        })
    }

    /// 获取最近 N 天的写作趋势
    pub fn get_writing_trend(
        &self,
        days: i32,
    ) -> Result<Vec<crate::models::DailyWritingStat>, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        // 覆盖索引 idx_notes_written 让范围过滤 + SUM(word_count) 走 index-only；
        // GROUP BY 只对过滤后的少量行做临时排序。
        let trend_sql = format!(
            "SELECT DATE(updated_at) as d, COUNT(*) as cnt, COALESCE(SUM(word_count), 0) as wc
             FROM notes INDEXED BY idx_notes_written
             WHERE is_deleted = 0
               AND NOT {}
               AND updated_at >= DATE('now', 'localtime', ?1)
             GROUP BY d
             ORDER BY d",
            external_index_only_sql("notes.id")
        );
        let mut stmt = conn.prepare(&trend_sql)?;
        let offset = format!("-{} days", days);
        let stats = stmt
            .query_map([&offset], |row| {
                Ok(crate::models::DailyWritingStat {
                    date: row.get(0)?,
                    note_count: row.get(1)?,
                    word_count: row.get(2)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(stats)
    }

    /// 删除配置
    pub fn delete_config(&self, key: &str) -> Result<bool, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let affected = conn.execute("DELETE FROM app_config WHERE key = ?1", [key])?;
        Ok(affected > 0)
    }
}

#[cfg(test)]
mod config_batch_tests {
    use super::*;
    use crate::models::AppConfig;

    #[test]
    fn batch_config_roundtrip() {
        let db = Database::init(":memory:").expect("init db");
        let entries = vec![
            AppConfig {
                key: "module.notes.auto_save_interval".into(),
                value: "45".into(),
            },
            AppConfig {
                key: "module.notes.show_word_count".into(),
                value: "1".into(),
            },
        ];

        db.set_configs(&entries).expect("set_configs");

        let got = db
            .get_configs(&[
                "module.notes.auto_save_interval".into(),
                "module.notes.show_word_count".into(),
                "module.notes.missing".into(),
            ])
            .expect("get_configs");

        assert_eq!(
            got.get("module.notes.auto_save_interval").map(String::as_str),
            Some("45")
        );
        assert_eq!(
            got.get("module.notes.show_word_count").map(String::as_str),
            Some("1")
        );
        assert!(!got.contains_key("module.notes.missing"));
    }

    #[test]
    fn set_configs_overwrites_existing() {
        let db = Database::init(":memory:").expect("init db");
        db.set_config("module.notes.default_sort", "old").unwrap();

        db.set_configs(&[AppConfig {
            key: "module.notes.default_sort".into(),
            value: "new".into(),
        }])
        .unwrap();

        assert_eq!(
            db.get_config("module.notes.default_sort").unwrap().as_deref(),
            Some("new")
        );
    }
}

#[cfg(test)]
mod upgrade_backup_tests {
    use super::*;

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "kb_upgrade_bak_{}_{}_{}",
            tag,
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn backup_created_before_schema_upgrade() {
        let dir = temp_dir("one");
        let db_path = dir.join("app.db");
        let path_str = db_path.to_string_lossy().to_string();

        // 先建当前版本的库，再把版本拨回上一版，模拟「旧库升级」
        let db = Database::init(&path_str).unwrap();
        {
            let conn = db.conn_lock().unwrap();
            conn.pragma_update(None, "user_version", schema::SCHEMA_VERSION - 1)
                .unwrap();
        }
        drop(db);

        let db = Database::init(&path_str).unwrap();
        drop(db);

        let names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        assert!(
            names.iter().any(|n| {
                n.contains(".before-upgrade-")
                    && n.ends_with(&format!("-v{}", schema::SCHEMA_VERSION - 1))
            }),
            "升级前应留一份完整备份: {names:?}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn no_backup_when_version_current() {
        let dir = temp_dir("current");
        let db_path = dir.join("app.db");
        let path_str = db_path.to_string_lossy().to_string();
        drop(Database::init(&path_str).unwrap());
        drop(Database::init(&path_str).unwrap());

        let names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        assert!(
            names.iter().all(|n| !n.contains(".before-upgrade-")),
            "版本已最新不应产生备份: {names:?}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod read_pool_bench {
    use super::*;
    use crate::models::NoteInput;
    use std::sync::atomic::{AtomicBool, Ordering as AOrd};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    fn measure(db: &Arc<Database>, with_writer: bool) -> Vec<Duration> {
        let stop = Arc::new(AtomicBool::new(false));
        let lat = Arc::new(std::sync::Mutex::new(Vec::<Duration>::new()));
        let writer = if with_writer {
            let db = db.clone();
            let stop = stop.clone();
            Some(std::thread::spawn(move || {
                let mut i = 0usize;
                while !stop.load(AOrd::Relaxed) {
                    let _ = db.update_note(
                        (i % 200) as i64 + 1,
                        &NoteInput {
                            title: format!("w{}", i % 50),
                            content: format!("updated {} lorem ipsum", i),
                            folder_id: None,
                        },
                    );
                    i += 1;
                }
            }))
        } else {
            None
        };
        let mut handles = Vec::new();
        for _ in 0..4 {
            let db = db.clone();
            let lat = lat.clone();
            handles.push(std::thread::spawn(move || {
                let deadline = Instant::now() + Duration::from_millis(800);
                while Instant::now() < deadline {
                    let t = Instant::now();
                    let _ = db.list_notes(
                        None, None, 1, 50, false, true, None, None, true, false, None, true,
                    );
                    lat.lock().unwrap().push(t.elapsed());
                }
            }));
        }
        for h in handles {
            let _ = h.join();
        }
        stop.store(true, AOrd::Relaxed);
        if let Some(w) = writer {
            let _ = w.join();
        }
        let v = lat.lock().unwrap().clone();
        v
    }

    fn pct(v: &[Duration], p: f64) -> Duration {
        let mut s = v.to_vec();
        s.sort();
        s[((s.len().saturating_sub(1)) as f64 * p) as usize]
    }

    #[test]
    #[ignore]
    fn bench_read_latency_under_write_contention() {
        let dir = std::env::temp_dir().join(format!("kb_read_pool_bench_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("app.db").to_string_lossy().to_string();
        let db = Arc::new(Database::init(&db_path).unwrap());
        for i in 0..300 {
            db.create_note(&NoteInput {
                title: format!("n{i}"),
                content: format!("body {i} lorem ipsum"),
                folder_id: None,
            })
            .unwrap();
        }
        let base = measure(&db, false);
        let cont = measure(&db, true);
        println!(
            "[bench] reads={}/{} baseline p50={:?} p95={:?} max={:?} | contended p50={:?} p95={:?} max={:?}",
            base.len(),
            cont.len(),
            pct(&base, 0.50),
            pct(&base, 0.95),
            pct(&base, 1.0),
            pct(&cont, 0.50),
            pct(&cont, 0.95),
            pct(&cont, 1.0),
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
