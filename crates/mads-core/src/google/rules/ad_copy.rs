//! Rules for the whole responsive search ad of an ad group: its specific texts merged with the
//! brand kit, as Google receives them.

use std::collections::{BTreeMap, BTreeSet};

use super::HEADLINE;
use crate::{
    google::{
        AdGroup, BrandKit, Intent, Issue, MAX_DESCRIPTION_PIN, MAX_DESCRIPTIONS, MAX_HEADLINE_PIN,
        MAX_HEADLINES, MergedRsa, Pin, Rsa, char_len, contains_word_sequence, merge_rsa, normalize,
    },
    input::fold,
};

/// A headline shorter than this counts as short. Short headlines leave room for a second and a
/// third headline on small screens.
pub(super) const SHORT_HEADLINE: usize = 20;
/// Short headlines every ad needs.
const MIN_SHORT: usize = 3;
/// Headlines that contain a keyword of the group, when the group has that many keywords that fit.
const MIN_KEYWORD_HEADLINES: usize = 3;
/// Two texts that share this share of their words say the same thing.
const SAME_IDEA: f64 = 0.6;

/// Issues of the merged ad of `ag`. `path` is the ad group path.
///
/// Groups without `main_keyword` were built before these rules and only get `W04`, so the
/// export of an older run is not blocked. In a `competitor` group the keywords are the
/// competitor's name, which stays out of ad text (`W01`), so `E36` and `E37` do not apply.
pub(super) fn merged_ad(ag: &AdGroup, kit: &BrandKit, intent: Intent, path: &str) -> Vec<Issue> {
    let mut out = Vec::new();
    let ad = merge_rsa(&ag.rsa, kit);
    let at = format!("{path}.rsa");
    pins(&mut out, &ag.rsa, &at);
    if ag.main_keyword.is_empty() {
        if ad.headlines.len() < MAX_HEADLINES || ad.descriptions.len() < MAX_DESCRIPTIONS {
            let msg = format!(
                "merged ad has {} headlines and {} descriptions (15 and 4 recommended)",
                ad.headlines.len(),
                ad.descriptions.len()
            );
            out.push(Issue::warning("W04", at, msg));
        }
        return out;
    }
    complete(&mut out, &ad, &at);
    short_headlines(&mut out, &ad, &at);
    if intent != Intent::Competitor {
        first_is_main_keyword(&mut out, ag, &at);
        keyword_headlines(&mut out, ag, &ad, &at);
    }
    let keys = keyword_keys(ag);
    let headlines = &ag.rsa.headlines;
    let kit_headlines = shown_kit(headlines, &ad.headlines);
    let at_headlines = format!("{at}.headlines");
    same_ideas(&mut out, headlines, &kit_headlines, &keys, &at_headlines);
    let descriptions = &ag.rsa.descriptions;
    let kit_descriptions = shown_kit(descriptions, &ad.descriptions);
    let at_descriptions = format!("{at}.descriptions");
    let none = BTreeSet::new();
    same_ideas(
        &mut out,
        descriptions,
        &kit_descriptions,
        &none,
        &at_descriptions,
    );
    out
}

/// Brand kit texts that made it into the ad: the merged texts that are not specific ones. The
/// cap at 15 headlines and 4 descriptions leaves the last kit lines out, and those never show
/// next to the specific texts.
fn shown_kit(specific: &[String], merged: &[String]) -> Vec<String> {
    let own: BTreeSet<String> = specific.iter().map(|t| normalize(t)).collect();
    merged
        .iter()
        .filter(|t| !own.contains(&normalize(t)))
        .cloned()
        .collect()
}

/// `W15` for every pair of texts of `items` that say the same thing. `path` is the list path.
pub(super) fn same_ideas_within(out: &mut Vec<Issue>, items: &[String], path: &str) {
    same_ideas(out, items, &[], &BTreeSet::new(), path);
}

