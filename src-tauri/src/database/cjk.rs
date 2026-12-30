//! 中文查询的分段与加权 n-gram 展开。
//!
//! # 为什么需要
//!
//! SQLite FTS5 的 `unicode61` 分词器把**连续汉字合并成一个长 token**：
//! 「本地仓库说明」整体是一个 token。这带来两层问题：
//!
//! 1. 精确匹配 `"仓库"` 找不到它（token 不等于 "仓库"）——
//!    现有做法是改用前缀匹配 `仓库*`，但**前缀只从 token 开头匹配**，
//!    「仓库」在中间照样 miss；
//! 2. FTS 落空后退到 LIKE 兜底，而 `%本地说明%` 要求**连续出现** ——
//!    用户搜「本地说明」，文档里写的是「本地仓库说明」，一样找不到。
//!
//! 第 2 条是真实的召回缺口：中文用户不会像英文那样自觉加空格分词。
//!
//! # 做法
//!
//! 不引入分词器（jieba 之类要带词典、增体积、且对新词/专有名词一样会切错），
//! 改用**加权 n-gram**：把一个中文 token 展开成「整体 + 3-gram + 2-gram」，
//! 按可信度给不同权重，最后用累加分过及格线。
//!
//! | 模式 | 权重 | 含义 |
//! |---|---|---|
//! | 整个 token | 5 | 完整命中，最可信 |
//! | 3-gram | 2 | 较可信 |
//! | 2-gram | 1 | 弱信号，单独一个不算数 |
//!
//! 「本地说明」→ 整体(5) + 本地说(2)/地说明(2) + 本地(1)/地说(1)/说明(1)。
//! 对「本地仓库说明」：本地 ✓ + 说明 ✓ = 2 分，过线 → 召回。
//! 而对一篇只碰巧出现「说明」的无关文档：1 分，不过线 → 不召回。
//! 及格线取 2 正是为了**挡住"只因为撞上一个通用二字词就命中"**。
//!
//! # 与用户输入的空格的关系
//!
//! 空格是用户明确的「收窄」意图（搜「docker 部署」= 两者都要有），
//! 所以**token 之间是 AND**，token 内部才是 n-gram 加权 OR。
//! 这比一律 OR 更贴合预期 —— 否则用户加了空格反而搜出更多结果。

/// 展开后单个匹配模式
#[derive(Debug, Clone, PartialEq)]
pub struct WeightedTerm {
    /// 待匹配的子串（调用方自行包 `%..%`）
    pub term: String,
    /// 命中该子串得多少分
    pub weight: i32,
}

/// 用户输入的**一个** token 展开出的模式组
#[derive(Debug, Clone, PartialEq)]
pub struct TokenPatterns {
    pub patterns: Vec<WeightedTerm>,
    /// 该组的及格线：累加分 >= 此值才算这个 token 命中
    pub threshold: i32,
}

/// 整体命中的权重
const W_WHOLE: i32 = 5;
/// 3-gram 权重
const W_TRIGRAM: i32 = 2;
/// 2-gram 权重
const W_BIGRAM: i32 = 1;

/// 单个 token 最多展开多少个模式。
///
/// 上限存在的意义是**兜住 SQL 体积**：每个模式都会变成一个 `CASE WHEN ... LIKE ?n`，
/// 一段长句若不设限会生成几百个占位符，SQL 解析本身就成了瓶颈。
const MAX_PATTERNS_PER_TOKEN: usize = 16;

/// 中文里高频出现、单独命中毫无信息量的二字组合。
///
/// 只用于**过滤 n-gram**，不过滤用户输入的完整 token ——
/// 用户真要搜「什么」这两个字（比如找一篇讲"什么是 RAG"的文档）应当照搜不误。
const NOISE_GRAMS: &[&str] = &[
    "什么", "怎么", "如何", "为何", "为什", "哪些", "哪个", "多少", "是否", "可以", "能否",
    "这个", "那个", "这些", "那些", "我们", "他们", "你们", "自己", "一个", "一下", "一些",
    "没有", "有没", "的话", "里面", "里的", "上面", "下面", "关于", "对于", "以及", "还有",
    "然后", "但是", "因为", "所以", "如果", "虽然", "而且", "或者",
];

