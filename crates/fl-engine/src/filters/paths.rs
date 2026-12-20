use super::FilterFault;

fn is_separator(character: char) -> bool {
    matches!(character, '/' | '\\')
}

fn drive_path(path: &str) -> bool {
    matches!(path.as_bytes(), [letter, b':', b'/' | b'\\', ..] if letter.is_ascii_alphabetic())
}

pub(super) fn valid_filename(name: &str) -> bool {
    if name.is_empty()
        || name.encode_utf16().count() > 255
        || name.ends_with([' ', '.'])
        || name.chars().any(|character| {
            character.is_control()
                || matches!(
                    character,
                    '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'
                )
        })
    {
        return false;
    }

    let stem = name.split('.').next().unwrap_or(name).trim_end_matches(' ');
    let upper = stem.to_ascii_uppercase();
    !matches!(
        upper.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) && !upper
        .strip_prefix("COM")
        .or_else(|| upper.strip_prefix("LPT"))
        .is_some_and(|number| {
            matches!(
                number,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
}

pub(super) fn valid_identifier(name: &str) -> bool {
    name.as_bytes()
        .first()
        .is_some_and(u8::is_ascii_alphanumeric)
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

pub(super) fn valid_sound_reference(path: &str) -> bool {
    let local = if drive_path(path) {
        &path[3..]
    } else {
        path.strip_prefix(is_separator).unwrap_or(path)
    };
    let mut segments = local.split(is_separator).peekable();
    while let Some(segment) = segments.next() {
        if segment.contains(';')
            || !(valid_filename(segment)
                || (segments.peek().is_some() && matches!(segment, "." | "..")))
        {
            return false;
        }
    }
    true
}

pub(super) struct OwnedSoundRoot {
    path: String,
    separator: char,
}

impl OwnedSoundRoot {
    /// Validate the text of the host's confirmed, absolute owned directory.
    pub fn new(path: &str) -> Result<Self, FilterFault> {
        let (prefix_length, separator, path) = if drive_path(path) {
            (3, '\\', path.replace('/', "\\"))
        } else if path.starts_with('/') && !path.starts_with("//") && !path.contains('\\') {
            (1, '/', path.to_owned())
        } else {
            return Err(FilterFault::SoundPath);
        };
        let components = path[prefix_length..].trim_end_matches(separator);
        if !components.is_empty()
            && components
                .split(separator)
                .any(|component| !valid_filename(component) || component.contains(';'))
        {
            return Err(FilterFault::SoundPath);
        }
        Ok(Self {
            path: path.trim_end_matches(separator).to_owned(),
            separator,
        })
    }

    pub fn wav(&self, event: &str) -> String {
        format!("{}{}{event}.wav", self.path, self.separator)
    }
}
