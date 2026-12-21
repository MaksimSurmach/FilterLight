//! Ordered rule coverage for a single inspected snapshot. Author comments are labels only.
use super::{
    BlockKind, FilterBinding, FilterBlock, FilterDocument, SelectorKind, digest,
    suggestions::{Selector, specific_id, specific_selector, suggestible, whole_parent},
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use fl_contracts::generated::{CoverageBranch, CoverageMember};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, PartialEq, Eq)]
struct Span(u32, u32);

impl Default for Span {
    fn default() -> Self {
        Self(1, u32::MAX)
    }
}
impl Span {
    fn intersect(self, other: Self) -> Option<Self> {
        let span = Self(self.0.max(other.0), self.1.min(other.1));
        (span.0 <= span.1).then_some(span)
    }
    fn label(self) -> String {
        match self {
            Self(lo, u32::MAX) => format!("{lo}+"),
            Self(lo, hi) if lo == hi => lo.to_string(),
            Self(lo, hi) => format!("{lo}–{hi}"),
        }
    }
}

#[derive(Default, Clone, Copy)]
struct Case {
    stack: Span,
    area: Span,
}
impl Case {
    fn intersection(self, other: Self) -> Option<Self> {
        Some(Self {
            stack: self.stack.intersect(other.stack)?,
            area: self.area.intersect(other.area)?,
        })
    }
    // Subtract the earlier terminal match. Keep the four possible disjoint strips.
    fn subtract(self, other: Self, out: &mut Vec<Self>) {
        let Some(hit) = self.intersection(other) else {
            out.push(self);
            return;
        };
        if self.stack.0 < hit.stack.0 {
            out.push(Self {
                stack: Span(self.stack.0, hit.stack.0 - 1),
                ..self
            });
        }
        if self.stack.1 > hit.stack.1 {
            out.push(Self {
                stack: Span(hit.stack.1 + 1, self.stack.1),
                ..self
            });
        }
        if self.area.0 < hit.area.0 {
            out.push(Self {
                area: Span(self.area.0, hit.area.0 - 1),
                ..hit
            });
        }
        if self.area.1 > hit.area.1 {
            out.push(Self {
                area: Span(hit.area.1 + 1, self.area.1),
                ..hit
            });
        }
    }
    fn label(self) -> String {
        let mut text = format!("×{}", self.stack.label());
        if self.area != Span::default() {
            text.push_str(&format!(" · Area {}", self.area.label()));
        }
        text
    }
}

#[derive(Default)]
pub(super) struct Criteria<'a> {
    category: &'a str,
    tier: &'a str,
    rarity: Option<String>,
    sockets: Option<Span>,
    variants: BTreeMap<String, bool>,
    bounds: Case,
    conditions: Vec<String>,
    pub unsupported: bool,
    pub repeated: bool,
    guarded: bool,
}

