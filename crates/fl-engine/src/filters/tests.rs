use super::*;

const POE1: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../tests/fixtures/filters/poe1.filter"
));
const POE1_GENERATED: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../tests/fixtures/filters/poe1.generated.filter"
));
const POE2: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../tests/fixtures/filters/poe2.filter"
));
const POE2_GENERATED: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../tests/fixtures/filters/poe2.generated.filter"
));

fn binding(block: &FilterBlock<'_>, event: &str) -> FilterBinding {
    FilterBinding {
        block_id: block.id().into(),
        event_name: event.into(),
    }
}

fn destination() -> FilterDestination {
    FilterDestination::new(Some("Loot.filter"), "Loot-FilterLight").unwrap()
}

fn manifest() -> SoundManifest {
    SoundManifest::new(r"C:\FilterLight\Owned Audio").unwrap()
}

#[test]
fn selected_block_only_changes_sound_directive() {
    let before = POE1.to_vec();
    let document = inspect_filter(POE1).unwrap();
    assert_eq!(
        document
            .blocks()
            .iter()
            .map(FilterBlock::kind)
            .collect::<Vec<_>>(),
        [BlockKind::Show, BlockKind::Hide, BlockKind::Show]
    );
    let first = binding(&document.blocks()[0], "divine");
    let last = binding(&document.blocks()[2], "unique");
    let unordered = plan_generation(
        &document,
        &[last.clone(), first.clone()],
        &manifest(),
        &destination(),
    )
    .unwrap();
    let ordered = plan_generation(&document, &[first, last], &manifest(), &destination()).unwrap();

    assert_eq!(unordered.render(POE1).unwrap(), POE1_GENERATED);
    assert_eq!(ordered.render(POE1).unwrap(), POE1_GENERATED);
    assert_eq!(POE1, before);
    assert_eq!(
        unordered.destination().filename(),
        "Loot-FilterLight.filter"
    );
    assert_eq!(ordered.edits().len(), 2);
    assert_eq!(&POE1[ordered.edits()[0].span()], b"PlayAlertSound\t6");
    assert_eq!(
        ordered.edits()[0].replacement(),
        r#"CustomAlertSound	"C:\FilterLight\Owned Audio\divine.wav""#.replace("\\t", "\t")
    );
}

#[test]
fn poe2_copy_preserves_import_continue_and_minimal_blocks() {
    let document = inspect_filter(POE2).unwrap();
    assert_eq!(document.import_lines(), &[2]);
    assert!(document.blocks()[0].continues());
    assert_eq!(document.blocks()[1].kind(), BlockKind::Minimal);
    let selections = [
        binding(&document.blocks()[0], "waystone"),
        binding(&document.blocks()[2], "divine"),
    ];
    let plan = plan_generation(&document, &selections, &manifest(), &destination()).unwrap();
    assert_eq!(plan.render(POE2).unwrap(), POE2_GENERATED);
    assert!(plan.edits()[1].span().is_empty());
}

#[test]
fn comments_and_line_endings_survive_generation() {
    let input = b"\xef\xbb\xbf# header\r\nShow # block\n\tRarity Rare\r\n\tPlayAlertSound 4 # comment\n\tSetFontSize 31";
    let expected = b"\xef\xbb\xbf# header\r\nShow # block\n\tRarity Rare\r\n\tCustomAlertSound \"C:\\FilterLight\\Owned Audio\\rare.wav\" 50 # comment\n\tSetFontSize 31";
    let document = inspect_filter(input).unwrap();
    let chosen = binding(&document.blocks()[0], "rare");
    let plan = plan_generation(&document, &[chosen], &manifest(), &destination()).unwrap();
    assert_eq!(plan.render(input).unwrap(), expected);

    let no_alert = b"# header\r\nShow\nClass \"Currency\"";
    let document = inspect_filter(no_alert).unwrap();
    let plan = plan_generation(
        &document,
        &[binding(&document.blocks()[0], "currency")],
        &manifest(),
        &destination(),
    )
    .unwrap();
    assert_eq!(plan.render(no_alert).unwrap(), b"# header\r\nShow\nClass \"Currency\"\r\nCustomAlertSound \"C:\\FilterLight\\Owned Audio\\currency.wav\"");
}

#[test]
fn original_custom_sound_is_referenced_for_import() {
    let document = inspect_filter(POE1).unwrap();
    assert_eq!(
        document.blocks()[2].original_sound(),
        Some("sounds/unique # one.wav")
    );
    let plan = plan_generation(
        &document,
        &[binding(&document.blocks()[2], "unique")],
        &manifest(),
        &destination(),
    )
    .unwrap();
    let preparation = &plan.sounds()[0];
    assert!(
        matches!(&preparation.input, SoundInput::Original(path) if path == "sounds/unique # one.wav")
    );
    assert_eq!(
        preparation.owned_wav_path,
        r"C:\FilterLight\Owned Audio\unique.wav"
    );
}