/// 是否为 CJK 字符（含日文假名，用户文档里可能有）
pub fn is_cjk(c: char) -> bool {
    matches!(c as u32,
        0x4E00..=0x9FFF   // CJK 统一表意文字
        | 0x3400..=0x4DBF // 扩展 A
        | 0x3040..=0x309F // 平假名
        | 0x30A0..=0x30FF // 片假名
        | 0xF900..=0xFAFF // 兼容表意文字
    )
}

/// 把查询串切成「用户 token」：连续 CJK 为一段，连续字母数字为一段，其余字符作分隔。
///
/// 注意**不按空格切 CJK**：中文用户不加空格，「本地仓库说明」必须是一个整体
/// 交给下面的 n-gram 展开，而不是被当成一个不可拆的长词。
pub fn split_tokens(query: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cjk_buf = String::new();
    let mut ascii_buf = String::new();

    let flush = |buf: &mut String, out: &mut Vec<String>| {
        if !buf.is_empty() {
            out.push(std::mem::take(buf));
        }
    };

    for ch in query.chars() {
        if is_cjk(ch) {
            flush(&mut ascii_buf, &mut tokens);
            cjk_buf.push(ch);
        } else if ch.is_alphanumeric() || ch == '_' {
            flush(&mut cjk_buf, &mut tokens);
            ascii_buf.push(ch);
        } else {
            flush(&mut cjk_buf, &mut tokens);
            flush(&mut ascii_buf, &mut tokens);
        }
    }
    flush(&mut cjk_buf, &mut tokens);
    flush(&mut ascii_buf, &mut tokens);
    tokens
}

/// 取一个 CJK 串的全部 n-gram（按出现顺序，已去重）
fn ngrams(chars: &[char], n: usize) -> Vec<String> {
    if chars.len() < n {
        return Vec::new();
    }
    let mut seen = std::collections::HashSet::new();
    chars
        .windows(n)
        .map(|w| w.iter().collect::<String>())
        .filter(|g| seen.insert(g.clone()))
        .collect()
}

/// 把单个 token 展开成加权模式组
fn expand_token(token: &str) -> Option<TokenPatterns> {
    if token.is_empty() {
        return None;
    }
    let chars: Vec<char> = token.chars().collect();
    let is_cjk_token = chars.iter().any(|c| is_cjk(*c));

    // 非中文 token（英文单词 / 数字）：本来就自带边界，不需要 n-gram
    if !is_cjk_token || chars.len() < 3 {
        return Some(TokenPatterns {
            patterns: vec![WeightedTerm {
                term: token.to_string(),
                weight: W_WHOLE,
            }],
            // 整体必须命中
            threshold: W_WHOLE,
        });
    }

    let mut patterns = vec![WeightedTerm {
        term: token.to_string(),
        weight: W_WHOLE,
    }];
    let mut seen: std::collections::HashSet<String> =
        std::iter::once(token.to_string()).collect();

    for (grams, weight) in [(ngrams(&chars, 3), W_TRIGRAM), (ngrams(&chars, 2), W_BIGRAM)] {
        for g in grams {
            if patterns.len() >= MAX_PATTERNS_PER_TOKEN {
                break;
            }
            // 噪声词只在 n-gram 层过滤：用户完整输入的 token 一律保留
            if NOISE_GRAMS.contains(&g.as_str()) || !seen.insert(g.clone()) {
                continue;
            }
            patterns.push(WeightedTerm { term: g, weight });
        }
    }

    Some(TokenPatterns {
        patterns,
        // 及格线 2：一个 2-gram（1 分）不够，需要整体命中、一个 3-gram，
        // 或两个不同的 2-gram —— 挡住"只撞上一个通用二字词"的误召回
        threshold: W_TRIGRAM,
    })
}

