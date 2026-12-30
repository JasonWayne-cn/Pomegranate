use crate::database::Database;
use crate::error::AppError;
use crate::models::{
    HiddenFolderCount, Note, NoteContentItem, NoteImageRef, NoteInput, NotePresence, NoteQuery,
    PageResult,
};
use crate::services::mount::MountService;
use crate::services::sync_v1::attachment_scan::extract_local_refs;

/// 单篇文档最多回传的图片数，防一篇图墙文档撑爆 IPC 载荷 / 刷屏 AI 回答下方。
const MAX_IMAGES_PER_NOTE: usize = 12;

/// 文档服务
pub struct NoteService;

impl NoteService {
    /// 抽取一批文档 content 里的图片资源，给 AI 回答下方"溯源"挂缩略图用。
    ///
    /// 入参一般来自 AI message 的 references（引用了哪几篇文档）。逐篇取 content，
    /// 复用 `extract_local_refs` 抽出所有本地资产相对路径，再按 `kb_assets/images/`
    /// 路径段过滤——只留图片，自然排除视频(`videos/`)、PDF(`pdfs/`)、附件(`attachments/`)。
    /// 加密文档 content 是占位符，抽不到图；查不到的 note_id 静默跳过（可能已删）。
    pub fn images_for_notes(
        db: &Database,
        note_ids: &[i64],
    ) -> Result<Vec<NoteImageRef>, AppError> {
        let mut out = Vec::new();
        for &id in note_ids {
            // get_note 返回 Result<Option<Note>>：查不到（None）或出错都静默跳过
            let note = match db.get_note(id) {
                Ok(Some(n)) => n,
                _ => continue,
            };
            let images: Vec<String> = extract_local_refs(&note.content)
                .into_iter()
                // dev 前缀目录 `dev-kb_assets/images/` 同样含该子串，prod/dev 都覆盖
                .filter(|rel| rel.contains("kb_assets/images/"))
                .take(MAX_IMAGES_PER_NOTE)
                .collect();
            if !images.is_empty() {
                out.push(NoteImageRef {
                    note_id: id,
                    title: note.title,
                    images,
                });
            }
        }
        Ok(out)
    }

    /// 创建文档
    pub fn create(db: &Database, input: &NoteInput) -> Result<Note, AppError> {
        if input.title.trim().is_empty() {
            return Err(AppError::InvalidInput("文档标题不能为空".into()));
        }
        let note = db.create_note(input)?;
        crate::services::index_queue::enqueue_note(note.id);
        Self::sync_chunks_best_effort(db, note.id);
        Ok(note)
    }

    /// 内部笔记 chunk/FTS 最佳努力同步（失败只记日志，不阻断保存）。
    fn sync_chunks_best_effort(db: &Database, note_id: i64) {
        if let Err(e) =
            crate::services::doc_indexer::DocIndexService::index_internal_note(db, note_id)
        {
            log::warn!("[note] 内部笔记切块失败 note={}: {}", note_id, e);
        }
    }

    /// 直接 DB 写入路径（导入 / 同步 / 白板 / 快照恢复等）后的 chunk + 向量维护。
    /// 走统一索引内核，失败只记日志不阻断写入。
    pub fn after_note_write(db: &Database, note_id: i64) {
        Self::sync_chunks_best_effort(db, note_id);
        crate::services::index_queue::enqueue_note(note_id);
    }

    /// 更新文档
    ///
    /// 仅做 DB 写入。外部 .md 写回由前端在保存成功后**显式调用** `write_back_source_md`，
    /// 这样冲突状态可以直接返回给调用方，避免事件 + 状态机的复杂度。
    pub fn update(db: &Database, id: i64, input: &NoteInput) -> Result<Note, AppError> {
        if input.title.trim().is_empty() {
            return Err(AppError::InvalidInput("文档标题不能为空".into()));
        }
        // 覆盖之前留一份旧正文（自带时间窗节流 + 内容去重，见 services::snapshot）。
        // 必须在 update_note 之前 —— 此刻库里还是上一版；也必须在这一层而不是 DAO 里，
        // 因为 capture_auto 会自己去 get_note，在 DAO 的锁内再调会把同一个 Mutex 锁死。
        crate::services::snapshot::capture_auto(db, id);
        let note = db.update_note(id, input)?;
        crate::services::index_queue::enqueue_note(id);
        Self::sync_chunks_best_effort(db, id);
        Ok(note)
    }

