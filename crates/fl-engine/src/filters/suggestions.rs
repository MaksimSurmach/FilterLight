use super::{
    BlockKind, FilterBinding, FilterBlock, FilterDocument, digest, generation::validate_event_name,
    paths::valid_sound_reference,
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};

pub(super) const WHOLE_PREFIX: &str = "block-v1-";
const SPECIFIC_PREFIX: &str = "specific-v1-";
const BLOCK_HASH_LENGTH: usize = 43;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum SelectorKind {
    Item,
    Class,
}

impl SelectorKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Item => "item",
            Self::Class => "class",
        }
    }

    pub(super) fn index(self) -> usize {
        match self {
            Self::Item => 0,
            Self::Class => 1,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct SelectorValue<'input> {
    pub raw: &'input str,
    pub name: &'input str,
}

pub(super) struct Selector<'input> {
    pub kind: SelectorKind,
    pub exact: bool,
    pub span: Range<usize>,
    pub values: Vec<SelectorValue<'input>>,
    value_count: usize,
}

impl<'input> Selector<'input> {
    pub fn new(
        kind: SelectorKind,
        exact: bool,
        span: Range<usize>,
        mut values: Vec<SelectorValue<'input>>,
    ) -> Self {
        let value_count = values.len();
        let mut seen = BTreeSet::new();
        values.retain(|value| seen.insert(value.name.to_lowercase()));
        Self {
            kind,
            exact,
            span,
            values,
            value_count,
        }
    }

    pub fn specific_ids(&self) -> bool {
        self.exact && self.values.len() >= 2 && self.values.len() == self.value_count
    }
}

pub struct FilterSuggestion<'a> {
    pub block_id: &'a str,
    pub line: usize,
    pub kind: SelectorKind,
    pub value: &'a str,
    pub value_count: usize,
    pub other_conditions: bool,
    pub ambiguous: bool,
    pub continues: bool,
    pub exact: bool,
    pub specific_block_id: Option<String>,
    pub suggested_event: String,
}

impl FilterDocument<'_> {
    /// Search labels in bindable Show rules across the entire document.
    pub fn suggest(
        &self,
        query: &str,
        kind: Option<SelectorKind>,
    ) -> (Vec<FilterSuggestion<'_>>, bool) {
        const LIMIT: usize = 40;
        let query = query.trim().to_lowercase();
        let mut ranked = [Vec::new(), Vec::new(), Vec::new()];
        let mut hits = 0usize;
        for (block, selector) in self.suggestible(kind) {
            for value in &selector.values {
                let Some(rank) = rank(value.name, &query) else {
                    continue;
                };
                hits += 1;
                let bucket = &mut ranked[rank];
                if bucket.len() < LIMIT {
                    bucket.push((block, selector, value));
                }
            }
        }
        let shortlist: Vec<_> = ranked.into_iter().flatten().take(LIMIT).collect();
        if shortlist.is_empty() {
            return (Vec::new(), false);
        }
        let mut seen: BTreeMap<_, _> = shortlist
            .iter()
            .map(|(block, selector, value)| {
                (
                    (selector.kind, value.name.to_lowercase()),
                    (block.line(), false),
                )
            })
            .collect();
        for (block, selector) in self.suggestible(kind) {
            for value in &selector.values {
                if let Some((line, ambiguous)) =
                    seen.get_mut(&(selector.kind, value.name.to_lowercase()))
                {
                    *ambiguous |= *line != block.line();
                }
            }
        }
        let suggestions = shortlist
            .into_iter()
            .map(|(block, selector, value)| {
                let (_, ambiguous) = seen[&(selector.kind, value.name.to_lowercase())];
                FilterSuggestion {
                    block_id: block.id(),
                    line: block.line(),
                    kind: selector.kind,
                    value: value.name,
                    value_count: selector.value_count,
                    other_conditions: block.condition_count > 1,
                    ambiguous,
                    continues: block.continues(),
                    exact: selector.exact,
                    specific_block_id: (!block.continues() && selector.specific_ids())
                        .then(|| specific_id(block.id(), selector.kind, value.raw))
                        .flatten(),
                    suggested_event: suggested_event(value.name),
                }
            })
            .collect();
        (suggestions, hits > LIMIT)
    }

    fn suggestible(
        &self,
        kind: Option<SelectorKind>,
    ) -> impl Iterator<Item = (&FilterBlock<'_>, &Selector<'_>)> {
        self.blocks
            .iter()
            .filter(|block| suggestible(block))
            .flat_map(move |block| {
                block
                    .selectors
                    .iter()
                    .flatten()
                    .filter(move |selector| kind.is_none_or(|kind| selector.kind == kind))
                    .map(move |selector| (block, selector))
            })
    }
}