/// `E38` for a pin outside the positions Google has (headlines 1 to 3, descriptions 1 or 2), a
/// text pinned to two positions, or every position pinned: one position stays free, so Google
/// still has combinations to test. Several texts may share a position. `E39` for a pin of a text
/// the ad group does not write itself: a kit text is shared by every ad group and never pinned
/// in one.
fn pins(out: &mut Vec<Issue>, rsa: &Rsa, at: &str) {
    let kinds: [(&str, &[Pin], &[String], u8); 2] = [
        (
            "headline",
            &rsa.headline_pins,
            &rsa.headlines,
            MAX_HEADLINE_PIN,
        ),
        (
            "description",
            &rsa.description_pins,
            &rsa.descriptions,
            MAX_DESCRIPTION_PIN,
        ),
    ];
    for (kind, list, texts, max) in kinds {
        let own: BTreeSet<String> = texts.iter().map(|t| normalize(t)).collect();
        let mut at_position: BTreeMap<String, u8> = BTreeMap::new();
        for (i, p) in list.iter().enumerate() {
            let here = format!("{at}.{kind}_pins[{i}]");
            if !(1..=max).contains(&p.position) {
                let msg = format!(
                    "'{}' is pinned to position {}, a {kind} goes in 1 to {max}",
                    p.text, p.position
                );
                out.push(Issue::error("E38", here, msg));
                continue;
            }
            let key = normalize(&p.text);
            if !own.contains(&key) {
                let msg = format!(
                    "'{}' is pinned but is not one of this ad group's own {kind}s",
                    p.text
                );
                out.push(Issue::error("E39", here, msg));
            } else if at_position
                .insert(key, p.position)
                .is_some_and(|q| q != p.position)
            {
                let msg = format!("'{}' is pinned to two positions: pick one", p.text);
                out.push(Issue::error("E38", here, msg));
            }
        }
        too_many_positions(out, list, max, &format!("{at}.{kind}_pins"), kind);
    }
}

/// `E38` when the pins of one kind fill every position Google has for it. Pinning every position
/// turns the ad into a fixed one: Google can no longer test combinations.
fn too_many_positions(out: &mut Vec<Issue>, list: &[Pin], max: u8, at: &str, kind: &str) {
    let used: BTreeSet<u8> = list
        .iter()
        .map(|p| p.position)
        .filter(|p| (1..=max).contains(p))
        .collect();
    let cap = usize::from(max - 1);
    if used.len() > cap {
        let msg = format!(
            "{} {kind} positions are pinned, at most {cap}: leave one position free so Google \
             still tests combinations (texts may share a position)",
            used.len()
        );
        out.push(Issue::error("E38", at.to_string(), msg));
    }
}

fn complete(out: &mut Vec<Issue>, ad: &MergedRsa, at: &str) {
    let (h, d) = (ad.headlines.len(), ad.descriptions.len());
    let missing: Vec<String> = [
        more(MAX_HEADLINES.saturating_sub(h), "headline"),
        more(MAX_DESCRIPTIONS.saturating_sub(d), "description"),
    ]
    .into_iter()
    .flatten()
    .collect();
    if !missing.is_empty() {
        let msg = format!(
            "merged ad has {h} headlines and {d} descriptions, it needs {MAX_HEADLINES} and \
             {MAX_DESCRIPTIONS}: add {} that differ from the brand kit",
            missing.join(" and ")
        );
        out.push(Issue::error("E34", at, msg));
    }
}

/// `2 more specific headlines`, `1 more specific description`, nothing for 0.
fn more(n: usize, what: &str) -> Option<String> {
    match n {
        0 => None,
        1 => Some(format!("1 more specific {what}")),
        _ => Some(format!("{n} more specific {what}s")),
    }
}

fn short_headlines(out: &mut Vec<Issue>, ad: &MergedRsa, at: &str) {
    let short = ad
        .headlines
        .iter()
        .filter(|h| char_len(h.trim()) < SHORT_HEADLINE)
        .count();
    if short < MIN_SHORT {
        let msg = format!(
            "merged ad has {short} headlines under {SHORT_HEADLINE} characters, it needs \
             {MIN_SHORT}: write short specific headlines"
        );
        out.push(Issue::error("E35", format!("{at}.headlines"), msg));
    }
}