    /// 传入的正文是否只是加密占位符（各版本 / 同步写入的占位都以「🔒 已加密」开头）
    pub fn is_encrypted_placeholder(content: &str) -> bool {
        content.trim_start().starts_with("🔒 已加密")
    }

    /// 保存文档（编辑器等 IPC 入口走这里）：加密文档自动重新加密，普通文档同 [`Self::update`]。
    ///
    /// 加密文档三种情况：
    /// - 传来的正文是占位符（只改了标题 / 文件夹，或者没解锁的入口原样传回）→ 只更新标题，密文不动
    /// - 保险库已解锁 → 把新正文加密写进 blob，content 继续是占位符
    /// - 保险库锁着 → 拒绝保存，绝不把明文写进 content
    pub fn update_with_vault(
        db: &Database,
        vault: &std::sync::RwLock<crate::services::vault::VaultState>,
        id: i64,
        input: &NoteInput,
    ) -> Result<Note, AppError> {
        let encrypted = db.get_note_is_encrypted(id)?;
        if !encrypted {
            return Self::update(db, id, input);
        }
        if input.title.trim().is_empty() {
            return Err(AppError::InvalidInput("文档标题不能为空".into()));
        }
        if Self::is_encrypted_placeholder(&input.content) {
            let note = db.update_encrypted_note(id, &input.title, input.folder_id, None)?;
            crate::services::index_queue::enqueue_note(id);
            Self::sync_chunks_best_effort(db, id);
            return Ok(note);
        }
        let blob = crate::services::vault::VaultService::encrypt_plaintext(
            vault,
            input.content.as_bytes(),
        )
        .map_err(|_| {
            AppError::Custom("保险库已锁定，请先解锁再保存这篇加密文档".to_string())
        })?;
        let note = db.update_encrypted_note(id, &input.title, input.folder_id, Some(&blob))?;
        crate::services::index_queue::enqueue_note(id);
        Self::sync_chunks_best_effort(db, id);
        Ok(note)
    }

    /// 批量移动文档到指定文件夹；返回实际移动的条数
    ///
    /// - `folder_id = None` → 移到根目录
    /// - folder_id 的合法性由前端（`folderApi.list()`）保证；这里不再 round-trip 校验
    pub fn move_batch(
        db: &Database,
        ids: &[i64],
        folder_id: Option<i64>,
    ) -> Result<usize, AppError> {
        if ids.is_empty() {
            return Ok(0);
        }
        db.move_notes_batch(ids, folder_id)
    }

    /// 批量软删除（移入回收站）；返回实际标记删除的条数
    pub fn trash_batch(db: &Database, ids: &[i64]) -> Result<usize, AppError> {
        if ids.is_empty() {
            return Ok(0);
        }
        let affected = db.soft_delete_notes_batch(ids)?;
        if affected > 0 {
            for &id in ids {
                crate::services::index_queue::enqueue_note(id);
            }
        }
        Ok(affected)
    }

    /// 批量给多篇文档追加标签（不清除原有标签）；返回新增的关联条数
    ///
    /// 挂载的 Markdown 文档先写回源文件 frontmatter；
    /// 不可写回的挂载文档（PDF / Word / Excel、只读挂载点）会被跳过，
    /// 避免出现「UI 显示已打标签、下次扫描又被源文件覆盖」的假象。
    pub fn add_tags_batch(
        db: &Database,
        note_ids: &[i64],
        tag_ids: &[i64],
    ) -> Result<usize, AppError> {
        if note_ids.is_empty() || tag_ids.is_empty() {
            return Ok(0);
        }

        let mut writable_ids = Vec::with_capacity(note_ids.len());
        for &note_id in note_ids {
            let mut names: Vec<String> = db
                .get_note_tags(note_id)?
                .into_iter()
                .map(|t| t.name)
                .collect();
            for &tag_id in tag_ids {
                if let Some(name) = db.get_tag_name(tag_id)? {
                    if !names.iter().any(|n| n == &name) {
                        names.push(name);
                    }
                }
            }
            // 内部文档恒为 Ok；挂载文档仅在可写 Markdown 时 Ok
            if MountService::write_tags_to_markdown(db, note_id, &names).is_ok() {
                writable_ids.push(note_id);
            }
        }

        if writable_ids.is_empty() {
            return Ok(0);
        }
        db.add_tags_to_notes_batch(&writable_ids, tag_ids)
    }