pub(super) fn suggestible(block: &FilterBlock<'_>) -> bool {
    block.kind() == BlockKind::Show
        && block.binding_fault().is_none()
        && block.original_sound().is_none_or(valid_sound_reference)
}

fn rank(name: &str, query: &str) -> Option<usize> {
    if query.is_empty() {
        return Some(0);
    }
    let name = name.to_lowercase();
    if name == query {
        Some(0)
    } else if name.starts_with(query) {
        Some(1)
    } else if name.contains(query) {
        Some(2)
    } else {
        None
    }
}

pub(super) fn specific_id(parent: &str, kind: SelectorKind, literal: &str) -> Option<String> {
    let parent = whole_parent(parent)?;
    let digest = URL_SAFE_NO_PAD.encode(digest(literal.as_bytes()));
    Some(format!(
        "{SPECIFIC_PREFIX}{parent}-{}-{digest}",
        kind.as_str()
    ))
}

pub(super) fn whole_parent(id: &str) -> Option<&str> {
    id.strip_prefix(WHOLE_PREFIX)
        .filter(|hash| is_block_hash(hash))
}

pub(super) fn specific_selector(id: &str) -> Option<(&str, SelectorKind)> {
    let (parent, suffix) = id
        .strip_prefix(SPECIFIC_PREFIX)?
        .split_at_checked(BLOCK_HASH_LENGTH)?;
    let (kind, literal) = suffix.strip_prefix('-')?.split_once('-')?;
    if !is_block_hash(parent) || !is_block_hash(literal) {
        return None;
    }
    let kind = match kind {
        "item" => SelectorKind::Item,
        "class" => SelectorKind::Class,
        _ => return None,
    };
    Some((parent, kind))
}

fn is_block_hash(hash: &str) -> bool {
    hash.len() == BLOCK_HASH_LENGTH
        && hash
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

/// Bindings with different scopes on the same parent may both match the same item.
pub(crate) fn first_scope_overlap(bindings: &[FilterBinding]) -> Option<usize> {
    let mut scopes = BTreeMap::new();
    for (index, binding) in bindings.iter().enumerate() {
        let (parent, kind) = match specific_selector(&binding.block_id) {
            Some((parent, kind)) => (parent, Some(kind)),
            None => match whole_parent(&binding.block_id) {
                Some(parent) => (parent, None),
                None => continue,
            },
        };
        if scopes
            .insert(parent, kind)
            .is_some_and(|earlier| earlier != kind)
        {
            return Some(index);
        }
    }
    None
}

fn suggested_event(name: &str) -> String {
    let mut event = String::new();
    let mut separator = false;
    for c in name.chars() {
        if !c.is_ascii_alphanumeric() {
            separator = !event.is_empty();
            continue;
        }
        if event.len() + usize::from(separator) >= 48 {
            break;
        }
        if separator {
            event.push('-');
            separator = false;
        }
        event.push(c.to_ascii_lowercase());
    }
    if validate_event_name(&event).is_ok() {
        event
    } else {
        "drop-alert".into()
    }
}
