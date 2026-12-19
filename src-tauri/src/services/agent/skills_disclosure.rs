//! 用户自定义 Skills 的按需披露。
//!
//! 目录：`<data_dir>/skills/<name>/SKILL.md`（或 `<data_dir>/skills/<name>.md`）。
//! 文件头部可用 frontmatter 声明 `name` / `description`：
//! ```text
//! ---
//! name: weekly-report
//! description: 生成周报草稿
//! ---
//! 正文...
//! ```
//! system prompt 只注入「名字 + 一行描述」索引；模型命中后用 `load_skill(name)` 加载正文。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::error::AppError;

/// 正文最大加载长度
const MAX_BODY_CHARS: usize = 12_000;

#[derive(Debug, Clone)]
pub struct SkillEntry {
    pub name: String,
    pub description: String,
    pub path: PathBuf,
}

/// 解析可选 frontmatter，返回 (字段表, 正文)
fn parse_frontmatter(content: &str) -> (HashMap<String, String>, String) {
    let mut fields = HashMap::new();
    let trimmed = content.strip_prefix('\u{feff}').unwrap_or(content);
    if let Some(rest) = trimmed.strip_prefix("---") {
        if let Some(end) = rest.find("\n---") {
            let header = &rest[..end];
            for line in header.lines() {
                if let Some((k, v)) = line.split_once(':') {
                    fields.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
                }
            }
            let body_start = end + 4; // "\n---"
            let body = rest[body_start..]
                .strip_prefix('\n')
                .unwrap_or(&rest[body_start..]);
            return (fields, body.to_string());
        }
    }
    (fields, trimmed.to_string())
}

fn first_non_empty_line(text: &str) -> String {
    text.lines()
        .map(|l| l.trim().trim_start_matches('#').trim())
        .find(|l| !l.is_empty())
        .unwrap_or("")
        .chars()
        .take(120)
        .collect()
}

/// 扫描技能目录
pub fn discover_skills(data_dir: &Path) -> Vec<SkillEntry> {
    let dir = data_dir.join("skills");
    let mut entries = Vec::new();
    let Ok(read_dir) = std::fs::read_dir(&dir) else {
        return entries;
    };
    for item in read_dir.flatten() {
        let path = item.path();
        let file = if path.is_dir() {
            let skill = path.join("SKILL.md");
            if !skill.is_file() {
                continue;
            }
            skill
        } else if path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("md"))
            .unwrap_or(false)
        {
            path.clone()
        } else {
            continue;
        };
        let Ok(content) = std::fs::read_to_string(&file) else {
            continue;
        };
        let (fields, body) = parse_frontmatter(&content);
        let fallback_name = if path.is_dir() {
            path.file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_string()
        } else {
            path.file_stem()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_string()
        };
        let name = fields
            .get("name")
            .filter(|n| !n.is_empty())
            .cloned()
            .unwrap_or(fallback_name);
        if name.is_empty() {
            continue;
        }
        let description = fields
            .get("description")
            .filter(|d| !d.is_empty())
            .cloned()
            .unwrap_or_else(|| first_non_empty_line(&body));
        entries.push(SkillEntry {
            name,
            description,
            path: file,
        });
    }
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    entries
}

/// 渲染 system prompt 用的技能索引（名字 + 一行描述）
pub fn render_skill_index(entries: &[SkillEntry]) -> String {
    if entries.is_empty() {
        return String::new();
    }
    let mut out = String::from("【可按需加载的技能】用 load_skill(name) 读取正文后再使用：\n");
    for e in entries {
        out.push_str(&format!("- {}：{}\n", e.name, e.description));
    }
    out
}

/// 校验技能名，避免路径穿越
fn is_valid_skill_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// 加载技能正文（带大小上限）
pub fn load_skill(data_dir: &Path, name: &str) -> Result<String, AppError> {
    let name = name.trim();
    if !is_valid_skill_name(name) {
        return Err(AppError::InvalidInput(format!(
            "技能名非法: {name}（仅允许字母/数字/-/_）"
        )));
    }
    let entries = discover_skills(data_dir);
    let Some(entry) = entries.into_iter().find(|e| e.name == name) else {
        return Err(AppError::NotFound(format!("未找到技能: {name}")));
    };
    let content = std::fs::read_to_string(&entry.path)?;
    let (_fields, body) = parse_frontmatter(&content);
    let body = body.trim();
    if body.chars().count() > MAX_BODY_CHARS {
        let head: String = body.chars().take(MAX_BODY_CHARS).collect();
        Ok(format!("{head}\n…（技能正文超过 {MAX_BODY_CHARS} 字符，已截断）"))
    } else {
        Ok(body.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "pome-skill-{tag}-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn discovers_and_loads_skill_with_frontmatter() {
        let root = temp_dir("ok");
        let skill_dir = root.join("skills/weekly-report");
        std::fs::create_dir_all(&skill_dir).unwrap();
        std::fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: weekly-report\ndescription: 生成周报草稿\n---\n# 步骤\n先收集本周笔记。",
        )
        .unwrap();
        let entries = discover_skills(&root);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "weekly-report");
        assert_eq!(entries[0].description, "生成周报草稿");
        let index = render_skill_index(&entries);
        assert!(index.contains("weekly-report：生成周报草稿"));
        let body = load_skill(&root, "weekly-report").unwrap();
        assert!(body.contains("先收集本周笔记"));
        assert!(!body.contains("description:"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_invalid_names_and_unknown_skills() {
        let root = temp_dir("bad");
        assert!(load_skill(&root, "../etc").is_err());
        assert!(load_skill(&root, "not-exist").is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn falls_back_to_first_line_description() {
        let root = temp_dir("nofm");
        std::fs::create_dir_all(root.join("skills")).unwrap();
        std::fs::write(root.join("skills/sum.md"), "# 总结助手\n把长文压成要点").unwrap();
        let entries = discover_skills(&root);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "sum");
        assert_eq!(entries[0].description, "总结助手");
        let _ = std::fs::remove_dir_all(&root);
    }
}
