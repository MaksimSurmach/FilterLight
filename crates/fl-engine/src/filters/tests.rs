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
fn suggests_declared_items_and_classes_with_whole_rule_context() {
    let input = br#"# BaseType ignored
Show
  Class Currency
  BaseType == "Divine Orb" "Mirror of Kalandra" # alternatives
  ItemLevel >= 68
  SetTextColor 255 255 0
Show
  BaseType = "Divine Orb"
  Continue
Show
  BaseType != "Divine Orb"
Show
  BaseType == "Divine Orb"
  CustomAlertSound "one.wav;two.wav"
Hide
  BaseType == "Divine Orb"
Minimal
  Class Currency
Show
  BaseType "Duplicated Orb"
Show
  BaseType "Duplicated Orb"
Show
  Class "Stackable Currency"
  SetTextColor 255 0 0
Import "external.filter"
"#;
    let document = inspect_filter(input).unwrap();
    let (items, truncated) = document.suggest("dIvInE OrB", Some(SelectorKind::Item));
    assert!(!truncated);
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].value, "Divine Orb");
    assert_eq!(items[0].value_count, 2);
    assert_eq!(items[0].suggested_event, "divine-orb");
    assert!(items[0].exact && items[0].other_conditions && items[0].ambiguous);
    assert!(items[0].specific_block_id.is_some());
    assert!(items[1].continues && items[1].ambiguous);
    assert!(!items[1].exact);
    assert!(items[1].specific_block_id.is_none());
    assert!(document.suggest("duplicated", None).0.is_empty());

    let (classes, _) = document.suggest("currency", Some(SelectorKind::Class));
    assert_eq!(
        classes.iter().map(|row| row.value).collect::<Vec<_>>(),
        ["Currency", "Stackable Currency"]
    );
    assert!(classes[0].other_conditions);
    assert!(!classes[1].other_conditions);
    assert_eq!(document.import_lines(), &[26]);
}

fn specific(
    document: &FilterDocument<'_>,
    kind: SelectorKind,
    label: &str,
    name: &str,
) -> FilterBinding {
    let (rows, _) = document.suggest(label, Some(kind));
    let selected = rows.iter().find(|row| row.value == label).unwrap();
    FilterBinding {
        block_id: selected.specific_block_id.clone().unwrap(),
        event_name: name.into(),
    }
}

#[test]
fn exact_item_binding_specializes_only_the_selected_literal() {
    let input = b"\xef\xbb\xbf# original\r\nShow # main rule\r\n\tBaseType == \"Divine Orb\" \"Mirror of Kalandra\" # list\r\n\tItemLevel >= 68\r\n\tSetTextColor 255 255 0\r\n\tPlayAlertSound 4 25 # alert\r\n\r\nHide\r\n";
    let document = inspect_filter(input).unwrap();
    let selected = specific(&document, SelectorKind::Item, "Divine Orb", "divine");
    let parent = document.blocks()[0].id().strip_prefix("block-v1-").unwrap();
    assert!(
        selected
            .block_id
            .starts_with(&format!("specific-v1-{parent}-item-"))
    );
    let plan = plan_generation(&document, &[selected], &manifest(), &destination()).unwrap();
    assert_eq!(
        plan.edits()[0].replacement(),
        "Show # main rule\r\n\tBaseType == \"Divine Orb\" # list\r\n\tItemLevel >= 68\r\n\tSetTextColor 255 255 0\r\n\tCustomAlertSound \"C:\\FilterLight\\Owned Audio\\divine.wav\" 25 # alert\r\n"
    );
    let output = plan.render(input).unwrap();
    let offset = plan.edits()[0].span().start;
    assert_eq!(&output[..offset], &input[..offset]);
    assert!(output.ends_with(&input[offset..]));
    assert_eq!(inspect_filter(&output).unwrap().blocks().len(), 3);
}

#[test]
fn exact_class_bindings_add_disjoint_copies_before_the_source_rule() {
    let input = b"Show\n  Rarity Rare\n  Class == Currency \"Stackable Currency\"\n  MinimapIcon 0 Red Star";
    let document = inspect_filter(input).unwrap();
    let first = specific(&document, SelectorKind::Class, "Currency", "currency");
    let second = specific(
        &document,
        SelectorKind::Class,
        "Stackable Currency",
        "stackable",
    );
    let plan = plan_generation(&document, &[second, first], &manifest(), &destination()).unwrap();
    assert_eq!(plan.edits().len(), 2);
    assert!(
        plan.edits()[0]
            .replacement()
            .contains("Class == Currency\n")
    );
    assert!(
        plan.edits()[1]
            .replacement()
            .contains("Class == \"Stackable Currency\"\n")
    );
    for edit in plan.edits() {
        assert!(edit.replacement().contains("MinimapIcon 0 Red Star\n"));
        assert!(edit.replacement().ends_with(".wav\"\n"));
    }
    assert!(plan.render(input).unwrap().ends_with(input));
}