    /// 删除文档（永久删除，预留给未来使用）
    #[allow(dead_code)]
    pub fn delete(db: &Database, id: i64) -> Result<(), AppError> {
        let deleted = db.delete_note(id)?;
        if !deleted {
            return Err(AppError::NotFound(format!("文档 {} 不存在", id)));
        }
        crate::services::index_queue::enqueue_note(id);
        Ok(())
    }

    /// 获取单个文档
    ///
    /// 外部挂载文档先从磁盘刷新一次影子缓存，保证打开时看到的是最新内容。
    pub fn get(db: &Database, id: i64) -> Result<Note, AppError> {
        let refreshed = crate::services::mount::MountService::refresh_if_external(db, id);
        let mut note = db
            .get_note(id)?
            .ok_or_else(|| AppError::NotFound(format!("文档 {} 不存在", id)))?;
        // M2：外部文档正文唯一真相在磁盘/转换产物，统一经 DocTextService 读取
        if db.get_document(id)?.is_some() {
            match refreshed {
                Some(text) => note.content = text,
                None => {
                    match crate::services::doc_text::DocTextService::full_text_anywhere(db, id) {
                        Ok(text) => note.content = text,
                        Err(e) => log::warn!("[note] 读取外部文档正文失败 id={}: {}", id, e),
                    }
                }
            }
        }
        Ok(note)
    }

    /// 切换文档置顶状态
    pub fn toggle_pin(db: &Database, id: i64) -> Result<bool, AppError> {
        db.toggle_pin(id)
    }

    /// 移动文档到文件夹
    pub fn move_to_folder(
        db: &Database,
        note_id: i64,
        folder_id: Option<i64>,
    ) -> Result<(), AppError> {
        db.move_note_to_folder(note_id, folder_id)
    }

    /// 批量重排同一 folder 内文档的 sort_order（自定义排序专用）
    pub fn reorder(db: &Database, ordered_ids: &[i64]) -> Result<(), AppError> {
        db.reorder_notes(ordered_ids)
    }

    /// 拖拽排序用：取当前筛选条件下**全部**文档 id（不分页），按当前 sort_by 排序。
    /// 前端拿到完整 id 列表后做 arrayMove → reorder，保证跨页 sort_order 一致。
    pub fn list_ids_for_reorder(db: &Database, query: &NoteQuery) -> Result<Vec<i64>, AppError> {
        db.list_note_ids_for_reorder(
            query.folder_id,
            query.keyword.as_deref(),
            query.uncategorized.unwrap_or(false),
            query.include_descendants.unwrap_or(true),
            query.sort_by.as_deref(),
            query.sort_desc,
            query.include_external_docs.unwrap_or(false),
            query.search_content.unwrap_or(false),
        )
    }

    /// 全部移到回收站（软删，可在回收站恢复）
    pub fn trash_all(db: &Database) -> Result<usize, AppError> {
        let affected = db.trash_all_notes()?;
        if affected > 0 {
            crate::services::index_queue::enqueue_all();
        }
        Ok(affected)
    }

    /// 查询文档列表（分页）
    pub fn list(db: &Database, query: &NoteQuery) -> Result<PageResult<Note>, AppError> {
        let page = query.page.unwrap_or(1).max(1);
        let page_size = query.page_size.unwrap_or(20).clamp(1, 100);

        let (items, total) = db.list_notes(
            query.folder_id,
            query.keyword.as_deref(),
            page,
            page_size,
            query.uncategorized.unwrap_or(false),
            // 默认递归子文件夹（符合用户直觉：点父目录看到所有子树文档）
            query.include_descendants.unwrap_or(true),
            query.sort_by.as_deref(),
            query.sort_desc,
            query.include_external_docs.unwrap_or(false),
            query.search_content.unwrap_or(false),
            query.file_kinds.as_deref(),
            query.include_readonly.unwrap_or(true),
        )?;

        Ok(PageResult {
            items,
            total,
            page,
            page_size,
        })
    }

