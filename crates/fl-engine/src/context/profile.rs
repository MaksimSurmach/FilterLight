use super::MAX_CONTEXT_INPUT_BYTES;
use fl_domain::ids::Game;
use std::num::NonZeroU32;

const MAX_ZONE_BYTES: usize = 128;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ZoneKind {
    Town,
    Hideout,
    Field,
    Unknown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Confidence {
    High,
    Low,
    Unknown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ContextFact<'a> {
    Zone {
        name: &'a str,
        kind: ZoneKind,
        confidence: Confidence,
    },
    UnclassifiedScene,
    Death,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ParsedContext<'a> {
    pub pid: NonZeroU32,
    pub fact: ContextFact<'a>,
}

/// Parse a bounded Client.txt system line. Unrecognized and chat records carry no facts.
pub fn parse_line(game: Game, line: &str) -> Option<ParsedContext<'_>> {
    let (pid, body) = client_record(line)?;

    let fact = if let Some(message) = body.strip_prefix(": ") {
        parse_system_message(game, message)?
    } else if game == Game::Poe2 {
        let name = body
            .strip_prefix("[SCENE] Set Source [")?
            .strip_suffix(']')?;
        if !is_zone_label(name) || name == "Atlas" {
            return None;
        }
        let kind = classify(game, name);
        match kind {
            ZoneKind::Unknown => ContextFact::UnclassifiedScene,
            _ => ContextFact::Zone {
                name,
                kind,
                confidence: Confidence::Low,
            },
        }
    } else {
        return None;
    };
    Some(ParsedContext { pid, fact })
}

fn parse_system_message(game: Game, message: &str) -> Option<ContextFact<'_>> {
    if let Some(name) = message
        .strip_prefix("You have entered ")
        .and_then(|name| name.strip_suffix('.'))
        .filter(|name| is_zone_label(name))
    {
        return Some(ContextFact::Zone {
            name,
            kind: classify(game, name),
            confidence: Confidence::High,
        });
    }

    // Character identity is irrelevant to the fact and never leaves the parser.
    let character = message.strip_suffix(" has been slain.")?;
    (!character.is_empty()
        && character
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_'))
    .then_some(ContextFact::Death)
}

fn client_record(line: &str) -> Option<(NonZeroU32, &str)> {
    if line.len() > MAX_CONTEXT_INPUT_BYTES {
        return None;
    }
    let line = line.strip_suffix('\r').unwrap_or(line);
    if line.bytes().any(|byte| byte.is_ascii_control()) {
        return None;
    }
    let (prefix, rest) = line.split_once(" [INFO Client ")?;
    let mut parts = prefix.split_ascii_whitespace();
    let (date, time, counter, marker) =
        (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some()
        || !numeric_shape(date.as_bytes(), b"####/##/##")
        || !numeric_shape(time.as_bytes(), b"##:##:##")
        || !counter.bytes().all(|byte| byte.is_ascii_digit())
        || !marker.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return None;
    }
    let (pid, body) = rest.split_once("] ")?;
    if !pid.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    Some((pid.parse().ok()?, body))
}

fn numeric_shape(input: &[u8], pattern: &[u8]) -> bool {
    input.len() == pattern.len()
        && input.iter().zip(pattern).all(|(&byte, &expected)| {
            if expected == b'#' {
                byte.is_ascii_digit()
            } else {
                byte == expected
            }
        })
}

fn is_zone_label(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_ZONE_BYTES
        && name.trim() == name
        && name.chars().all(|ch| {
            ch.is_alphanumeric() || matches!(ch, ' ' | '\'' | '’' | '-' | ',' | '.' | '(' | ')')
        })
}

fn classify(game: Game, name: &str) -> ZoneKind {
    // Match exact area names. "Hideout" can occur in localized names and
    // unrelated client text, so substring matches would overstate certainty.
    let zones = match game {
        Game::Poe1 => POE1_ZONES,
        Game::Poe2 => POE2_ZONES,
    };
    zones
        .iter()
        .find_map(|&(zone, kind)| (zone == name).then_some(kind))
        .unwrap_or(ZoneKind::Unknown)
}

const POE1_ZONES: &[(&str, ZoneKind)] = &[
    ("Lioneye's Watch", ZoneKind::Town),
    ("The Forest Encampment", ZoneKind::Town),
    ("The Sarn Encampment", ZoneKind::Town),
    ("Highgate", ZoneKind::Town),
    ("Overseer's Tower", ZoneKind::Town),
    ("The Bridge Encampment", ZoneKind::Town),
    ("Oriath", ZoneKind::Town),
    ("Karui Shores", ZoneKind::Town),
    ("Hideout", ZoneKind::Hideout),
    ("Celestial Hideout", ZoneKind::Hideout),
    ("The Coast", ZoneKind::Field),
    ("The Blood Aqueduct", ZoneKind::Field),
];

const POE2_ZONES: &[(&str, ZoneKind)] = &[
    ("Clearfell Encampment", ZoneKind::Town),
    ("Kingsmarch", ZoneKind::Town),
    ("Shoreline Hideout", ZoneKind::Hideout),
    ("Canal Hideout", ZoneKind::Hideout),
    ("Felled Hideout", ZoneKind::Hideout),
    ("Limestone Hideout", ZoneKind::Hideout),
    ("Shrine Hideout", ZoneKind::Hideout),
    ("The Riverbank", ZoneKind::Field),
    ("Clearfell", ZoneKind::Field),
];
