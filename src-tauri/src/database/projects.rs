use rusqlite::{params, ErrorCode, OptionalExtension};

use crate::error::AppError;
use crate::models::{CreateProjectInput, Project, UpdateProjectInput};

/// v109：待办「项目」并入统一标签表 tags（`kind = 'project'`）。
/// 本文件的所有读写都落在 tags 上；`Project` 结构体保留为面向调用方的视图。
/// 任务归属仍单选：`tasks.project_id` 存对应标签 id（无外键，逻辑关联）。
fn translate_project_name_conflict(err: rusqlite::Error, name: &str) -> AppError {
    if let rusqlite::Error::SqliteFailure(ref ffi, _) = err {
        if ffi.code == ErrorCode::ConstraintViolation {
            return AppError::InvalidInput(format!("名称「{}」已被现有标签/项目占用", name));
        }
    }
    AppError::Database(err)
}

impl super::Database {
    /// 列出所有项目（带任务计数）；可按 archived 过滤。
    ///
    /// - `include_archived=false`：只列出未归档（首页默认行为）
    /// - `include_archived=true`：含已归档（设置/归档管理页用）
    pub fn list_projects(&self, include_archived: bool) -> Result<Vec<Project>, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let where_sql = if include_archived {
            "WHERE t.kind = 'project' AND t.is_deleted = 0"
        } else {
            "WHERE t.kind = 'project' AND t.is_deleted = 0 AND t.archived = 0"
        };
        let sql = format!(
            "SELECT t.id, t.name, t.description, COALESCE(t.color, '#1677ff'),
                    t.start_date, t.end_date,
                    t.archived, t.sort_order, t.created_at,
                    COALESCE(t.updated_at, t.created_at),
                    t.stable_uuid, t.is_deleted,
                    COALESCE(SUM(CASE WHEN tk.status = 0 THEN 1 ELSE 0 END), 0) AS active_cnt,
                    COALESCE(SUM(CASE WHEN tk.status = 1 THEN 1 ELSE 0 END), 0) AS done_cnt
             FROM tags t
             LEFT JOIN tasks tk ON tk.project_id = t.id AND tk.parent_task_id IS NULL AND tk.is_deleted = 0
             {}
             GROUP BY t.id
             ORDER BY t.archived ASC, t.sort_order ASC, t.id ASC",
            where_sql,
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt
            .query_map([], |row| {
                Ok(Project {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    description: row.get(2)?,
                    color: row.get(3)?,
                    start_date: row.get(4)?,
                    end_date: row.get(5)?,
                    archived: row.get::<_, i32>(6)? != 0,
                    sort_order: row.get(7)?,
                    created_at: row.get(8)?,
                    updated_at: row.get(9)?,
                    stable_uuid: row.get(10)?,
                    is_deleted: row.get::<_, i32>(11)? != 0,
                    active_task_count: row.get(12)?,
                    done_task_count: row.get(13)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// 获取单个项目（含任务计数）
    pub fn get_project(&self, id: i64) -> Result<Option<Project>, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let project = conn
            .query_row(
                "SELECT t.id, t.name, t.description, COALESCE(t.color, '#1677ff'),
                        t.start_date, t.end_date,
                        t.archived, t.sort_order, t.created_at,
                        COALESCE(t.updated_at, t.created_at),
                        t.stable_uuid, t.is_deleted,
                        COALESCE((SELECT COUNT(*) FROM tasks
                                  WHERE project_id = t.id AND parent_task_id IS NULL
                                    AND is_deleted = 0 AND status = 0), 0),
                        COALESCE((SELECT COUNT(*) FROM tasks
                                  WHERE project_id = t.id AND parent_task_id IS NULL
                                    AND is_deleted = 0 AND status = 1), 0)
                 FROM tags t
                 WHERE t.id = ?1 AND t.kind = 'project' AND t.is_deleted = 0",
                params![id],
                |row| {
                    Ok(Project {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        description: row.get(2)?,
                        color: row.get(3)?,
                        start_date: row.get(4)?,
                        end_date: row.get(5)?,
                        archived: row.get::<_, i32>(6)? != 0,
                        sort_order: row.get(7)?,
                        created_at: row.get(8)?,
                        updated_at: row.get(9)?,
                        stable_uuid: row.get(10)?,
                        is_deleted: row.get::<_, i32>(11)? != 0,
                        active_task_count: row.get(12)?,
                        done_task_count: row.get(13)?,
                    })
                },
            )
            .optional()?;
        Ok(project)
    }

    /// 创建项目 = 在 tags 中新建一条 kind='project' 的标签（名称与普通标签共享全局唯一）。
    pub fn create_project(&self, input: CreateProjectInput) -> Result<i64, AppError> {
        let name = input.name.trim();
        if name.is_empty() {
            return Err(AppError::InvalidInput("项目名称不能为空".into()));
        }
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let color = input
            .color
            .as_deref()
            .filter(|c| !c.trim().is_empty())
            .unwrap_or("#1677ff")
            .to_string();
        let uuid = uuid::Uuid::new_v4().to_string();
        conn.execute(
            "INSERT INTO tags (name, color, kind, description, start_date, end_date,
                               stable_uuid, updated_at)
             VALUES (?1, ?2, 'project', ?3, ?4, ?5, ?6, datetime('now','localtime'))",
            params![
                name,
                color,
                input.description,
                input.start_date,
                input.end_date,
                uuid,
            ],
        )
        .map_err(|e| translate_project_name_conflict(e, name))?;
        Ok(conn.last_insert_rowid())
    }

    /// 同步 pull 端用：按远端 UUID 创建项目标签，保证多端 ID 稳定。
    #[allow(dead_code)]
    pub fn create_project_with_uuid(
        &self,
        input: &CreateProjectInput,
        stable_uuid: &str,
        archived: bool,
        sort_order: i32,
        updated_at_override: Option<&str>,
    ) -> Result<i64, AppError> {
        let name = input.name.trim();
        if name.is_empty() {
            return Err(AppError::InvalidInput("项目名称不能为空".into()));
        }
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let color = input
            .color
            .as_deref()
            .filter(|c| !c.trim().is_empty())
            .unwrap_or("#1677ff")
            .to_string();
        // updated_at_override：pull 端用远端 entry 的 updated_at，避免同步震荡
        if let Some(ts) = updated_at_override {
            conn.execute(
                "INSERT INTO tags (name, color, kind, description, start_date, end_date,
                                   archived, sort_order, stable_uuid, created_at, updated_at)
                 VALUES (?1, ?2, 'project', ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)",
                params![
                    name,
                    color,
                    input.description,
                    input.start_date,
                    input.end_date,
                    if archived { 1 } else { 0 },
                    sort_order,
                    stable_uuid,
                    ts,
                ],
            )
            .map_err(|e| translate_project_name_conflict(e, name))?;
        } else {
            conn.execute(
                "INSERT INTO tags (name, color, kind, description, start_date, end_date,
                                   archived, sort_order, stable_uuid, updated_at)
                 VALUES (?1, ?2, 'project', ?3, ?4, ?5, ?6, ?7, ?8, datetime('now','localtime'))",
                params![
                    name,
                    color,
                    input.description,
                    input.start_date,
                    input.end_date,
                    if archived { 1 } else { 0 },
                    sort_order,
                    stable_uuid,
                ],
            )
            .map_err(|e| translate_project_name_conflict(e, name))?;
        }
        Ok(conn.last_insert_rowid())
    }

    /// 按 stable_uuid 找本地项目 id（sync pull 端用）。
    #[allow(dead_code)]
    pub fn get_project_id_by_stable_uuid(
        &self,
        stable_uuid: &str,
    ) -> Result<Option<i64>, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let id: Option<i64> = conn
            .query_row(
                "SELECT id FROM tags WHERE kind = 'project' AND stable_uuid = ?1",
                params![stable_uuid],
                |row| row.get(0),
            )
            .optional()?;
        Ok(id)
    }

