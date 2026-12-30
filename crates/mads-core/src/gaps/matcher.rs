//! Which catalog product a search or a keyword is about.
//!
//! A product is named by its catalog name and each of its aliases. A text is about a product when
//! it holds every word of one of those names, in any order and among other words: "ticket from
//! Central Station" is about "Central Station", and "bus to hill view" about the product whose
//! alias is "hill view". Connectors such as "de", "para" or "to" are not required, so "Rio de
//! Janeiro" also matches "rio janeiro".
//!
//! When names of several products match, the one with the most words wins, since it is the most
//! specific. Two products can have the very same words in another order ("A to B" and "B to A",
//! "Malbec Reserva" and "Reserva Malbec"): then the one whose words appear in the text in its own
//! order wins. A tie left after that is a `Split`: the text is about each of them.

use std::collections::{BTreeMap, BTreeSet};

use crate::input::{CatalogItem, fold};

/// Words a search may leave out without changing what it asks for.
const CONNECTORS: &[&str] = &[
    "a", "o", "e", "de", "da", "do", "das", "dos", "para", "pra", "em", "no", "na", "nos", "nas",
    "the", "of", "to", "from", "and", "for", "in", "el", "la", "los", "las", "y", "en", "por",
    "del",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Hit {
    None,
    /// Index of the product in the catalog.
    Product(usize),
    /// Products the text names equally, by catalog index: it is about each of them.
    Split(Vec<usize>),
}

/// The catalog names, indexed by their longest word: every word of a name must be in the text,
/// so the longest one, usually the rarest, is enough to find the candidates.
pub struct Matcher {
    names: Vec<Name>,
    by_word: BTreeMap<String, Vec<usize>>,
}

struct Name {
    product: usize,
    /// Sorted, once each: what a text must hold.
    words: Vec<String>,
    /// As written, once each: the order that settles a tie between the same words.
    ordered: Vec<String>,
}

impl Matcher {
    pub fn new(catalog: &[CatalogItem]) -> Self {
        let mut m = Matcher {
            names: Vec::new(),
            by_word: BTreeMap::new(),
        };
        for (product, item) in catalog.iter().enumerate() {
            let mut seen = BTreeSet::new();
            for text in std::iter::once(&item.name).chain(&item.aliases) {
                let ordered = words_of(text);
                if !ordered.is_empty() && seen.insert(ordered.clone()) {
                    m.add(product, ordered);
                }
            }
        }
        m
    }

    fn add(&mut self, product: usize, ordered: Vec<String>) {
        let mut words = ordered.clone();
        words.sort();
        let key = words
            .iter()
            .max_by_key(|w| (w.chars().count(), std::cmp::Reverse(w.as_str())))
            .cloned()
            .unwrap_or_default();
        self.by_word.entry(key).or_default().push(self.names.len());
        self.names.push(Name {
            product,
            words,
            ordered,
        });
    }

    /// The product a search term or keyword is about.
    pub fn hit(&self, text: &str) -> Hit {
        let tokens: Vec<String> = fold(text).split_whitespace().map(String::from).collect();
        let set: BTreeSet<&str> = tokens.iter().map(String::as_str).collect();
        let best = self.most_specific(&set);
        let products: BTreeSet<usize> = best.iter().map(|n| n.product).collect();
        match products.len() {
            0 => Hit::None,
            1 => products.into_iter().next().map_or(Hit::None, Hit::Product),
            _ => settle(&best, products, &tokens),
        }
    }

    /// The matching names with the most words.
    fn most_specific(&self, set: &BTreeSet<&str>) -> Vec<&Name> {
        let mut best: Vec<&Name> = Vec::new();
        for i in set.iter().filter_map(|w| self.by_word.get(*w)).flatten() {
            let name = &self.names[*i];
            let size = best.first().map_or(0, |b| b.words.len());
            if name.words.len() < size || !name.words.iter().all(|w| set.contains(w.as_str())) {
                continue;
            }
            if name.words.len() > size {
                best.clear();
            }
            best.push(name);
        }
        best
    }
}

/// Names with the very same words are told apart by their order in the text. Anything else that
/// ties is a split.
fn settle(best: &[&Name], products: BTreeSet<usize>, tokens: &[String]) -> Hit {
    let same_words = best.windows(2).all(|w| w[0].words == w[1].words);
    if same_words {
        let in_order: BTreeSet<usize> = best
            .iter()
            .filter(|n| in_sequence(&n.ordered, tokens))
            .map(|n| n.product)
            .collect();
        if in_order.len() == 1 {
            return in_order.into_iter().next().map_or(Hit::None, Hit::Product);
        }
    }
    Hit::Split(products.into_iter().collect())
}

/// True when `words` appear in `tokens` in that order, other words allowed between them.
fn in_sequence(words: &[String], tokens: &[String]) -> bool {
    let mut rest = tokens.iter();
    words.iter().all(|w| rest.any(|t| t == w))
}

/// Every word of a product's name and aliases, folded, connectors left out.
pub fn name_words(item: &CatalogItem) -> BTreeSet<String> {
    std::iter::once(&item.name)
        .chain(&item.aliases)
        .flat_map(|t| words_of(t))
        .collect()
}

/// The words of a text as `name_words` reads them, for comparing a keyword with a product.
pub fn text_words(text: &str) -> Vec<String> {
    words_of(text)
}

/// The words a text must hold to name it: folded, without connectors, once each, in order.
fn words_of(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for w in fold(text).split_whitespace() {
        if !CONNECTORS.contains(&w) && !out.iter().any(|o| o == w) {
            out.push(w.to_string());
        }
    }
    out
}