impl<'a> Criteria<'a> {
    pub fn hints(&mut self, header: &'a str) {
        for token in header.split_ascii_whitespace() {
            if token.len() > 128
                || !token
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"$-_.>".contains(&c))
            {
                continue;
            }
            if let Some(value) = token.strip_prefix("$type->") {
                self.category = value;
            }
            if let Some(value) = token.strip_prefix("$tier->") {
                self.tier = value;
            }
        }
    }
    pub fn observe<'b>(&mut self, command: &str, args: impl Iterator<Item = &'b str>) {
        // Known predicates outside the range model are opaque guards. Do not select
        // such a rule, or assume it always wins over a later exact terminal match.
        if matches!(
            command,
            "Mirrored"
                | "Corrupted"
                | "LinkedSockets"
                | "ItemLevel"
                | "HasInfluence"
                | "HasSearingExarchImplicit"
                | "HasEaterOfWorldsImplicit"
                | "UnidentifiedItemTier"
                | "MemoryStrands"
                | "FracturedItem"
                | "Identified"
                | "DropLevel"
                | "HasExplicitMod"
                | "Quality"
                | "CorruptedMods"
                | "Imbued"
                | "SynthesisedItem"
                | "SocketGroup"
                | "AnyEnchantment"
                | "HasCruciblePassiveTree"
                | "Width"
                | "Height"
                | "Fated"
                | "TwiceCorrupted"
                | "HasImplicitMod"
                | "HasVaalUniqueMod"
                | "IsVaalUnique"
                | "ZanaMemory"
                | "MapTier"
                | "EnchantmentPassiveNum"
                | "EnchantmentPassiveNode"
                | "GemLevel"
                | "TransfiguredGem"
                | "UberBlightedMap"
                | "BlightedMap"
                | "Vestigial"
                | "WaystoneTier"
                | "BaseEnergyShield"
                | "BaseEvasion"
                | "BaseArmour"
        ) {
            self.guarded = true;
            return;
        }
        if self.conditions.len() >= 16 {
            self.unsupported = true;
            return;
        }
        let args = args.take(6).collect::<Vec<_>>();
        if command == "Rarity" {
            let values = match args.as_slice() {
                ["=" | "==", rest @ ..] => rest,
                values => values,
            };
            if self.rarity.is_some()
                || !(1..=4).contains(&values.len())
                || values
                    .iter()
                    .any(|v| !matches!(*v, "Normal" | "Magic" | "Rare" | "Unique"))
            {
                self.unsupported = true;
                return;
            }
            self.rarity = Some(values.join(" "));
            self.conditions.push(format!("Rarity {}", args.join(" ")));
            return;
        }
        let (op, value) = match args.as_slice() {
            [value] => ("", *value),
            [op, value] => (*op, *value),
            _ => {
                self.unsupported = true;
                return;
            }
        };
        if !matches!(op, "" | "==" | "=" | "<" | "<=" | ">" | ">=") {
            self.unsupported = true;
            return;
        }
        if matches!(command, "Replica" | "Foulborn")
            && matches!(op, "" | "=" | "==")
            && matches!(value, "True" | "False")
        {
            if self
                .variants
                .insert(command.into(), value == "True")
                .is_some()
            {
                self.unsupported = true;
            }
        } else {
            let target = match command {
                "StackSize" => &mut self.bounds.stack,
                "AreaLevel" => &mut self.bounds.area,
                "Sockets" => self.sockets.get_or_insert(Span(0, u32::MAX)),
                _ => {
                    self.unsupported = true;
                    return;
                }
            };
            let Some(n) = value
                .parse::<u32>()
                .ok()
                .filter(|n| *n < u32::MAX && value.len() <= 10)
            else {
                self.unsupported = true;
                return;
            };
            let bounds = match op {
                "<" if n == 0 => Span(1, 0),
                "<" => Span(0, n - 1),
                "<=" => Span(0, n),
                ">" => Span(n + 1, u32::MAX),
                ">=" => Span(n, u32::MAX),
                _ => Span(n, n),
            };
            let Some(range) = target.intersect(bounds) else {
                self.unsupported = true;
                return;
            };
            *target = range;
        }
        self.conditions
            .push(format!("{command} {}", args.join(" ")));
    }
}

fn base<'a, 'b>(block: &'a FilterBlock<'b>) -> Option<&'a Selector<'b>> {
    block.selectors[SelectorKind::Item.index()].as_ref()
}
fn class<'a, 'b>(block: &'a FilterBlock<'b>) -> Option<&'a Selector<'b>> {
    block.selectors[SelectorKind::Class.index()].as_ref()
}

fn matches_query(
    block: &FilterBlock<'_>,
    query: &str,
    kind: Option<SelectorKind>,
    exact: bool,
) -> bool {
    if query.is_empty() {
        return true;
    }
    let c = &block.criteria;
    if kind.is_none() && query == "unique" {
        return c.rarity.as_deref() == Some("Unique");
    }
    if kind.is_none() && query.contains('/') {
        return format!("{}/{}", c.category, c.tier).eq_ignore_ascii_case(query);
    }
    if kind.is_none()
        && (c.category.to_lowercase().contains(query)
            || c.rarity
                .as_ref()
                .is_some_and(|r| r.to_lowercase().contains(query))
            || format!("{}/{}", c.category, c.tier)
                .to_lowercase()
                .contains(query))
    {
        return true;
    }
    block.selectors.iter().flatten().any(|selector| {
        kind.is_none_or(|k| k == selector.kind)
            && selector.values.iter().any(|v| {
                if exact {
                    v.name.to_lowercase() == query
                } else {
                    v.name.to_lowercase().contains(query)
                }
            })
    })
}

