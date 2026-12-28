//! 外部 .md 双向同步——内 → 外（文档保存 → 写回原文件）
//!
//! 流程概要：
//! 1. 入口: `WriteBackService::write_back(db, note_id, force)`
//! 2. 前置：文档必须 `source_file_type = "md"` 且 `source_file_path` 非空，否则跳过（Skipped）
//! 3. 冲突检测：读 `last_writeback_mtime` 与原文件当前 mtime 比对；不一致且未 force → Conflict
//! 4. URL 反向替换：
//!    - 命中 `note_url_mapping`（internal_url → original_url）→ 写回原始 URL
//!    - 未命中（用户在编辑器里新插的图）→ 拷到 `<basename>.assets/` 写相对路径
//! 5. fs::write + 更新 `last_writeback_mtime`
//!
//! 设计要点：URL 扫描逻辑不依赖 export.rs 的 private helpers，自包含一份避免耦合。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::database::Database;
use crate::error::AppError;
use crate::services::markdown::{parse_frontmatter, set_frontmatter_tags};

/// 写回结果——给前端做不同 UI 提示
#[derive(Debug, Clone, serde::Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WriteBackResult {
    /// 写回成功；含拷到原文件旁的资产数
    Ok {
        assets_copied: usize,
        file_path: String,
    },
    /// 文档不是从外部 .md 打开来的，没什么可写回的
    Skipped { reason: String },
    /// 原文件 mtime 与上次写回时不一致 = 外部改过，让用户选策略
    Conflict {
        external_mtime: i64,
        last_known_mtime: Option<i64>,
        file_path: String,
    },
    /// 原文件已被删/移走/挂网盘失败等
    Missing { file_path: String },
}

pub struct WriteBackService;