    /// 同步层用：列出所有项目标签（含 is_deleted=1 的墓碑）。
    #[allow(dead_code)]
    pub fn list_projects_for_sync(&self) -> Result<Vec<Project>, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let mut stmt = conn.prepare(
            "SELECT id, name, description, COALESCE(color, '#1677ff'),
                    start_date, end_date, archived, sort_order, created_at,
                    COALESCE(updated_at, created_at), stable_uuid, is_deleted
             FROM tags
             WHERE kind = 'project'
             ORDER BY id ASC",
        )?;
        let rows = stmt
            .query_map([], |row| {
                // TEXT 列走降级读：本方法在同步 manifest 链路上，
                // 一个坏 cell 不该让整次同步失败。见 database::text_health。
                use crate::database::text_health::{get_opt_text_lossy, get_text_lossy};
                Ok(Project {
                    id: row.get(0)?,
                    name: get_text_lossy(row, 1, "tags.name")?,
                    description: get_opt_text_lossy(row, 2, "tags.description")?,
                    color: get_text_lossy(row, 3, "tags.color")?,
                    start_date: get_opt_text_lossy(row, 4, "tags.start_date")?,
                    end_date: get_opt_text_lossy(row, 5, "tags.end_date")?,
                    archived: row.get::<_, i32>(6)? != 0,
                    sort_order: row.get(7)?,
                    created_at: get_text_lossy(row, 8, "tags.created_at")?,
                    updated_at: get_text_lossy(row, 9, "tags.updated_at")?,
                    stable_uuid: get_opt_text_lossy(row, 10, "tags.stable_uuid")?,
                    is_deleted: row.get::<_, i32>(11)? != 0,
                    active_task_count: 0,
                    done_task_count: 0,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// 同步 pull 端用：按 stable_uuid 更新项目标签所有字段 + 用远端 updated_at。
    #[allow(dead_code)]
    pub fn update_project_synced(
        &self,
        local_id: i64,
        input: &CreateProjectInput,
        archived: bool,
        sort_order: i32,
        is_deleted: bool,
        updated_at: &str,
    ) -> Result<(), AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let color = input
            .color
            .as_deref()
            .filter(|c| !c.trim().is_empty())
            .unwrap_or("#1677ff")
            .to_string();
        let name = input.name.trim();
        conn.execute(
            "UPDATE tags
             SET name = ?1, description = ?2, color = ?3, start_date = ?4, end_date = ?5,
                 archived = ?6, sort_order = ?7, is_deleted = ?8, updated_at = ?9
             WHERE id = ?10 AND kind = 'project'",
            params![
                name,
                input.description,
                color,
                input.start_date,
                input.end_date,
                if archived { 1 } else { 0 },
                sort_order,
                if is_deleted { 1 } else { 0 },
                updated_at,
                local_id,
            ],
        )
        .map_err(|e| translate_project_name_conflict(e, name))?;
        Ok(())
    }

    /// 更新项目（动态 SET；只改传入的字段）
    pub fn update_project(
        &self,
        id: i64,
        input: UpdateProjectInput,
    ) -> Result<bool, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let mut sets: Vec<&'static str> = Vec::new();
        let mut binds: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
        let mut new_name: Option<String> = None;

        if let Some(name) = input.name {
            let trimmed = name.trim().to_string();
            if trimmed.is_empty() {
                return Err(AppError::InvalidInput("项目名称不能为空".into()));
            }
            new_name = Some(trimmed.clone());
            sets.push("name = ?");
            binds.push(Box::new(trimmed));
        }
        if input.clear_description.unwrap_or(false) {
            sets.push("description = NULL");
        } else if let Some(d) = input.description {
            sets.push("description = ?");
            binds.push(Box::new(d));
        }
        if let Some(c) = input.color {
            sets.push("color = ?");
            binds.push(Box::new(c));
        }
        if input.clear_start_date.unwrap_or(false) {
            sets.push("start_date = NULL");
        } else if let Some(s) = input.start_date {
            sets.push("start_date = ?");
            binds.push(Box::new(s));
        }
        if input.clear_end_date.unwrap_or(false) {
            sets.push("end_date = NULL");
        } else if let Some(e) = input.end_date {
            sets.push("end_date = ?");
            binds.push(Box::new(e));
        }
        if let Some(a) = input.archived {
            sets.push("archived = ?");
            binds.push(Box::new(if a { 1i32 } else { 0i32 }));
        }
        if let Some(s) = input.sort_order {
            sets.push("sort_order = ?");
            binds.push(Box::new(s));
        }

        if sets.is_empty() {
            return Ok(false);
        }
        sets.push("updated_at = datetime('now','localtime')");
        let sql = format!(
            "UPDATE tags SET {} WHERE id = ? AND kind = 'project'",
            sets.join(", ")
        );
        binds.push(Box::new(id));
        let affected = conn
            .execute(
                &sql,
                rusqlite::params_from_iter(binds.iter().map(|b| b.as_ref())),
            )
            .map_err(|e| {
                translate_project_name_conflict(e, new_name.as_deref().unwrap_or(""))
            })?;
        Ok(affected > 0)
    }

    /// 删除项目 = 软删项目标签（tombstone，跨端可见）。
    /// 关联任务的 project_id 主动置 NULL；返回是否真正改动了一行。
    pub fn delete_project(&self, id: i64) -> Result<bool, AppError> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let tx = conn.transaction()?;
        tx.execute(
            "UPDATE tasks SET project_id = NULL,
                              updated_at = datetime('now','localtime')
             WHERE project_id = ?1 AND is_deleted = 0",
            params![id],
        )?;
        let affected = tx.execute(
            "UPDATE tags SET is_deleted = 1,
                             updated_at = datetime('now','localtime')
             WHERE id = ?1 AND kind = 'project' AND is_deleted = 0",
            params![id],
        )?;
        tx.commit()?;
        Ok(affected > 0)
    }
}

#[cfg(test)]
mod tests {
    use crate::database::Database;
    use crate::models::{CreateProjectInput, UpdateProjectInput};

