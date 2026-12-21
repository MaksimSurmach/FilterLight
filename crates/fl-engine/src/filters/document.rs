use super::{
    FilterFault, UnsupportedSound,
    coverage::Criteria,
    digest,
    suggestions::{Selector, SelectorKind, SelectorValue, WHOLE_PREFIX},
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, ops::Range};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BlockKind {
    Show,
    Hide,
    Minimal,
}

pub struct FilterDocument<'input> {
    pub(super) checksum: [u8; 32],
    pub(super) source: &'input str,
    pub(super) newline: &'input str,
    pub(super) blocks: Vec<FilterBlock<'input>>,
    imports: Vec<usize>,
}

impl<'input> FilterDocument<'input> {
    pub fn checksum(&self) -> [u8; 32] {
        self.checksum
    }

    pub fn blocks(&self) -> &[FilterBlock<'input>] {
        &self.blocks
    }

    /// Imported rule files are outside this document. Their directives remain byte-identical.
    pub fn import_lines(&self) -> &[usize] {
        &self.imports
    }
}

pub struct FilterBlock<'input> {
    pub(super) id: String,
    pub(super) line: usize,
    pub(super) alert: Option<Result<Alert<'input>, FilterFault>>,
    pub(super) insertion: Insertion<'input>,
    pub(super) ambiguous: bool,
    pub(super) start: usize,
    pub(super) selectors: [Option<Selector<'input>>; 2],
    pub(super) colors: [Option<[u8; 4]>; 3],
    pub(super) condition_count: usize,
    pub(super) criteria: Criteria<'input>,
    kind: BlockKind,
    continues: bool,
}

impl FilterBlock<'_> {
    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn line(&self) -> usize {
        self.line
    }

    pub fn kind(&self) -> BlockKind {
        self.kind
    }

    /// A later matching block can supersede an alert after this block continues.
    pub fn continues(&self) -> bool {
        self.continues
    }

    pub fn original_sound(&self) -> Option<&str> {
        self.alert.as_ref()?.as_ref().ok()?.original
    }

    pub fn binding_fault(&self) -> Option<FilterFault> {
        if self.ambiguous {
            return Some(FilterFault::BindingAmbiguous);
        }
        self.alert.as_ref()?.as_ref().err().copied()
    }
}

pub(super) struct Alert<'input> {
    pub span: Range<usize>,
    pub gap: &'input str,
    pub original: Option<&'input str>,
    pub materialize_builtin_default: bool,
    pub builtin: bool,
}

pub(super) struct Insertion<'input> {
    pub offset: usize,
    pub indent: &'input str,
    pub newline: Option<&'input str>,
}

struct Token<'input> {
    text: &'input str,
    span: Range<usize>,
}

struct BlockBuilder<'input> {
    block: FilterBlock<'input>,
    identity: Sha256,
    seen_selectors: [bool; 2],
}

impl<'input> BlockBuilder<'input> {
    fn new(kind: BlockKind, line: usize, start: usize, insertion: Insertion<'input>) -> Self {
        Self {
            block: FilterBlock {
                id: String::new(),
                line,
                alert: None,
                insertion,
                ambiguous: false,
                start,
                selectors: [None, None],
                colors: [None; 3],
                condition_count: 0,
                criteria: Criteria::default(),
                kind,
                continues: false,
            },
            identity: Sha256::new_with_prefix(b"filterlight/filter-block/v1\0"),
            seen_selectors: [false, false],
        }
    }

    fn hash_line(&mut self, tokens: &[Token<'_>]) {
        for token in tokens {
            self.identity
                .update((token.text.len() as u64).to_le_bytes());
            self.identity.update(token.text);
        }
        self.identity.update(0u64.to_le_bytes());
    }

    fn finish(mut self) -> FilterBlock<'input> {
        self.block.id = format!(
            "{WHOLE_PREFIX}{}",
            URL_SAFE_NO_PAD.encode(self.identity.finalize())
        );
        self.block
    }

