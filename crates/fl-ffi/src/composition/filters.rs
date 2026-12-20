use fl_engine::filters::*;
use fl_rpc::bootstrap::{Fault, Result, encode, text};
use serde_json::{Value, json};

pub(super) fn inspect(config: &Value, p: &Value, local: Option<Vec<u8>>) -> Result<Value> {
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
    let blocks=document.blocks().iter().map(|b|json!({
        "blockId":b.id(),"line":b.line(),"kind":format!("{:?}",b.kind()),"bindable":b.binding_fault().is_none()
    })).collect::<Vec<_>>();
    Ok(json!({"blocks":blocks,"importLines":document.import_lines()}))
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