    fn fresh() -> Database {
        Database::init(":memory:").unwrap()
    }

    #[test]
    fn create_and_get_project() {
        let db = fresh();
        let id = db
            .create_project(CreateProjectInput {
                name: "v1.11 发版".into(),
                description: Some("Sprint 2 集中冲刺".into()),
                color: None,
                start_date: Some("2026-05-01".into()),
                end_date: Some("2026-05-31".into()),
            })
            .unwrap();
        let p = db.get_project(id).unwrap().expect("项目应存在");
        assert_eq!(p.name, "v1.11 发版");
        assert_eq!(p.color, "#1677ff"); // 默认色
        assert_eq!(p.start_date.as_deref(), Some("2026-05-01"));
        assert!(!p.archived);
        assert_eq!(p.active_task_count, 0);
    }

    #[test]
    fn update_project_partial() {
        let db = fresh();
        let id = db
            .create_project(CreateProjectInput {
                name: "X".into(),
                description: None,
                color: None,
                start_date: None,
                end_date: None,
            })
            .unwrap();
        // 只改 color，其他不动
        db.update_project(
            id,
            UpdateProjectInput {
                color: Some("#ff0000".into()),
                ..Default::default()
            },
        )
        .unwrap();
        let p = db.get_project(id).unwrap().unwrap();
        assert_eq!(p.color, "#ff0000");
        assert_eq!(p.name, "X");
    }

    #[test]
    fn reject_empty_name() {
        let db = fresh();
        let err = db
            .create_project(CreateProjectInput {
                name: "  ".into(),
                description: None,
                color: None,
                start_date: None,
                end_date: None,
            })
            .unwrap_err();
        assert!(err.to_string().contains("不能为空"));
    }

    #[test]
    fn list_projects_filter_archived() {
        let db = fresh();
        let active_id = db
            .create_project(CreateProjectInput {
                name: "A".into(),
                description: None,
                color: None,
                start_date: None,
                end_date: None,
            })
            .unwrap();
        let archived_id = db
            .create_project(CreateProjectInput {
                name: "B".into(),
                description: None,
                color: None,
                start_date: None,
                end_date: None,
            })
            .unwrap();
        db.update_project(
            archived_id,
            UpdateProjectInput {
                archived: Some(true),
                ..Default::default()
            },
        )
        .unwrap();

        let active_only = db.list_projects(false).unwrap();
        assert_eq!(active_only.len(), 1);
        assert_eq!(active_only[0].id, active_id);

        let all = db.list_projects(true).unwrap();
        assert_eq!(all.len(), 2);
    }
}