// A known disjoint class or rarity rules out even a block containing unsupported tests.
fn earlier_relation(
    block: &FilterBlock<'_>,
    prior: &FilterBlock<'_>,
    current_class: Option<&str>,
) -> Option<bool> {
    let mut covers = true;
    for (name, value) in &prior.criteria.variants {
        match block.criteria.variants.get(name) {
            Some(mine) if mine != value => return None,
            None => covers = false,
            _ => {}
        }
    }
    if let Some(previous) = prior.criteria.sockets {
        let current = block.criteria.sockets.unwrap_or(Span(0, u32::MAX));
        covers &= previous.intersect(current)? == current;
    }
    if let Some(rarity) = &prior.criteria.rarity {
        match &block.criteria.rarity {
            Some(mine) => {
                let count = mine
                    .split_ascii_whitespace()
                    .filter(|value| rarity.split_ascii_whitespace().any(|r| r == *value))
                    .count();
                if count == 0 {
                    return None;
                }
                covers &= count == mine.split_ascii_whitespace().count();
            }
            None => covers = false,
        }
    }
    if let Some(previous) = class(prior) {
        if let Some(current) =
            current_class.filter(|_| previous.exact && previous.values.len() <= 128)
        {
            if !previous
                .values
                .iter()
                .any(|v| v.name.eq_ignore_ascii_case(current))
            {
                return None;
            }
        } else {
            covers = false;
        }
    }
    Some(covers)
}

#[derive(Default)]
struct Index {
    exact: BTreeMap<String, Vec<usize>>,
    broad: Vec<usize>,
}

impl Index {
    fn insert(&mut self, i: usize, block: &FilterBlock<'_>) {
        if let Some(items) = base(block).filter(|s| s.exact) {
            for item in &items.values {
                self.exact
                    .entry(item.name.to_lowercase())
                    .or_default()
                    .push(i);
            }
        } else {
            self.broad.push(i);
        }
    }

    fn resolve(
        &self,
        blocks: &[FilterBlock<'_>],
        block: &FilterBlock<'_>,
        item: &str,
        earlier: &mut BTreeSet<i64>,
        budget: &mut usize,
    ) -> (String, &'static str) {
        let Some(classes) = class(block).filter(|s| s.exact && s.values.len() <= 32) else {
            return self.resolve_case(blocks, block, item, None, earlier, budget);
        };
        let mut ranges = BTreeMap::<String, Vec<&str>>::new();
        for value in &classes.values {
            let (range, risk) =
                self.resolve_case(blocks, block, item, Some(value.name), earlier, budget);
            if !risk.is_empty() && risk != "shadowed" {
                return (range, risk);
            }
            if risk.is_empty() {
                ranges.entry(range).or_default().push(value.name);
            }
        }
        if ranges.is_empty() {
            return (String::new(), "shadowed");
        }
        let label = if ranges.len() == 1
            && ranges
                .values()
                .next()
                .is_some_and(|group| group.len() == classes.values.len())
        {
            ranges.into_keys().next().unwrap_or_default()
        } else {
            ranges
                .into_iter()
                .map(|(range, group)| format!("{} {range}", group.join(", ")))
                .collect::<Vec<_>>()
                .join(" / ")
        };
        if label.len() > 512 {
            return (String::new(), "limit");
        }
        (label, "")
    }

    fn resolve_case(
        &self,
        blocks: &[FilterBlock<'_>],
        block: &FilterBlock<'_>,
        item: &str,
        current_class: Option<&str>,
        earlier: &mut BTreeSet<i64>,
        budget: &mut usize,
    ) -> (String, &'static str) {
        let key = item.to_lowercase();
        let mut remaining = vec![block.criteria.bounds];
        let mut conditional = item.is_empty() && !self.exact.is_empty();
        let mut candidates = self.broad.iter().peekable();
        let mut named = self.exact.get(&key).into_iter().flatten().peekable();
        while candidates.peek().is_some() || named.peek().is_some() {
            if *budget == 0 {
                return (String::new(), "limit");
            }
            *budget -= 1;
            let index = match (candidates.peek(), named.peek()) {
                (Some(a), Some(b)) if a < b => candidates.next(),
                (_, Some(_)) => named.next(),
                _ => candidates.next(),
            };
            let Some(index) = index else {
                break;
            };
            let previous = &blocks[*index];
            let Some(covers) = earlier_relation(block, previous, current_class) else {
                continue;
            };
            if !remaining
                .iter()
                .any(|case| case.intersection(previous.criteria.bounds).is_some())
            {
                continue;
            }
            if let Some(partial) = base(previous).filter(|s| !s.exact) {
                if partial.values.len() > *budget {
                    return (String::new(), "limit");
                }
                *budget -= partial.values.len();
                if !item.is_empty()
                    && !partial
                        .values
                        .iter()
                        .any(|value| key.contains(&value.name.to_lowercase()))
                {
                    continue;
                }
            }
            earlier.insert(previous.line() as i64);
            if earlier.len() > 16 {
                earlier.pop_first();
            }
            if previous.continues() {
                // A style-only Continue cannot terminate or supply an inherited alert.
                // Keep its provenance and leave the directive exactly where it was.
                if previous.alert.is_none() {
                    continue;
                }
                return (String::new(), "continue");
            }
            if previous.criteria.unsupported
                || base(previous).is_some_and(|s| !s.exact)
                || previous.kind() == BlockKind::Minimal
            {
                return (String::new(), "uncertain");
            }
            if !covers || previous.criteria.guarded {
                conditional |= item.is_empty();
                continue;
            }
            let mut next = Vec::new();
            for region in remaining {
                region.subtract(previous.criteria.bounds, &mut next);
            }
            if next.len() > 8 {
                return (String::new(), "limit");
            }
            if next.is_empty() {
                return (String::new(), "shadowed");
            }
            remaining = next;
        }
        if conditional {
            return (String::new(), "conditional");
        }
        (
            remaining
                .into_iter()
                .map(Case::label)
                .collect::<Vec<_>>()
                .join(" / "),
            "",
        )
    }
}

/// A forward scan indexes each earlier rule once, even across wire page boundaries.
pub struct CoverageScan<'a> {
    document: &'a FilterDocument<'a>,
    query: String,
    kind: Option<SelectorKind>,
    exact: bool,
    index: Index,
    position: usize,
    matched: usize,
    offset: usize,
    remaining: usize,
}

impl CoverageScan<'_> {
    /// Stop speculative reads when a page consumes substantial analysis work.
    pub fn can_prefetch(&self) -> bool {
        self.remaining >= 450_000
    }

