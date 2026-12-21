use fl_engine::filters::*;
use fl_rpc::bootstrap::{Fault, Result, encode, number, text};
use serde_json::{Value, json};

pub(super) fn inspect(config: &Value, p: &Value, local: Option<Vec<u8>>) -> Result<Value> {
    const PAGE: usize = 128;
    let query = match p.get("query") {
        None => "",
        Some(query) => query
            .as_str()
            .filter(|value| value.chars().count() <= 128 && !value.chars().any(char::is_control))
            .ok_or(Fault::Invalid)?,
    };
    let kind = match p.get("kind") {
        None => None,
        Some(kind) => Some(match kind.as_str() {
            Some("item") => SelectorKind::Item,
            Some("class") => SelectorKind::Class,
            _ => return Err(Fault::Invalid),
        }),
    };
    let offset = if p.get("blockOffset").is_some() {
        usize::try_from(number(p, "blockOffset")?).map_err(|_| Fault::Invalid)?
    } else {
        0
    };
    let game = text(p, "game")?;
    let filter = &config["filters"][game];
    if p["revision"] != config["revision"] || filter.is_null() {
        return Err(Fault::Invalid);
    }
    let template = filter["source"]["kind"] == "template";
    if template == p["originalFilename"].is_string() {
        return Err(Fault::Invalid);
    }
    let input = if template {
        DEFAULT_FILTER_TEMPLATE
    } else {
        local.as_deref().ok_or(Fault::Invalid)?
    };
    let document = inspect_filter(input).map_err(|_| Fault::Invalid)?;
    let blocks=document.blocks().get(offset..).unwrap_or_default().iter().take(PAGE).map(|b|json!({
        "blockId":b.id(),"line":b.line(),"kind":format!("{:?}",b.kind()),"bindable":b.binding_fault().is_none()
    })).collect::<Vec<_>>();
    let next = offset + blocks.len();
    let imports = document.import_lines();
    let (suggestions, suggestions_truncated) = document.suggest(query, kind);
    let suggestions = suggestions.into_iter().map(|row| {
        let mut suggestion = json!({
            "blockId": row.block_id, "line": row.line, "kind": row.kind.as_str(),
            "value": row.value, "valueCount": row.value_count, "otherConditions": row.other_conditions,
            "ambiguous": row.ambiguous, "continues": row.continues,
            "match": if row.exact { "exact" } else { "contains" },
            "suggestedEvent": row.suggested_event
        });
        if let Some(id) = row.specific_block_id {
            suggestion["specificBlockId"] = json!(id);
        }
        suggestion
    }).collect::<Vec<_>>();
    let mut page = json!({
        "blocks": blocks, "importLines": &imports[..imports.len().min(PAGE)],
        "suggestions": suggestions, "suggestionsTruncated": suggestions_truncated,
        "importsTruncated": imports.len() > PAGE
    });
    if next < document.blocks().len() {
        page["nextBlockOffset"] = json!(next);
    }
    Ok(page)
}