#[test]
fn builtin_sound_uses_default_mapping() {
    let source = b"Hide\r\n  Rarity Normal\r\n  PlayAlertSoundPositional ShDivine";
    let document = inspect_filter(source).unwrap();
    let plan = plan_generation(
        &document,
        &[binding(&document.blocks()[0], "drop")],
        &manifest(),
        &destination(),
    )
    .unwrap();
    assert!(matches!(plan.sounds()[0].input, SoundInput::BundledDefault));
    assert_eq!(plan.render(source).unwrap(), b"Hide\r\n  Rarity Normal\r\n  CustomAlertSound \"C:\\FilterLight\\Owned Audio\\drop.wav\" 50");
}

#[test]
fn stable_identity_ignores_formatting_comments_and_movement() {
    let first =
        inspect_filter(b"Show\n  BaseType \"A  B\" # original\n  PlayAlertSound 4 25\n").unwrap();
    let updated = b"Hide\n  Rarity Normal\n\nShow # moved\r\n\tBaseType\t\"A  B\"\r\n\tPlayAlertSound  4\t25\r\n";
    let second = inspect_filter(updated).unwrap();
    assert_eq!(first.blocks()[0].id(), second.blocks()[1].id());
    let plan = plan_generation(
        &second,
        &[binding(&first.blocks()[0], "bound")],
        &manifest(),
        &destination(),
    )
    .unwrap();
    assert_eq!(plan.edits().len(), 1);
    assert!(
        plan.render(updated)
            .unwrap()
            .ends_with(b"\tCustomAlertSound  \"C:\\FilterLight\\Owned Audio\\bound.wav\"\t25\r\n")
    );
}

#[test]
fn ambiguous_updated_block_requires_confirmation() {
    let original = inspect_filter(b"Show\n  BaseType \"Orb\"\n  PlayAlertSound 3 21\n").unwrap();
    let saved = binding(&original.blocks()[0], "orb");
    let duplicated = inspect_filter(b"Show\n  BaseType \"Orb\"\n  PlayAlertSound 3 21\nShow\n  BaseType \"Orb\"\n  PlayAlertSound 3 21\n").unwrap();
    assert_eq!(
        duplicated.blocks()[0].binding_fault(),
        Some(FilterFault::BindingAmbiguous)
    );
    assert_eq!(
        plan_generation(
            &duplicated,
            std::slice::from_ref(&saved),
            &manifest(),
            &destination()
        )
        .err(),
        Some(FilterFault::BindingAmbiguous)
    );

    let changed = inspect_filter(b"Show\n  BaseType \"New Orb\"\n  PlayAlertSound 3 21\n").unwrap();
    assert_eq!(
        plan_generation(&changed, &[saved], &manifest(), &destination()).err(),
        Some(FilterFault::SourceChanged)
    );
}

#[test]
fn reapplying_plan_to_changed_bytes_fails_even_if_binding_is_still_valid() {
    let original = b"Show\n  PlayAlertSound 2 38 # first note\n";
    let changed = b"Show\n  PlayAlertSound 2 38 # newer note\n";
    let document = inspect_filter(original).unwrap();
    let plan = plan_generation(
        &document,
        &[binding(&document.blocks()[0], "note")],
        &manifest(),
        &destination(),
    )
    .unwrap();
    assert_eq!(plan.render(changed), Err(FilterFault::SourceChanged));
    assert_eq!(
        inspect_filter(changed).unwrap().blocks()[0].id(),
        document.blocks()[0].id()
    );
}

#[test]
fn unsupported_sound_combinations_only_block_the_selected_block() {
    let source = b"Show\n  PlayAlertSound 1\n  CustomAlertSoundOptional \"one.wav\"\nHide\n  CustomAlertSound \"one.wav;two.wav\"\nShow\n  PlayAlertSoundFuture 2\nShow\n  CustomAlertSound \"approved.wav\" 450\nMinimal\n  Rarity Rare\n";
    let document = inspect_filter(source).unwrap();
    let faults = [
        FilterFault::Unsupported {
            line: 1,
            reason: UnsupportedSound::MultipleDirectives,
        },
        FilterFault::Unsupported {
            line: 5,
            reason: UnsupportedSound::RandomizedFiles,
        },
        FilterFault::Unsupported {
            line: 7,
            reason: UnsupportedSound::Directive,
        },
        FilterFault::Alert { line: 9 },
    ];
    for (block, fault) in document.blocks().iter().zip(faults) {
        assert_eq!(block.binding_fault(), Some(fault));
        assert_eq!(
            plan_generation(
                &document,
                &[binding(block, "event")],
                &manifest(),
                &destination()
            )
            .err(),
            Some(fault)
        );
    }
    let plan = plan_generation(
        &document,
        &[binding(&document.blocks()[4], "rare")],
        &manifest(),
        &destination(),
    )
    .unwrap();
    assert_eq!(&plan.render(source).unwrap()[..source.len()], source);
}

