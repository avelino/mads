use std::collections::BTreeSet;

use super::{BrandKit, Pin, Rsa, normalize};

pub const MAX_HEADLINES: usize = 15;
pub const MAX_DESCRIPTIONS: usize = 4;
/// Google's limit of enabled responsive search ads in one ad group.
pub const MAX_ENABLED_RSA: usize = 3;

/// The ad as it is exported.
#[derive(Debug, Clone, PartialEq)]
pub struct MergedRsa {
    pub headlines: Vec<String>,
    pub descriptions: Vec<String>,
    pub path1: Option<String>,
    pub path2: Option<String>,
    /// Position of each headline, aligned with `headlines`. None: Google picks where it shows.
    pub headline_pins: Vec<Option<u8>>,
    pub description_pins: Vec<Option<u8>>,
}

impl MergedRsa {
    /// Some headline or description holds a position.
    pub fn has_pins(&self) -> bool {
        self.headline_pins
            .iter()
            .chain(&self.description_pins)
            .any(Option::is_some)
    }
}

/// Ad group specific texts first, brand kit completing up to 15 headlines and 4 descriptions.
/// A brand kit text equal to a specific one is dropped. An ad that carries its own kit
/// (`Rsa::kit`, a held ad put back) is completed from that kit and not from `kit`.
pub fn merge_rsa(rsa: &Rsa, kit: &BrandKit) -> MergedRsa {
    let kit = rsa.kit.as_ref().unwrap_or(kit);
    let headlines = merge(&rsa.headlines, &kit.headlines, MAX_HEADLINES);
    let descriptions = merge(&rsa.descriptions, &kit.descriptions, MAX_DESCRIPTIONS);
    MergedRsa {
        headline_pins: pins_of(&headlines, &rsa.headline_pins),
        description_pins: pins_of(&descriptions, &rsa.description_pins),
        headlines,
        descriptions,
        path1: rsa.path1.clone(),
        path2: rsa.path2.clone(),
    }
}

/// The position of each merged text: the first pin that names it, matched by `normalize`.
fn pins_of(texts: &[String], pins: &[Pin]) -> Vec<Option<u8>> {
    texts
        .iter()
        .map(|t| {
            let key = normalize(t);
            pins.iter()
                .find(|p| normalize(&p.text) == key)
                .map(|p| p.position)
        })
        .collect()
}