impl WriteBackService {
    /// 把文档当前内容写回原 .md 文件
    ///
    /// - `force = true`：跳过 mtime 冲突检测，强制覆盖（冲突 Modal 选"覆盖外部"后调用）
    /// - 默认 `force = false`：检测到冲突就返回 `WriteBackResult::Conflict` 让前端弹 Modal
    pub fn write_back(
        db: &Database,
        note_id: i64,
        force: bool,
    ) -> Result<WriteBackResult, AppError> {
        // 1. 拉文档 title + content + source_file_path/type
        let (title, content, source_path, source_type) = {
            let conn = db.conn_lock()?;
            let mut stmt = conn.prepare(
                "SELECT title, content, source_file_path, source_file_type
                 FROM notes WHERE id = ?1 AND is_deleted = 0",
            )?;
            stmt.query_row([note_id], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, Option<String>>(3)?,
                ))
            })
            .map_err(|_| AppError::NotFound(format!("文档 {} 不存在", note_id)))?
        };

        // 3.5 外部文档（documents 元数据）优先用内容 hash 判定冲突
        let doc = db.get_document(note_id)?;

        // 2. 仅对外部 .md 文档写回；新内核挂载文档可能没有 legacy source_file_path，
        //    此时以 documents.source_path 为准。
        let path_str = match (source_type.as_deref(), source_path) {
            (Some("md"), Some(p)) => p,
            _ => match doc.as_ref().filter(|d| d.source_type == "md") {
                Some(rec) => rec.source_path.clone(),
                None => {
                    return Ok(WriteBackResult::Skipped {
                        reason: "文档不是从外部 .md 打开来的".into(),
                    })
                }
            },
        };
        let path = PathBuf::from(&path_str);

        // 3. 文件是否还在
        let cur_meta = match std::fs::metadata(&path) {
            Ok(m) => m,
            Err(_) => {
                return Ok(WriteBackResult::Missing {
                    file_path: path_str,
                })
            }
        };
        let cur_mtime = cur_meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);

        let doc_matches_path = doc
            .as_ref()
            .map(|d| d.source_type == "md" && d.source_path == path_str)
            .unwrap_or(false);

        // external 文档正文不镜像进 notes.content：空正文不覆盖非空磁盘文件，
        // 避免旧写回路径把磁盘文件清空。
        if doc_matches_path && content.trim().is_empty() {
            if let Ok(disk) = std::fs::read_to_string(&path) {
                if !disk.trim().is_empty() {
                    return Ok(WriteBackResult::Skipped {
                        reason: "外部文档正文由磁盘管理，未镜像到数据库".into(),
                    });
                }
            }
        }

        let cur_hash = if doc_matches_path {
            crate::services::hash::sha256_file_hex(&path).ok()
        } else {
            None
        };

        // 4. 冲突检测：documents 文档用内容 hash；旧链路退回 mtime
        let last = db.get_writeback_mtime(note_id)?;
        if !force {
            if let Some(rec) = doc.as_ref().filter(|_| doc_matches_path) {
                if let Some(h) = cur_hash.as_deref() {
                    if h != rec.source_hash {
                        return Ok(WriteBackResult::Conflict {
                            external_mtime: cur_mtime,
                            last_known_mtime: Some(rec.mtime),
                            file_path: path_str,
                        });
                    }
                }
            } else if let Some(last_mt) = last {
                if cur_mtime != last_mt {
                    return Ok(WriteBackResult::Conflict {
                        external_mtime: cur_mtime,
                        last_known_mtime: Some(last_mt),
                        file_path: path_str,
                    });
                }
            }
            // last 为 None 视为"刚打开还没写回过"，外部 mtime 自然不等于"无"——
            // 但这种情况外部其实 = 我们刚读进来的版本，强行报冲突会很烦人。
            // 用 last 是 None 表示首次打开，跳过冲突检测。
        }

        // 5. URL 反向替换
        let mappings = db.list_url_mappings(note_id)?;
        let basename = path
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| format!("note-{}", note_id));
        let parent = path.parent().unwrap_or(Path::new("."));
        let assets_subdir = format!("{}.assets", basename);

        let (mut rewritten, assets_copied) =
            rewrite_for_writeback(&content, &mappings, parent, &assets_subdir);

        // 挂载文档：标签由标签 UI 独立管理并写回磁盘 frontmatter。
        // 编辑器持有的正文可能是标签变更之前的旧版本，保存时若直接覆盖会丢标签，
        // 因此以磁盘上最新的 tags 为准合并回待写内容。
        if db.get_external_note_meta(note_id)?.is_some() {
            if let Ok(disk) = std::fs::read_to_string(&path) {
                if let (Some(fm), _) = parse_frontmatter(&disk) {
                    rewritten = set_frontmatter_tags(&rewritten, &fm.tags);
                }
            }
        }

        // 标题跟随：外部 .md 的标题通常写在首个 H1 里。只替换这一行，
        // front-matter 与正文其余部分保持原样；没有 H1 则不强行插入。
        rewritten = set_first_h1(&rewritten, &title);

        // 6. 写回 + 更新 mtime（documents 文档同步更新 hash 与 chunk 索引）
        std::fs::write(&path, &rewritten)?;
        let new_mtime = std::fs::metadata(&path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64);
        if let Some(mt) = new_mtime {
            let _ = db.set_writeback_mtime(note_id, mt);
        }
        if doc_matches_path {
            let new_hash = crate::services::hash::sha256_hex(&rewritten);
            let new_size = rewritten.len() as i64;
            let _ = db.update_document_fingerprint(
                note_id,
                &new_hash,
                new_mtime.unwrap_or(0),
                new_size,
            );
            let chunks = crate::services::chunker::Chunker::chunk("md", &rewritten);
            let _ = db.replace_note_chunks(note_id, &title, &chunks);
            crate::services::index_queue::enqueue_note(note_id);
            // M3：写回成功清空 notes.content 镜像，cached hash 对齐源指纹
            let _ = db.sync_external_note_hash(note_id, &new_hash);
            if let Some(rid) = doc.as_ref().and_then(|d| d.root_id) {
                if !db.is_builtin_root(rid).unwrap_or(false) {
                    let _ = db.sync_note_external_index_meta(
                        note_id,
                        &new_hash,
                        new_mtime.unwrap_or(0),
                        new_size,
                        "ok",
                        None,
                        false,
                    );
                }
            }
        }

        log::info!(
            "[writeback] 文档 #{} 已写回 {} (mappings={}, copied={})",
            note_id,
            path.display(),
            mappings.len(),
            assets_copied
        );

        Ok(WriteBackResult::Ok {
            assets_copied,
            file_path: path_str,
        })
    }

    /// 解除文档与外部 .md 的双向同步关联（原文件丢失或用户主动解除时调用）
    pub fn clear_link(db: &Database, note_id: i64) -> Result<(), AppError> {
        db.set_note_source_file(note_id, None, None)?;
        db.clear_url_mappings(note_id)?;
        db.clear_writeback_mtime(note_id)?;
        log::info!("[writeback] 文档 #{} 已解除外部 .md 关联", note_id);
        Ok(())
    }
}

