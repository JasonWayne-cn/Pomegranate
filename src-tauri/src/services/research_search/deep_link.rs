//! 知网 / 百度学术的检索深链。
//!
//! 应用**不**对这两家平台发起任何请求，只生成 URL 交给系统浏览器打开；
//! 用户在自己账号下检索、导出题录，回到应用导入。
//!
//! 平台改版只改这里。

use crate::error::AppError;

/// 生成检索深链（仅支持 cnki / baidu_scholar）。
pub fn build_url(source: &str, query: &str) -> Result<String, AppError> {
    let query = query.trim();
    if query.is_empty() {
        return Err(AppError::InvalidInput("检索关键词不能为空".into()));
    }
    let encoded = urlencoding::encode(query);
    match source {
        // 知网新版检索页（主题检索）。URL 结构若有变动，只需改本行。
        "cnki" => Ok(format!(
            "https://kns.cnki.net/kns8s/defaultresult/index?kw={encoded}&korder=SU"
        )),
        // 百度学术综合检索。
        "baidu_scholar" => Ok(format!("https://xueshu.baidu.com/s?wd={encoded}")),
        other => Err(AppError::InvalidInput(format!(
            "不支持跳转的来源: {other}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_cnki_url() {
        let url = build_url("cnki", "深度学习").unwrap();
        assert!(url.starts_with("https://kns.cnki.net/"));
        assert!(!url.contains("深度学习"));
    }

    #[test]
    fn builds_baidu_scholar_url() {
        let url = build_url("baidu_scholar", "machine learning").unwrap();
        assert_eq!(url, "https://xueshu.baidu.com/s?wd=machine%20learning");
    }

    #[test]
    fn rejects_unknown_source() {
        assert!(build_url("elsevier", "x").is_err());
        assert!(build_url("cnki", "  ").is_err());
    }
}