fn merge(specific: &[String], shared: &[String], cap: usize) -> Vec<String> {
    let mut seen = BTreeSet::new();
    specific
        .iter()
        .chain(shared)
        .filter(|t| seen.insert(normalize(t)))
        .take(cap)
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::google::{BrandKit, Rsa};

    fn kit(h: &[&str], d: &[&str]) -> BrandKit {
        BrandKit {
            differentiators: Vec::new(),
            headlines: h.iter().map(|s| s.to_string()).collect(),
            descriptions: d.iter().map(|s| s.to_string()).collect(),
        }
    }

    fn rsa(h: &[&str], d: &[&str]) -> Rsa {
        Rsa {
            headlines: h.iter().map(|s| s.to_string()).collect(),
            descriptions: d.iter().map(|s| s.to_string()).collect(),
            path1: None,
            path2: None,
            ..Default::default()
        }
    }

    #[test]
    fn specific_texts_come_first_then_brand_kit() {
        let m = merge_rsa(&rsa(&["s1", "s2"], &["sd"]), &kit(&["k1", "k2"], &["kd"]));
        assert_eq!(m.headlines, ["s1", "s2", "k1", "k2"]);
        assert_eq!(m.descriptions, ["sd", "kd"]);
    }

    #[test]
    fn specific_wins_over_equal_brand_kit_text() {
        let m = merge_rsa(&rsa(&["Same"], &[]), &kit(&["same", "k2"], &[]));
        assert_eq!(m.headlines, ["Same", "k2"]);
    }

    #[test]
    fn caps_at_15_headlines_and_4_descriptions() {
        let h: Vec<String> = (0..20).map(|i| format!("h{i}")).collect();
        let d: Vec<String> = (0..9).map(|i| format!("d{i}")).collect();
        let hr: Vec<&str> = h.iter().map(String::as_str).collect();
        let dr: Vec<&str> = d.iter().map(String::as_str).collect();
        let m = merge_rsa(&rsa(&hr[..5], &dr[..1]), &kit(&hr[5..], &dr[1..]));
        assert_eq!(m.headlines.len(), 15);
        assert_eq!(m.descriptions.len(), 4);
        assert_eq!(m.headlines[14], "h14");
    }

    #[test]
    fn reproduces_every_rsa_row_of_the_reference_csv() {
        let csv_text = include_str!("../../../../data/5-responsive-search-ads.csv");
        let mut rdr = csv::Reader::from_reader(csv_text.as_bytes());
        let rows: Vec<csv::StringRecord> = rdr.records().map(|r| r.unwrap()).collect();
        assert_eq!(rows.len(), 12);
        // columns: 6..=20 headlines, 21..=24 descriptions, 25 path1, 26 path2
        let col = |r: &csv::StringRecord, a: usize, b: usize| -> Vec<String> {
            (a..=b)
                .map(|i| r[i].to_string())
                .filter(|s| !s.is_empty())
                .collect()
        };
        let first = &rows[0];
        let brand = BrandKit {
            differentiators: Vec::new(),
            headlines: col(first, 11, 20),
            descriptions: col(first, 22, 24),
        };
        for r in &rows {
            let specific = Rsa {
                headlines: col(r, 6, 10),
                descriptions: col(r, 21, 21),
                path1: Some(r[25].to_string()),
                path2: Some(r[26].to_string()),
                ..Default::default()
            };
            let merged = merge_rsa(&specific, &brand);
            assert_eq!(merged.headlines, col(r, 6, 20), "headlines of {}", &r[4]);
            assert_eq!(
                merged.descriptions,
                col(r, 21, 24),
                "descriptions of {}",
                &r[4]
            );
        }
    }
    fn pin(text: &str, position: u8) -> crate::google::Pin {
        crate::google::Pin {
            text: text.into(),
            position,
        }
    }

    #[test]
    fn pins_follow_their_text_through_the_merge() {
        let mut r = rsa(&["s1", "Winner", "s3"], &["d1", "d2"]);
        r.headline_pins = vec![pin("winner", 1)];
        r.description_pins = vec![pin("D2", 2)];
        let m = merge_rsa(&r, &kit(&["Winner", "k1"], &["kd"]));
        assert_eq!(m.headlines, ["s1", "Winner", "s3", "k1"]);
        assert_eq!(m.headline_pins, [None, Some(1), None, None]);
        assert_eq!(m.description_pins, [None, Some(2), None]);
        assert!(m.has_pins());
    }

    #[test]
    fn an_ad_without_pins_has_none_aligned_with_its_texts() {
        let m = merge_rsa(&rsa(&["s1"], &["d1"]), &kit(&["k1"], &[]));
        assert_eq!(m.headline_pins, [None, None]);
        assert_eq!(m.description_pins, [None]);
        assert!(!m.has_pins());
    }

    #[test]
    fn a_workspace_written_before_pins_still_loads() {
        let old = r#"{"headlines":["a"],"descriptions":["b"],"path1":null,"path2":null}"#;
        let r: Rsa = serde_json::from_str(old).unwrap();
        assert!(r.headline_pins.is_empty() && r.description_pins.is_empty());
        let back = serde_json::to_string(&r).unwrap();
        assert!(!back.contains("pins"), "no pins, no keys: {back}");
    }

    #[test]
    fn a_kit_frozen_on_the_ad_wins_over_the_kit_passed_in() {
        let frozen = kit(&["old1"], &["oldd"]);
        let ran = merge_rsa(&rsa(&["s1"], &["sd"]), &frozen);
        let mut held = rsa(&["s1"], &["sd"]);
        held.kit = Some(frozen);
        assert_eq!(merge_rsa(&held, &kit(&["new1", "new2"], &["newd"])), ran);
    }
}