/// 把整条查询展开成「每个 token 一组加权模式」。
///
/// 组间是 AND（用户用空格表达的收窄意图），组内按权重累加过及格线。
pub fn expand_query(query: &str) -> Vec<TokenPatterns> {
    split_tokens(query)
        .into_iter()
        .filter_map(|t| expand_token(&t))
        .collect()
}

/// 一条「标题 + 正文」加权匹配 SQL 及其绑定参数。
///
/// 供全局搜索（`search_like`）与文档列表正文检索（`list_notes`）共用，
/// 避免两处各写一套导致召回口径漂移。
#[derive(Debug, Clone)]
pub struct MatchSql {
    /// 组间 AND、组内「加权累加 >= 及格线」的 WHERE 片段（可直接拼进 WHERE）。
    pub where_sql: String,
    /// 每组整体模式（第一个 pattern）的占位符编号，供"标题命中优先"排序复用。
    pub title_hit_params: Vec<usize>,
    /// 按占位符顺序绑定的 `%term%` 字符串。
    pub binds: Vec<String>,
    /// 下一个可用占位符编号。
    pub next_index: usize,
}

/// 根据 token 组生成匹配 SQL。
///
/// - `start_index`：第一个占位符编号（如列表查询里已有 folder 参数时为 2）。
/// - `title_expr` / `body_expr`：SQL 列表达式（如 `title`、`COALESCE(search_text, content)`；
///   调用方自行决定是否加表别名前缀）。
///
/// token 组为空时返回 `None`（调用方应视为"无可检索词"）。
pub fn build_match_sql(
    groups: &[TokenPatterns],
    start_index: usize,
    title_expr: &str,
    body_expr: &str,
) -> Option<MatchSql> {
    if groups.is_empty() {
        return None;
    }
    let mut binds: Vec<String> = Vec::new();
    let mut where_parts: Vec<String> = Vec::new();
    let mut title_hit_params: Vec<usize> = Vec::new();
    let mut ph = start_index;

    for g in groups {
        // 每组第一个 pattern 是「整体词」，作为标题命中判定的锚点
        title_hit_params.push(ph);
        let mut score_parts: Vec<String> = Vec::new();
        for p in &g.patterns {
            binds.push(format!("%{}%", p.term));
            score_parts.push(format!(
                "(CASE WHEN {title} LIKE ?{ph} OR {body} LIKE ?{ph} THEN {w} ELSE 0 END)",
                title = title_expr,
                body = body_expr,
                ph = ph,
                w = p.weight,
            ));
            ph += 1;
        }
        where_parts.push(format!(
            "(({}) >= {})",
            score_parts.join(" + "),
            g.threshold
        ));
    }

    Some(MatchSql {
        where_sql: where_parts.join(" AND "),
        title_hit_params,
        binds,
        next_index: ph,
    })
}

/// 为 contentless FTS5 准备索引文本：保留原文，并追加 CJK 连续段的 2/3-gram。
///
/// SQLite `unicode61` 把连续汉字当作单个 token，查询子串无法命中；
/// 索引侧追加 n-gram 后，查询侧用 `build_fts_match_query` 就能做中文子串召回。
/// 注意：这只影响 FTS 倒排（contentless 表不存原文），chunk 表仍只存定位。
pub fn expand_for_fts(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    let mut out = String::with_capacity(text.len().saturating_mul(2));
    out.push_str(text);
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    for token in split_tokens(text) {
        let chars: Vec<char> = token.chars().collect();
        if !chars.iter().any(|c| is_cjk(*c)) || chars.len() < 2 {
            continue;
        }
        // 原文已有该 token，避免重复计数
        seen.insert(token.clone());
        let mut grams: Vec<String> = Vec::new();
        if chars.len() >= 3 {
            grams.extend(ngrams(&chars, 3));
        }
        grams.extend(ngrams(&chars, 2));
        for g in grams {
            if seen.insert(g.clone()) {
                out.push(' ');
                out.push_str(&g);
            }
        }
    }
    out
}

fn fts_quote(term: &str) -> String {
    format!("\"{}\"", term.replace('"', ""))
}