// ───────── 标题写回 ─────────

/// 把正文里**第一个**一级标题（`# xxx`）替换为 `# {title}`。
///
/// - 跳过开头的 front-matter 块（`---` … `---`），避免把 front-matter 内的
///   行误判成标题；
/// - 没找到 H1 时原样返回（不凭空插入标题，保持文件结构不变）。
fn set_first_h1(content: &str, title: &str) -> String {
    let title = title.trim();
    if title.is_empty() {
        return content.to_string();
    }

    // front-matter 截止位置（body 起始字节偏移）
    let body_start = {
        let mut lines = content.split_inclusive('\n');
        let first = lines.next().unwrap_or("");
        if first.trim_end_matches(['\r', '\n']).trim() != "---" {
            0
        } else {
            let mut offset = first.len();
            let mut end = 0;
            for line in lines {
                offset += line.len();
                if line.trim_end_matches(['\r', '\n']).trim() == "---" {
                    end = offset;
                    break;
                }
            }
            end
        }
    };

    // 只在 body 内找第一行 `# `，按原行尾风格替换，其余字节原样保留
    let mut offset = body_start;
    for line in content[body_start..].split_inclusive('\n') {
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.starts_with("# ") {
            let newline = if line.ends_with("\r\n") {
                "\r\n"
            } else if line.ends_with('\n') {
                "\n"
            } else {
                ""
            };
            return format!(
                "{}# {}{}{}",
                &content[..offset],
                title,
                newline,
                &content[offset + line.len()..]
            );
        }
        offset += line.len();
    }
    content.to_string()
}

// ───────── URL 反向替换实现 ─────────

/// 扫 content 里所有 URL，命中映射表 → 替换为原始 URL；未命中 → 复制到 assets/ 改相对路径
///
/// 返回 (新 content, 实际拷贝到 assets/ 的资产数)
fn rewrite_for_writeback(
    content: &str,
    mappings: &HashMap<String, String>,
    md_parent_dir: &Path,
    assets_subdir: &str,
) -> (String, usize) {
    let spans = extract_md_url_spans(content);
    if spans.is_empty() {
        return (content.to_string(), 0);
    }

    let assets_dir = md_parent_dir.join(assets_subdir);
    let mut taken_names: HashSet<String> = HashSet::new();
    let mut path_to_relative: HashMap<PathBuf, String> = HashMap::new();
    let mut copied = 0usize;
    let mut replacements: Vec<(usize, usize, String)> = Vec::new();

    for (start, end, url) in spans {
        // 1) 内部 URL 命中映射 → 还原为原始 URL
        if let Some(orig) = mappings.get(&url) {
            if &url != orig {
                replacements.push((start, end, orig.clone()));
            }
            continue;
        }

        // 2) 用户新插入的图：仅处理本地 asset URL（http(s) / 相对路径都不动）
        let abs = match url_to_local_path(&url) {
            Some(p) => p,
            None => continue,
        };
        let canon_abs = match abs.canonicalize() {
            Ok(p) => p,
            Err(_) => continue,
        };

        let relative = if let Some(rel) = path_to_relative.get(&canon_abs) {
            rel.clone()
        } else {
            if std::fs::create_dir_all(&assets_dir).is_err() {
                continue;
            }
            let original_name = canon_abs
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| "asset".to_string());
            let unique = unique_file_name(&original_name, &mut taken_names);
            let dest = assets_dir.join(&unique);
            if std::fs::copy(&canon_abs, &dest).is_err() {
                continue;
            }
            copied += 1;
            // markdown 用正斜杠
            let rel = format!("{}/{}", assets_subdir, unique);
            path_to_relative.insert(canon_abs.clone(), rel.clone());
            rel
        };
        replacements.push((start, end, relative));
    }

    // 倒序应用替换避免下标错位
    replacements.sort_by(|a, b| b.0.cmp(&a.0));
    let mut new_content = content.to_string();
    for (s, e, repl) in replacements {
        new_content.replace_range(s..e, &repl);
    }
    (new_content, copied)
}

