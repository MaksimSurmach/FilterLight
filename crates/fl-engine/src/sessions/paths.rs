use fl_domain::ids::Game;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum ConfirmedPathError {
    #[error("expected an absolute executable image path")]
    InvalidPath,
    #[error("the same image path was assigned to multiple games")]
    AmbiguousPath,
}

/// Exact allowlist of owner-confirmed executable image paths.
#[derive(Default)]
pub struct ConfirmedExecutables {
    games: BTreeMap<String, Game>,
}

impl ConfirmedExecutables {
    pub fn new<'a>(
        paths: impl IntoIterator<Item = (Game, &'a str)>,
    ) -> Result<Self, ConfirmedPathError> {
        let mut games = BTreeMap::new();
        for (game, path) in paths {
            let path = normalize(path).ok_or(ConfirmedPathError::InvalidPath)?;
            if games
                .insert(path, game)
                .is_some_and(|previous| previous != game)
            {
                return Err(ConfirmedPathError::AmbiguousPath);
            }
        }
        Ok(Self { games })
    }

    pub(super) fn game(&self, path: &str) -> Option<Game> {
        self.games.get(path).copied()
    }
}

/// Compare Windows image paths without opening executables. Use invariant
/// single-character casing so expansion never aliases e.g. ß with SS.
pub(super) fn normalize(path: &str) -> Option<String> {
    let path = path.replace('/', "\\");
    let absolute = match path.strip_prefix("\\\\?\\") {
        Some(extended) => match extended.strip_prefix("UNC\\") {
            Some(unc) => format!("\\\\{unc}"),
            None => extended.to_owned(),
        },
        None => path,
    };
    let components = if let Some(network) = absolute.strip_prefix("\\\\") {
        // UNC must contain a server, share, and executable component.
        if network.split('\\').count() < 3 {
            return None;
        }
        network
    } else {
        let bytes = absolute.as_bytes();
        if bytes.len() < 4 || !bytes[0].is_ascii_alphabetic() || bytes[1..3] != *b":\\" {
            return None;
        }
        &absolute[3..]
    };

    // No lexical resolution across dot segments, Win32 devices, or streams.
    if components.split('\\').any(|name| {
        name.is_empty()
            || matches!(name, "." | "..")
            || name.ends_with(['.', ' '])
            || name.chars().any(|character| {
                character.is_control()
                    || matches!(character, '<' | '>' | ':' | '"' | '|' | '?' | '*')
            })
    }) {
        return None;
    }

    Some(
        absolute
            .chars()
            .map(|c| {
                let mut upper = c.to_uppercase();
                match (upper.next(), upper.next()) {
                    (Some(single), None) => single,
                    _ => c,
                }
            })
            .collect(),
    )
}
