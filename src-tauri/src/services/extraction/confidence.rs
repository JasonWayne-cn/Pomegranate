//! 本地抽取结果的置信度评分与采纳门槛（纯函数，可单测）。
use crate::services::extraction::local::{LocalEntity, LocalRelation};

/// 有效关系占比：两端都在实体集合中的关系比例。
pub fn valid_relation_ratio(entities: &[LocalEntity], relations: &[LocalRelation]) -> f32 {
    if relations.is_empty() {
        return 0.0;
    }
    let names: std::collections::HashSet<String> = entities
        .iter()
        .map(|e| crate::services::llm_graph::normalize_entity_name(&e.name))
        .collect();
    let valid = relations
        .iter()
        .filter(|r| {
            let s = crate::services::llm_graph::normalize_entity_name(&r.source);
            let t = crate::services::llm_graph::normalize_entity_name(&r.target);
            s != t && names.contains(&s) && names.contains(&t)
        })
        .count();
    valid as f32 / relations.len() as f32
}

/// 综合置信度：实体数量（0.5）+ 关系数量（0.3）+ 实体平均分（0.2）。
pub fn compute_confidence(entities: &[LocalEntity], relations: &[LocalRelation]) -> f32 {
    if entities.is_empty() {
        return 0.0;
    }
    let entity_part = (entities.len().min(12) as f32 / 12.0) * 0.5;
    let relation_part = (relations.len().min(8) as f32 / 8.0) * 0.3;
    let avg: f32 = entities.iter().map(|e| e.score).sum::<f32>() / entities.len() as f32;
    let score_part = avg.clamp(0.0, 1.0) * 0.2;
    (entity_part + relation_part + score_part).clamp(0.0, 1.0)
}

/// 是否达到阈值并满足最低质量门槛（实体 ≥3，关系有效率 ≥0.6）。
pub fn should_accept_local(
    entities: &[LocalEntity],
    relations: &[LocalRelation],
    min_confidence: f32,
) -> bool {
    if entities.len() < 3 {
        return false;
    }
    if !relations.is_empty() && valid_relation_ratio(entities, relations) < 0.6 {
        return false;
    }
    compute_confidence(entities, relations) >= min_confidence
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(name: &str, score: f32) -> LocalEntity {
        LocalEntity {
            name: name.into(),
            entity_type: "concept".into(),
            description: "d".into(),
            score,
        }
    }
    fn r(s: &str, t: &str) -> LocalRelation {
        LocalRelation {
            source: s.into(),
            target: t.into(),
            description: "d".into(),
            score: 0.35,
        }
    }

    #[test]
    fn empty_entities_is_zero() {
        assert_eq!(compute_confidence(&[], &[]), 0.0);
        assert!(!should_accept_local(&[], &[], 0.0));
    }

    #[test]
    fn more_entities_raises_confidence() {
        let low = compute_confidence(&[e("A", 0.5)], &[]);
        let high = compute_confidence(
            &[e("A", 0.7), e("B", 0.7), e("C", 0.7)],
            &[r("A", "B")],
        );
        assert!(high > low);
    }

    #[test]
    fn relation_ratio_detects_dangling() {
        let ents = vec![e("A", 0.6), e("B", 0.6), e("C", 0.6)];
        assert_eq!(valid_relation_ratio(&ents, &[r("A", "B"), r("A", "X")]), 0.5);
        assert!(!should_accept_local(&ents, &[r("A", "B"), r("A", "X")], 0.0));
    }

    #[test]
    fn accepts_good_payload() {
        let ents = vec![e("A", 0.7), e("B", 0.7), e("C", 0.7), e("D", 0.7)];
        let rels = vec![r("A", "B"), r("B", "C")];
        let conf = compute_confidence(&ents, &rels);
        assert!(conf > 0.3);
        assert!(should_accept_local(&ents, &rels, 0.3));
        assert!(!should_accept_local(&ents, &rels, 0.99));
    }
}
