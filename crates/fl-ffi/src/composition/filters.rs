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
    if p.get("coverage").is_some_and(|v| !v.is_boolean())
        || p.get("includeAppearance")
            .is_some_and(|v| !v.is_boolean() || p["coverage"] != true)
        || (p.get("coverageOffset").is_some() && p["coverage"] != true)
    {
        return Err(Fault::Invalid);
    }
    if p["coverage"] == true {
        let offset = if p.get("coverageOffset").is_some() {
            usize::try_from(number(p, "coverageOffset")?).map_err(|_| Fault::Invalid)?
        } else {
            0
        };
        let (mut rows, mut next) = document.coverage(query, kind, offset);
        // Keep the inspection response below the host's inline payload limit, including imports.
        let mut bytes = 0;
        for (i, row) in rows.iter_mut().enumerate() {
            if p["includeAppearance"] != true {
                row.appearance = None;
            }
            let mut size = serde_json::to_vec(row).map_err(|_| Fault::Invalid)?.len();
            if size > 36_000 {
                row.reason = "limit".into();
                row.members.clear();
                size = serde_json::to_vec(row).map_err(|_| Fault::Invalid)?.len();
            }
            if bytes + size > 36_000 {
                next = Some(offset + i);
                rows.truncate(i);
                break;
            }
            bytes += size;
        }
        let imports = document.import_lines();
        let mut page = json!({"blocks":[], "coverage":rows,"importLines":&imports[..imports.len().min(PAGE)],
            "importsTruncated":imports.len()>PAGE,
            "sourceSha256":digest(input).iter().map(|b|format!("{b:02X}")).collect::<String>()});
        if let Some(next) = next {
            page["nextCoverageOffset"] = json!(next);
        }
        return Ok(page);
    }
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
    if p["recovery"] == true
        && (filter["regeneration"] != "automatic"
            || bindings.is_empty()
            || p["revision"] != config["revision"]
            || (!template && !original.ends_with(b"\n")))
    {
        return Err(Fault::Invalid);
    }
    let document = inspect_filter(original).map_err(|_| Fault::Invalid)?;
    if p["recovery"] == true && !document.recovery_safe(&bindings) {
        return Err(Fault::Invalid);
    }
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
    fn recovery_requires_permission_complete_input_and_all_unambiguous_bindings() {
        let strict = b"Show\n  BaseType == \"Divine Orb\"\nShow\n  BaseType == \"Chaos Orb\"\n";
        let document = inspect_filter(strict).unwrap();
        let mut settings = config();
        let rules = &mut settings["filters"]["poe1"];
        rules["generatedName"] = json!("Owned.filter");
        rules["bindings"] = json!([
            {"blockId":document.blocks()[0].id(), "eventName":"gold"},
            {"blockId":document.blocks()[1].id(), "eventName":"green"}
        ]);
        let request = json!({"game":"poe1","revision":3,"originalFilename":"Strict.filter",
            "recovery":true,"soundDirectory":r"C:\FilterLight\Owned Audio"});
        assert!(plan(&settings, &request, Some(strict.to_vec())).is_err());
        settings["filters"]["poe1"]["regeneration"] = json!("automatic");
        let mut moved = b"# new tier order\n".to_vec();
        moved.extend_from_slice(strict);
        assert!(plan(&settings, &request, Some(moved)).is_ok());
        let partial = strict[..strict.len() - 1].to_vec();
        assert!(plan(&settings, &request, Some(partial)).is_err());
        // The original Show hashes survive but the first Hide now consumes the event.
        let mut shadowed = b"Hide\n  BaseType == \"Chaos Orb\"\n".to_vec();
        shadowed.extend_from_slice(strict);
        assert!(plan(&settings, &request, Some(shadowed)).is_err());
        let ambiguous = strict.repeat(2);
        assert!(plan(&settings, &request, Some(ambiguous)).is_err());
        let tighter = b"Show\n  BaseType == \"Divine Orb\"\nHide\n  BaseType == \"Chaos Orb\"\n";
        assert!(plan(&settings, &request, Some(tighter.to_vec())).is_err());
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
    fn coverage_pages_fit_the_wire_and_preserve_the_snapshot_digest() {
        let mut source = String::new();
        for size in 1..=80 {
            writeln!(
                source,
                "Show\n BaseType == Orb Other Neighbor Sibling\n StackSize = {size}"
            )
            .unwrap();
        }
        let mut request =
            json!({"game":"poe1","revision":3,"originalFilename":"Loot.filter","coverage":true});
        let validator = fl_contracts::ContractValidator::new().unwrap();
        let mut rows = 0;
        let mut checksum = None;
        loop {
            let result = inspect(&config(), &request, Some(source.clone().into_bytes())).unwrap();
            validator
                .validate(
                    "https://filterlight.local/schemas/rpc/filter-inspection.schema.json",
                    &result,
                )
                .unwrap();
            assert!(serde_json::to_vec(&result).unwrap().len() < 40960);
            assert_eq!(
                checksum.get_or_insert(result["sourceSha256"].clone()),
                &result["sourceSha256"]
            );
            rows += result["coverage"].as_array().unwrap().len();
            let Some(next) = result.get("nextCoverageOffset") else {
                break;
            };
            assert_eq!(*next, rows);
            request["coverageOffset"] = next.clone();
        }
        assert_eq!(rows, 80);
    }

    #[test]
    fn explicit_appearance_is_opt_in_and_does_not_change_the_source_identity() {
        let src=b"Show\n BaseType \"Chaos Orb\"\n SetTextColor 256 0 0\n SetBackgroundColor 255 255 255\n SetBorderColor 255 0 0 128\n";
        let mut req =
            json!({"game":"poe1","revision":3,"originalFilename":"Loot.filter","coverage":true});
        let before = inspect(&config(), &req, Some(src.to_vec())).unwrap();
        assert!(before["coverage"][0].get("appearance").is_none());
        req["includeAppearance"] = json!(true);
        let after = inspect(&config(), &req, Some(src.to_vec())).unwrap();
        assert_eq!(before["sourceSha256"], after["sourceSha256"]);
        assert_eq!(after["coverage"][0]["appearance"], "-/#FFFFFFFF/#FF000080");
        assert_eq!(
            before["coverage"][0]["blockId"],
            after["coverage"][0]["blockId"]
        );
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
            ("coverage", json!("yes")),
            ("coverageOffset", json!(1)),
            ("includeAppearance", json!(true)),
            ("includeAppearance", json!("yes")),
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