    /// 按 id 批量取文档正文（卡片视图 / 移动端预览等按需查询）。
    pub fn contents(db: &Database, note_ids: &[i64]) -> Result<Vec<NoteContentItem>, AppError> {
        let rows = db.get_note_contents(note_ids)?;
        Ok(rows
            .into_iter()
            .map(|(id, content)| NoteContentItem { id, content })
            .collect())
    }

    /// 批量查询文档是否存在 LLM 图谱 / 框图（列表仅判断有无，状态在单文档页查询）。
    pub fn presence(db: &Database, note_ids: &[i64]) -> Result<Vec<NotePresence>, AppError> {
        db.list_note_presence(note_ids)
    }

    /// 批量生成卡片预览摘要：后端把 Markdown/HTML 转纯文本并截断到 `max_chars`，
    /// 前端不再拉整篇正文做解析（`notePreviewText` 的语义在 Rust 侧保持简化版）。
    pub fn previews(
        db: &Database,
        note_ids: &[i64],
        max_chars: Option<usize>,
    ) -> Result<Vec<crate::models::NotePreviewItem>, AppError> {
        let max = max_chars.unwrap_or(360).clamp(1, 2000);
        let rows = db.get_note_preview_sources(note_ids)?;
        Ok(rows
            .into_iter()
            .map(|(id, title, content, note_type)| {
                let preview = if note_type == "whiteboard" {
                    "白板".to_string()
                } else {
                    // 保留换行先剥标记：第一行恰好是标题时跳过，避免卡片标题重复出现
                    let plain = kb_core::plain_text::markdown_to_plain(&content, true);
                    let title = title.trim();
                    let lines: Vec<&str> = plain.lines().collect();
                    let body = if !title.is_empty()
                        && lines.first().map(|l| l.trim()) == Some(title)
                    {
                        lines[1..].join(" ")
                    } else {
                        lines.join(" ")
                    };
                    body.split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")
                        .chars()
                        .take(max)
                        .collect::<String>()
                };
                crate::models::NotePreviewItem { id, preview }
            })
            .collect())
    }

    // ─── T-003 隐藏文档 ────────────────────────────

    /// 切换文档"隐藏"状态
    pub fn set_hidden(db: &Database, id: i64, hidden: bool) -> Result<bool, AppError> {
        let changed = db.set_note_hidden(id, hidden)?;
        if changed {
            crate::services::index_queue::enqueue_note(id);
        }
        Ok(changed)
    }

    /// 列出所有隐藏文档（分页 + 可选目录过滤）
    pub fn list_hidden(
        db: &Database,
        page: Option<usize>,
        page_size: Option<usize>,
        folder_id: Option<i64>,
        uncategorized: Option<bool>,
    ) -> Result<PageResult<Note>, AppError> {
        let page = page.unwrap_or(1).max(1);
        let page_size = page_size.unwrap_or(20).clamp(1, 100);
        let (items, total) =
            db.list_hidden_notes(page, page_size, folder_id, uncategorized.unwrap_or(false))?;
        Ok(PageResult {
            items,
            total,
            page,
            page_size,
        })
    }

    /// 列出所有"含至少一篇隐藏文档"的 folder_id（含 None=未分类）
    pub fn list_hidden_folder_ids(db: &Database) -> Result<Vec<Option<i64>>, AppError> {
        db.list_hidden_folder_ids()
    }

    /// 按文件夹统计隐藏文档数量（None=未分类）
    pub fn list_hidden_folder_counts(db: &Database) -> Result<Vec<HiddenFolderCount>, AppError> {
        db.list_hidden_folder_counts()
    }

    // ─── T-007 文档加密 ────────────────────────────

