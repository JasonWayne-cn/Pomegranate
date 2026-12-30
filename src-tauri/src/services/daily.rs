use crate::database::Database;
use crate::error::AppError;
use crate::models::{DailyEntry, Note};

/// 每日笔记服务
pub struct DailyService;

impl DailyService {
    /// 列出全部日记（轻量元数据：id / 标题 / 日期 / 更新时间）
    pub fn list_all(db: &Database) -> Result<Vec<DailyEntry>, AppError> {
        db.list_all_dailies()
    }

    /// 查询每日笔记（不创建）
    pub fn get(db: &Database, date: &str) -> Result<Option<Note>, AppError> {
        validate_date(date)?;
        db.get_daily(date)
    }

    /// 获取或创建每日笔记
    pub fn get_or_create(db: &Database, date: &str) -> Result<Note, AppError> {
        validate_date(date)?;
        db.get_or_create_daily(date)
    }

    /// 找当前日期相邻的"真实存在"的日记日期。
    /// 用于每日笔记顶部 ← / → 按钮跳转——按真实日记跳，跳过没写的日子。
    pub fn get_neighbors(
        db: &Database,
        date: &str,
    ) -> Result<(Option<String>, Option<String>), AppError> {
        validate_date(date)?;
        db.get_daily_neighbors(date)
    }

    /// 获取某月有日记的日期列表
    pub fn list_dates(db: &Database, year: i32, month: i32) -> Result<Vec<String>, AppError> {
        if !(1..=12).contains(&month) {
            return Err(AppError::InvalidInput("月份必须在 1-12 之间".into()));
        }
        if year < 1970 || year > 9999 {
            return Err(AppError::InvalidInput("年份无效".into()));
        }
        db.list_daily_dates(year, month)
    }

    /// 快速记一笔：带 `[HH:MM]` 时间戳追加到今天的日记末尾。
    /// `images` 可选：已用 save_note_image 存进今天日记的图片相对路径，接在这条后面。
    /// 返回当天日记的 id。
    pub fn append_quick_capture(
        db: &Database,
        text: &str,
        images: &[String],
    ) -> Result<i64, AppError> {
        let text = text.trim();
        // 只认素材目录里的普通相对路径：不许跳出目录、不许带引号 / 尖括号
        let images: Vec<&str> = images
            .iter()
            .map(|s| s.trim().trim_start_matches('/'))
            .filter(|s| !s.is_empty())
            .collect();
        for p in &images {
            if p.contains("..") || p.contains(['"', '<', '>', '\n', '\r']) {
                return Err(AppError::InvalidInput(format!("图片路径不合法: {}", p)));
            }
        }
        if text.is_empty() && images.is_empty() {
            return Err(AppError::InvalidInput("内容不能为空".into()));
        }

        let today = chrono::Local::now().date_naive().format("%Y-%m-%d").to_string();
        let note = db.get_or_create_daily(&today)?;

        let now = chrono::Local::now().format("%H:%M").to_string();
        fn esc(s: &str) -> String {
            s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
        }
        let body = text
            .lines()
            .map(|l| l.trim_end())
            .filter(|l| !l.is_empty())
            .map(esc)
            .collect::<Vec<_>>()
            .join("<br>");
        let mut block = if body.is_empty() {
            format!("<p><strong>[{}]</strong></p>", now)
        } else {
            format!("<p><strong>[{}]</strong> {}</p>", now, body)
        };
        for p in &images {
            block.push_str(&format!(
                "<p><img src=\"kb-asset://{}\"></p>",
                p.replace('&', "&amp;")
            ));
        }

        // 与已有内容之间留一个空行，确保 markdown-it 把它当作独立 HTML 块解析
        let new_content = if note.content.is_empty() {
            block
        } else if note.content.ends_with("\n\n") {
            format!("{}{}", note.content, block)
        } else if note.content.ends_with('\n') {
            format!("{}\n{}", note.content, block)
        } else {
            format!("{}\n\n{}", note.content, block)
        };

        db.update_note_content(note.id, &new_content)?;
        crate::services::note::NoteService::after_note_write(db, note.id);
        Ok(note.id)
    }
}

/// 验证日期格式 YYYY-MM-DD
fn validate_date(date: &str) -> Result<(), AppError> {
    if date.len() != 10 || date.chars().nth(4) != Some('-') || date.chars().nth(7) != Some('-') {
        return Err(AppError::InvalidInput("日期格式必须为 YYYY-MM-DD".into()));
    }

    // 验证年月日是否为有效数字
    let parts: Vec<&str> = date.split('-').collect();
    if parts.len() != 3 {
        return Err(AppError::InvalidInput("日期格式必须为 YYYY-MM-DD".into()));
    }

    let _year: i32 = parts[0]
        .parse()
        .map_err(|_| AppError::InvalidInput("年份无效".into()))?;
    let month: i32 = parts[1]
        .parse()
        .map_err(|_| AppError::InvalidInput("月份无效".into()))?;
    let day: i32 = parts[2]
        .parse()
        .map_err(|_| AppError::InvalidInput("日期无效".into()))?;

    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return Err(AppError::InvalidInput("日期不合法".into()));
    }

    Ok(())
}