    fn observe_condition(&mut self, command: &str, args: &[Token<'input>], offset: usize) {
        let slot = match command {
            "SetTextColor" => Some(0),
            "SetBackgroundColor" => Some(1),
            "SetBorderColor" => Some(2),
            _ => None,
        };
        if let Some(slot) = slot {
            self.block.colors[slot] = explicit_color(args);
            return;
        }
        if command == "Continue" || is_action(command) {
            return;
        }
        self.block.condition_count += 1;
        let kind = match command {
            "BaseType" => SelectorKind::Item,
            "Class" => SelectorKind::Class,
            _ => {
                self.block
                    .criteria
                    .observe(command, args.iter().map(|arg| arg.text));
                return;
            }
        };
        let index = kind.index();
        if self.seen_selectors[index] {
            // AND cannot widen the first predicate. Retain it for eliminating unrelated
            // predecessors, but never offer an edit against a repeated selector.
            self.block.criteria.repeated = true;
            self.block.criteria.unsupported = true;
            return;
        }
        self.block.selectors[index] = parse_selector(kind, args, offset);
        self.seen_selectors[index] = true;
        if self.block.selectors[index].is_none() {
            self.block.criteria.unsupported = true;
        }
    }
}

pub fn inspect_filter(input: &[u8]) -> Result<FilterDocument<'_>, FilterFault> {
    let text = std::str::from_utf8(input).map_err(|_| FilterFault::Encoding)?;
    let source = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut offset = text.len() - source.len();
    let mut blocks = Vec::new();
    let mut imports = Vec::new();
    let mut current: Option<BlockBuilder<'_>> = None;
    let mut preferred_newline = None;
    let mut tokens = Vec::new();

    for (index, physical) in source.split_inclusive('\n').enumerate() {
        let line = index + 1;
        let (body, newline) = if let Some(body) = physical.strip_suffix("\r\n") {
            (body, Some("\r\n"))
        } else if let Some(body) = physical.strip_suffix('\n') {
            (body, Some("\n"))
        } else {
            (physical, None)
        };
        if preferred_newline.is_none() {
            preferred_newline = newline;
        }
        let start = offset;
        offset += physical.len();
        lex(body, &mut tokens).map_err(|()| FilterFault::Structure { line })?;
        let Some(command) = tokens.first() else {
            continue;
        };

        let kind = match command.text {
            "Show" => Some(BlockKind::Show),
            "Hide" => Some(BlockKind::Hide),
            "Minimal" => Some(BlockKind::Minimal),
            _ => None,
        };
        if let Some(kind) = kind {
            if tokens.len() != 1 {
                return Err(FilterFault::Structure { line });
            }
            if let Some(previous) = current.take() {
                blocks.push(previous.finish());
            }
            let insertion = Insertion {
                offset,
                indent: "    ",
                newline,
            };
            let mut next = BlockBuilder::new(kind, line, start, insertion);
            next.block.criteria.hints(&body[command.span.end..]);
            next.hash_line(&tokens);
            current = Some(next);
        } else if command.text == "Import" {
            if let Some(previous) = current.take() {
                blocks.push(previous.finish());
            }
            imports.push(line);
        } else {
            let block = current.as_mut().ok_or(FilterFault::Structure { line })?;
            block.hash_line(&tokens);
            block.block.continues |= command.text == "Continue";
            block.observe_condition(command.text, &tokens[1..], start);
            block.block.insertion = Insertion {
                offset,
                indent: &body[..command.span.start],
                newline,
            };
            if is_alert(command.text) {
                block.block.alert = Some(if block.block.alert.is_some() {
                    Err(FilterFault::Unsupported {
                        line: block.block.line,
                        reason: UnsupportedSound::MultipleDirectives,
                    })
                } else {
                    parse_alert(&tokens, body, start, line)
                });
            }
        }
    }

    if let Some(last) = current {
        blocks.push(last.finish());
    }
    if blocks.is_empty() {
        return Err(FilterFault::NoBlocks);
    }

    let mut counts = BTreeMap::<_, usize>::new();
    for block in &blocks {
        *counts.entry(block.id.clone()).or_default() += 1;
    }
    for block in &mut blocks {
        block.ambiguous = counts[&block.id] > 1;
    }

    Ok(FilterDocument {
        checksum: digest(input),
        source: text,
        newline: preferred_newline.unwrap_or("\n"),
        blocks,
        imports,
    })
}

fn parse_selector<'input>(
    kind: SelectorKind,
    args: &[Token<'input>],
    offset: usize,
) -> Option<Selector<'input>> {
    let operator = args.first()?.text;
    let exact = operator == "==";
    let args = match operator {
        "==" | "=" => &args[1..],
        _ => args,
    };
    let span = offset + args.first()?.span.start..offset + args.last()?.span.end;
    let mut values = Vec::with_capacity(args.len());
    for token in args {
        let raw = token.text;
        let name = match raw.strip_prefix('"') {
            Some(quoted) => quoted.strip_suffix('"')?,
            None if raw.starts_with(['=', '!', '<', '>']) => return None,
            None => raw,
        };
        if name.is_empty()
            || (exact && name.trim() != name)
            || name.len() > 128
            || name.contains(['"', '\\'])
            || name.contains("://")
            || name.chars().any(|c| {
                c.is_control() || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            })
        {
            return None;
        }
        values.push(SelectorValue { raw, name });
    }
    Some(Selector::new(kind, exact, span, values))
}

