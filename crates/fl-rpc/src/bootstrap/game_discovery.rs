use crate::RpcFault;
use fl_contracts::generated::Game;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

const MAX_INSTALLS: usize = 4;
const MAX_FILTER_FACTS: usize = 48;
const MAX_FILTER_OPTIONS: usize = 8;
const MAX_DIRECTORY: usize = 512;
const MAX_FILENAME: usize = 128;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Facts {
    games: Vec<GameFacts>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct GameFacts {
    game: Game,
    install_paths: Vec<String>,
    my_games_path: Option<String>,
    filters: Vec<FilterFact>,
    filters_complete: bool,
    selection: Selection,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct FilterFact {
    file_name: String,
    generated: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Selection {
    item_filter: Option<String>,
    // Load history is valid host evidence but does not choose the current filter.
    #[serde(rename = "itemFilterLoadedSuccessfully")]
    _loaded: Option<String>,
}

pub fn project(facts: &Value, document: &Value) -> Result<Value, RpcFault> {
    let Facts { games } = Facts::deserialize(facts).map_err(|_| RpcFault::Internal)?;
    if games.len() > 2
        || matches!(games.as_slice(), [first, second] if game_name(&first.game) == game_name(&second.game))
        || games.iter().any(|game| {
            game.install_paths.len() > MAX_INSTALLS || game.filters.len() > MAX_FILTER_FACTS
        })
    {
        return Err(RpcFault::Internal);
    }
    let games: Vec<_> = games
        .iter()
        .filter_map(|facts| project_game(facts, &games, document))
        .collect();
    Ok(json!({"games": games}))
}

fn project_game(facts: &GameFacts, games: &[GameFacts], document: &Value) -> Option<Value> {
    let game = game_name(&facts.game);
    let others = games.iter().filter(|other| game_name(&other.game) != game);
    // Verified platform paths may be repeated by multiple launcher sources.
    let mut installs = BTreeMap::new();
    let mut shared_install = false;
    for path in facts.install_paths.iter().filter(|path| directory(path)) {
        let key = path_key(path);
        if others.clone().any(|other| {
            other
                .install_paths
                .iter()
                .any(|path| directory(path) && path_key(path) == key)
        }) {
            shared_install = true;
        } else {
            installs.entry(key).or_insert(path.as_str());
        }
    }
    let install_paths: Vec<_> = installs.into_values().collect();
    let (install_status, install_path) = match install_paths.as_slice() {
        [] if !shared_install => ("missing", None),
        [path] if !shared_install => ("found", Some(*path)),
        _ => ("ambiguous", None),
    };
    let folder = facts
        .my_games_path
        .as_deref()
        .filter(|path| directory(path))
        .filter(|folder| {
            !others.clone().any(|other| {
                other
                    .my_games_path
                    .as_deref()
                    .is_some_and(|path| directory(path) && path_key(path) == path_key(folder))
            })
        });
    let generated = document["filters"][game]["generatedName"]
        .as_str()
        .map(|name| {
            let mut key = name.to_lowercase();
            if !key.ends_with(".filter") {
                key.push_str(".filter");
            }
            key
        });
    let is_generated =
        |name: &str| name == "filterlight.filter" || generated.as_deref() == Some(name);
    let mut candidates: BTreeMap<String, Vec<&FilterFact>> = BTreeMap::new();
    for filter in facts
        .filters
        .iter()
        .filter(|filter| filter_name(&filter.file_name))
    {
        candidates
            .entry(filter.file_name.to_lowercase())
            .or_default()
            .push(filter);
    }
    let join = |folder: &str, name: &str| format!("{}\\{name}", folder.trim_end_matches('\\'));
    let filter_paths: Vec<_> = folder
        .into_iter()
        .flat_map(|folder| {
            candidates
                .iter()
                .filter_map(|(name, rows)| match rows.as_slice() {
                    [filter] if !filter.generated && !is_generated(name) => {
                        Some(join(folder, &filter.file_name))
                    }
                    _ => None,
                })
        })
        .take(MAX_FILTER_OPTIONS)
        .collect();

    let (selection, filter_path) = match facts.selection.item_filter.as_deref() {
        Some(value) if online(value) => ("online", None),
        Some(value) if filter_name(value) => {
            let key = value.to_lowercase();
            match candidates.get(&key).map(Vec::as_slice) {
                _ if is_generated(&key) => ("generated", None),
                Some([file]) if file.generated => ("generated", None),
                Some([file]) if file.file_name == value && folder.is_some() => {
                    ("local", folder.map(|folder| join(folder, &file.file_name)))
                }
                Some(rows) if rows.len() > 1 => ("ambiguous", None),
                None if facts.filters_complete && folder.is_some() => ("missing", None),
                _ => ("unknown", None),
            }
        }
        _ => ("unknown", None),
    };
    if install_status == "missing" && folder.is_none() && selection == "unknown" {
        return None;
    }
    Some(
        json!({"game":game,"installPath":install_path,"installPaths":install_paths,
        "installStatus":install_status,"myGamesPath":folder,"filterPath":filter_path,
        "filterPaths":filter_paths,"filterSelection":selection}),
    )
}

fn game_name(game: &Game) -> &'static str {
    match game {
        Game::Poe1 => "poe1",
        Game::Poe2 => "poe2",
    }
}

fn path_key(path: &str) -> String {
    path.trim_end_matches('\\').to_lowercase()
}

fn directory(path: &str) -> bool {
    path.encode_utf16().count() <= MAX_DIRECTORY
        && matches!(path.as_bytes(), [drive, b':', b'\\', ..] if drive.is_ascii_alphabetic())
        && (path.len() == 3 || path[3..].split('\\').all(component))
}

fn component(name: &str) -> bool {
    if name.is_empty()
        || name.ends_with(['.', ' '])
        || name.chars().any(|c| {
            c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
        })
    {
        return false;
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    !matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) && !stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|digit| {
            matches!(
                digit,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
}

fn filter_name(name: &str) -> bool {
    name.encode_utf16().count() <= MAX_FILENAME
        && component(name)
        && name.rsplit_once('.').is_some_and(|(stem, ext)| {
            !stem.is_empty()
                && stem.trim() == stem
                && !stem.ends_with('.')
                && ext.eq_ignore_ascii_case("filter")
        })
}

fn online(value: &str) -> bool {
    value
        .split_once(['/', '\\'])
        .is_some_and(|(directory, name)| {
            directory.eq_ignore_ascii_case("OnlineFilters") && filter_name(name)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    const FOLDER: &str = r"C:\Documents\My Games\Path of Exile";

    fn facts(current: Option<&str>, complete: bool) -> Value {
        json!({"game":"poe1","installPaths":[r"C:\Games\Path of Exile"],"myGamesPath":FOLDER,
            "filters":[
                {"fileName":"Current.filter","generated":false},
                {"fileName":"Old.filter","generated":false},
                {"fileName":"FilterLight.filter","generated":false},
                {"fileName":"Saved Copy.filter","generated":false},
                {"fileName":"Old Generated.filter","generated":true},
                {"fileName":r"..\Other.filter","generated":false},
                {"fileName":"CON.filter","generated":false}
            ], "filtersComplete":complete,
            "selection":{"itemFilter":current,"itemFilterLoadedSuccessfully":"Old.filter"}})
    }

    fn saved() -> Value {
        json!({"filters":{"poe1":{"generatedName":"Saved Copy"}}})
    }

    #[test]
    fn matches_saved_selection_and_excludes_all_known_owned_copies() {
        let result = project(
            &json!({"games":[facts(Some("Current.filter"), true)]}),
            &saved(),
        )
        .unwrap();
        let game = &result["games"][0];
        assert_eq!(game["installStatus"], "found");
        assert_eq!(game["filterSelection"], "local");
        assert_eq!(game["filterPath"], format!(r"{FOLDER}\Current.filter"));
        assert_eq!(
            game["filterPaths"],
            json!([
                format!(r"{FOLDER}\Current.filter"),
                format!(r"{FOLDER}\Old.filter")
            ])
        );
        assert!(game.get("selection").is_none());
    }

    #[test]
    fn nonlocal_missing_and_unverified_selection_never_propose_a_default() {
        for (selection, complete, expected) in [
            (None, true, "unknown"),
            (Some("None"), true, "unknown"),
            (Some("current.filter"), true, "unknown"),
            (Some(r"C:\Somewhere\Current.filter"), true, "unknown"),
            (Some("OnlineFilters/Current.filter"), true, "online"),
            (Some("Missing.filter"), true, "missing"),
            (Some("Missing.filter"), false, "unknown"),
            (Some("FilterLight.filter"), true, "generated"),
            (Some("Saved Copy.filter"), true, "generated"),
            (Some("Old Generated.filter"), true, "generated"),
        ] {
            let result = project(&json!({"games":[facts(selection, complete)]}), &saved()).unwrap();
            let game = &result["games"][0];
            assert_eq!(game["filterSelection"], expected, "{selection:?}");
            assert!(game["filterPath"].is_null());
        }
    }

    #[test]
    fn conflicting_paths_never_become_automatic_or_unsafe_suggestions() {
        let mut first = facts(Some("Current.filter"), true);
        first["installPaths"] = json!([
            r"C:\Games\Shared",
            r"D:\Games\Other",
            r"C:\Games\..\Windows",
            r"\\server\games"
        ]);
        first["filters"]
            .as_array_mut()
            .unwrap()
            .push(json!({"fileName":"current.FILTER","generated":false}));
        let second = json!({"game":"poe2","installPaths":[r"c:\games\shared"],"myGamesPath":null,
            "filters":[],"filtersComplete":false,"selection":{}});
        let result = project(&json!({"games":[first, second]}), &saved()).unwrap();
        let first = &result["games"][0];
        assert_eq!(first["installStatus"], "ambiguous");
        assert_eq!(first["installPaths"], json!([r"D:\Games\Other"]));
        assert!(first["installPath"].is_null());
        assert_eq!(first["filterSelection"], "ambiguous");
        assert_eq!(
            first["filterPaths"],
            json!([format!(r"{FOLDER}\Old.filter")])
        );
        assert!(first["filterPath"].is_null());
        assert_eq!(result["games"][1]["installStatus"], "ambiguous");
        assert_eq!(result["games"][1]["installPaths"], json!([]));
    }

    #[test]
    fn caps_alternatives_without_losing_exact_selection() {
        let mut game = facts(Some("99.filter"), true);
        game["filters"] = Value::Array(
            (88..=99)
                .map(|name| json!({"fileName":format!("{name}.filter"),"generated":false}))
                .collect(),
        );
        let result = project(&json!({"games":[game]}), &saved()).unwrap();
        assert_eq!(
            result["games"][0]["filterPaths"].as_array().unwrap().len(),
            MAX_FILTER_OPTIONS
        );
        assert_eq!(
            result["games"][0]["filterPath"],
            format!(r"{FOLDER}\99.filter")
        );
    }
}