/// 扫描 content 中所有 URL 字节范围（图片/链接/HTML 属性）
///
/// 三种形式：
/// 1. Markdown `](url)`（图片 + 链接）
/// 2. HTML `src="url"` / `src='url'`
/// 3. HTML `href="url"` / `href='url'`
fn extract_md_url_spans(content: &str) -> Vec<(usize, usize, String)> {
    let mut out = Vec::new();
    out.extend(scan_paren_urls(content));
    out.extend(scan_attr_urls(content, b"src"));
    out.extend(scan_attr_urls(content, b"href"));
    out.sort_by_key(|&(s, _, _)| s);
    let mut dedup = Vec::with_capacity(out.len());
    let mut last_end = 0usize;
    for span in out {
        if span.0 >= last_end {
            last_end = span.1;
            dedup.push(span);
        }
    }
    dedup
}

fn scan_paren_urls(content: &str) -> Vec<(usize, usize, String)> {
    let bytes = content.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i + 1 < bytes.len() {
        if bytes[i] == b']' && bytes[i + 1] == b'(' {
            let url_start = i + 2;
            let mut j = url_start;
            while j < bytes.len() && bytes[j] != b')' && bytes[j] != b'\n' && bytes[j] != b'\r' {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b')' {
                if let Ok(url) = std::str::from_utf8(&bytes[url_start..j]) {
                    out.push((url_start, j, url.to_string()));
                }
                i = j + 1;
                continue;
            }
        }
        i += 1;
    }
    out
}

fn scan_attr_urls(content: &str, attr_name: &[u8]) -> Vec<(usize, usize, String)> {
    let bytes = content.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i + attr_name.len() + 3 < bytes.len() {
        if &bytes[i..i + attr_name.len()] == attr_name {
            let prev_ok = i == 0 || matches!(bytes[i - 1], b' ' | b'\t' | b'\n' | b'\r' | b'<');
            let mut k = i + attr_name.len();
            while k < bytes.len() && matches!(bytes[k], b' ' | b'\t') {
                k += 1;
            }
            if prev_ok && k < bytes.len() && bytes[k] == b'=' {
                k += 1;
                while k < bytes.len() && matches!(bytes[k], b' ' | b'\t') {
                    k += 1;
                }
                if k < bytes.len() && (bytes[k] == b'"' || bytes[k] == b'\'') {
                    let quote = bytes[k];
                    let url_start = k + 1;
                    let mut j = url_start;
                    while j < bytes.len() && bytes[j] != quote && bytes[j] != b'\n' {
                        j += 1;
                    }
                    if j < bytes.len() && bytes[j] == quote {
                        if let Ok(url) = std::str::from_utf8(&bytes[url_start..j]) {
                            out.push((url_start, j, url.to_string()));
                        }
                        i = j + 1;
                        continue;
                    }
                }
            }
        }
        i += 1;
    }
    out
}

/// 把 Tauri asset 协议或 file 协议 URL 还原成本地绝对路径；返回 None 表示非本地资产
fn url_to_local_path(url: &str) -> Option<PathBuf> {
    let (body, is_file) = if let Some(r) = url.strip_prefix("http://asset.localhost/") {
        (r, false)
    } else if let Some(r) = url.strip_prefix("https://asset.localhost/") {
        (r, false)
    } else if let Some(r) = url.strip_prefix("asset://localhost/") {
        (r, false)
    } else if let Some(r) = url.strip_prefix("file://") {
        (r, true)
    } else {
        return None;
    };
    let body = body.split(['?', '#']).next().unwrap_or(body);
    let decoded = urlencoding::decode(body).ok()?.into_owned();
    let path_str = if is_file {
        if decoded.starts_with('/') && decoded.len() >= 3 && decoded.as_bytes()[2] == b':' {
            decoded[1..].to_string()
        } else {
            decoded
        }
    } else if decoded.len() >= 2 && decoded.as_bytes()[1] == b':' {
        decoded
    } else if decoded.starts_with('/') {
        decoded
    } else {
        format!("/{}", decoded)
    };
    Some(PathBuf::from(path_str))
}

/// 文件名重名加 `_1`、`_2` 后缀
fn unique_file_name(name: &str, taken: &mut HashSet<String>) -> String {
    if taken.insert(name.to_string()) {
        return name.to_string();
    }
    let (stem, ext) = match name.rfind('.') {
        Some(p) => (&name[..p], &name[p..]),
        None => (name, ""),
    };
    for n in 1..10_000 {
        let candidate = format!("{}_{}{}", stem, n, ext);
        if taken.insert(candidate.clone()) {
            return candidate;
        }
    }
    name.to_string()
}

#[cfg(test)]
mod writeback_hash_tests {
    use super::*;
    use crate::database::Database;
    use crate::services::doc_indexer::DocIndexService;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(tag: &str) -> PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "pomegranate-writeback-{}-{}-{}",
            tag,
            std::process::id(),
            n
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn hash_conflict_detection_for_external_document() {
        let db = Database::init(":memory:").unwrap();
        let root = temp_dir("root");
        let app_data = temp_dir("app");
        let file = root.join("note.md");
        let initial = "# note\noldtoken alpha\n";
        std::fs::write(&file, initial).unwrap();

        let out = DocIndexService::index_file(&db, &app_data, None, &root, &file, false).unwrap();
        let note_id = out.note_id;
        {
            let conn = db.conn_lock().unwrap();
            conn.execute(
                "UPDATE notes SET content = ?2, source_file_path = ?3, source_file_type = 'md' WHERE id = ?1",
                rusqlite::params![note_id, initial, file.to_string_lossy()],
            )
            .unwrap();
        }

        // 外部修改磁盘 → hash 变化 → 非强制写回报冲突
        let updated = "# note\nnewtoken beta\n";
        std::fs::write(&file, updated).unwrap();
        match WriteBackService::write_back(&db, note_id, false).unwrap() {
            WriteBackResult::Conflict { .. } => {}
            other => panic!("应检测到 hash 冲突，实际: {:?}", other),
        }
        // 冲突后磁盘内容未被覆盖
        assert_eq!(std::fs::read_to_string(&file).unwrap(), updated);

        // 模拟用户确认采用最新内容后强制写回
        {
            let conn = db.conn_lock().unwrap();
            conn.execute(
                "UPDATE notes SET content = ?2 WHERE id = ?1",
                rusqlite::params![note_id, updated],
            )
            .unwrap();
        }
        match WriteBackService::write_back(&db, note_id, true).unwrap() {
            WriteBackResult::Ok { .. } => {}
            other => panic!("强制写回应成功，实际: {:?}", other),
        }
        let rec = db.get_document(note_id).unwrap().unwrap();
        assert_eq!(
            rec.source_hash,
            crate::services::hash::sha256_hex(updated),
            "写回后 documents.source_hash 应更新"
        );
        assert!(!db.search_chunk_ids("oldtoken", 10).unwrap().iter().any(|_| true));
        assert!(!db.search_chunk_ids("newtoken", 10).unwrap().is_empty());

        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&app_data);
    }

    /// 新内核挂载文档（无 legacy source_file_path）也能写回，并同步 legacy ext_* 元数据
    #[test]
    fn writeback_resolves_document_path_and_syncs_legacy_meta() {
        use crate::models::{ExternalMountInput, MountSyncScope, SyncTypeSettings};

        let db = Database::init(":memory:").unwrap();
        let root = temp_dir("doc-root");
        let app_data = temp_dir("doc-app");
        let file = root.join("m.md");
        std::fs::write(&file, "# m\nalpha\n").unwrap();
        let mount = db
            .create_external_mount(&ExternalMountInput {
                name: "写回".into(),
                root_path: root.to_string_lossy().to_string(),
                read_only: false,
                index_enabled: true,
                daily_mode: false,
                scan_interval: 10,
                sync_types: SyncTypeSettings::default(),
                sync_scope: MountSyncScope::default(),
            })
            .unwrap();
        let out = DocIndexService::index_file(
            &db,
            &app_data,
            Some(mount.id),
            &root,
            &file,
            false,
        )
        .unwrap();
        let note_id = out.note_id;

        let edited = "# m\nnewtoken 写回\n";
        {
            let conn = db.conn_lock().unwrap();
            conn.execute(
                "UPDATE notes SET content = ?2, source_file_path = NULL, source_file_type = 'md' WHERE id = ?1",
                rusqlite::params![note_id, edited],
            )
            .unwrap();
        }
        match WriteBackService::write_back(&db, note_id, false).unwrap() {
            WriteBackResult::Ok { .. } => {}
            other => panic!("应能从 documents 解析路径并写回，实际: {:?}", other),
        }
        assert_eq!(std::fs::read_to_string(&file).unwrap(), edited);

        let row = db.find_external_note(mount.id, "m.md").unwrap().unwrap();
        assert_eq!(
            row.source_hash,
            Some(crate::services::hash::sha256_hex(edited)),
            "legacy ext_* 指纹应同步"
        );
        let entries = db.list_external_entries(mount.id).unwrap();
        let e = entries.iter().find(|e| e.note_id == note_id).unwrap();
        assert!(!e.user_edited, "写回后旧挂载 UI 不应显示 user_edited");

        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&app_data);
    }

    /// M3：编辑器保存 + 写回成功后清空 notes.content 镜像，cached hash 对齐源指纹
    #[test]
    fn writeback_clears_mirror_content_after_document_sync() {
        let db = Database::init(":memory:").unwrap();
        let root = temp_dir("clear-root");
        let app_data = temp_dir("clear-app");
        let file = root.join("note.md");
        std::fs::write(&file, "# note\nalpha\n").unwrap();
        let out = DocIndexService::index_file(&db, &app_data, None, &root, &file, false).unwrap();
        let note_id = out.note_id;

        let edited = "# note\n编辑后的 newtoken\n";
        {
            let conn = db.conn_lock().unwrap();
            conn.execute(
                "UPDATE notes SET content = ?2, source_file_path = ?3, source_file_type = 'md' WHERE id = ?1",
                rusqlite::params![note_id, edited, file.to_string_lossy()],
            )
            .unwrap();
        }
        match WriteBackService::write_back(&db, note_id, false).unwrap() {
            WriteBackResult::Ok { .. } => {}
            other => panic!("写回应成功，实际: {:?}", other),
        }
        assert_eq!(std::fs::read_to_string(&file).unwrap(), edited);
        let note = db.get_note(note_id).unwrap().unwrap();
        assert_eq!(note.content, "", "写回成功后应清空 notes.content 镜像");
        let cached = db.get_note_cached_hash(note_id).unwrap().unwrap();
        let rec = db.get_document(note_id).unwrap().unwrap();
        assert_eq!(cached, rec.source_hash);
        assert!(!db.search_chunk_ids("newtoken", 10).unwrap().is_empty());

        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&app_data);
    }
}