    /// 加密这篇文档：读 content → vault 加密 → 写入 blob + 占位 content；
    /// 同时立即把 `images/{id}/` 下所有明文图片迁移成 `.enc`。
    ///
    /// 要求 vault 已解锁。调用前自行检查 `VaultService::status`。
    /// 图片迁移是 best-effort：迁移失败会回滚 DB（取消加密），保证 DB 与磁盘一致。
    pub fn encrypt_note(
        db: &Database,
        vault: &std::sync::RwLock<crate::services::vault::VaultState>,
        app_data_dir: &std::path::Path,
        id: i64,
    ) -> Result<(), AppError> {
        // 读现有明文 content
        let note = db
            .get_note(id)?
            .ok_or_else(|| AppError::NotFound(format!("文档 {} 不存在", id)))?;
        if note.is_encrypted {
            return Err(AppError::Custom("文档已经处于加密态".to_string()));
        }
        // 外部挂载文件在磁盘上是明文，加密影子行没有意义且会破坏写回
        if db.get_external_note_meta(id)?.is_some() {
            return Err(AppError::Custom(
                "外部目录中的文档不能加密（源文件仍是明文）".to_string(),
            ));
        }
        let blob = crate::services::vault::VaultService::encrypt_plaintext(
            vault,
            note.content.as_bytes(),
        )?;
        // 占位符不会参与 FTS5 匹配（跟标题分隔开）；前端也用它做"已加密"提示
        const PLACEHOLDER: &str = "🔒 已加密内容——请解锁后查看";
        db.enable_note_encryption(id, PLACEHOLDER, &blob)?;

        // 立即迁移图片到 .enc。失败则回滚 DB，避免出现"DB 已加密但图片仍是明文"的不一致状态
        if let Err(e) = crate::services::image::ImageService::migrate_note_images(
            vault,
            app_data_dir,
            id,
            crate::services::image::ImageMigration::Encrypt,
        ) {
            log::error!("文档 {} 图片加密迁移失败，回滚 DB 加密：{}", id, e);
            db.disable_note_encryption(id, &note.content)?;
            return Err(AppError::Custom(format!("图片加密迁移失败：{}", e)));
        }
        // 加密后正文变为占位符：让后台索引删除该文档的明文向量
        crate::services::index_queue::enqueue_note(id);
        Ok(())
    }

    /// 解密并返回明文（不改库状态）。vault 必须已解锁
    pub fn decrypt_note(
        db: &Database,
        vault: &std::sync::RwLock<crate::services::vault::VaultState>,
        id: i64,
    ) -> Result<String, AppError> {
        let blob = db
            .get_encrypted_blob(id)?
            .ok_or_else(|| AppError::NotFound(format!("文档 {} 未加密或不存在", id)))?;
        let plaintext_bytes = crate::services::vault::VaultService::decrypt_blob(vault, &blob)?;
        String::from_utf8(plaintext_bytes)
            .map_err(|e| AppError::Custom(format!("密文解码为 UTF-8 失败: {}", e)))
    }

    /// 取消加密：解密后把明文写回 content + 清 blob；
    /// 同时立即把 `images/{id}/` 下所有 `.enc` 图片解密回原后缀。
    ///
    /// 图片迁移失败回滚 DB（重新加密 placeholder + blob），保证一致性。
    pub fn disable_encrypt(
        db: &Database,
        vault: &std::sync::RwLock<crate::services::vault::VaultState>,
        app_data_dir: &std::path::Path,
        id: i64,
    ) -> Result<(), AppError> {
        let plaintext = Self::decrypt_note(db, vault, id)?;
        // 先存一份加密 blob 用于回滚
        let blob = db
            .get_encrypted_blob(id)?
            .ok_or_else(|| AppError::NotFound(format!("文档 {} 未加密", id)))?;
        db.disable_note_encryption(id, &plaintext)?;

        if let Err(e) = crate::services::image::ImageService::migrate_note_images(
            vault,
            app_data_dir,
            id,
            crate::services::image::ImageMigration::Decrypt,
        ) {
            log::error!("文档 {} 图片解密迁移失败，回滚 DB 解密：{}", id, e);
            const PLACEHOLDER: &str = "🔒 已加密内容——请解锁后查看";
            db.enable_note_encryption(id, PLACEHOLDER, &blob)?;
            return Err(AppError::Custom(format!("图片解密迁移失败：{}", e)));
        }
        // 明文已恢复：重新索引该文档
        crate::services::index_queue::enqueue_note(id);
        Ok(())
    }