#[test]
fn output_cannot_equal_input() {
    assert_eq!(
        FilterDestination::new(Some("Ünicode.FILTER"), "ünicode").err(),
        Some(FilterFault::OutputCollision)
    );
    assert_eq!(
        FilterDestination::new(Some("Loot.filter"), "Loot.FILTER").err(),
        Some(FilterFault::OutputCollision)
    );
    for invalid in [
        "Loot.filter ",
        "..",
        "../loot",
        r"a\loot",
        "C:loot",
        "NUL.filter",
        "COM¹.filter",
    ] {
        assert_eq!(
            FilterDestination::new(None, invalid).err(),
            Some(FilterFault::FilterName)
        );
    }
}

#[test]
fn unsafe_sound_locations_and_names_are_rejected() {
    for invalid in [
        r"C:Owned",
        r"\\server\share",
        r"\\.\device",
        "C:/path/../escape",
        "C:/path;a",
        r#"C:\a"b"#,
    ] {
        assert_eq!(
            SoundManifest::new(invalid).err(),
            Some(FilterFault::SoundPath)
        );
    }
    let document = inspect_filter(b"Show\n").unwrap();
    for event in ["..", "x/escape", "COM1", "a.", "x:y", "percent%20"] {
        assert_eq!(
            plan_generation(
                &document,
                &[binding(&document.blocks()[0], event)],
                &manifest(),
                &destination()
            )
            .err(),
            Some(FilterFault::EventName)
        );
    }
    let unsafe_source = inspect_filter(
        br#"Show
    CustomAlertSound "\\server\share\sound.wav"
"#,
    )
    .unwrap();
    assert_eq!(
        plan_generation(
            &unsafe_source,
            &[binding(&unsafe_source.blocks()[0], "drop")],
            &manifest(),
            &destination()
        )
        .err(),
        Some(FilterFault::SoundPath)
    );
}

#[test]
fn repeated_event_needs_one_consistent_sound() {
    let input = b"Show\n  CustomAlertSound \"one.wav\"\nHide\n  CustomAlertSound \"two.wav\"\n";
    let document = inspect_filter(input).unwrap();
    let first = binding(&document.blocks()[0], "same");
    let second = binding(&document.blocks()[1], "same");
    assert_eq!(
        plan_generation(
            &document,
            &[first.clone(), first.clone()],
            &manifest(),
            &destination()
        )
        .err(),
        Some(FilterFault::BindingAmbiguous)
    );
    assert_eq!(
        plan_generation(
            &document,
            &[first.clone(), second.clone()],
            &manifest(),
            &destination()
        )
        .err(),
        Some(FilterFault::BindingAmbiguous)
    );

    let mut changed = manifest();
    changed
        .set_preference(
            "same",
            SoundPreference::Custom(CustomSoundSource::UploadedAssetId("upload-1".into())),
        )
        .unwrap();
    let plan = plan_generation(
        &document,
        &[first.clone(), second],
        &changed,
        &destination(),
    )
    .unwrap();
    assert_eq!(plan.sounds().len(), 1);
    assert_eq!(plan.edits().len(), 2);
    assert!(
        matches!(&plan.sounds()[0].input, SoundInput::Custom(CustomSoundSource::UploadedAssetId(id)) if id == "upload-1")
    );
    assert_eq!(
        plan_generation(
            &document,
            &[first, binding(&document.blocks()[1], "SAME")],
            &manifest(),
            &destination()
        )
        .err(),
        Some(FilterFault::EventName)
    );
}

#[test]
fn explicit_original_preference_requires_a_source_file() {
    let document = inspect_filter(b"Show\n  CustomAlertSound \"None\"\n").unwrap();
    let mut sounds = manifest();
    sounds
        .set_preference("drop", SoundPreference::Original)
        .unwrap();
    assert_eq!(
        plan_generation(
            &document,
            &[binding(&document.blocks()[0], "drop")],
            &sounds,
            &destination()
        )
        .err(),
        Some(FilterFault::OriginalUnavailable)
    );
}

#[test]
fn template_and_diagnostic_details_remain_usable() {
    let document = inspect_filter(DEFAULT_FILTER_TEMPLATE).unwrap();
    assert_eq!(document.blocks().len(), 3);
    assert!(
        document
            .blocks()
            .iter()
            .all(|block| block.kind() == BlockKind::Show)
    );
    assert_eq!(
        inspect_filter(b"\xffShow").err(),
        Some(FilterFault::Encoding)
    );
    assert_eq!(
        inspect_filter(b"# nothing\n").err(),
        Some(FilterFault::NoBlocks)
    );
    assert_eq!(
        inspect_filter(b"PlayAlertSound 1\n").err(),
        Some(FilterFault::Structure { line: 1 })
    );
    let (code, severity, details) = FilterFault::Unsupported {
        line: 23,
        reason: UnsupportedSound::MultipleDirectives,
    }
    .problem();
    assert_eq!((code, severity), FILTER_INVALID);
    assert!(
        matches!(details.get("reason"), Some(SafeParam::Text(reason)) if reason == "multiple_alerts")
    );
    assert_eq!(
        (
            FilterFault::SourceChanged.problem().0,
            FilterFault::SourceChanged.problem().1
        ),
        FILTER_SOURCE_CHANGED
    );
}