pub(super) fn plan(config: &Value, p: &Value, local: Option<Vec<u8>>) -> Result<Value> {
    if p.get("revision").is_some_and(|r| *r != config["revision"]) {
        return Err(Fault::Invalid);
    }
    let game = text(p, "game")?;
    let filter = &config["filters"][game];
    let template = filter["source"]["kind"] == "template";
    let original = if template {
        DEFAULT_FILTER_TEMPLATE
    } else {
        local.as_deref().ok_or(Fault::Invalid)?
    };
    let filename = p["originalFilename"].as_str();
    if template == filename.is_some() {
        return Err(Fault::Invalid);
    }
    let destination = FilterDestination::new(filename, text(filter, "generatedName")?)
        .map_err(|_| Fault::Invalid)?;
    let mut sounds = SoundManifest::new(text(p, "soundDirectory")?).map_err(|_| Fault::Invalid)?;
    if let Some(settings) = config["sounds"][game].as_object() {
        for (name, item) in settings {
            let pref = match text(item, "mode")? {
                "original" => SoundPreference::Original,
                "default" => SoundPreference::Default,
                "custom" => {
                    let source = &item["custom"]["source"];
                    SoundPreference::Custom(if let Some(path) = source["localPath"].as_str() {
                        CustomSoundSource::LocalPath(path.to_owned())
                    } else {
                        CustomSoundSource::UploadedAssetId(
                            text(source, "uploadedAssetId")?.to_owned(),
                        )
                    })
                }
                _ => return Err(Fault::Invalid),
            };
            sounds
                .set_preference(name, pref)
                .map_err(|_| Fault::Invalid)?;
        }
    }
    let bindings: Vec<FilterBinding> =
        serde_json::from_value(filter["bindings"].clone()).map_err(|_| Fault::Invalid)?;
    let document = inspect_filter(original).map_err(|_| Fault::Invalid)?;
    let plan =
        plan_generation(&document, &bindings, &sounds, &destination).map_err(|_| Fault::Invalid)?;
    let mut prepared = Vec::new();
    for item in plan.sounds() {
        let (kind, value) = match &item.input {
            SoundInput::Original(s) => ("original", Some(s)),
            SoundInput::BundledDefault => ("default", None),
            SoundInput::Custom(CustomSoundSource::LocalPath(s)) => ("local", Some(s)),
            SoundInput::Custom(CustomSoundSource::UploadedAssetId(s)) => ("uploaded", Some(s)),
        };
        prepared.push(json!({"eventName":item.event_name,"ownedWavPath":item.owned_wav_path,"kind":kind,"value":value}));
    }
    let source = (!template).then(|| {
        plan.source_sha256()
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect::<String>()
    });
    Ok(
        json!({"filename":destination.filename(),"sourceSha256":source,"filter":encode(&plan.render(original).map_err(|_|Fault::Invalid)?),"sounds":prepared}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use fl_contracts::SchemaValidator;
    use std::fmt::Write as _;

    fn config() -> Value {
        json!({"revision":3,"filters":{"poe1":{"source":{"kind":"local"}}}})
    }

    #[test]
    fn inspection_searches_past_the_manual_page_and_keeps_wire_size_bounded() {
        let label = "A".repeat(115);
        let mut source = String::new();
        for index in 0..340 {
            writeln!(
                source,
                "Show\n  BaseType == \"{label} {index:03}\" \"{label} B{index:03}\"\nImport \"other.filter\""
            ).unwrap();
        }
        source.push_str("Show\n  Class Currency\n  BaseType == \"Late Label\" \"Other Label\"\n");
        let request = json!({"game":"poe1","revision":3,"originalFilename":"Loot.filter"});
        let result = inspect(&config(), &request, Some(source.clone().into_bytes())).unwrap();
        assert_eq!(result["blocks"].as_array().unwrap().len(), 128);
        assert_eq!(result["nextBlockOffset"], 128);
        assert_eq!(result["suggestions"].as_array().unwrap().len(), 40);
        assert_eq!(result["suggestionsTruncated"], true);
        assert_eq!(result["importsTruncated"], true);
        assert!(serde_json::to_vec(&result).unwrap().len() < 40960);
        fl_contracts::ContractValidator::new()
            .unwrap()
            .validate(
                "https://filterlight.local/schemas/rpc/filter-inspection.schema.json",
                &result,
            )
            .unwrap();

        let mut request = request;
        request["query"] = json!("Late Label");
        request["kind"] = json!("item");
        request["blockOffset"] = json!(256);
        let later = inspect(&config(), &request, Some(source.into_bytes())).unwrap();
        let row = &later["suggestions"][0];
        assert_eq!(later["suggestions"].as_array().unwrap().len(), 1);
        assert_eq!(later["suggestionsTruncated"], false);
        assert_eq!(row["value"], "Late Label");
        assert_eq!(row["suggestedEvent"], "late-label");
        assert!(
            row["specificBlockId"]
                .as_str()
                .unwrap()
                .starts_with("specific-v1-")
        );
        assert_eq!(later["blocks"].as_array().unwrap().len(), 85);
        assert!(later.get("nextBlockOffset").is_none());
    }

    #[test]
    fn inspection_rejects_malformed_search_fields() {
        for (key, value) in [
            ("query", json!(null)),
            ("query", json!("\n")),
            ("query", json!("x".repeat(129))),
            ("kind", json!("BaseType")),
            ("blockOffset", json!(-1)),
            ("blockOffset", json!(9007199254740992_u64)),
        ] {
            let mut request = json!({"game":"poe1","revision":3,"originalFilename":"Loot.filter"});
            request[key] = value;
            assert_eq!(
                inspect(&config(), &request, Some(b"Show".to_vec())),
                Err(Fault::Invalid)
            );
        }
    }
}