fn explicit_color(args: &[Token<'_>]) -> Option<[u8; 4]> {
    if !(3..=4).contains(&args.len()) {
        return None;
    }
    let mut rgba = [255; 4];
    for (channel, arg) in rgba.iter_mut().zip(args) {
        *channel = arg.text.parse().ok()?;
    }
    Some(rgba)
}

fn is_action(command: &str) -> bool {
    is_alert(command)
        || matches!(
            command,
            "SetBorderColor"
                | "SetTextColor"
                | "SetBackgroundColor"
                | "SetFontSize"
                | "MinimapIcon"
                | "PlayEffect"
                | "EnableDropSound"
                | "DisableDropSound"
                | "EnableDropSoundIfAlertSound"
                | "DisableDropSoundIfAlertSound"
        )
}

fn lex<'input>(line: &'input str, out: &mut Vec<Token<'input>>) -> Result<(), ()> {
    out.clear();
    let bytes = line.as_bytes();
    if bytes
        .iter()
        .any(|byte| matches!(byte, 0..=8 | 10..=31 | 127))
    {
        return Err(());
    }
    let mut cursor = 0;
    while cursor < bytes.len() {
        match bytes[cursor] {
            b' ' | b'\t' => cursor += 1,
            b'#' => break,
            _ => {
                let start = cursor;
                let mut quoted = false;
                while let Some(&byte) = bytes.get(cursor) {
                    match byte {
                        b'"' => quoted = !quoted,
                        b' ' | b'\t' | b'#' if !quoted => break,
                        _ => {}
                    }
                    cursor += 1;
                }
                if quoted {
                    return Err(());
                }
                out.push(Token {
                    text: &line[start..cursor],
                    span: start..cursor,
                });
            }
        }
    }
    Ok(())
}

fn is_alert(command: &str) -> bool {
    ["PlayAlertSound", "CustomAlertSound"]
        .into_iter()
        .any(|prefix| {
            command
                .get(..prefix.len())
                .is_some_and(|text| text.eq_ignore_ascii_case(prefix))
        })
}

fn parse_alert<'input>(
    tokens: &[Token<'input>],
    body: &'input str,
    offset: usize,
    line: usize,
) -> Result<Alert<'input>, FilterFault> {
    let Some(command) = tokens.first() else {
        return Err(FilterFault::Alert { line });
    };
    let builtin = match command.text {
        "PlayAlertSound" | "PlayAlertSoundPositional" => true,
        "CustomAlertSound" | "CustomAlertSoundOptional" => false,
        _ => {
            return Err(FilterFault::Unsupported {
                line,
                reason: UnsupportedSound::Directive,
            });
        }
    };
    let Some(value) = tokens.get(1) else {
        return Err(FilterFault::Alert { line });
    };
    let volume = tokens.get(2);
    if tokens.len() > 3
        || volume.is_some_and(|token| {
            !token.text.bytes().all(|byte| byte.is_ascii_digit())
                || !token.text.parse::<u16>().is_ok_and(|amount| amount <= 300)
        })
    {
        return Err(FilterFault::Alert { line });
    }

    let original = if builtin {
        if !valid_builtin(value.text) {
            return Err(FilterFault::Alert { line });
        }
        None
    } else {
        let path = value
            .text
            .strip_prefix('"')
            .and_then(|text| text.strip_suffix('"'))
            .filter(|text| !text.is_empty() && !text.contains('"'))
            .ok_or(FilterFault::Alert { line })?;
        if path.contains(';') {
            return Err(FilterFault::Unsupported {
                line,
                reason: UnsupportedSound::RandomizedFiles,
            });
        }
        (path != "None").then_some(path)
    };

    Ok(Alert {
        span: offset + command.span.start..offset + value.span.end,
        gap: &body[command.span.end..value.span.start],
        original,
        materialize_builtin_default: builtin && value.text != "None" && volume.is_none(),
        builtin: builtin && value.text != "None",
    })
}

fn valid_builtin(name: &str) -> bool {
    if name.as_bytes().first().is_some_and(u8::is_ascii_digit) {
        name.bytes().all(|byte| byte.is_ascii_digit())
            && name.parse::<u8>().is_ok_and(|id| (1..=16).contains(&id))
    } else {
        name.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    }
}
