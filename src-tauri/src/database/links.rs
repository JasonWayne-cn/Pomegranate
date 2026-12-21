use crate::error::AppError;
use crate::models::{
    GraphData, GraphEdge, GraphNode, LinkedNote, NoteLink, NoteLinkSummary,
    WikiLinkSuggestItem,
};

/// 去 markdown 转义：把 `\X`（X 为非字母数字）中的 `\` 丢弃。
///
/// 用途：从 markdown 文件导入或经 markdown 序列化往返后，
/// 文档 content 中的 `_ * # [ ] ( )` 等会被 `\` 转义
/// （例如 `[[A_B]]` → `[[A\_B]]`，甚至外层 `[[` → `\[\[`）。
/// 既会让 `extract_wiki_titles` 找不到 `[[...]]` 配对，
/// 也会让标题字符串无法和原始 `title` 字段对齐。
/// 保留 `\n` 等真正的字母转义不变。
fn unescape_md(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(&next) = chars.peek() {
                if !next.is_alphanumeric() {
                    chars.next();
                    out.push(next);
                    continue;
                }
            }
        }
        out.push(c);
    }
    out
}

/// 标题规范化：去 markdown 转义 + trim + 连续空白折叠成单空格 + 转小写。
///
/// 暴露为 `pub(crate)`：schema 迁移回填、notes DAO 写入 `title_normalized` 列
/// 都需要调用，确保入库值和运行时匹配值用同一套规则。
pub(crate) fn normalize_title(s: &str) -> String {
    unescape_md(s)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// 从文档 HTML 内容里提取所有 `[[标题]]` / `[[标题|ID]]`（KB 2.0）。
pub(crate) fn extract_wiki_refs(html: &str) -> Vec<(String, Option<i64>)> {
    let mut text = String::with_capacity(html.len());
    let mut in_tag = false;
    for c in html.chars() {
        if in_tag {
            if c == '>' {
                in_tag = false;
            }
        } else if c == '<' {
            in_tag = true;
        } else {
            text.push(c);
        }
    }
    let text = text.replace("&nbsp;", " ");
    let text = unescape_md(&text);

    let mut refs: Vec<(String, Option<i64>)> = Vec::new();
    let mut seen: std::collections::HashSet<(String, Option<i64>)> =
        std::collections::HashSet::new();
    let mut rest: &str = text.as_str();
    while let Some(open) = rest.find("[[") {
        let after = &rest[open + 2..];
        match after.find("]]") {
            Some(close) => {
                let inside = &after[..close];
                let (title_part, id_part) = match inside.rfind('|') {
                    Some(p) => {
                        let id_str = inside[p + 1..].trim();
                        if !id_str.is_empty() && id_str.chars().all(|c| c.is_ascii_digit()) {
                            (inside[..p].trim(), id_str.parse::<i64>().ok())
                        } else {
                            (inside.trim(), None)
                        }
                    }
                    None => (inside.trim(), None),
                };
                if !title_part.is_empty() {
                    let key = (normalize_title(title_part), id_part);
                    if seen.insert(key) {
                        refs.push((title_part.to_string(), id_part));
                    }
                }
                rest = &after[close + 2..];
            }
            None => break,
        }
    }
    refs
}

/// 从文档 HTML 内容里提取所有 `[[标题]]` —— 与前端 `extractWikiLinks` 对齐。
///
/// 实现：极简 stripHtml → markdown 反转义 → 扫描 `[[ ... ]]` 配对 → trim + 去重。
/// 反转义这步至关重要：DB 里的 wiki 链接经常是 `\[\[标题\]\]` 这种被 markdown 整体转义的形式，
/// 不去转义就根本扫描不到 `[[`。所有边界操作都在 char 边界（`[`/`]` 是 ASCII）。
fn extract_wiki_titles(html: &str) -> Vec<String> {
    // 极简 stripHtml
    let mut text = String::with_capacity(html.len());
    let mut in_tag = false;
    for c in html.chars() {
        if in_tag {
            if c == '>' {
                in_tag = false;
            }
        } else if c == '<' {
            in_tag = true;
        } else {
            text.push(c);
        }
    }
    let text = text.replace("&nbsp;", " ");
    // 关键：去 markdown 转义，让 `\[\[…\]\]` 还原为 `[[…]]`
    let text = unescape_md(&text);

    let mut titles: Vec<String> = Vec::new();
    let mut rest: &str = text.as_str();
    while let Some(open) = rest.find("[[") {
        let after = &rest[open + 2..];
        match after.find("]]") {
            Some(close) => {
                let title = after[..close].trim();
                if !title.is_empty() && !titles.iter().any(|t| t == title) {
                    titles.push(title.to_string());
                }
                rest = &after[close + 2..];
            }
            None => break,
        }
    }
    titles
}

impl super::Database {
    /// 同步文档的出链（先删除旧链接，再插入新链接）
    pub fn sync_note_links(&self, source_id: i64, target_ids: Vec<i64>) -> Result<(), AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        conn.execute("DELETE FROM note_links WHERE source_id = ?1", [source_id])?;
        let mut stmt = conn
            .prepare("INSERT OR IGNORE INTO note_links (source_id, target_id) VALUES (?1, ?2)")?;
        for target_id in target_ids {
            if target_id != source_id {
                // 防止自引用
                stmt.execute(rusqlite::params![source_id, target_id])?;
            }
        }
        Ok(())
    }

    /// 从正文重建出链（KB 2.0）：先解析 wiki 引用，再校验目标可见性。
    pub fn rebuild_note_links_from_content(
        &self,
        source_id: i64,
        content: &str,
    ) -> Result<(), AppError> {
        let refs = extract_wiki_refs(content);
        if refs.is_empty() {
            return self.sync_note_links(source_id, Vec::new());
        }
        let mut target_ids: Vec<i64> = Vec::with_capacity(refs.len());
        let mut seen: std::collections::HashSet<i64> = std::collections::HashSet::new();
        for (title, explicit_id) in refs {
            let candidate = match explicit_id {
                Some(id) => {
                    let conn = self
                        .conn
                        .lock()
                        .map_err(|e| AppError::Custom(e.to_string()))?;
                    let visible: Option<i64> = conn
                        .query_row(
                            "SELECT id FROM notes
                             WHERE id = ?1 AND is_deleted = 0 AND is_hidden = 0 AND is_scratch = 0",
                            rusqlite::params![id],
                            |row| row.get(0),
                        )
                        .ok();
                    drop(conn);
                    visible
                }
                None => self.find_note_id_by_title_loose(&title)?,
            };
            if let Some(tid) = candidate {
                if tid != source_id && seen.insert(tid) {
                    target_ids.push(tid);
                }
            }
        }
        self.sync_note_links(source_id, target_ids)
    }

    /// 获取反向链接（哪些文档链接到了 target_id）
    pub fn get_backlinks(&self, target_id: i64) -> Result<Vec<NoteLink>, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        // T-003: 反向链接也过滤隐藏源文档——不想在"普通文档"的反链面板里泄露
        // "哪些隐藏文档引用了你"。跳转 [[...]] 本身不受影响（走 find_note_id_by_title_loose）。
        let mut stmt = conn.prepare(
            "SELECT nl.source_id, n.title, nl.context, n.updated_at
             FROM note_links nl
             JOIN notes n ON n.id = nl.source_id
             WHERE nl.target_id = ?1 AND n.is_deleted = 0 AND n.is_hidden = 0 AND n.is_scratch = 0
             ORDER BY n.updated_at DESC",
        )?;
        let links = stmt
            .query_map([target_id], |row| {
                Ok(NoteLink {
                    source_id: row.get(0)?,
                    source_title: row.get(1)?,
                    context: row.get(2)?,
                    updated_at: row.get(3)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(links)
    }

    /// 批量取一组文档各自的入链数（文档列表每行「链入 N」用，一次查完一页）。
    /// 返回 (target_id, 入链数)，没有入链的不在结果里；ids 为空直接返回空。
    pub fn get_backlink_counts(&self, ids: &[i64]) -> Result<Vec<(i64, i64)>, AppError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let placeholders = vec!["?"; ids.len()].join(",");
        let sql = format!(
            "SELECT nl.target_id, COUNT(*)
             FROM note_links nl
             JOIN notes n ON n.id = nl.source_id
             WHERE nl.target_id IN ({placeholders})
               AND n.is_deleted = 0 AND n.is_hidden = 0 AND n.is_scratch = 0
             GROUP BY nl.target_id"
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt
            .query_map(rusqlite::params_from_iter(ids.iter()), |row| {
                Ok((row.get(0)?, row.get(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// 取当前文档的链接全貌：出链 + 入链 + 断链（编辑器底部状态条一次拿齐）。
    pub fn get_note_link_summary(&self, note_id: i64) -> Result<NoteLinkSummary, AppError> {
        // ── 出链 ──
        let outgoing = {
            let conn = self
                .conn
                .lock()
                .map_err(|e| AppError::Custom(e.to_string()))?;
            let mut stmt = conn.prepare(
                "SELECT n.id, n.title, n.updated_at
                 FROM note_links nl
                 JOIN notes n ON n.id = nl.target_id
                 WHERE nl.source_id = ?1 AND n.is_deleted = 0 AND n.is_hidden = 0 AND n.is_scratch = 0
                 ORDER BY n.updated_at DESC",
            )?;
            let rows = stmt
                .query_map([note_id], |row| {
                    Ok(LinkedNote {
                        id: row.get(0)?,
                        title: row.get(1)?,
                        updated_at: row.get(2)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            rows
        };

        // ── 入链 ──
        let incoming = {
            let conn = self
                .conn
                .lock()
                .map_err(|e| AppError::Custom(e.to_string()))?;
            let mut stmt = conn.prepare(
                "SELECT n.id, n.title, n.updated_at
                 FROM note_links nl
                 JOIN notes n ON n.id = nl.source_id
                 WHERE nl.target_id = ?1 AND n.is_deleted = 0 AND n.is_hidden = 0 AND n.is_scratch = 0
                 ORDER BY n.updated_at DESC",
            )?;
            let rows = stmt
                .query_map([note_id], |row| {
                    Ok(LinkedNote {
                        id: row.get(0)?,
                        title: row.get(1)?,
                        updated_at: row.get(2)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            rows
        };

        // ── 断链 ──
        let content: Option<String> = {
            let conn = self
                .conn
                .lock()
                .map_err(|e| AppError::Custom(e.to_string()))?;
            conn.query_row(
                "SELECT content FROM notes WHERE id = ?1 AND is_deleted = 0",
                rusqlite::params![note_id],
                |row| row.get::<_, String>(0),
            )
            .ok()
        };
        let mut broken: Vec<String> = Vec::new();
        if let Some(content) = content {
            let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
            for (title, explicit_id) in extract_wiki_refs(&content) {
                let resolved = match explicit_id {
                    Some(id) => {
                        let conn = self
                            .conn
                            .lock()
                            .map_err(|e| AppError::Custom(e.to_string()))?;
                        conn.query_row(
                            "SELECT id FROM notes
                             WHERE id = ?1 AND is_deleted = 0 AND is_hidden = 0 AND is_scratch = 0",
                            rusqlite::params![id],
                            |row| row.get::<_, i64>(0),
                        )
                        .ok()
                    }
                    None => self.find_note_id_by_title_loose(&title)?,
                };
                // 自引用不算断链
                let ok = matches!(resolved, Some(tid) if tid == note_id) || resolved.is_some();
                if !ok && seen.insert(normalize_title(&title)) {
                    broken.push(title);
                }
            }
        }

        Ok(NoteLinkSummary {
            outgoing,
            incoming,
            broken,
        })
    }

    /// 通过"规范化精确匹配"查找文档 ID
    ///
    /// 优化：从全表扫 + 应用层逐行规范化，改为直接命中 `idx_notes_title_normalized`
    /// 索引。`title_normalized` 列在 v17 迁移时回填，`create_note` / `update_note` /
    /// `get_or_create_daily` 同步维护。这条路径被 wiki 链接编辑器、保存前链接同步
    /// 等高频调用，改完后 10k 文档库下的 IPC 响应从 ~50ms 级降到亚毫秒级。
    pub fn find_note_id_by_title_loose(&self, title: &str) -> Result<Option<i64>, AppError> {
        let needle = normalize_title(title);
        if needle.is_empty() {
            return Ok(None);
        }
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let mut stmt = conn.prepare(
            "SELECT id FROM notes
             WHERE title_normalized = ?1 AND is_deleted = 0
             ORDER BY updated_at DESC
             LIMIT 1",
        )?;
        let result: Option<i64> = stmt.query_row([&needle], |row| row.get(0)).ok();
        Ok(result)
    }

    /// 根据标题模糊搜索文档（用于 [[ 自动补全）
    ///
    /// 返回带 folder_name 的 `WikiLinkSuggestItem`，重名标题时用直接父文件夹名消歧义。
    pub fn search_notes_by_title(
        &self,
        keyword: &str,
        limit: usize,
    ) -> Result<Vec<WikiLinkSuggestItem>, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let pattern = format!("%{}%", keyword);
        // T-003: wiki link 候选下拉不暴露隐藏文档标题（弱保护）；
        // 用户已经写好的 [[隐藏文档]] 跳转仍可用（走 find_note_id_by_title_loose，那里不过滤）。
        let mut stmt = conn.prepare(
            "SELECT n.id, n.title, f.name
             FROM notes n
             LEFT JOIN folders f ON f.id = n.folder_id
             WHERE n.title LIKE ?1 AND n.is_deleted = 0 AND n.is_hidden = 0 AND n.is_scratch = 0
             ORDER BY n.updated_at DESC
             LIMIT ?2",
        )?;
        let results = stmt
            .query_map(rusqlite::params![pattern, limit as i64], |row| {
                Ok(WikiLinkSuggestItem {
                    id: row.get::<_, i64>(0)?,
                    title: row.get::<_, String>(1)?,
                    folder_name: row.get::<_, Option<String>>(2)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(results)
    }

    /// 获取知识图谱数据（实时计算的链接关系 + 文件夹层级）
    ///
    /// - `folder_id = None`：全库图谱（所有未删除文档 + 所有文件夹层级）。
    /// - `folder_id = Some(id)`：只取该文件夹及其所有子孙文件夹内的文档；
    ///   与范围内文档存在 wiki 链接、但本身在范围外的文档，作为 `is_boundary`
    ///   的"边界节点"保留，便于看出这个文件夹的入口/出口。
    ///
    /// 边的来源：**实时扫描每条文档 content 里的 `[[标题]]`**，与所有文档标题做规范化匹配建边。
    /// 不再依赖 `note_links` 表（该表由 handleSave 时同步，存在"目标文档后创建则永远不补全"的问题）。
    /// `note_links` 表仍由其他功能（反向链接面板）使用，本方法不读它。
    pub fn get_graph_data(&self, folder_id: Option<i64>) -> Result<GraphData, AppError> {
        use std::collections::{HashMap, HashSet};

        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;

        // 一次性查所有未删除文档的元信息 + content（用于扫 wiki 链接）
        struct Row {
            id: i64,
            title: String,
            content: String,
            is_daily: bool,
            is_pinned: bool,
            tag_count: usize,
            folder_id: Option<i64>,
        }

        // 用 LEFT JOIN + GROUP BY 一次性拿到 tag_count，替代原来每行一条相关子查询（N+1）。
        // 对于 10k+ 文档、平均 3 标签的情况，扫描量从 10k * 10k → 10k + 30k，快十数倍。
        // T-003: 过滤隐藏文档。节点不返回后，下面扫 wiki 建边时 title_to_id 里也没这些文档，
        // 对隐藏文档的 [[wiki link]] 自动成为"断边"，图里既无节点也无指向它的边，达到隐身效果。
        let mut stmt = conn.prepare(
            "SELECT n.id, n.title, n.content, n.is_daily, n.is_pinned,
                    COUNT(nt.tag_id) AS tag_count, n.folder_id
             FROM notes n
             LEFT JOIN note_tags nt ON nt.note_id = n.id
             WHERE n.is_deleted = 0 AND n.is_hidden = 0
             GROUP BY n.id
             ORDER BY n.updated_at DESC",
        )?;
        let rows: Vec<Row> = stmt
            .query_map([], |r| {
                Ok(Row {
                    id: r.get(0)?,
                    title: r.get(1)?,
                    content: r.get(2)?,
                    is_daily: r.get(3)?,
                    is_pinned: r.get(4)?,
                    tag_count: r.get::<_, i64>(5)? as usize,
                    folder_id: r.get(6)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;

        // 文件夹元信息（图谱里用文件夹节点 + 层级边呈现目录结构）
        struct FolderRow {
            id: i64,
            name: String,
            parent_id: Option<i64>,
            color: Option<String>,
        }
        let folder_rows: Vec<FolderRow> = {
            let mut stmt =
                conn.prepare("SELECT id, name, parent_id, color FROM folders ORDER BY sort_order, id")?;
            let rows = stmt
                .query_map([], |r| {
                    Ok(FolderRow {
                        id: r.get(0)?,
                        name: r.get(1)?,
                        parent_id: r.get(2)?,
                        color: r.get(3)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            rows
        };

        // 作用域：None = 全部；Some(root) = root 及其所有子孙文件夹
        let scope_folders: HashSet<i64> = if let Some(root) = folder_id {
            let mut stmt = conn.prepare(
                "WITH RECURSIVE sub(id) AS (
                     SELECT ?1
                     UNION
                     SELECT f.id FROM folders f JOIN sub ON f.parent_id = sub.id
                 )
                 SELECT id FROM sub",
            )?;
            let ids = stmt
                .query_map([root], |r| r.get::<_, i64>(0))?
                .collect::<Result<HashSet<i64>, _>>()?;
            ids
        } else {
            folder_rows.iter().map(|f| f.id).collect()
        };

        let note_in_scope = |r: &Row| -> bool {
            folder_id.is_none()
                || r.folder_id
                    .map_or(false, |fid| scope_folders.contains(&fid))
        };
        let scope_note_ids: HashSet<i64> = rows
            .iter()
            .filter(|r| note_in_scope(r))
            .map(|r| r.id)
            .collect();

        // 建索引：normalized_title → id（同名取第一个，与 find_note_id_by_title_loose 行为一致）
        let mut title_to_id: HashMap<String, i64> = HashMap::with_capacity(rows.len());
        for r in &rows {
            title_to_id.entry(normalize_title(&r.title)).or_insert(r.id);
        }

        // 扫 content 提取 wiki，匹配建边。
        // 限定文件夹时：边的任一端在范围内就保留；范围外的那一端标记为边界节点。
        let mut edges: Vec<GraphEdge> = Vec::new();
        let mut link_count: HashMap<i64, usize> = HashMap::new();
        let mut boundary_ids: HashSet<i64> = HashSet::new();
        let mut seen: HashSet<(i64, i64)> = HashSet::new();
        for r in &rows {
            let source_in_scope = note_in_scope(r);
            let titles = extract_wiki_titles(&r.content);
            for t in titles {
                let norm = normalize_title(&t);
                if let Some(&target_id) = title_to_id.get(&norm) {
                    if target_id == r.id {
                        continue; // 防自引用
                    }
                    let target_in_scope = scope_note_ids.contains(&target_id);
                    if folder_id.is_some() && !source_in_scope && !target_in_scope {
                        continue; // 与当前文件夹完全无关的边
                    }
                    if !seen.insert((r.id, target_id)) {
                        continue; // 同 (source, target) 在 content 中可能出现多次，去重
                    }
                    edges.push(GraphEdge {
                        source: r.id,
                        target: target_id,
                        edge_type: "link".to_string(),
                    });
                    *link_count.entry(r.id).or_insert(0) += 1;
                    *link_count.entry(target_id).or_insert(0) += 1;
                    if folder_id.is_some() {
                        if !source_in_scope {
                            boundary_ids.insert(r.id);
                        }
                        if !target_in_scope {
                            boundary_ids.insert(target_id);
                        }
                    }
                }
            }
        }

        // 文件夹层级边：folder → 子文件夹
        for f in &folder_rows {
            if !scope_folders.contains(&f.id) {
                continue;
            }
            if let Some(pid) = f.parent_id {
                if scope_folders.contains(&pid) {
                    edges.push(GraphEdge {
                        source: pid,
                        target: f.id,
                        edge_type: "folder_child".to_string(),
                    });
                }
            }
        }

        // folder → 文档归属边（边界文档不挂文件夹，避免图里出现范围外目录）
        for r in &rows {
            if !note_in_scope(r) {
                continue;
            }
            if let Some(fid) = r.folder_id {
                if scope_folders.contains(&fid) {
                    edges.push(GraphEdge {
                        source: fid,
                        target: r.id,
                        edge_type: "folder_note".to_string(),
                    });
                }
            }
        }

        // 节点：范围内文档 + 边界文档 + 作用域内文件夹
        let mut nodes: Vec<GraphNode> = Vec::new();
        for r in rows {
            let in_scope = folder_id.is_none()
                || r.folder_id
                    .map_or(false, |fid| scope_folders.contains(&fid));
            let is_boundary = boundary_ids.contains(&r.id);
            if !in_scope && !is_boundary {
                continue;
            }
            nodes.push(GraphNode {
                link_count: link_count.get(&r.id).copied().unwrap_or(0),
                id: r.id,
                title: r.title,
                node_type: "note".to_string(),
                is_daily: r.is_daily,
                is_pinned: r.is_pinned,
                tag_count: r.tag_count,
                color: None,
                is_boundary,
            });
        }
        for f in &folder_rows {
            if !scope_folders.contains(&f.id) {
                continue;
            }
            nodes.push(GraphNode {
                id: f.id,
                title: f.name.clone(),
                node_type: "folder".to_string(),
                is_daily: false,
                is_pinned: false,
                tag_count: 0,
                link_count: 0,
                color: f.color.clone(),
                is_boundary: false,
            });
        }

        Ok(GraphData { nodes, edges })
    }
}