#[test]
fn specific_binding_ids_survive_formatting_and_fail_closed_when_rules_change() {
    let original = inspect_filter(b"Show\n  Class == Currency \"Stackable Currency\"\n  BaseType == Orb Shard\n  Rarity Rare\n").unwrap();
    let item = specific(&original, SelectorKind::Item, "Orb", "orb");
    let class = specific(&original, SelectorKind::Class, "Currency", "currency");
    let moved = inspect_filter(b"Hide\n\nShow # moved\r\n\tClass == Currency   \"Stackable Currency\"\r\n\tBaseType\t== Orb Shard\r\n\tRarity Rare\r\n").unwrap();
    assert_eq!(
        specific(&moved, SelectorKind::Item, "Orb", "orb").block_id,
        item.block_id
    );
    let reordered = inspect_filter(b"Show\n  Rarity Rare\n  Class == Currency \"Stackable Currency\"\n  BaseType == Orb Shard\n").unwrap();
    let continued = inspect_filter(b"Show\n  Class == Currency \"Stackable Currency\"\n  BaseType == Orb Shard\n  Rarity Rare\n  Continue\n").unwrap();
    assert!(
        continued.suggest("Orb", Some(SelectorKind::Item)).0[0]
            .specific_block_id
            .is_none()
    );
    for changed in [reordered, continued] {
        assert_eq!(
            plan_generation(
                &changed,
                std::slice::from_ref(&item),
                &manifest(),
                &destination()
            )
            .err(),
            Some(FilterFault::SourceChanged)
        );
    }
    assert_eq!(
        plan_generation(
            &original,
            &[item.clone(), class],
            &manifest(),
            &destination()
        )
        .err(),
        Some(FilterFault::BindingAmbiguous)
    );
    let duplicates = b"Show\n  BaseType == Orb orb Shard\n";
    let duplicates = inspect_filter(duplicates).unwrap();
    assert!(
        duplicates.suggest("Orb", Some(SelectorKind::Item)).0[0]
            .specific_block_id
            .is_none()
    );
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
#[test]
fn coverage_splits_stacks_and_keeps_neighbors_and_source_styling() {
    let source = b"\xef\xbb\xbfShow\r\n  SetFontSize 35\r\n  Continue\r\nShow # $type->currency $tier->b\r\n  BaseType == \"Chaos Orb\" \"Divine Orb\"\r\n  StackSize >= 6\r\n  SetFontSize 45\r\n  CustomAlertSound \"first.wav\" 270\r\nShow\r\n  StackSize >= 3\r\n  BaseType == \"Chaos Orb\"\r\n  PlayAlertSound 4 300\r\nHide\r\n  BaseType == \"Chaos Orb\"\r\nShow\r\n  BaseType == \"Tainted Chaos Orb\"\r\n";
    let doc = inspect_filter(source).unwrap();
    let (rows, next) = doc.coverage("Chaos Orb", Some(SelectorKind::Item), 0);
    assert_eq!(next, None);
    assert_eq!(rows.len(), 3);
    for (row, expected) in rows.iter().zip(["×6+", "×3–5", "×1–2"]) {
        assert_eq!(row.members.len(), 1);
        assert_eq!(row.members[0].range, expected);
        assert_eq!(row.members[0].reason, "");
    }
    assert_eq!(rows[0].earlier, [1]);
    assert_eq!(rows[1].earlier, [1, 4]);
    assert_eq!(rows[2].reason, "hidden");
    assert_eq!(rows[0].audio, "custom");
    assert_eq!(rows[1].audio, "builtin");
    let group = binding(&doc.blocks()[1], "currency");
    let special = FilterBinding {
        block_id: rows[0].members[0].block_id.clone(),
        event_name: "six".into(),
    };
    let forward = plan_generation(
        &doc,
        &[group.clone(), special.clone()],
        &manifest(),
        &destination(),
    )
    .unwrap();
    let reverse = plan_generation(&doc, &[special, group], &manifest(), &destination()).unwrap();
    let generated = forward.render(source).unwrap();
    assert_eq!(generated, reverse.render(source).unwrap());
    assert_eq!(forward.sounds().len(), 2);
    assert!(
        forward
            .sounds()
            .iter()
            .all(|asset| asset.input == SoundInput::Original("first.wav".into()))
    );
    let text = std::str::from_utf8(&generated).unwrap();
    assert!(text.contains("BaseType == \"Chaos Orb\"\r\n  StackSize >= 6\r\n  SetFontSize 45\r\n  CustomAlertSound \"C:\\FilterLight\\Owned Audio\\six.wav\" 270\r\nShow"));
    assert!(text.contains("BaseType == \"Chaos Orb\" \"Divine Orb\"\r\n  StackSize >= 6\r\n  SetFontSize 45\r\n  CustomAlertSound \"C:\\FilterLight\\Owned Audio\\currency.wav\" 270"));
    assert!(text.ends_with(
        "Hide\r\n  BaseType == \"Chaos Orb\"\r\nShow\r\n  BaseType == \"Tainted Chaos Orb\"\r\n"
    ));
}

#[test]
fn automatic_recovery_checks_only_the_selected_scope_of_a_group() {
    let source =
        b"Hide\n  BaseType == \"Chaos Orb\"\nShow\n  BaseType == \"Chaos Orb\" \"Divine Orb\"\n";
    let doc = inspect_filter(source).unwrap();
    let group = binding(&doc.blocks()[1], "currency");
    let divine = specific(&doc, SelectorKind::Item, "Divine Orb", "gold");
    assert!(!doc.recovery_safe(&[group]));
    assert!(doc.recovery_safe(&[divine]));
}

#[test]
fn coverage_keeps_area_and_class_intersections_distinct() {
    let doc=inspect_filter(b"Show\n Class == Currency\n BaseType == Orb\n AreaLevel <= 64\nHide\n Class == Incubators Currency\n BaseType == Orb\nShow\n Class == Currency\n BaseType == Orb").unwrap();
    let (rows, _) = doc.coverage("Orb", Some(SelectorKind::Item), 0);
    assert_eq!(rows[0].members[0].range, "×1+ · Area 1–64");
    assert_eq!(
        rows[1].members[0].range,
        "Incubators ×1+ / Currency ×1+ · Area 65+"
    );
    assert_eq!(rows[1].reason, "hidden");
    assert_eq!(rows[2].members[0].reason, "shadowed");
}

#[test]
fn coverage_is_conservative_about_unsupported_rules_and_imports() {
    for (earlier, reason) in [
        ("Hide\n BaseType == Orb", "shadowed"),
        ("Minimal\n BaseType == Orb", "uncertain"),
        (
            "Show\n BaseType == Orb\n Continue\n PlayAlertSound 1",
            "continue",
        ),
        ("Show\n BaseType \"Or\"", "uncertain"),
        ("Show\n BaseType == Orb\n FutureCondition On", "uncertain"),
        (
            "Show\n BaseType == Orb\n BaseType == Orb Other",
            "uncertain",
        ),
    ] {
        let input = format!("{earlier}\nShow\n BaseType == Orb Neighbor");
        let doc = inspect_filter(input.as_bytes()).unwrap();
        let (rows, _) = doc.coverage("Orb", Some(SelectorKind::Item), 0);
        assert_eq!(rows.last().unwrap().members[0].reason, reason, "{earlier}");
    }
    let doc=inspect_filter(b"Show\n BaseType == Orb\nShow\n BaseType == Orb\nImport \"other.filter\"\nShow\n BaseType == Neighbor").unwrap();
    let (rows, _) = doc.coverage("", None, 0);
    assert_eq!(rows[0].reason, "duplicate");
    assert_eq!(rows[1].reason, "duplicate");
    assert_eq!(rows[2].reason, "import");
}

#[test]
fn tiers_follow_author_categories_but_visibility_depends_on_predicates() {
    let doc = inspect_filter(
        br#"Show # $type->currency $tier->b
      Rarity Normal Magic Rare
      BaseType == Ring
    Hide
      BaseType == Orb
      BaseType == Orb
    Show # $type->uniques $tier->b
      Rarity Unique
      BaseType == Ring Belt
    Show # $type->uniques $tier->b2
      Rarity Unique
      BaseType == Jewel"#,
    )
    .unwrap();
    let (rows, _) = doc.coverage("uniques/b", None, 0);
    assert_eq!(rows.len(), 1);
    assert!(rows[0].unique);
    assert_eq!(rows[0].member_count, 2);
    assert!(
        rows[0]
            .members
            .iter()
            .all(|member| member.reason.is_empty())
    );
    assert_eq!(doc.coverage("unique", None, 0).0.len(), 2);
}

#[test]
fn coverage_pages_ignore_legacy_search_limits_and_stop_at_analysis_budget() {
    use std::fmt::Write as _;
    let mut source = String::new();
    for size in 1..=75 {
        writeln!(source, "Show\n BaseType == Orb\n StackSize = {size}").unwrap();
    }
    let doc = inspect_filter(source.as_bytes()).unwrap();
    let (first, next) = doc.coverage("Orb", Some(SelectorKind::Item), 0);
    assert_eq!(first.len(), 64);
    let (last, end) = doc.coverage("Orb", Some(SelectorKind::Item), next.unwrap());
    assert_eq!(last.len(), 11);
    assert_eq!(last[10].members[0].range, "×75");
    assert_eq!(end, None);
    let mut source = String::new();
    for size in (2..=18).step_by(2) {
        writeln!(source, "Hide\n BaseType == Orb\n StackSize = {size}").unwrap();
    }
    source.push_str("Show\n BaseType == Orb");
    let doc = inspect_filter(source.as_bytes()).unwrap();
    assert_eq!(
        doc.coverage("Orb", None, 0).0.last().unwrap().members[0].reason,
        "limit"
    );
}