/// A headline pinned to position 1 is what shows first, so it takes the place of `headlines[0]`
/// only when it has the main keyword in it. A proven winner without the keyword goes to position
/// 2. A pin at 2 or 3 leaves the first slot free, so the rule holds for `headlines[0]`.
fn first_is_main_keyword(out: &mut Vec<Issue>, ag: &AdGroup, at: &str) {
    if char_len(ag.main_keyword.trim()) > HEADLINE {
        return;
    }
    if ag.rsa.headline_pins.iter().any(|p| p.position == 1) {
        first_pins_have_main_keyword(out, ag, at);
        return;
    }
    let first = ag
        .rsa
        .headlines
        .first()
        .map(|h| fold(h))
        .unwrap_or_default();
    if first != fold(&ag.main_keyword) {
        let msg = format!(
            "headlines[0] must be the main keyword '{}' (the first variant), only accents, \
             capitals and punctuation may differ",
            ag.main_keyword
        );
        out.push(Issue::error("E36", format!("{at}.headlines[0]"), msg));
    }
}

fn first_pins_have_main_keyword(out: &mut Vec<Issue>, ag: &AdGroup, at: &str) {
    let key = fold(&ag.main_keyword);
    for (i, p) in ag.rsa.headline_pins.iter().enumerate() {
        if p.position == 1 && !contains_word_sequence(&fold(&p.text), &key) {
            let msg = format!(
                "'{}' is pinned to position 1 without the main keyword '{}': pin it to \
                 position 2, position 1 is for a headline with the main keyword",
                p.text, ag.main_keyword
            );
            out.push(Issue::error("E36", format!("{at}.headline_pins[{i}]"), msg));
        }
    }
}

/// A headline counts when a keyword of the group is inside it, its words in order, as Google's
/// "Buy Digital Cameras" example. A group with fewer keywords that fit needs as many headlines.
fn keyword_headlines(out: &mut Vec<Issue>, ag: &AdGroup, ad: &MergedRsa, at: &str) {
    let keys = keyword_keys(ag);
    let need = keys.len().min(MIN_KEYWORD_HEADLINES);
    let have: BTreeSet<String> = ad
        .headlines
        .iter()
        .map(|h| fold(h))
        .filter(|h| keys.iter().any(|k| contains_word_sequence(h, k)))
        .collect();
    if have.len() < need {
        let sample: Vec<&str> = keys.iter().map(String::as_str).take(5).collect();
        let msg = format!(
            "{} headlines contain a keyword of the group, it needs {need}: put keywords in \
             headlines, such as {}",
            have.len(),
            sample.join(", ")
        );
        out.push(Issue::error("E37", format!("{at}.headlines"), msg));
    }
}

/// Keywords of the group that fit in a headline, folded.
fn keyword_keys(ag: &AdGroup) -> BTreeSet<String> {
    ag.keywords
        .iter()
        .filter(|k| char_len(k.text.trim()) <= HEADLINE)
        .map(|k| fold(&k.text))
        .filter(|k| !k.is_empty())
        .collect()
}

/// `W15` for each text of `own` that says the same as a later text of `own` or a text of `other`.
/// Texts that are keywords (`exempt`) are variations by design and are skipped.
fn same_ideas(
    out: &mut Vec<Issue>,
    own: &[String],
    other: &[String],
    exempt: &BTreeSet<String>,
    path: &str,
) {
    let skip = |t: &String| exempt.contains(&fold(t));
    for (i, a) in own.iter().enumerate().filter(|(_, t)| !skip(t)) {
        let later = own.iter().skip(i + 1).chain(other).filter(|t| !skip(t));
        if let Some(b) = later.into_iter().find(|b| same_idea(a, b)) {
            let msg = format!("'{a}' repeats the words of '{b}': give it another idea");
            out.push(Issue::warning("W15", format!("{path}[{i}]"), msg));
        }
    }
}