/// 把用户查询转为 `chunk_fts` 的 MATCH 表达式。
///
/// - 字母数字词元：按原 token 精确匹配
/// - 短 CJK（≤2 字）：整词匹配（索引侧已含 2-gram 倒排）
/// - 长 CJK：整体 + 2/3-gram 的 OR 组；组间 AND（用户空格 = 收窄意图）
pub fn build_fts_match_query(query: &str) -> Option<String> {
    let mut groups: Vec<String> = Vec::new();
    for token in split_tokens(query) {
        let chars: Vec<char> = token.chars().collect();
        if chars.is_empty() {
            continue;
        }
        let cjk = chars.iter().any(|c| is_cjk(*c));
        if !cjk {
            groups.push(token);
            continue;
        }
        if chars.len() <= 2 {
            groups.push(fts_quote(&token));
            continue;
        }
        let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut terms: Vec<String> = Vec::new();
        let push = |t: String,
                    seen: &mut std::collections::HashSet<String>,
                    terms: &mut Vec<String>| {
            if seen.insert(t.clone()) {
                terms.push(fts_quote(&t));
            }
        };
        push(token.clone(), &mut seen, &mut terms);
        if chars.len() >= 3 {
            for g in ngrams(&chars, 3) {
                push(g, &mut seen, &mut terms);
                if terms.len() >= 24 {
                    break;
                }
            }
        }
        if terms.len() < 24 {
            for g in ngrams(&chars, 2) {
                push(g, &mut seen, &mut terms);
                if terms.len() >= 24 {
                    break;
                }
            }
        }
        groups.push(format!("({})", terms.join(" OR ")));
    }
    if groups.is_empty() {
        None
    } else {
        Some(groups.join(" AND "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn terms(tp: &TokenPatterns) -> Vec<(&str, i32)> {
        tp.patterns
            .iter()
            .map(|p| (p.term.as_str(), p.weight))
            .collect()
    }

    #[test]
    fn splits_cjk_and_ascii_runs() {
        assert_eq!(split_tokens("本地docker部署"), vec!["本地", "docker", "部署"]);
        assert_eq!(split_tokens("docker k8s"), vec!["docker", "k8s"]);
        assert_eq!(split_tokens("本地仓库说明"), vec!["本地仓库说明"]);
        // 标点作分隔
        assert_eq!(split_tokens("部署，回滚"), vec!["部署", "回滚"]);
    }

    #[test]
    fn ascii_token_requires_whole_match() {
        let tp = expand_token("docker").unwrap();
        assert_eq!(terms(&tp), vec![("docker", 5)]);
        // 英文自带词边界，不该被拆成 n-gram
        assert_eq!(tp.threshold, 5);
    }

    #[test]
    fn short_cjk_token_requires_whole_match() {
        // 两个字的词本身就是最小语义单位，拆 2-gram 等于没拆
        let tp = expand_token("部署").unwrap();
        assert_eq!(terms(&tp), vec![("部署", 5)]);
        assert_eq!(tp.threshold, 5);
    }

    #[test]
    fn long_cjk_token_expands_to_weighted_ngrams() {
        let tp = expand_token("本地说明").unwrap();
        assert_eq!(tp.threshold, 2);
        // 整体 5 分
        assert_eq!(tp.patterns[0], WeightedTerm { term: "本地说明".into(), weight: 5 });
        // 3-gram 2 分
        assert!(tp.patterns.iter().any(|p| p.term == "本地说" && p.weight == 2));
        assert!(tp.patterns.iter().any(|p| p.term == "地说明" && p.weight == 2));
        // 2-gram 1 分
        assert!(tp.patterns.iter().any(|p| p.term == "本地" && p.weight == 1));
        assert!(tp.patterns.iter().any(|p| p.term == "说明" && p.weight == 1));
    }

    /// 这是整个模块存在的理由：用户搜「本地说明」，文档里写的是「本地仓库说明」。
    /// FTS 前缀匹配和 `%本地说明%` 都找不到，加权 n-gram 能找到。
    #[test]
    fn recalls_non_contiguous_chinese() {
        let tp = expand_token("本地说明").unwrap();
        let doc = "本地仓库说明";
        let score: i32 = tp
            .patterns
            .iter()
            .filter(|p| doc.contains(&p.term))
            .map(|p| p.weight)
            .sum();
        // 本地(1) + 说明(1) = 2，正好过线
        assert!(score >= tp.threshold, "得分 {} 应过线 {}", score, tp.threshold);
    }

    /// 反面：只碰巧撞上一个通用二字词的无关文档不该被召回
    #[test]
    fn rejects_single_generic_bigram_hit() {
        let tp = expand_token("本地说明").unwrap();
        let doc = "今天天气不错，说明会推迟";
        let score: i32 = tp
            .patterns
            .iter()
            .filter(|p| doc.contains(&p.term))
            .map(|p| p.weight)
            .sum();
        // 只有 说明(1)，不过线
        assert!(score < tp.threshold, "得分 {} 不该过线 {}", score, tp.threshold);
    }

    #[test]
    fn filters_noise_grams_but_keeps_user_token() {
        // 「什么」作为 n-gram 被过滤
        let tp = expand_token("这是什么东西").unwrap();
        assert!(
            !tp.patterns.iter().any(|p| p.term == "什么"),
            "噪声 n-gram 应被过滤: {:?}",
            terms(&tp)
        );
        // 但用户直接搜「什么」时照搜不误
        let tp2 = expand_token("什么").unwrap();
        assert_eq!(terms(&tp2), vec![("什么", 5)]);
    }

    #[test]
    fn caps_pattern_count() {
        // 长句不能炸出几百个占位符
        let tp = expand_token("这是一段非常长的中文查询用来测试模式数量上限是否生效").unwrap();
        assert!(
            tp.patterns.len() <= 16,
            "模式数 {} 超过上限",
            tp.patterns.len()
        );
    }

    #[test]
    fn dedups_repeated_grams() {
        // 「说明说明」的 2-gram「说明」只应出现一次
        let tp = expand_token("说明说明").unwrap();
        let count = tp.patterns.iter().filter(|p| p.term == "说明").count();
        assert_eq!(count, 1, "重复 n-gram 应去重: {:?}", terms(&tp));
    }

    #[test]
    fn expands_mixed_query_into_multiple_groups() {
        let groups = expand_query("docker 本地部署说明");
        assert_eq!(groups.len(), 2);
        // 英文组要求整体命中
        assert_eq!(groups[0].threshold, 5);
        // 中文长 token 走 n-gram
        assert_eq!(groups[1].threshold, 2);
    }

    #[test]
    fn empty_query_yields_nothing() {
        assert!(expand_query("").is_empty());
        assert!(expand_query("   ").is_empty());
        assert!(expand_query("!!!").is_empty());
    }
}

#[cfg(test)]
mod fts_expansion_tests {
    use super::*;

    #[test]
    fn expand_appends_cjk_ngrams() {
        let out = expand_for_fts("本地仓库说明");
        assert!(out.starts_with("本地仓库说明"));
        for g in ["本地", "地仓", "仓库", "库说", "说明", "本地仓", "仓库说", "库说明"] {
            assert!(
                out.split_whitespace().any(|t| t == g),
                "缺少 n-gram {}: {}",
                g,
                out
            );
        }
        // 英文 token 原样保留，不追加 n-gram
        let out2 = expand_for_fts("docker 部署");
        assert!(out2.contains("docker"));
        assert!(out2.split_whitespace().any(|t| t == "部署"));
    }

    #[test]
    fn match_query_expands_long_cjk_and_keeps_ascii() {
        let q = build_fts_match_query("docker 本地说明").unwrap();
        assert!(q.contains("docker"));
        assert!(q.contains(" AND "));
        assert!(q.contains("\"本地说明\""));
        assert!(q.contains("\"本地\" OR ") || q.contains(" OR \"本地\""));

        let short = build_fts_match_query("仓库").unwrap();
        assert_eq!(short, "\"仓库\"");

        assert!(build_fts_match_query("  ").is_none());
    }
}