    /// T-014 网页剪藏：抓 URL → markdown → 创建文档 → 正文图片落本地
    ///
    /// `folder_id` 优先级：用户传入 > None（根目录）。
    ///
    /// `app_data_dir` 必须是 `AppState.data_dir`（DataDirResolver 解析过的实际数据目录），
    /// 不能用 framework 默认的 `app_data_dir()`——否则图片会落到用户没在用的目录里。
    ///
    /// 图片处理放在建文档**之后**：`rewrite_external_images` 按 note_id 分目录落盘，
    /// 必须先有 id。下载失败不影响剪藏本身（正文保留原始外链，仅记 warn）。
    pub async fn clip_url(
        db: &Database,
        url: &str,
        folder_id: Option<i64>,
        app_data_dir: &std::path::Path,
    ) -> Result<Note, AppError> {
        // 用户在设置里配的 Jina API Key（可空）——仅作直连失败时的兜底，读不到就当没配
        let jina_key = db
            .get_config(crate::services::web_clip::JINA_KEY_CONFIG)
            .unwrap_or(None);

        let clipped = crate::services::web_clip::fetch_page(url, jina_key.as_deref()).await?;

        // 文档正文头部加一行 source 元信息，方便用户回溯原文
        let body = format!(
            "> 🌐 来源：[{src}]({src})\n\n{content}",
            src = clipped.source_url,
            content = clipped.markdown,
        );

        let mut input = NoteInput {
            title: clipped.title,
            content: body,
            folder_id,
        };
        let note = Self::create(db, &input)?;

        // 正文里的 https:// 图片下载到本地（微信等站点的防盗链绕过已在该函数内处理），
        // 否则文档里的图迟早因 CDN 过期 / Referer 校验而裂掉。
        match crate::services::import_attachments::rewrite_external_images(
            &input.content,
            note.id,
            app_data_dir,
        )
        .await
        {
            Ok(rewrite) => {
                if !rewrite.missing.is_empty() {
                    log::warn!(
                        "[web-clip] 文档 {} 有 {} 张图片下载失败，保留原始外链",
                        note.id,
                        rewrite.missing.len()
                    );
                }
                if rewrite.copied > 0 {
                    input.content = rewrite.new_body;
                    return Self::update(db, note.id, &input);
                }
            }
            Err(e) => {
                log::warn!("[web-clip] 文档 {} 图片本地化失败：{}", note.id, e);
            }
        }

        Ok(note)
    }

    /// 剪藏网页并返回**可直接插入编辑器的 HTML**，不新建文档——供编辑器工具栏用。
    ///
    /// 与 [`Self::clip_url`] 的区别只在落点：那个建新文档，这个把正文插进已有文档。
    /// 因此图片本地化要传**当前文档的 id**（`rewrite_external_images` 按 note_id 分目录），
    /// 图片才会跟着宿主文档走、随其一起被同步和清理。
    ///
    /// 返回 HTML 而非 markdown：Tiptap 的 `insertContent` 吃 HTML，
    /// 在这里用现成的 `markdown_to_html` 转好，前端就不必再引一个 markdown 解析器。
    /// 内容带 `> 🌐 来源：...` 头，与新建文档的正文格式保持一致。
    pub async fn clip_url_to_html(
        db: &Database,
        url: &str,
        note_id: i64,
        app_data_dir: &std::path::Path,
    ) -> Result<String, AppError> {
        let jina_key = db
            .get_config(crate::services::web_clip::JINA_KEY_CONFIG)
            .unwrap_or(None);

        let clipped = crate::services::web_clip::fetch_page(url, jina_key.as_deref()).await?;

        let body = format!(
            "> 🌐 来源：[{src}]({src})\n\n{content}",
            src = clipped.source_url,
            content = clipped.markdown,
        );

        // 图片本地化失败不阻断插入：正文保留原始外链，用户仍拿得到内容（与 clip_url 同策略）
        match crate::services::import_attachments::rewrite_external_images(
            &body,
            note_id,
            app_data_dir,
        )
        .await
        {
            Ok(rewrite) => {
                if !rewrite.missing.is_empty() {
                    log::warn!(
                        "[web-clip] 插入文档 {} 时有 {} 张图片下载失败，保留原始外链",
                        note_id,
                        rewrite.missing.len()
                    );
                }
                if rewrite.copied > 0 {
                    return Ok(crate::services::markdown::markdown_to_html(&rewrite.new_body));
                }
            }
            Err(e) => {
                log::warn!("[web-clip] 插入文档 {} 时图片本地化失败：{}", note_id, e);
            }
        }

        Ok(crate::services::markdown::markdown_to_html(&body))
    }
}