    pub fn page(
        &mut self,
        mut accept: impl FnMut(&mut CoverageBranch) -> bool,
    ) -> (Vec<CoverageBranch>, Option<usize>) {
        let mut rows = Vec::new();
        self.remaining = 500_000;
        while let Some(block) = self.document.blocks.get(self.position) {
            if matches_query(block, &self.query, self.kind, self.exact) {
                if self.matched >= self.offset {
                    if rows.len() == 64 {
                        return (rows, Some(self.matched));
                    }
                    let mut row = self.document.branch(
                        &self.index,
                        block,
                        &self.query,
                        self.kind,
                        self.exact,
                        &mut self.remaining,
                    );
                    if !accept(&mut row) {
                        return (rows, Some(self.matched));
                    }
                    rows.push(row);
                }
                self.matched += 1;
            }
            self.index.insert(self.position, block);
            self.position += 1;
        }
        (rows, None)
    }
}

impl FilterDocument<'_> {
    /// A matching block hash is insufficient when earlier rules changed.
    /// Apply the wizard's ordered coverage checks to the saved scope before
    /// unattended publication. Manual generation remains separately reviewed.
    pub fn recovery_safe(&self, bindings: &[FilterBinding]) -> bool {
        let mut pending = BTreeSet::new();
        let mut parents = BTreeSet::new();
        for binding in bindings {
            let id = binding.block_id.as_str();
            if !pending.insert(id) {
                return false;
            }
            if let Some((parent, _)) = specific_selector(id) {
                parents.insert(parent);
            }
        }
        let mut index = Index::default();
        let mut budget = 500_000;
        for (i, block) in self.blocks.iter().enumerate() {
            let whole = pending.remove(block.id());
            if whole || whole_parent(block.id()).is_some_and(|id| parents.contains(id)) {
                let row = self.branch(&index, block, "", None, false, &mut budget);
                if !row.reason.is_empty() || (whole && row.member_count != row.members.len() as i64)
                {
                    return false;
                }
                for member in row.members {
                    let specific = pending.remove(member.block_id.as_str());
                    if (specific || whole) && !member.reason.is_empty() {
                        return false;
                    }
                }
            }
            index.insert(i, block);
        }
        pending.is_empty()
    }

    /// Offset counts matching blocks, independent of the legacy suggestion shortlist.
    #[cfg(test)]
    pub(super) fn coverage(
        &self,
        query: &str,
        kind: Option<SelectorKind>,
        offset: usize,
    ) -> (Vec<CoverageBranch>, Option<usize>) {
        self.coverage_scan(query, kind, offset).page(|_| true)
    }

    pub fn coverage_scan(
        &self,
        query: &str,
        kind: Option<SelectorKind>,
        offset: usize,
    ) -> CoverageScan<'_> {
        let query = query.trim().to_lowercase();
        let exact = kind == Some(SelectorKind::Item)
            && !query.is_empty()
            && self
                .blocks
                .iter()
                .any(|b| matches_query(b, &query, kind, true));
        CoverageScan {
            document: self,
            query,
            kind,
            exact,
            index: Index::default(),
            position: 0,
            matched: 0,
            offset,
            remaining: 500_000,
        }
    }

    fn branch(
        &self,
        index: &Index,
        block: &FilterBlock<'_>,
        query: &str,
        kind: Option<SelectorKind>,
        exact: bool,
        budget: &mut usize,
    ) -> CoverageBranch {
        let c = &block.criteria;
        let items = base(block);
        let class = class(block);
        let member_count = items.map_or(0, |s| s.values.len());
        let mut reason = if block.kind() == BlockKind::Hide {
            "hidden"
        } else if block.kind() == BlockKind::Minimal {
            "minimal"
        } else if block.ambiguous {
            "duplicate"
        } else if c.repeated {
            "unknown"
        } else if !suggestible(block) {
            "audio"
        } else if block.continues() {
            "continue"
        } else if self
            .import_lines()
            .first()
            .is_some_and(|line| *line < block.line())
        {
            "import"
        } else if c.unsupported || c.guarded {
            "unknown"
        } else if items.is_some_and(|s| !s.exact || (member_count > 1 && !s.specific_ids()))
            || class.is_some_and(|s| !s.exact)
        {
            "partial"
        } else if class.is_some_and(|s| s.values.len() > 32) {
            "limit"
        } else {
            ""
        };
        let audio = match &block.alert {
            Some(Ok(alert)) if alert.original.is_some() => "custom",
            Some(Ok(alert)) if alert.builtin => "builtin",
            Some(Err(_)) => "unsupported",
            _ => "silent",
        };
        let mut earlier = BTreeSet::new();
        let mut members = Vec::new();
        if items.is_none() && reason.is_empty() {
            reason = index
                .resolve(&self.blocks, block, "", &mut earlier, budget)
                .1;
        }
        if let Some(selector) = items {
            let values = selector.values.iter().filter(|v| {
                kind != Some(SelectorKind::Item)
                    || if exact {
                        v.name.to_lowercase() == query
                    } else {
                        v.name.to_lowercase().contains(query)
                    }
            });
            for value in values.take(128) {
                let (range, risk) =
                    index.resolve(&self.blocks, block, value.name, &mut earlier, budget);
                let block_id = if selector.specific_ids() {
                    specific_id(block.id(), SelectorKind::Item, value.raw).unwrap_or_default()
                } else {
                    block.id().into()
                };
                members.push(CoverageMember {
                    name: value.name.into(),
                    block_id,
                    range,
                    reason: risk.into(),
                });
            }
        }
        let appearance = block.colors.iter().any(Option::is_some).then(|| {
            block
                .colors
                .map(|color| match color {
                    Some([r, g, b, a]) => format!("#{r:02X}{g:02X}{b:02X}{a:02X}"),
                    None => "-".to_owned(),
                })
                .join("/")
        });
        CoverageBranch {
            appearance,
            block_id: block.id().into(),
            line: block.line() as i64,
            kind: format!("{:?}", block.kind()),
            category: c.category.into(),
            tier: c.tier.into(),
            unique: c.rarity.as_deref() == Some("Unique"),
            conditions: c.conditions.clone(),
            classes: class
                .into_iter()
                .flat_map(|s| s.values.iter().take(32).map(|v| v.name.to_owned()))
                .collect(),
            members,
            member_count: member_count as i64,
            earlier: earlier.into_iter().collect(),
            reason: reason.into(),
            audio: audio.into(),
            audio_key: block
                .original_sound()
                .map(|path| URL_SAFE_NO_PAD.encode(digest(path.as_bytes())))
                .unwrap_or_default(),
        }
    }
}