/// Words of three letters or more, without accents. Short words carry no idea.
fn idea_words(text: &str) -> BTreeSet<String> {
    fold(text)
        .split_whitespace()
        .filter(|w| w.chars().count() >= 3)
        .map(str::to_string)
        .collect()
}

fn same_idea(a: &str, b: &str) -> bool {
    let (wa, wb) = (idea_words(a), idea_words(b));
    if wa.len() < 2 || wb.len() < 2 {
        return false;
    }
    let shared = wa.intersection(&wb).count() as f64;
    let all = wa.union(&wb).count() as f64;
    shared / all >= SAME_IDEA
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::google::{Cents, Keyword, MatchType, Rsa};

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|t| t.to_string()).collect()
    }

    fn kw(t: &str, m: MatchType) -> Keyword {
        Keyword {
            text: t.into(),
            match_type: m,
        }
    }

    fn kit() -> BrandKit {
        BrandKit {
            headlines: s(&[
                "Cancelamento grátis",
                "Viaje com segurança",
                "Reserve online",
                "Escolha onde embarcar",
                "Mais de 800 cidades",
                "Compre no site ou no app",
                "Motoristas monitorados",
                "Ônibus com câmera anti-fadiga",
                "Suporte em toda a viagem",
                "Passagens de ônibus na Buser",
            ]),
            descriptions: s(&[
                "Ônibus monitorados por câmera e telemetria. Reserve já.",
                "Cancele grátis e compre pelo site ou app. Busque seu trecho.",
                "Escolha onde embarcar e desembarcar. Compre sua passagem online.",
            ]),
            differentiators: s(&["Cancelamento grátis", "Escolha onde embarcar"]),
        }
    }

    fn group() -> AdGroup {
        AdGroup {
            name: "Ônibus SP RJ".into(),
            main_keyword: "onibus sp rj".into(),
            default_cpc: Cents(150),
            cpc_rationale: String::new(),
            final_url: "https://www.buser.com.br/onibus/sao-paulo-sp/rio-de-janeiro-rj".into(),
            keywords: vec![
                kw("passagem onibus sp rj", MatchType::Phrase),
                kw("onibus sp rj barato", MatchType::Phrase),
                kw("onibus sp rj", MatchType::Exact),
                kw("onibus sao paulo rio de janeiro", MatchType::Exact),
            ],
            negatives: vec![],
            rsa: Rsa {
                headlines: s(&[
                    "Ônibus SP RJ",
                    "Passagem ônibus SP RJ",
                    "Ônibus SP RJ barato",
                    "Viaje de SP ao Rio",
                    "Embarque perto de casa",
                ]),
                descriptions: s(&["Viaje de São Paulo ao Rio com cancelamento grátis. Reserve."]),
                path1: None,
                path2: None,
                ..Default::default()
            },
        }
    }

    fn codes_for(ag: &AdGroup, kit: &BrandKit, intent: Intent) -> Vec<String> {
        merged_ad(ag, kit, intent, "ad_groups[0]")
            .into_iter()
            .map(|i| i.code)
            .collect()
    }

    fn codes(ag: &AdGroup, kit: &BrandKit) -> Vec<String> {
        codes_for(ag, kit, Intent::Catalog)
    }

    type Case = (
        &'static str,
        fn(&mut AdGroup, &mut BrandKit),
        &'static [&'static str],
    );

    #[test]
    fn merged_ad_rules() {
        let cases: &[Case] = &[
            ("complete and varied", |_, _| {}, &[]),
            (
                "E34 fewer than 15 headlines",
                |_, k| k.headlines.truncate(8),
                &["E34"],
            ),
            (
                "E34 fewer than 4 descriptions",
                |_, k| k.descriptions.truncate(2),
                &["E34"],
            ),
            (
                "E35 fewer than 3 short headlines",
                |g, k| {
                    g.rsa.headlines[3] = "Viaje de São Paulo ao Rio hoje".into();
                    k.headlines = (1..=10)
                        .map(|i| format!("Titulo longo da marca numero {i}"))
                        .collect()
                },
                &["E35"],
            ),
            (
                "E36 first headline is not the main keyword",
                |g, _| g.rsa.headlines.swap(0, 3),
                &["E36"],
            ),
            (
                "E36 skipped when the main keyword does not fit a headline",
                |g, _| {
                    g.main_keyword = "passagem de onibus sao paulo rio de janeiro".into();
                    g.rsa.headlines[0] = "Ônibus SP RJ".into();
                },
                &[],
            ),
            (
                "E37 fewer than 3 headlines contain a keyword",
                |g, _| {
                    g.rsa.headlines[1] = "Saída da Barra Funda".into();
                    g.rsa.headlines[2] = "Chegada na Rodoviária Novo Rio".into();
                },
                &["E37"],
            ),
            (
                "E37 counts a headline that contains a keyword",
                |g, _| {
                    g.rsa.headlines[1] = "Ônibus SP RJ: vale a pena?".into();
                    g.rsa.headlines[2] = "Passagem ônibus SP RJ hoje".into();
                },
                &[],
            ),
            (
                "E37 needs the keyword words in order",
                |g, _| {
                    g.rsa.headlines[1] = "RJ SP de ônibus".into();
                    g.rsa.headlines[2] = "Ônibus do Rio a SP".into();
                },
                &["E37"],
            ),
            (
                "E37 asks only for the keywords that exist",
                |g, _| {
                    g.keywords.truncate(1);
                    g.keywords[0].text = "onibus sp rj".into();
                    g.rsa.headlines[1] = "Saída da Barra Funda".into();
                    g.rsa.headlines[2] = "Chegada no Novo Rio".into();
                },
                &[],
            ),
            (
                "W15 a specific headline repeats a kit headline",
                |g, _| g.rsa.headlines[3] = "Cancelamento grátis hoje".into(),
                &["W15"],
            ),
            (
                "W15 ignores keyword headlines",
                |g, _| g.keywords.push(kw("onibus sp rj hoje", MatchType::Phrase)),
                &[],
            ),
            (
                "W15 ignores kit headlines the cap at 15 leaves out of the ad",
                |_, k| {
                    k.headlines.push("Viagens todos os dias".into());
                    k.headlines.push("Embarque perto de casa hoje".into());
                },
                &[],
            ),
            (
                "W15 ignores kit descriptions the cap at 4 leaves out of the ad",
                |g, _| {
                    g.rsa
                        .descriptions
                        .push("Compre online com segurança e embarque perto de casa.".into());
                    g.rsa.descriptions[0] =
                        "Escolha onde embarcar e desembarcar. Compre sua passagem já.".into();
                },
                &[],
            ),
            (
                "legacy group without main keyword keeps W04",
                |g, k| {
                    g.main_keyword.clear();
                    k.headlines.truncate(8);
                    g.rsa.headlines.swap(0, 3);
                },
                &["W04"],
            ),
        ];
        for (name, change, want) in cases {
            let (mut ag, mut k) = (group(), kit());
            change(&mut ag, &mut k);
            let mut got = codes(&ag, &k);
            got.dedup();
            assert_eq!(got, *want, "{name}");
        }
    }

    #[test]
    fn issues_name_the_limit_and_the_value() {
        let (mut ag, mut k) = (group(), kit());
        k.headlines.truncate(8);
        ag.rsa.headlines.swap(0, 3);
        let issues = merged_ad(&ag, &k, Intent::Catalog, "ad_groups[0]");
        let e34 = issues.iter().find(|i| i.code == "E34").unwrap();
        assert!(e34.message.contains("13 headlines") && e34.message.contains("15"));
        assert!(
            e34.message.contains("add 2 more specific headlines")
                && !e34.message.contains("description that")
                && !e34.message.contains("descriptions that"),
            "{}",
            e34.message
        );
        let e36 = issues.iter().find(|i| i.code == "E36").unwrap();
        assert_eq!(e36.path, "ad_groups[0].rsa.headlines[0]");
        assert!(e36.message.contains("onibus sp rj"));
        assert!(e36.message.contains("punctuation"), "{}", e36.message);
    }

    #[test]
    fn e34_counts_each_missing_text_in_the_singular_and_the_plural() {
        let (ag, mut k) = (group(), kit());
        k.headlines.truncate(9);
        k.descriptions.truncate(2);
        let issues = merged_ad(&ag, &k, Intent::Catalog, "ad_groups[0]");
        let e34 = issues.iter().find(|i| i.code == "E34").unwrap();
        assert!(
            e34.message
                .contains("add 1 more specific headline and 1 more specific description"),
            "{}",
            e34.message
        );
    }

    #[test]
    fn competitor_groups_skip_the_keyword_headline_rules() {
        // In a competitor group the keywords are the competitor's name, which stays out of ad text.
        let mut ag = group();
        ag.main_keyword = "clickbus".into();
        ag.keywords = vec![
            kw("clickbus", MatchType::Exact),
            kw("clickbus passagens", MatchType::Phrase),
            kw("clickbus onibus", MatchType::Phrase),
        ];
        assert_eq!(
            codes_for(&ag, &kit(), Intent::Competitor),
            Vec::<String>::new()
        );
        assert_eq!(codes_for(&ag, &kit(), Intent::Catalog), ["E36", "E37"]);
        ag.rsa.headlines[3] = "Cancelamento grátis hoje".into();
        assert_eq!(
            codes_for(&ag, &kit(), Intent::Competitor),
            ["W15"],
            "the other rules still apply"
        );
    }

    fn pin(text: &str, position: u8) -> crate::google::Pin {
        crate::google::Pin {
            text: text.into(),
            position,
        }
    }

    #[test]
    fn pin_rules() {
        type PinCase = (&'static str, fn(&mut AdGroup), &'static [&'static str]);
        let cases: &[PinCase] = &[
            (
                "a valid pin passes",
                |g| g.rsa.headline_pins = vec![pin("Ônibus SP RJ", 1)],
                &[],
            ),
            (
                "E38 headline position above 3",
                |g| g.rsa.headline_pins = vec![pin("Viaje de SP ao Rio", 4)],
                &["E38"],
            ),
            (
                "E38 headline position 0",
                |g| g.rsa.headline_pins = vec![pin("Viaje de SP ao Rio", 0)],
                &["E38"],
            ),
            (
                "E38 description position above 2",
                |g| g.rsa.description_pins = vec![pin(&g.rsa.descriptions[0].clone(), 3)],
                &["E38"],
            ),
            (
                "E38 one text at two positions",
                |g| {
                    g.rsa.headline_pins =
                        vec![pin("Viaje de SP ao Rio", 2), pin("viaje de sp ao rio", 3)]
                },
                &["E38"],
            ),
            (
                "E39 pin of a text the ad does not have",
                |g| g.rsa.headline_pins = vec![pin("Texto que não existe", 2)],
                &["E39"],
            ),
            (
                "E39 headline pin on a kit headline",
                |g| g.rsa.headline_pins = vec![pin("Reserve online", 2)],
                &["E39"],
            ),
            (
                "E36 holds when the pinned first headline is the main keyword",
                |g| g.rsa.headline_pins = vec![pin("Ônibus SP RJ", 1)],
                &[],
            ),
            (
                "a winner pinned to 1 that has the main keyword takes the first slot",
                |g| {
                    g.rsa.headlines.swap(0, 1);
                    g.rsa.headline_pins = vec![pin("Passagem ônibus SP RJ", 1)];
                },
                &[],
            ),
            (
                "E36 for a winner pinned to 1 without the main keyword",
                |g| {
                    g.rsa.headlines.swap(0, 3);
                    g.rsa.headline_pins = vec![pin("Viaje de SP ao Rio", 1)];
                },
                &["E36"],
            ),
            (
                "E36 for every text pinned to 1, the keyword one does not cover the other",
                |g| {
                    g.rsa.headline_pins =
                        vec![pin("Ônibus SP RJ", 1), pin("Viaje de SP ao Rio", 1)];
                },
                &["E36"],
            ),
            (
                "two headline positions pass, two texts may share one",
                |g| {
                    g.rsa.headline_pins = vec![
                        pin("Ônibus SP RJ", 1),
                        pin("Viaje de SP ao Rio", 2),
                        pin("Embarque perto de casa", 2),
                    ];
                },
                &[],
            ),
            (
                "E38 all three headline positions pinned",
                |g| {
                    g.rsa.headline_pins = vec![
                        pin("Ônibus SP RJ", 1),
                        pin("Viaje de SP ao Rio", 2),
                        pin("Embarque perto de casa", 3),
                    ];
                },
                &["E38"],
            ),
            (
                "E38 both description positions pinned",
                |g| {
                    g.rsa
                        .descriptions
                        .push("Compre online e embarque no centro.".into());
                    let d = g.rsa.descriptions.clone();
                    g.rsa.description_pins = vec![pin(&d[0], 1), pin(&d[1], 2)];
                },
                &["E38"],
            ),
            (
                "E36 still fires when the pin holds another position",
                |g| {
                    g.rsa.headlines.swap(0, 3);
                    g.rsa.headline_pins = vec![pin("Viaje de SP ao Rio", 2)];
                },
                &["E36"],
            ),
        ];
        for (name, change, want) in cases {
            let (mut ag, k) = (group(), kit());
            change(&mut ag);
            let mut got = codes(&ag, &k);
            got.dedup();
            assert_eq!(got, *want, "{name}");
        }
    }

    #[test]
    fn pin_issues_name_the_path_and_the_limit() {
        let (mut ag, k) = (group(), kit());
        ag.rsa.headline_pins = vec![pin("Viaje de SP ao Rio", 4)];
        let issues = merged_ad(&ag, &k, Intent::Catalog, "ad_groups[0]");
        let e38 = issues.iter().find(|i| i.code == "E38").unwrap();
        assert_eq!(e38.path, "ad_groups[0].rsa.headline_pins[0]");
        assert!(e38.message.contains("1 to 3"), "{}", e38.message);
    }

    #[test]
    fn e36_for_a_pinned_winner_says_to_pin_it_to_2() {
        let (mut ag, k) = (group(), kit());
        ag.rsa.headlines.swap(0, 3);
        ag.rsa.headline_pins = vec![pin("Viaje de SP ao Rio", 1)];
        let issues = merged_ad(&ag, &k, Intent::Catalog, "ad_groups[0]");
        let e36 = issues.iter().find(|i| i.code == "E36").unwrap();
        assert_eq!(e36.path, "ad_groups[0].rsa.headline_pins[0]");
        assert!(e36.message.contains("position 2"), "{}", e36.message);
    }

    #[test]
    fn e38_for_too_many_positions_names_the_cap() {
        let (mut ag, k) = (group(), kit());
        ag.rsa.headline_pins = vec![
            pin("Ônibus SP RJ", 1),
            pin("Viaje de SP ao Rio", 2),
            pin("Embarque perto de casa", 3),
        ];
        let issues = merged_ad(&ag, &k, Intent::Catalog, "ad_groups[0]");
        let e38 = issues.iter().find(|i| i.code == "E38").unwrap();
        assert_eq!(e38.path, "ad_groups[0].rsa.headline_pins");
        assert!(e38.message.contains("at most 2"), "{}", e38.message);
    }

    #[test]
    fn pins_are_checked_in_older_groups_and_competitor_groups_too() {
        let (mut ag, k) = (group(), kit());
        ag.main_keyword.clear();
        ag.rsa.headline_pins = vec![pin("Viaje de SP ao Rio", 9)];
        assert!(codes(&ag, &k).contains(&"E38".to_string()));
        ag.main_keyword = "onibus sp rj".into();
        assert!(codes_for(&ag, &k, Intent::Competitor).contains(&"E38".to_string()));
    }
}