#[cfg(test)]
mod preview_and_daily_range_tests {
    use super::*;
    use crate::database::Database;
    use crate::models::{NoteInput, NotePreviewItem};
    use crate::services::note_tasks;

    fn make_note(db: &Database, title: &str, content: &str) -> i64 {
        db.create_note(&NoteInput {
            title: title.into(),
            content: content.into(),
            folder_id: None,
        })
        .unwrap()
        .id
    }

    #[test]
    fn previews_strip_markdown_and_skip_duplicate_title() {
        let db = Database::init(":memory:").unwrap();
        let id = make_note(
            &db,
            "标题甲",
            "# 标题甲\n\n**加粗** 与 [[双链]] 和 [链接](https://x.com)，后面很长很长的一段文字",
        );
        let items: Vec<NotePreviewItem> = NoteService::previews(&db, &[id], Some(10)).unwrap();
        assert_eq!(items.len(), 1);
        let p = &items[0].preview;
        assert!(p.starts_with("加粗"), "应剥掉 markdown 并跳过重复标题: {p}");
        assert!(p.chars().count() <= 10, "应按字符截断: {p}");
    }

    #[test]
    fn get_external_document_reads_content_from_disk() {
        let db = Database::init(":memory:").unwrap();
        let base = std::env::temp_dir().join(format!(
            "pomegranate-note-get-ext-{}",
            uuid::Uuid::new_v4()
        ));
        let root = base.join("root");
        let app_data = base.join("app");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&app_data).unwrap();
        let file = root.join("a.md");
        std::fs::write(&file, "# 外部\nexternaltoken 正文\n").unwrap();

        let out = crate::services::doc_indexer::DocIndexService::index_file(
            &db,
            &app_data,
            None,
            &root,
            &file,
            false,
        )
        .unwrap();
        let note = NoteService::get(&db, out.note_id).unwrap();
        assert!(
            note.content.contains("externaltoken"),
            "外部文档正文应来自磁盘: {:?}",
            note.content
        );

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn migration_removes_is_scratch_and_rebuilds_indexes() {
        let db = Database::init(":memory:").unwrap();
        let conn = db.conn_lock().unwrap();
        let cols: Vec<String> = conn
            .prepare("PRAGMA table_info(notes)")
            .unwrap()
            .query_map([], |r| r.get(1))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert!(!cols.iter().any(|c| c == "is_scratch"), "is_scratch 列应已删除");
        let idx: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='index' AND name IN ('idx_notes_active_pinned','idx_notes_stats')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(idx, 2, "重建的两个性能索引应存在");
        let scratch_idx: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='index' AND name='idx_notes_scratch'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(scratch_idx, 0, "idx_notes_scratch 应已删除");
    }

    #[test]
    fn daily_task_range_only_returns_notes_inside_range() {
        let db = Database::init(":memory:").unwrap();
        // 15 号、20 号各一篇日记，查询 16~19 号应返回空
        for date in ["2026-12-15", "2026-12-20"] {
            db.create_note_with_uuid(
                &NoteInput {
                    title: format!("{date} 的日记"),
                    content: "- [ ] 任务".into(),
                    folder_id: None,
                },
                &format!("uuid-{date}"),
                true,
                Some(date),
                false,
            )
            .unwrap();
        }
        let none = note_tasks::list_daily_range(&db, "2026-12-16", "2026-12-19", true).unwrap();
        assert!(none.is_empty(), "区间外不应返回: {none:?}");
        let hit = note_tasks::list_daily_range(&db, "2026-12-14", "2026-12-16", true).unwrap();
        assert_eq!(hit.len(), 1);
        assert_eq!(hit[0].text, "任务");
    }
}
