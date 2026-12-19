use super::*;

fn collect_text(shape: &egui::Shape, texts: &mut Vec<String>) {
    match shape {
        egui::Shape::Text(text) => {
            let label = text.galley.job.text.clone();
            if !label.is_empty() {
                texts.push(label);
            }
        }
        egui::Shape::Vec(shapes) => {
            for shape in shapes {
                collect_text(shape, texts);
            }
        }
        _ => {}
    }
}

fn collect_text_positions(shape: &egui::Shape, output: &mut Vec<(String, egui::Pos2)>) {
    match shape {
        egui::Shape::Text(text) => output.push((
            text.galley.job.text.clone(),
            text.pos + text.galley.size() * 0.5,
        )),
        egui::Shape::Vec(shapes) => {
            for shape in shapes {
                collect_text_positions(shape, output);
            }
        }
        _ => {}
    }
}

fn run_frame(context: &egui::Context, render: impl FnMut(&mut egui::Ui)) {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1400.0, 1400.0),
        )),
        ..Default::default()
    };
    context.run_ui(input, render).drop_without_applying_deltas();
}

fn form(kind: OperationKind, archive: &str) -> OperationForm {
    let mut form = OperationForm::new(kind, archive);
    form.commit_ids = vec!["first".into(), "middle".into(), "last".into()];
    form.from_id = "first".into();
    form.to_id = "last".into();
    form.to = "last".into();
    form
}

#[test]
fn encrypted_commit_indicators_follow_encryption_and_verified_password_state() {
    let id = "00000001";
    let encrypted = std::collections::BTreeSet::from([id.to_owned()]);
    let mut passwords = std::collections::BTreeMap::new();

    assert_eq!(
        commit_indicator_icon(id, &encrypted, &passwords),
        Some(UiIcon::Lock)
    );
    assert_eq!(
        commit_indicator_icon("00000002", &encrypted, &passwords),
        None
    );

    passwords.insert(1_u32.to_le_bytes(), "verified".to_owned());
    assert_eq!(
        commit_indicator_icon(id, &encrypted, &passwords),
        Some(UiIcon::Unlock)
    );
    assert_eq!(
        commit_indicator_icon("not-a-commit-id", &encrypted, &passwords),
        None
    );
}

#[test]
fn locked_commit_count_excludes_verified_commit_passwords() {
    let encrypted = std::collections::BTreeSet::from([
        "00000001".to_owned(),
        "00000002".to_owned(),
        "00000003".to_owned(),
    ]);
    let passwords =
        std::collections::BTreeMap::from([(2_u32.to_le_bytes(), "verified".to_owned())]);

    assert_eq!(locked_commit_count(&encrypted, &passwords), 2);
    assert_eq!(
        locked_commit_count(&std::collections::BTreeSet::new(), &passwords),
        0
    );
}

#[test]
fn saved_default_password_prefills_new_and_add_forms_and_enables_encryption() {
    let app = ZargApp {
        default_password: "from-password-safe".into(),
        ..Default::default()
    };

    for kind in [OperationKind::NewArchive, OperationKind::AddToArchive] {
        let form = app.new_operation_form(kind, "archive.zar");
        assert_eq!(form.password, "from-password-safe");
        assert_eq!(form.password_confirm, "from-password-safe");
        assert!(form.password_is_set);
    }
}

#[test]
fn operation_kinds_have_distinct_titles_and_dialog_size_keys() {
    let kinds = [
        OperationKind::NewArchive,
        OperationKind::AddToArchive,
        OperationKind::RemoveEntries,
        OperationKind::JoinCommits,
        OperationKind::RemoveCommits,
        OperationKind::UndoCommits,
        OperationKind::ChangeCommits,
        OperationKind::CustomMetadata,
        OperationKind::TestArchive,
        OperationKind::ListArchive,
        OperationKind::ExtractArchive,
    ];
    let titles: std::collections::BTreeSet<_> = kinds.iter().map(|kind| kind.title()).collect();
    let keys: std::collections::BTreeSet<_> =
        kinds.iter().map(|kind| kind.dialog_size_key()).collect();
    assert_eq!(titles.len(), kinds.len());
    assert_eq!(keys.len(), kinds.len());
    for kind in kinds {
        assert_eq!(kind.needs_archive(), kind != OperationKind::NewArchive);
    }
}

#[test]
fn all_operation_dialogs_render_with_representative_state() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("input.txt");
    std::fs::write(&input, b"content").unwrap();
    for kind in [
        OperationKind::NewArchive,
        OperationKind::AddToArchive,
        OperationKind::JoinCommits,
        OperationKind::RemoveCommits,
        OperationKind::UndoCommits,
        OperationKind::ChangeCommits,
        OperationKind::CustomMetadata,
        OperationKind::TestArchive,
        OperationKind::ListArchive,
        OperationKind::ExtractArchive,
    ] {
        let context = egui::Context::default();
        let mut app = ZargApp {
            operation: form(kind, input.to_str().unwrap()),
            ..Default::default()
        };
        app.operation.input_paths = vec![directory.path().to_owned(), input.clone()];
        app.operation.destination = directory.path().to_string_lossy().into_owned();
        app.operation.password_is_set = true;
        app.operation.password = "weak".into();
        app.operation.password_confirm = "different".into();
        app.operation.meta_items = vec![
            ("existing".into(), "old".into(), "value".into(), false),
            ("removed".into(), "old".into(), "value".into(), true),
        ];
        app.operation.meta_new = vec![("new".into(), "value".into())];
        run_frame(&context, |ui| app.render_operation_dialog(ui.ctx()));
        assert_eq!(app.operation.kind, Some(kind));
        assert!(!app.busy);
    }
}

#[test]
fn fields_cover_encryption_commit_range_and_details_states() {
    let context = egui::Context::default();
    let mut app = ZargApp::default();
    for action in 0..=3 {
        app.operation = form(OperationKind::ChangeCommits, "archive.zar");
        app.operation.transform_action = action;
        app.operation.password = "weak".into();
        app.operation.details_commit_id = "first".into();
        run_frame(&context, |ui| {
            app.render_operation_fields(ui, OperationKind::ChangeCommits);
        });
        assert_eq!(app.operation.transform_action, action);
    }
}

#[test]
fn change_commit_details_editors_expand_to_form_width_and_height() {
    for (width, height) in [(600.0, 320.0), (800.0, 720.0)] {
        let context = egui::Context::default();
        let mut app = ZargApp {
            operation: form(OperationKind::ChangeCommits, "archive.zar"),
            ..Default::default()
        };
        app.operation.transform_action = 3;
        app.operation.details_commit_id = "first".into();
        app.operation.commit_details.insert(
            "first".into(),
            (Some("release_1".into()), Some("Existing notes".into())),
        );
        let output = context.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, height),
                )),
                ..Default::default()
            },
            |ui| app.render_operation_fields(ui, OperationKind::ChangeCommits),
        );
        let name = context
            .read_response(egui::Id::unique("change-commit-details-name"))
            .expect("commit name editor response");
        let description = context
            .read_response(egui::Id::unique("change-commit-details-description"))
            .expect("commit description editor response");
        assert!(
            name.rect.width() > width * 0.7,
            "name editor should fill the row"
        );
        assert!(
            description.rect.width() > width * 0.85,
            "description editor should fill the form width"
        );
        assert!(description.rect.height() >= 120.0);
        assert!(description.rect.height() <= 190.0);
        output.drop_without_applying_deltas();
    }
}

#[test]
fn commit_combobox_options_expand_names_but_preserve_raw_commit_ids() {
    let context = egui::Context::default();
    let mut app = ZargApp {
        operation: form(OperationKind::JoinCommits, "archive.zar"),
        ..Default::default()
    };
    app.operation.commit_names = std::collections::BTreeMap::from([
        ("first".to_owned(), "release_1".to_owned()),
        ("last".to_owned(), "release_2".to_owned()),
    ]);

    let output = context.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(700.0, 300.0),
            )),
            ..Default::default()
        },
        |ui| app.render_operation_fields(ui, OperationKind::JoinCommits),
    );
    let mut texts = Vec::new();
    for shape in &output.shapes {
        collect_text(&shape.shape, &mut texts);
    }
    output.drop_without_applying_deltas();

    assert!(texts.iter().any(|text| text == "first release_1"));
    assert!(texts.iter().any(|text| text == "last release_2"));
    assert_eq!(app.operation.from_id, "first");
    assert_eq!(app.operation.to_id, "last");
}

#[test]
fn join_form_prefills_details_from_the_selected_commit_range() {
    let mut app = ZargApp {
        operation: form(OperationKind::JoinCommits, "archive.zar"),
        ..Default::default()
    };
    app.operation.commit_names = std::collections::BTreeMap::from([
        ("first".to_owned(), "release_1".to_owned()),
        ("middle".to_owned(), "release_2".to_owned()),
    ]);
    app.operation.commit_descriptions = std::collections::BTreeMap::from([
        ("first".to_owned(), "First snapshot".to_owned()),
        ("middle".to_owned(), "Second snapshot".to_owned()),
        ("last".to_owned(), "Final snapshot".to_owned()),
    ]);

    app.operation.refresh_join_details_prefill();
    assert_eq!(app.operation.commit_name, "release_1");
    assert_eq!(
        app.operation.commit_description,
        "First snapshot\nSecond snapshot\nFinal snapshot"
    );

    app.operation.to_id = "middle".to_owned();
    app.operation.refresh_join_details_prefill();
    assert_eq!(
        app.operation.commit_description,
        "First snapshot\nSecond snapshot"
    );

    app.operation.commit_name = "manual_name".to_owned();
    app.operation.commit_description = "Manually edited".to_owned();
    app.operation.to_id = "last".to_owned();
    app.operation.refresh_join_details_prefill();
    assert_eq!(app.operation.commit_name, "manual_name");
    assert_eq!(app.operation.commit_description, "Manually edited");

    let output = egui::Context::default().run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(700.0, 500.0),
            )),
            ..Default::default()
        },
        |ui| app.render_operation_fields(ui, OperationKind::JoinCommits),
    );
    let mut texts = Vec::new();
    for shape in &output.shapes {
        collect_text(&shape.shape, &mut texts);
    }
    output.drop_without_applying_deltas();
    assert!(texts.iter().any(|text| text == "Commit name"));
    assert!(texts.iter().any(|text| text == "Description"));
    let compression = texts
        .iter()
        .position(|text| text == "Compression level")
        .unwrap();
    let name = texts.iter().position(|text| text == "Commit name").unwrap();
    let description = texts.iter().position(|text| text == "Description").unwrap();
    assert!(compression < name && name < description);
}

#[test]
fn extract_tabs_render_requested_fields_without_nested_sections() {
    let context = egui::Context::default();
    let mut app = ZargApp {
        operation: form(OperationKind::ExtractArchive, "archive.zar"),
        ..Default::default()
    };
    app.operation.extract_has_encrypted_commits = true;
    for (tab, labels) in [
        (
            ExtractTab::General,
            &[
                "Destination:",
                "First commit",
                "Last commit",
                "Case collision policy",
                "Existing file policy",
            ][..],
        ),
        (
            ExtractTab::Advanced,
            &[
                "Dry run",
                "Restore metadata",
                "Restore symbolic links and Windows reparse points",
                "Allow absolute or escaping link targets",
                "Restore device nodes",
                "Skip top-level folder (extract its contents directly)",
                "Skip validation of unselected frames",
            ][..],
        ),
        (ExtractTab::Encryption, &["Unlock encrypted archive"][..]),
        (
            ExtractTab::Filter,
            &[
                "Include files",
                "Exclude files",
                "Include folders",
                "Exclude folders",
            ][..],
        ),
    ] {
        app.operation.extract_tab = tab;
        let output = context.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000.0, 900.0),
                )),
                ..Default::default()
            },
            |ui| app.render_extract_tab_contents(ui),
        );
        let mut texts = Vec::new();
        for shape in &output.shapes {
            collect_text(&shape.shape, &mut texts);
        }
        output.drop_without_applying_deltas();
        for label in labels {
            assert!(texts.iter().any(|text| text == label), "{tab:?}: {label}");
        }
    }
}

#[test]
fn external_link_target_option_requires_link_restoration() {
    let context = egui::Context::default();
    let mut app = ZargApp {
        operation: form(OperationKind::ExtractArchive, "archive.zar"),
        ..Default::default()
    };
    app.operation.allow_external_link_targets = true;
    let mut enabled = true;
    context
        .run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(700.0, 700.0),
                )),
                ..Default::default()
            },
            |ui| enabled = app.render_extract_advanced(ui)[3].enabled(),
        )
        .drop_without_applying_deltas();
    assert!(!enabled);
    assert!(!app.operation.allow_external_link_targets);

    app.operation.restore_symlinks = true;
    context
        .run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(700.0, 700.0),
                )),
                ..Default::default()
            },
            |ui| enabled = app.render_extract_advanced(ui)[3].enabled(),
        )
        .drop_without_applying_deltas();
    assert!(enabled);
}

#[test]
fn extract_first_commit_selector_changes_range_and_can_restore_full_history() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("archive.zar");
    std::fs::write(&archive, b"archive").unwrap();
    let mut app = ZargApp {
        operation: form(OperationKind::ExtractArchive, archive.to_str().unwrap()),
        ..Default::default()
    };
    app.operation.destination = directory.path().to_string_lossy().into_owned();
    app.operation
        .commit_names
        .insert("middle".into(), "named".into());
    let context = egui::Context::default();
    let frame = |app: &mut ZargApp, events: Vec<egui::Event>| {
        let output = context.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000.0, 900.0),
                )),
                events,
                ..Default::default()
            },
            |ui| app.render_extract_tab_contents(ui),
        );
        let mut text = Vec::new();
        for shape in &output.shapes {
            collect_text_positions(&shape.shape, &mut text);
        }
        output.drop_without_applying_deltas();
        text
    };
    let click = |app: &mut ZargApp, position: egui::Pos2| {
        for pressed in [true, false] {
            frame(
                app,
                vec![
                    egui::Event::PointerMoved(position),
                    egui::Event::PointerButton {
                        pos: position,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
    };
    frame(&mut app, vec![]);
    let labels = frame(&mut app, vec![]);
    let first_label = labels
        .iter()
        .find(|(text, _)| text == "First commit")
        .unwrap()
        .1;
    let last_label = labels
        .iter()
        .find(|(text, _)| text == "Last commit")
        .unwrap()
        .1;
    assert!(first_label.y < last_label.y);
    let first = labels.iter().find(|(text, _)| text == "first").unwrap().1;
    click(&mut app, first);
    let options = frame(&mut app, vec![]);
    let middle = options
        .iter()
        .find(|(text, _)| text == "middle named")
        .unwrap()
        .1;
    click(&mut app, middle);
    assert_eq!(app.operation.first_commit, "middle");
    assert!(action_enabled(&mut app, OperationKind::ExtractArchive));
    app.operation.to = "first".into();
    assert!(!action_enabled(&mut app, OperationKind::ExtractArchive));
    app.operation.to = "last".into();
    let selected = frame(&mut app, vec![])
        .iter()
        .find(|(text, _)| text == "middle named")
        .unwrap()
        .1;
    click(&mut app, selected);
    let options = frame(&mut app, vec![]);
    let first_option = options
        .iter()
        .find(|(text, position)| text == "first" && position.y > first.y)
        .unwrap()
        .1;
    click(&mut app, first_option);
    assert!(app.operation.first_commit.is_empty());

    let first = frame(&mut app, vec![])
        .iter()
        .find(|(text, _)| text == "first")
        .unwrap()
        .1;
    click(&mut app, first);
    let pattern = frame(&mut app, vec![])
        .iter()
        .find(|(text, _)| text == "Pattern")
        .unwrap()
        .1;
    click(&mut app, pattern);
    assert_eq!(app.operation.commit_pattern.as_deref(), Some("*"));
    let labels = frame(&mut app, vec![]);
    assert!(
        labels
            .iter()
            .any(|(label, _)| label == "Commit name pattern")
    );
    assert!(!labels.iter().any(|(label, _)| label == "Last commit"));
    app.operation.commit_pattern = Some(String::new());
    assert!(!action_enabled(&mut app, OperationKind::ExtractArchive));
    app.operation.commit_pattern = Some("[".into());
    assert!(!action_enabled(&mut app, OperationKind::ExtractArchive));
    app.operation.commit_pattern = Some("named*".into());
    assert!(action_enabled(&mut app, OperationKind::ExtractArchive));
    let pattern = frame(&mut app, vec![])
        .iter()
        .find(|(text, _)| text == "Pattern")
        .unwrap()
        .1;
    click(&mut app, pattern);
    let first_option = frame(&mut app, vec![])
        .iter()
        .find(|(text, _)| text == "first")
        .unwrap()
        .1;
    click(&mut app, first_option);
    assert!(app.operation.commit_pattern.is_none());
}

#[test]
fn extract_first_commit_row_precedes_last_at_supported_scales_and_themes() {
    for dark in [false, true] {
        for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
            let context = egui::Context::default();
            context.set_visuals(if dark {
                egui::Visuals::dark()
            } else {
                egui::Visuals::light()
            });
            context.set_zoom_factor(scale);
            let mut app = ZargApp {
                operation: form(OperationKind::ExtractArchive, "archive.zar"),
                ..Default::default()
            };
            let output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1000.0, 900.0),
                    )),
                    ..Default::default()
                },
                |ui| app.render_extract_tab_contents(ui),
            );
            let mut text = Vec::new();
            for shape in &output.shapes {
                collect_text_positions(&shape.shape, &mut text);
            }
            output.drop_without_applying_deltas();
            let first = text
                .iter()
                .find(|(label, _)| label == "First commit")
                .unwrap()
                .1;
            let last = text
                .iter()
                .find(|(label, _)| label == "Last commit")
                .unwrap()
                .1;
            let first_value = text.iter().find(|(label, _)| label == "first").unwrap().1;
            let last_value = text.iter().find(|(label, _)| label == "last").unwrap().1;
            assert!(first.y < last.y, "dark={dark}, scale={scale}");
            assert!(
                (first.y - first_value.y).abs() < 5.0,
                "dark={dark}, scale={scale}"
            );
            assert!(
                (last.y - last_value.y).abs() < 5.0,
                "dark={dark}, scale={scale}"
            );
            app.operation.commit_pattern = Some("build*".into());
            let output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1000.0, 900.0),
                    )),
                    ..Default::default()
                },
                |ui| app.render_extract_tab_contents(ui),
            );
            let mut text = Vec::new();
            for shape in &output.shapes {
                collect_text_positions(&shape.shape, &mut text);
            }
            output.drop_without_applying_deltas();
            let first = text
                .iter()
                .find(|(label, _)| label == "First commit")
                .unwrap()
                .1;
            let pattern = text
                .iter()
                .find(|(label, _)| label == "Commit name pattern")
                .unwrap()
                .1;
            let field = text.iter().find(|(label, _)| label == "build*").unwrap().1;
            assert!(
                first.y < pattern.y && (pattern.y - field.y).abs() < 5.0,
                "dark={dark}, scale={scale}"
            );
        }
    }
}

#[test]
fn extract_tabs_preserve_options_and_password() {
    let context = egui::Context::default();
    let mut app = ZargApp {
        operation: form(OperationKind::ExtractArchive, "archive.zar"),
        ..Default::default()
    };
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(700.0, 700.0));

    fn frame(
        context: &egui::Context,
        app: &mut ZargApp,
        screen: egui::Rect,
        events: Vec<egui::Event>,
    ) -> (Vec<egui::Rect>, Vec<egui::Rect>, bool) {
        let mut result = None;
        context
            .run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |ui| {
                    let tabs = app
                        .render_extract_tabs(ui)
                        .into_iter()
                        .map(|r| r.rect)
                        .collect();
                    let (fields, password_visible) = match app.operation.extract_tab {
                        ExtractTab::Advanced => (
                            app.render_extract_advanced(ui)
                                .into_iter()
                                .map(|r| r.rect)
                                .collect(),
                            false,
                        ),
                        ExtractTab::Encryption => {
                            let (unlock, password) = app.render_extract_encryption(ui);
                            (vec![unlock.rect], password.is_some())
                        }
                        _ => {
                            app.render_extract_tab_contents(ui);
                            (Vec::new(), false)
                        }
                    };
                    result = Some((tabs, fields, password_visible));
                },
            )
            .drop_without_applying_deltas();
        result.unwrap()
    }

    fn click(context: &egui::Context, app: &mut ZargApp, screen: egui::Rect, pos: egui::Pos2) {
        for pressed in [true, false] {
            frame(
                context,
                app,
                screen,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
    }

    let (tabs, _, _) = frame(&context, &mut app, screen, vec![]);
    assert_eq!(tabs.len(), 3);
    app.operation.extract_has_encrypted_commits = true;
    let (tabs, _, _) = frame(&context, &mut app, screen, vec![]);
    assert_eq!(tabs.len(), 4);
    click(&context, &mut app, screen, tabs[1].center());
    assert_eq!(app.operation.extract_tab, ExtractTab::Advanced);
    for index in [0, 1, 2, 4, 5, 6] {
        let (_, options, _) = frame(&context, &mut app, screen, vec![]);
        click(&context, &mut app, screen, options[index].center());
    }
    assert!(
        app.operation.dry_run
            && app.operation.metadata
            && app.operation.restore_symlinks
            && app.operation.restore_devices
            && app.operation.strip_top_level
            && app.operation.skip_unselected_frame_validation
    );
    let (tabs, _, _) = frame(&context, &mut app, screen, vec![]);
    click(&context, &mut app, screen, tabs[2].center());
    assert_eq!(app.operation.extract_tab, ExtractTab::Encryption);
    let (_, unlock, password_visible) = frame(&context, &mut app, screen, vec![]);
    assert!(!password_visible);
    click(&context, &mut app, screen, unlock[0].center());
    app.operation.password = "secret".to_owned();
    let (tabs, _, password_visible) = frame(&context, &mut app, screen, vec![]);
    assert!(password_visible);
    click(&context, &mut app, screen, tabs[3].center());
    assert_eq!(app.operation.extract_tab, ExtractTab::Filter);
    app.operation.include_files = "*.rs".into();
    let (tabs, _, _) = frame(&context, &mut app, screen, vec![]);
    click(&context, &mut app, screen, tabs[0].center());
    assert_eq!(app.operation.extract_tab, ExtractTab::General);
    assert_eq!(app.operation.include_files, "*.rs");
    assert!(app.operation.password_is_set);
    assert_eq!(app.operation.password, "secret");
    assert!(
        app.operation.dry_run
            && app.operation.metadata
            && app.operation.restore_symlinks
            && app.operation.restore_devices
            && app.operation.strip_top_level
            && app.operation.skip_unselected_frame_validation
    );
}

#[test]
fn extract_selection_checkbox_is_conditional_and_toggleable() {
    let context = egui::Context::default();
    let mut app = ZargApp {
        operation: form(OperationKind::ExtractArchive, "archive.zar"),
        ..Default::default()
    };
    let mut checkbox = None;
    run_frame(&context, |ui| {
        checkbox = app
            .render_extract_selection(ui)
            .map(|response| response.rect);
    });
    assert!(checkbox.is_none());

    app.operation
        .extract_selected_paths
        .insert("file.txt".into());
    run_frame(&context, |ui| {
        checkbox = app
            .render_extract_selection(ui)
            .map(|response| response.rect);
    });
    assert!(!app.operation.extract_selected_only);
    let position = checkbox.unwrap().center();
    for pressed in [true, false] {
        context
            .run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1400.0, 1400.0),
                    )),
                    events: vec![
                        egui::Event::PointerMoved(position),
                        egui::Event::PointerButton {
                            pos: position,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                    ..Default::default()
                },
                |ui| {
                    app.render_extract_selection(ui);
                },
            )
            .drop_without_applying_deltas();
    }
    assert!(app.operation.extract_selected_only);
}

#[test]
fn fields_cover_join_and_undo_ranges() {
    let context = egui::Context::default();
    let mut app = ZargApp {
        operation: form(OperationKind::JoinCommits, "archive.zar"),
        ..Default::default()
    };
    app.operation.from_id = "last".into();
    app.operation.to_id = "first".into();
    run_frame(&context, |ui| {
        app.render_operation_fields(ui, OperationKind::JoinCommits);
    });
    assert_eq!(app.operation.to_id, "last");

    app.operation = form(OperationKind::RemoveCommits, "archive.zar");
    app.operation.from_id = "last".into();
    app.operation.to_id = "first".into();
    run_frame(&context, |ui| {
        app.render_operation_fields(ui, OperationKind::RemoveCommits);
    });
    assert_eq!(app.operation.to_id, "last");

    app.operation = form(OperationKind::UndoCommits, "archive.zar");
    for _ in 0..2 {
        app.rewrite_snapshots.push(RewriteSnapshot {
            directory: tempfile::tempdir().unwrap(),
            dirty: true,
            password: None,
            passwords: BTreeMap::new(),
        });
    }
    app.operation.undo_commits = 100;
    run_frame(&context, |ui| {
        app.render_operation_fields(ui, OperationKind::UndoCommits);
    });
    assert_eq!(app.operation.undo_commits, 2);
    app.rewrite_snapshots.clear();
    run_frame(&context, |ui| {
        app.render_operation_fields(ui, OperationKind::UndoCommits);
    });
    assert_eq!(app.operation.undo_commits, 1);
}

#[test]
fn creation_options_preserve_filter_and_encryption_values() {
    let context = egui::Context::default();
    let mut app = ZargApp {
        operation: form(OperationKind::NewArchive, ""),
        ..Default::default()
    };
    app.operation.include_files = "*.rs".into();
    app.operation.exclude_files = "*.tmp".into();
    app.operation.include_folders = "src/**".into();
    app.operation.exclude_folders = "target/**".into();
    for (enabled, password, confirmation) in [
        (false, "", ""),
        (true, "weak", "different"),
        (true, "GoodPassword9!", "GoodPassword9!"),
    ] {
        app.operation.password_is_set = enabled;
        app.operation.password = password.into();
        app.operation.password_confirm = confirmation.into();
        for tab in NewArchiveTab::ALL {
            app.operation.new_archive_tab = tab;
            run_frame(&context, |ui| app.render_new_archive_tab_contents(ui));
        }
        assert_eq!(app.operation.password_is_set, enabled);
        assert_eq!(app.operation.password, password);
        assert_eq!(app.operation.password_confirm, confirmation);
    }
    assert_eq!(app.operation.include_files, "*.rs");
    assert_eq!(app.operation.exclude_files, "*.tmp");
    assert_eq!(app.operation.include_folders, "src/**");
    assert_eq!(app.operation.exclude_folders, "target/**");

    app.operation.kind = Some(OperationKind::AddToArchive);
    app.operation.filelists.push("filters.txt".into());
    run_frame(&context, |ui| {
        app.render_compression_options(ui);
        app.render_encryption_options(ui);
        app.render_filter_fields_contents(ui);
    });
    assert_eq!(app.operation.filelists, [PathBuf::from("filters.txt")]);
    app.operation.kind = Some(OperationKind::ListArchive);
    run_frame(&context, |ui| app.render_filter_fields_contents(ui));
}

#[test]
fn new_archive_advanced_scroll_area_spans_available_width() {
    let context = egui::Context::default();
    context.all_styles_mut(|style| style.animation_time = 0.0);
    let mut app = ZargApp {
        operation: form(OperationKind::NewArchive, ""),
        ..Default::default()
    };
    app.operation.new_archive_tab = NewArchiveTab::Advanced;

    for (width, height) in [(500.0, 100.0), (700.0, 100.0), (500.0, 400.0)] {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, height));
        for frame in 0..3 {
            context
                .run_ui(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        ..Default::default()
                    },
                    |ui| {
                        let right = ui.available_rect_before_wrap().right();
                        let output = app.render_new_archive_scroll_area(ui);
                        if height == 100.0 {
                            assert!(output.content_size.y > output.inner_rect.height());
                            if frame == 2 {
                                let scrollbar = ui.ctx().read_response(output.id.with(1)).unwrap();
                                let expected = right - ui.spacing().scroll.bar_outer_margin;
                                assert!(
                                    (scrollbar.rect.right() - expected).abs() <= 1.0,
                                    "scrollbar ends at {}, expected {expected}",
                                    scrollbar.rect.right()
                                );
                            }
                        }
                        assert!(
                            (ui.min_rect().right() - right).abs() <= 1.0,
                            "scroll area ends at {}, expected {right}",
                            ui.min_rect().right()
                        );
                    },
                )
                .drop_without_applying_deltas();
        }
    }
}

#[test]
fn extract_advanced_scroll_area_spans_available_width() {
    let context = egui::Context::default();
    context.all_styles_mut(|style| style.animation_time = 0.0);
    let mut app = ZargApp {
        operation: form(OperationKind::ExtractArchive, ""),
        ..Default::default()
    };
    app.operation.extract_tab = ExtractTab::Advanced;

    for (width, height) in [(500.0, 100.0), (700.0, 100.0), (500.0, 400.0)] {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, height));
        for frame in 0..3 {
            context
                .run_ui(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        ..Default::default()
                    },
                    |ui| {
                        let right = ui.available_rect_before_wrap().right();
                        let output = app.render_extract_scroll_area(ui);
                        if height == 100.0 {
                            assert!(output.content_size.y > output.inner_rect.height());
                            if frame == 2 {
                                let scrollbar = ui.ctx().read_response(output.id.with(1)).unwrap();
                                let expected = right - ui.spacing().scroll.bar_outer_margin;
                                assert!(
                                    (scrollbar.rect.right() - expected).abs() <= 1.0,
                                    "scrollbar ends at {}, expected {expected}",
                                    scrollbar.rect.right()
                                );
                            }
                        }
                        assert!(
                            (ui.min_rect().right() - right).abs() <= 1.0,
                            "scroll area ends at {}, expected {right}",
                            ui.min_rect().right()
                        );
                    },
                )
                .drop_without_applying_deltas();
        }
    }
}

#[test]
fn new_archive_tabs_switch_and_preserve_values_and_validation() {
    let context = egui::Context::default();
    let mut app = ZargApp {
        operation: form(OperationKind::NewArchive, ""),
        ..Default::default()
    };
    app.operation.compression_level = "9".into();
    app.operation.metadata = true;
    app.operation.dates = true;
    app.operation.special_files = true;
    app.operation.strict = true;
    app.operation.verbose = true;
    app.operation.save_user = true;
    app.operation.include_files = "*.rs".into();
    app.operation.commit_name = "release_1".into();
    app.operation.commit_description = "Notes".into();
    app.operation.password_is_set = true;
    app.operation.password = "secret".into();
    app.operation.password_confirm = "different".into();

    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(700.0, 700.0));
    for (index, expected) in [
        (1, NewArchiveTab::Metadata),
        (2, NewArchiveTab::Advanced),
        (3, NewArchiveTab::Encryption),
        (4, NewArchiveTab::Filters),
        (0, NewArchiveTab::General),
    ] {
        let mut position = egui::Pos2::ZERO;
        for frame in 0..4 {
            let events = if frame < 2 {
                Vec::new()
            } else {
                vec![
                    egui::Event::PointerMoved(position),
                    egui::Event::PointerButton {
                        pos: position,
                        button: egui::PointerButton::Primary,
                        pressed: frame == 2,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]
            };
            context
                .run_ui(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        position = app.render_new_archive_tabs(ui)[index].rect.center();
                        app.render_new_archive_tab_contents(ui);
                    },
                )
                .drop_without_applying_deltas();
        }
        assert_eq!(app.operation.new_archive_tab, expected);
        assert_eq!(app.operation.compression_level, "9");
        assert!(app.operation.metadata);
        assert!(app.operation.dates);
        assert!(app.operation.special_files);
        assert!(app.operation.strict);
        assert!(app.operation.verbose);
        assert!(app.operation.save_user);
        assert_eq!(app.operation.include_files, "*.rs");
        assert_eq!(app.operation.commit_name, "release_1");
        assert_eq!(app.operation.commit_description, "Notes");
        assert_eq!(app.operation.password, "secret");
        assert!(!action_enabled(&mut app, OperationKind::NewArchive));
    }
    app.operation.password_confirm = "secret".into();
    assert!(action_enabled(&mut app, OperationKind::NewArchive));
    app.show_operation_now(OperationKind::NewArchive);
    assert_eq!(app.operation.new_archive_tab, NewArchiveTab::General);
}

#[test]
fn context_created_archive_shows_files_only_on_its_first_tab() {
    let paths = vec![
        PathBuf::from("/tmp/first file.txt"),
        PathBuf::from("/tmp/second file.txt"),
    ];
    let mut app = ZargApp {
        operation: form(OperationKind::NewArchive, ""),
        ..Default::default()
    };
    app.operation.show_context_files_tab = true;
    app.operation.new_archive_tab = NewArchiveTab::Files;
    app.operation.input_paths = paths.clone();

    let context = egui::Context::default();
    let render_and_collect_text = |app: &mut ZargApp| {
        let output = context.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(700.0, 500.0),
                )),
                ..Default::default()
            },
            |ui| {
                let _ = app.render_new_archive_tabs(ui);
                app.render_new_archive_tab_contents(ui);
            },
        );
        let mut texts = Vec::new();
        for shape in &output.shapes {
            collect_text(&shape.shape, &mut texts);
        }
        output.drop_without_applying_deltas();
        texts
    };

    let texts = render_and_collect_text(&mut app);
    assert_eq!(app.operation.new_archive_tab, NewArchiveTab::Files);
    let files_tab = texts.iter().position(|text| text == "Files").unwrap();
    let general_tab = texts.iter().position(|text| text == "General").unwrap();
    assert!(files_tab < general_tab);
    for path in &paths {
        assert!(texts.iter().any(|text| text == &path.display().to_string()));
    }

    app.operation.new_archive_tab = NewArchiveTab::General;
    let texts = render_and_collect_text(&mut app);
    for path in &paths {
        assert!(!texts.iter().any(|text| text == &path.display().to_string()));
    }

    app.operation.show_context_files_tab = false;
    let texts = render_and_collect_text(&mut app);
    assert!(!texts.iter().any(|text| text == "Files"));
    for path in &paths {
        assert!(texts.iter().any(|text| text == &path.display().to_string()));
    }
}

#[test]
fn new_archive_masks_a_distinct_password_for_each_zip_7z_or_rar_input() {
    let mut app = ZargApp {
        operation: form(OperationKind::NewArchive, ""),
        ..Default::default()
    };
    let zip = PathBuf::from("/tmp/source.zip");
    let seven_zip = PathBuf::from("/tmp/secret.7z");
    let rar = PathBuf::from("/tmp/private.rar");
    app.operation.input_paths = vec![zip.clone(), seven_zip.clone(), rar.clone()];
    app.operation
        .input_archive_passwords
        .insert(zip, "zip-secret".to_owned());
    app.operation
        .input_archive_passwords
        .insert(seven_zip, "7z-secret".to_owned());
    app.operation
        .input_archive_passwords
        .insert(rar.clone(), "rar-secret".to_owned());

    let context = egui::Context::default();
    let output = context.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(700.0, 500.0),
            )),
            ..Default::default()
        },
        |ui| app.render_new_archive_tab_contents(ui),
    );
    let mut texts = Vec::new();
    for shape in &output.shapes {
        collect_text(&shape.shape, &mut texts);
    }
    output.drop_without_applying_deltas();

    assert!(
        texts
            .iter()
            .any(|text| text == "Encrypted ZIP / 7z / RAR source passwords")
    );
    assert!(texts.iter().any(|text| text == "source.zip"));
    assert!(texts.iter().any(|text| text == "secret.7z"));
    assert!(texts.iter().any(|text| text == "private.rar"));
    assert!(!texts.iter().any(|text| text.contains("zip-secret")));
    assert!(!texts.iter().any(|text| text.contains("7z-secret")));
    assert!(!texts.iter().any(|text| text.contains("rar-secret")));
}

#[test]
fn extract_form_masks_rar_source_password_separately_from_zar_password() {
    let mut app = ZargApp {
        operation: form(OperationKind::ExtractArchive, "/tmp/private.rar"),
        ..Default::default()
    };
    app.operation
        .input_archive_passwords
        .insert(PathBuf::from("/tmp/private.rar"), "rar-secret".to_owned());
    app.operation.extract_tab = ExtractTab::General;

    let context = egui::Context::default();
    let output = context.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(700.0, 500.0),
            )),
            ..Default::default()
        },
        |ui| app.render_extract_tab_contents(ui),
    );
    let mut texts = Vec::new();
    for shape in &output.shapes {
        collect_text(&shape.shape, &mut texts);
    }
    output.drop_without_applying_deltas();
    assert!(
        texts
            .iter()
            .any(|text| text == "Encrypted RAR source password")
    );
    assert!(!texts.iter().any(|text| text.contains("rar-secret")));
    let passwords = app.operation.archive_import_passwords();
    assert_eq!(
        passwords.get(Path::new("/tmp/private.rar")),
        Some(b"rar-secret".as_slice())
    );
}

#[test]
fn new_archive_metadata_limits_paste_and_validates_name() {
    let context = egui::Context::default();
    let mut app = ZargApp {
        operation: form(OperationKind::NewArchive, ""),
        ..Default::default()
    };
    app.operation.new_archive_tab = NewArchiveTab::Metadata;
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(700.0, 500.0));

    for (field, pasted, type_after_paste) in [
        ("new-archive-commit-name", "a".repeat(80), true),
        (
            "new-archive-commit-description",
            (0..8)
                .map(|_| "é".repeat(128))
                .collect::<Vec<_>>()
                .join("\n"),
            false,
        ),
    ] {
        context
            .run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ui| {
                    app.render_new_archive_tab_contents(ui);
                    ui.memory_mut(|memory| memory.request_focus(egui::Id::unique(field)));
                },
            )
            .drop_without_applying_deltas();
        context
            .run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events: vec![egui::Event::Paste(pasted.clone())],
                    ..Default::default()
                },
                |ui| app.render_new_archive_tab_contents(ui),
            )
            .drop_without_applying_deltas();
        if type_after_paste {
            context
                .run_ui(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        events: vec![egui::Event::Text("x".into())],
                        ..Default::default()
                    },
                    |ui| app.render_new_archive_tab_contents(ui),
                )
                .drop_without_applying_deltas();
        }
    }

    assert_eq!(app.operation.commit_name, "a".repeat(64));
    assert_eq!(
        app.operation.commit_description,
        (0..8)
            .map(|_| "é".repeat(128))
            .collect::<Vec<_>>()
            .join("\n")
    );
    assert!(action_enabled(&mut app, OperationKind::NewArchive));
    app.operation.commit_description = "é".repeat(129);
    assert!(!action_enabled(&mut app, OperationKind::NewArchive));
    app.operation.commit_description = (0..9).map(|_| "x").collect::<Vec<_>>().join("\n");
    assert!(!action_enabled(&mut app, OperationKind::NewArchive));
    app.operation.commit_description = "Valid description".into();
    app.operation.commit_name = "not valid".into();
    assert!(!action_enabled(&mut app, OperationKind::NewArchive));
    app.operation.commit_name.clear();
    assert!(action_enabled(&mut app, OperationKind::NewArchive));
}

#[test]
fn new_archive_metadata_counters_and_editor_fill_available_space() {
    fn collect_text(shape: &egui::Shape, texts: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(text) => texts.push(text.galley.job.text.clone()),
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    collect_text(shape, texts);
                }
            }
            _ => {}
        }
    }

    for (dark, scale, size) in [
        (false, 1.0, [500.0, 300.0]),
        (true, 2.0, [1000.0, 600.0]),
        (false, 1.25, [700.0, 500.0]),
    ] {
        let context = egui::Context::default();
        context.set_visuals(if dark {
            egui::Visuals::dark()
        } else {
            egui::Visuals::light()
        });
        context.set_zoom_factor(scale);
        let mut app = ZargApp {
            operation: form(OperationKind::NewArchive, ""),
            ..Default::default()
        };
        app.operation.new_archive_tab = NewArchiveTab::Metadata;
        app.operation.commit_name = "backup".into();
        app.operation.commit_description = "é".repeat(12);
        let output = context.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(size[0], size[1]),
                )),
                ..Default::default()
            },
            |ui| {
                let available = ui.available_rect_before_wrap();
                app.render_new_archive_tab_contents(ui);
                let editor = ui
                    .ctx()
                    .read_response(egui::Id::unique("new-archive-commit-description"))
                    .unwrap();
                assert!((editor.rect.right() - available.right()).abs() < 1.0);
                assert!((editor.rect.bottom() - available.bottom()).abs() < 1.0);
            },
        );
        let mut texts = Vec::new();
        for shape in &output.shapes {
            collect_text(&shape.shape, &mut texts);
        }
        output.drop_without_applying_deltas();
        assert!(texts.iter().any(|text| text == "58 remaining"));
        assert!(
            texts
                .iter()
                .any(|text| text == "Up to 8 lines; 128 characters per line")
        );
    }
}

#[test]
fn add_archive_unlock_tab_and_rows_follow_encrypted_commits() {
    let context = egui::Context::default();
    let mut app = ZargApp {
        operation: form(OperationKind::AddToArchive, "archive.zar"),
        ..Default::default()
    };
    run_frame(&context, |ui| {
        assert_eq!(app.render_add_archive_tabs(ui).len(), 6)
    });
    app.operation.input_paths.push("input".into());
    app.operation.commit_unlocks = vec![
        CommitUnlock {
            id: 1u32.to_le_bytes(),
            ..Default::default()
        },
        CommitUnlock {
            id: 2u32.to_le_bytes(),
            ..Default::default()
        },
    ];
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(700.0, 400.0));
    let mut checkbox = egui::Pos2::ZERO;
    for frame in 0..4 {
        let events = if frame < 2 {
            vec![]
        } else {
            vec![
                egui::Event::PointerMoved(checkbox),
                egui::Event::PointerButton {
                    pos: checkbox,
                    button: egui::PointerButton::Primary,
                    pressed: frame == 2,
                    modifiers: egui::Modifiers::NONE,
                },
            ]
        };
        context
            .run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |ui| {
                    assert_eq!(app.render_add_archive_tabs(ui).len(), 7);
                    let rows = app.render_add_archive_unlock(ui);
                    assert_eq!(rows.len(), 2);
                    checkbox = rows[0].0.rect.center();
                    assert!(rows[0].1.rect.right() < rows[0].2.rect.left());
                    assert!(rows[0].2.rect.top() < rows[1].2.rect.top());
                },
            )
            .drop_without_applying_deltas();
    }
    assert!(app.operation.commit_unlocks[0].selected);
    assert!(!app.operation.commit_unlocks[1].selected);
    assert!(!action_enabled(&mut app, OperationKind::AddToArchive));
    app.operation.commit_unlocks[0].password = "first".into();
    assert!(action_enabled(&mut app, OperationKind::AddToArchive));
    let passwords = app.operation.unlock_passwords().unwrap();
    assert_eq!(
        passwords.password_for(&1u32.to_le_bytes()),
        Some(b"first".as_slice())
    );
    assert_eq!(passwords.password_for(&2u32.to_le_bytes()), None);
}

#[test]
fn add_archive_tabs_switch_and_preserve_values() {
    let context = egui::Context::default();
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("archive.zar");
    operations::create_archive(archive.to_str().unwrap(), &[]).unwrap();
    let mut app = ZargApp {
        operation: form(OperationKind::AddToArchive, "archive.zar"),
        ..Default::default()
    };
    app.operation.input_paths.push("input.txt".into());
    app.operation.compression_level = "9".into();
    app.operation.metadata = true;
    app.operation.dates = true;
    app.operation.special_files = true;
    app.operation.strict = true;
    app.operation.verbose = true;
    app.operation.include_files = "*.rs".into();
    app.operation.commit_name = "addition".into();
    app.operation.commit_description = "Added files".into();
    app.operation.commit_unlocks.push(CommitUnlock {
        id: 1u32.to_le_bytes(),
        selected: true,
        password: "old".into(),
    });
    app.operation.password_is_set = true;
    app.operation.password = "new".into();
    app.operation.password_confirm = "different".into();

    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(700.0, 700.0));
    for (index, expected) in AddArchiveTab::ALL
        .into_iter()
        .enumerate()
        .skip(1)
        .chain([(0, AddArchiveTab::Files)])
    {
        let mut position = egui::Pos2::ZERO;
        for frame in 0..4 {
            let events = if frame < 2 {
                Vec::new()
            } else {
                vec![
                    egui::Event::PointerMoved(position),
                    egui::Event::PointerButton {
                        pos: position,
                        button: egui::PointerButton::Primary,
                        pressed: frame == 2,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]
            };
            context
                .run_ui(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        position = app.render_add_archive_tabs(ui)[index].rect.center();
                        app.render_add_archive_tab_contents(ui);
                    },
                )
                .drop_without_applying_deltas();
        }
        assert_eq!(app.operation.add_archive_tab, expected);
        assert_eq!(app.operation.input_paths, [PathBuf::from("input.txt")]);
        assert_eq!(app.operation.compression_level, "9");
        assert!(app.operation.metadata);
        assert!(app.operation.dates);
        assert!(app.operation.special_files);
        assert!(app.operation.strict);
        assert!(app.operation.verbose);
        assert_eq!(app.operation.include_files, "*.rs");
        assert_eq!(app.operation.commit_name, "addition");
        assert_eq!(app.operation.commit_description, "Added files");
        assert_eq!(app.operation.commit_unlocks[0].password, "old");
        assert_eq!(app.operation.password, "new");
        assert!(!action_enabled(&mut app, OperationKind::AddToArchive));
    }
    app.operation.password_confirm = "new".into();
    assert!(action_enabled(&mut app, OperationKind::AddToArchive));
    app.close_operation();
    app.archive = archive.to_string_lossy().into_owned();
    app.show_operation_now(OperationKind::AddToArchive);
    assert_eq!(app.operation.add_archive_tab, AddArchiveTab::Files);
    assert_eq!(app.operation.compression_level, "9");
    assert!(app.operation.commit_name.is_empty());
    assert!(app.operation.commit_description.is_empty());
    assert!(
        app.operation.metadata
            && app.operation.dates
            && app.operation.special_files
            && app.operation.strict
            && app.operation.verbose
    );
}

#[test]
fn add_archive_metadata_limits_paste_and_disables_invalid_names() {
    let context = egui::Context::default();
    let mut app = ZargApp {
        operation: form(OperationKind::AddToArchive, "archive.zar"),
        ..Default::default()
    };
    app.operation.input_paths.push("input".into());
    app.operation.add_archive_tab = AddArchiveTab::Metadata;
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(700.0, 500.0));
    for (field, pasted, type_after_paste) in [
        ("new-archive-commit-name", "a".repeat(80), true),
        (
            "new-archive-commit-description",
            (0..8)
                .map(|_| "é".repeat(128))
                .collect::<Vec<_>>()
                .join("\n"),
            false,
        ),
    ] {
        context
            .run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ui| {
                    app.render_add_archive_tab_contents(ui);
                    ui.memory_mut(|memory| memory.request_focus(egui::Id::unique(field)));
                },
            )
            .drop_without_applying_deltas();
        context
            .run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events: vec![egui::Event::Paste(pasted.clone())],
                    ..Default::default()
                },
                |ui| app.render_add_archive_tab_contents(ui),
            )
            .drop_without_applying_deltas();
        if type_after_paste {
            context
                .run_ui(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        events: vec![egui::Event::Text("x".into())],
                        ..Default::default()
                    },
                    |ui| app.render_add_archive_tab_contents(ui),
                )
                .drop_without_applying_deltas();
        }
    }
    assert_eq!(app.operation.commit_name, "a".repeat(64));
    assert_eq!(
        app.operation.commit_description,
        (0..8)
            .map(|_| "é".repeat(128))
            .collect::<Vec<_>>()
            .join("\n")
    );
    assert!(action_enabled(&mut app, OperationKind::AddToArchive));
    app.operation.commit_description = "é".repeat(129);
    assert!(!action_enabled(&mut app, OperationKind::AddToArchive));
    app.operation.commit_description = (0..9).map(|_| "x").collect::<Vec<_>>().join("\n");
    assert!(!action_enabled(&mut app, OperationKind::AddToArchive));
    app.operation.commit_description = "Valid description".into();
    app.operation.commit_name = "invalid name".into();
    assert!(!action_enabled(&mut app, OperationKind::AddToArchive));
    app.operation.add_archive_tab = AddArchiveTab::Files;
    assert!(!action_enabled(&mut app, OperationKind::AddToArchive));
    app.operation.commit_name.clear();
    assert!(action_enabled(&mut app, OperationKind::AddToArchive));
}

#[test]
fn add_archive_files_list_fills_space_and_buttons_work() {
    for height in [360.0, 600.0] {
        let context = egui::Context::default();
        let mut app = ZargApp {
            operation: form(OperationKind::AddToArchive, "archive.zar"),
            ..Default::default()
        };
        app.operation.input_paths = (0..30)
            .map(|i| PathBuf::from(format!("file-{i}.txt")))
            .collect();
        app.operation
            .selected_input_paths
            .insert(PathBuf::from("file-0.txt"));
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(500.0, height));
        let mut position = egui::Pos2::ZERO;
        for frame in 0..4 {
            let events = if frame < 2 {
                Vec::new()
            } else {
                vec![
                    egui::Event::PointerMoved(position),
                    egui::Event::PointerButton {
                        pos: position,
                        button: egui::PointerButton::Primary,
                        pressed: frame == 2,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]
            };
            context
                .run_ui(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            let available = ui.available_rect_before_wrap();
                            let (list, buttons) = app.render_add_archive_files(ui);
                            assert!((list.top() - available.top()).abs() < 1.0);
                            assert!((buttons[0].rect.bottom() - available.bottom()).abs() < 2.0);
                            assert!(list.bottom() <= buttons[0].rect.top());
                            assert!(list.height() > height - 60.0);
                            position = buttons[1].rect.center();
                        });
                    },
                )
                .drop_without_applying_deltas();
        }
        assert_eq!(app.operation.input_paths.len(), 29);
        assert!(
            !app.operation
                .input_paths
                .contains(&PathBuf::from("file-0.txt"))
        );
        assert!(app.operation.selected_input_paths.is_empty());
        for frame in 0..4 {
            let events = if frame < 2 {
                Vec::new()
            } else {
                vec![
                    egui::Event::PointerMoved(position),
                    egui::Event::PointerButton {
                        pos: position,
                        button: egui::PointerButton::Primary,
                        pressed: frame == 2,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]
            };
            context
                .run_ui(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            let (_, buttons) = app.render_add_archive_files(ui);
                            assert!(!buttons[1].enabled());
                            position = buttons[2].rect.center();
                        });
                    },
                )
                .drop_without_applying_deltas();
        }
        assert!(app.operation.input_paths.is_empty());
        assert!(!action_enabled(&mut app, OperationKind::AddToArchive));
    }
}

fn action_enabled(app: &mut ZargApp, kind: OperationKind) -> bool {
    let context = egui::Context::default();
    let mut enabled = false;
    run_frame(&context, |ui| {
        enabled = app.render_operation_actions(ui, kind).unwrap().enabled();
    });
    enabled
}

#[test]
fn list_and_extract_disable_invalid_commit_ranges() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("archive.zar");
    std::fs::write(&archive, b"archive").unwrap();
    for kind in [OperationKind::ListArchive, OperationKind::ExtractArchive] {
        let mut app = ZargApp {
            operation: form(kind, archive.to_str().unwrap()),
            ..Default::default()
        };
        app.operation.destination = directory.path().to_string_lossy().into_owned();
        app.operation.commit_ids = vec!["first".into(), "second".into()];
        app.operation.first_commit = "second".into();
        app.operation.to = "first".into();
        assert!(!action_enabled(&mut app, kind));
        app.operation.to = "second".into();
        assert!(action_enabled(&mut app, kind));
        app.operation.to.clear();
        assert!(action_enabled(&mut app, kind));
    }
}

#[test]
fn undo_action_allows_a_staged_rewrite_with_one_commit() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("archive.zar");
    std::fs::write(&archive, b"archive").unwrap();
    let mut app = ZargApp {
        operation: form(OperationKind::UndoCommits, archive.to_str().unwrap()),
        read_archive: archive.to_string_lossy().into_owned(),
        has_unsaved_changes: true,
        ..Default::default()
    };
    app.operation.commit_ids = vec!["first".into()];
    app.rewrite_snapshots.push(RewriteSnapshot {
        directory: tempfile::tempdir().unwrap(),
        dirty: false,
        password: None,
        passwords: BTreeMap::new(),
    });
    app.operation.undo_commits = 1;
    assert!(action_enabled(&mut app, OperationKind::UndoCommits));
    app.operation.undo_commits = 2;
    assert!(!action_enabled(&mut app, OperationKind::UndoCommits));
    app.operation.undo_commits = 3;
    assert!(!action_enabled(&mut app, OperationKind::UndoCommits));
}

#[test]
fn action_buttons_validate_inputs_and_passwords() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("archive.zar");
    std::fs::write(&archive, b"archive").unwrap();
    let archive = archive.to_str().unwrap();
    let mut app = ZargApp {
        operation: form(OperationKind::AddToArchive, archive),
        ..Default::default()
    };
    assert!(!action_enabled(&mut app, OperationKind::AddToArchive));
    app.operation.input_paths.push("input".into());
    assert!(action_enabled(&mut app, OperationKind::AddToArchive));
    app.operation.password = "secret".into();
    app.operation.password_confirm = "different".into();
    assert!(!action_enabled(&mut app, OperationKind::AddToArchive));
    app.operation.password.clear();
    app.operation.password_confirm.clear();
    assert!(action_enabled(&mut app, OperationKind::AddToArchive));
    app.operation.password_is_set = true;
    assert!(!action_enabled(&mut app, OperationKind::AddToArchive));
    app.operation.password = "secret".into();
    app.operation.password_confirm = "different".into();
    assert!(!action_enabled(&mut app, OperationKind::AddToArchive));
    app.operation.password_confirm = "secret".into();
    assert!(action_enabled(&mut app, OperationKind::AddToArchive));

    app.operation = form(OperationKind::ExtractArchive, archive);
    app.operation.destination = directory.path().to_string_lossy().into_owned();
    assert!(action_enabled(&mut app, OperationKind::ExtractArchive));
    app.operation.destination.clear();
    assert!(!action_enabled(&mut app, OperationKind::ExtractArchive));
    app.operation = form(OperationKind::TestArchive, archive);
    assert!(action_enabled(&mut app, OperationKind::TestArchive));
    app.operation.archive.clear();
    assert!(!action_enabled(&mut app, OperationKind::TestArchive));

    app.operation = form(OperationKind::CustomMetadata, archive);
    assert!(!action_enabled(&mut app, OperationKind::CustomMetadata));
    app.operation.meta_new.push(("key".into(), "value".into()));
    assert!(action_enabled(&mut app, OperationKind::CustomMetadata));
    app.operation = form(OperationKind::UndoCommits, archive);
    app.operation.undo_commits = 1;
    assert!(!action_enabled(&mut app, OperationKind::UndoCommits));
    app.operation.undo_commits = 3;
    assert!(!action_enabled(&mut app, OperationKind::UndoCommits));

    app.operation = form(OperationKind::RemoveCommits, archive);
    assert!(!action_enabled(&mut app, OperationKind::RemoveCommits));
    app.operation.to_id = "middle".into();
    assert!(action_enabled(&mut app, OperationKind::RemoveCommits));
    app.operation.from_id = "last".into();
    assert!(!action_enabled(&mut app, OperationKind::RemoveCommits));
    app.operation = form(OperationKind::JoinCommits, archive);
    assert!(action_enabled(&mut app, OperationKind::JoinCommits));
    app.operation.to_id = "first".into();
    assert!(!action_enabled(&mut app, OperationKind::JoinCommits));
    app.operation = form(OperationKind::ChangeCommits, archive);
    assert!(!action_enabled(&mut app, OperationKind::ChangeCommits));
    app.operation.transform_action = 3;
    app.operation.details_commit_id = "first".into();
    app.operation.commit_details = BTreeMap::from([("first".into(), (None, None))]);
    assert!(!action_enabled(&mut app, OperationKind::ChangeCommits));
    app.operation.commit_name = "release_1".into();
    assert!(action_enabled(&mut app, OperationKind::ChangeCommits));
    app.operation.commit_name = "not valid".into();
    assert!(!action_enabled(&mut app, OperationKind::ChangeCommits));
    app.operation.transform_action = 0;
    app.operation.password = "secret".into();
    app.operation.password_confirm = "secret".into();
    assert!(action_enabled(&mut app, OperationKind::ChangeCommits));
    app.operation.transform_action = 1;
    app.operation.transform_strict = true;
    assert!(!action_enabled(&mut app, OperationKind::ChangeCommits));
    app.operation.existing_password = "old".into();
    assert!(action_enabled(&mut app, OperationKind::ChangeCommits));
    app.operation = form(OperationKind::NewArchive, "");
    assert!(action_enabled(&mut app, OperationKind::NewArchive));
    app.operation.password = "secret".into();
    app.operation.password_confirm = "different".into();
    assert!(!action_enabled(&mut app, OperationKind::NewArchive));
    app.operation.password_confirm = "secret".into();
    assert!(action_enabled(&mut app, OperationKind::NewArchive));
    app.operation.password_is_set = true;
    app.operation.password.clear();
    app.operation.password_confirm.clear();
    assert!(!action_enabled(&mut app, OperationKind::NewArchive));
    app.operation = form(OperationKind::ListArchive, archive);
    assert!(action_enabled(&mut app, OperationKind::ListArchive));
    let context = egui::Context::default();
    run_frame(&context, |ui| {
        assert!(
            app.render_operation_actions(ui, OperationKind::RemoveEntries)
                .is_none()
        );
    });
}

#[test]
fn commit_details_worker_updates_selected_commit_without_changing_its_id_or_contents() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("contents.txt");
    let archive = directory.path().join("archive.zar");
    std::fs::write(&input, b"unchanged file contents").unwrap();
    operations::create_archive(archive.to_str().unwrap(), &[input]).unwrap();
    let before = operations::info_archive(archive.to_str().unwrap(), false).unwrap();
    let commit_id = format!("{:08x}", u32::from_le_bytes(before[0].id));

    let mut edit = form(OperationKind::ChangeCommits, archive.to_str().unwrap());
    edit.transform_action = 3;
    edit.commit_ids = vec![commit_id.clone()];
    edit.details_commit_id = commit_id.clone();
    edit.commit_details = commit_details(&before);
    edit.commit_name = "release_1".into();
    edit.commit_description = "Metadata only".into();
    let (events, _event_rx) = mpsc::channel();
    let (_answers, answer_rx) = mpsc::channel();
    let progress = UiProgress {
        events: events.clone(),
        answers: Arc::new(Mutex::new(answer_rx)),
        cancellation: None,
        limit_status_updates: false,
        last_status_update: Mutex::new(None),
    };
    let job = build_job(
        OperationKind::ChangeCommits,
        edit,
        events,
        progress,
        None,
        ExtractionChecksum::Always,
    )
    .unwrap();
    job().unwrap();

    let after = operations::info_archive(archive.to_str().unwrap(), false).unwrap();
    assert_eq!(after[0].id, before[0].id);
    assert_eq!(after[0].name.as_deref(), Some("release_1"));
    assert_eq!(after[0].description.as_deref(), Some("Metadata only"));
    let contents = operations::list_archive(archive.to_str().unwrap(), None, None).unwrap();
    assert_eq!(contents.len(), 1);
    assert_eq!(contents.iter().next().unwrap().0.as_str(), "contents.txt");
}

#[test]
fn cancel_button_remembers_add_settings_without_inputs_or_password() {
    let context = egui::Context::default();
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("archive.zar");
    operations::create_archive(archive.to_str().unwrap(), &[]).unwrap();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(500.0, 360.0));
    let mut app = ZargApp {
        operation: form(OperationKind::AddToArchive, "archive.zar"),
        ..Default::default()
    };
    app.operation.compression_level = "7".into();
    app.operation.input_paths.push("input".into());
    app.operation.password = "secret".into();
    let mut cancel_position = egui::Pos2::ZERO;
    for frame in 0..4 {
        let events = if frame < 2 {
            Vec::new()
        } else {
            vec![
                egui::Event::PointerMoved(cancel_position),
                egui::Event::PointerButton {
                    pos: cancel_position,
                    button: egui::PointerButton::Primary,
                    pressed: frame == 2,
                    modifiers: egui::Modifiers::NONE,
                },
            ]
        };
        let input = egui::RawInput {
            screen_rect: Some(screen),
            events,
            ..Default::default()
        };
        context
            .run_ui(input, |ui| {
                egui::Panel::bottom("operation-actions")
                    .default_size(ui.spacing().interact_size.y.max(16.0) + 24.0)
                    .show(ui, |ui| {
                        let right = ui.max_rect().right();
                        let response = app
                            .render_operation_actions(ui, OperationKind::AddToArchive)
                            .unwrap();
                        cancel_position = egui::pos2(
                            (right + response.rect.right()) / 2.0,
                            response.rect.center().y,
                        );
                    });
            })
            .drop_without_applying_deltas();
    }
    assert!(app.operation.kind.is_none(), "Cancel was not clicked");
    app.archive = archive.to_string_lossy().into_owned();
    app.show_operation_now(OperationKind::AddToArchive);
    assert_eq!(app.operation.compression_level, "7");
    assert!(app.operation.input_paths.is_empty());
    assert!(app.operation.password.is_empty());
}

#[test]
fn closing_operation_viewport_remembers_add_settings() {
    let context = egui::Context::default();
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("archive.zar");
    operations::create_archive(archive.to_str().unwrap(), &[]).unwrap();
    let mut app = ZargApp {
        operation: form(OperationKind::AddToArchive, "archive.zar"),
        ..Default::default()
    };
    app.operation.compression_level = "5".into();
    let mut input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1000.0, 1000.0),
        )),
        ..Default::default()
    };
    input
        .viewports
        .get_mut(&egui::ViewportId::ROOT)
        .unwrap()
        .events
        .push(egui::ViewportEvent::Close);
    context
        .run_ui(input, |ui| app.render_operation_dialog(ui.ctx()))
        .drop_without_applying_deltas();
    assert!(app.operation.kind.is_none());
    app.archive = archive.to_string_lossy().into_owned();
    app.show_operation_now(OperationKind::AddToArchive);
    assert_eq!(app.operation.compression_level, "5");
}

#[test]
fn operation_dialogs_render_every_tab_state() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("archive.zar");
    let input = directory.path().join("input.txt");
    std::fs::write(&input, b"content").unwrap();
    operations::create_archive(archive.to_str().unwrap(), std::slice::from_ref(&input)).unwrap();

    let mut empty = ZargApp::default();
    run_frame(&egui::Context::default(), |ui| {
        empty.render_operation_dialog(ui.ctx())
    });
    empty.operation.kind = Some(OperationKind::RemoveEntries);
    run_frame(&egui::Context::default(), |ui| {
        empty.render_operation_dialog(ui.ctx())
    });

    for (kind, key, legacy_size) in [
        (OperationKind::JoinCommits, "operation-join", [440.0, 180.0]),
        (OperationKind::JoinCommits, "operation-join", [440.0, 200.0]),
        (
            OperationKind::CustomMetadata,
            "operation-metadata",
            [440.0, 180.0],
        ),
        (
            OperationKind::CustomMetadata,
            "operation-metadata",
            [440.0, 210.0],
        ),
        (
            OperationKind::ChangeCommits,
            "operation-change-commits",
            [560.0, 400.0],
        ),
    ] {
        let context = egui::Context::default();
        let mut app = ZargApp {
            operation: form(kind, archive.to_str().unwrap()),
            ..Default::default()
        };
        app.dialog_sizes.insert(key.into(), legacy_size);
        run_frame(&context, |ui| app.render_operation_dialog(ui.ctx()));
    }

    for tab in NewArchiveTab::ALL {
        let context = egui::Context::default();
        let mut app = ZargApp {
            operation: form(OperationKind::NewArchive, archive.to_str().unwrap()),
            ..Default::default()
        };
        app.operation.input_paths.push(input.clone());
        app.operation.new_archive_tab = tab;
        app.operation.password_is_set = true;
        app.operation.password = "StrongPassword9!".into();
        app.operation.password_confirm = app.operation.password.clone();
        run_frame(&context, |ui| app.render_operation_dialog(ui.ctx()));
        assert_eq!(app.operation.new_archive_tab, tab);
    }

    for tab in AddArchiveTab::ALL {
        let context = egui::Context::default();
        let mut app = ZargApp {
            operation: form(OperationKind::AddToArchive, archive.to_str().unwrap()),
            ..Default::default()
        };
        app.operation.input_paths.push(input.clone());
        app.operation.add_archive_tab = tab;
        app.operation.commit_unlocks.push(CommitUnlock {
            id: 1_u32.to_le_bytes(),
            selected: true,
            password: "commit-password".into(),
        });
        app.operation.password_is_set = true;
        app.operation.password = "StrongPassword9!".into();
        app.operation.password_confirm = app.operation.password.clone();
        run_frame(&context, |ui| app.render_operation_dialog(ui.ctx()));
        assert_eq!(app.operation.add_archive_tab, tab);
    }

    for tab in ExtractTab::ALL {
        let context = egui::Context::default();
        let mut app = ZargApp {
            operation: form(OperationKind::ExtractArchive, archive.to_str().unwrap()),
            ..Default::default()
        };
        app.operation.destination = directory.path().to_string_lossy().into_owned();
        app.operation.extract_has_encrypted_commits = true;
        app.operation.extract_tab = tab;
        run_frame(&context, |ui| app.render_operation_dialog(ui.ctx()));
        assert_eq!(app.operation.extract_tab, tab);
    }
}

#[test]
fn operation_dropdowns_and_metadata_rows_are_interactive() {
    fn frame(
        context: &egui::Context,
        app: &mut ZargApp,
        kind: OperationKind,
        events: Vec<egui::Event>,
    ) -> Vec<(String, egui::Pos2)> {
        let output = context.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000.0, 900.0),
                )),
                events,
                ..Default::default()
            },
            |ui| app.render_operation_fields(ui, kind),
        );
        let mut texts = Vec::new();
        for shape in &output.shapes {
            collect_text_positions(&shape.shape, &mut texts);
        }
        output.drop_without_applying_deltas();
        texts
    }

    fn click(context: &egui::Context, app: &mut ZargApp, kind: OperationKind, pos: egui::Pos2) {
        for pressed in [true, false] {
            frame(
                context,
                app,
                kind,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
    }

    fn select(
        context: &egui::Context,
        app: &mut ZargApp,
        kind: OperationKind,
        current: &str,
        choice: &str,
    ) {
        let current = frame(context, app, kind, vec![])
            .into_iter()
            .find(|(text, _)| text == current)
            .unwrap_or_else(|| panic!("missing selected option {current:?}"))
            .1;
        click(context, app, kind, current);
        let choice = frame(context, app, kind, vec![])
            .into_iter()
            .find(|(text, _)| text == choice)
            .unwrap_or_else(|| panic!("missing dropdown option {choice:?}"))
            .1;
        click(context, app, kind, choice);
    }

    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("archive.zar");
    std::fs::write(&archive, b"archive").unwrap();
    let encrypted = std::collections::BTreeSet::from([
        "first".to_owned(),
        "middle".to_owned(),
        "last".to_owned(),
    ]);

    let context = egui::Context::default();
    let mut app = ZargApp {
        operation: form(OperationKind::RemoveCommits, archive.to_str().unwrap()),
        ..Default::default()
    };
    app.operation.encrypted_commit_ids = encrypted.clone();
    app.operation
        .archive_passwords
        .insert(1_u32.to_le_bytes(), "verified".into());
    select(
        &context,
        &mut app,
        OperationKind::RemoveCommits,
        "first",
        "middle",
    );
    select(
        &context,
        &mut app,
        OperationKind::RemoveCommits,
        "last",
        "last",
    );
    assert_eq!(app.operation.from_id, "middle");

    let context = egui::Context::default();
    let mut app = ZargApp {
        operation: form(OperationKind::JoinCommits, archive.to_str().unwrap()),
        ..Default::default()
    };
    app.operation.encrypted_commit_ids = encrypted.clone();
    select(
        &context,
        &mut app,
        OperationKind::JoinCommits,
        "first",
        "middle",
    );
    select(
        &context,
        &mut app,
        OperationKind::JoinCommits,
        "last",
        "last",
    );
    select(
        &context,
        &mut app,
        OperationKind::JoinCommits,
        "8 MB",
        "16 MB",
    );
    select(&context, &mut app, OperationKind::JoinCommits, "3", "-7");
    assert_eq!(app.operation.from_id, "middle");

    let context = egui::Context::default();
    let mut app = ZargApp {
        operation: form(OperationKind::ChangeCommits, archive.to_str().unwrap()),
        ..Default::default()
    };
    app.operation.encrypted_commit_ids = encrypted.clone();
    select(
        &context,
        &mut app,
        OperationKind::ChangeCommits,
        "Encrypt",
        "Change encryption",
    );
    select(
        &context,
        &mut app,
        OperationKind::ChangeCommits,
        "AES-256-GCM",
        "ChaCha20-Poly1305",
    );
    select(
        &context,
        &mut app,
        OperationKind::ChangeCommits,
        "Header and data",
        "Data only",
    );
    select(
        &context,
        &mut app,
        OperationKind::ChangeCommits,
        "first",
        "middle",
    );
    select(
        &context,
        &mut app,
        OperationKind::ChangeCommits,
        "last",
        "last",
    );
    assert_eq!(app.operation.transform_action, 2);
    select(
        &context,
        &mut app,
        OperationKind::ChangeCommits,
        "Change encryption",
        "Decrypt",
    );

    let context = egui::Context::default();
    let mut app = ZargApp {
        operation: form(OperationKind::ListArchive, archive.to_str().unwrap()),
        ..Default::default()
    };
    app.operation.password_is_set = true;
    select(
        &context,
        &mut app,
        OperationKind::ListArchive,
        "last",
        "middle",
    );

    let context = egui::Context::default();
    let mut app = ZargApp {
        operation: form(OperationKind::ExtractArchive, archive.to_str().unwrap()),
        ..Default::default()
    };
    app.operation.encrypted_commit_ids = encrypted;
    select(
        &context,
        &mut app,
        OperationKind::ExtractArchive,
        "first",
        "middle",
    );
    select(
        &context,
        &mut app,
        OperationKind::ExtractArchive,
        "last",
        "last",
    );
    select(
        &context,
        &mut app,
        OperationKind::ExtractArchive,
        "Error",
        "Rename",
    );
    select(
        &context,
        &mut app,
        OperationKind::ExtractArchive,
        "Overwrite",
        "Skip",
    );

    let context = egui::Context::default();
    let mut app = ZargApp {
        operation: form(OperationKind::CustomMetadata, archive.to_str().unwrap()),
        ..Default::default()
    };
    app.operation.meta_items = vec![("existing".into(), "old".into(), "value".into(), false)];
    app.operation.meta_new = vec![("zar.reserved".into(), "x".repeat(1025))];
    let texts = frame(&context, &mut app, OperationKind::CustomMetadata, vec![]);
    let remove = texts.iter().find(|(text, _)| text == "Remove").unwrap().1;
    click(&context, &mut app, OperationKind::CustomMetadata, remove);
    assert!(app.operation.meta_items[0].3);
    let undo = frame(&context, &mut app, OperationKind::CustomMetadata, vec![])
        .into_iter()
        .find(|(text, _)| text == "Undo")
        .unwrap()
        .1;
    click(&context, &mut app, OperationKind::CustomMetadata, undo);
    assert!(!app.operation.meta_items[0].3);
    let add = frame(&context, &mut app, OperationKind::CustomMetadata, vec![])
        .into_iter()
        .find(|(text, _)| text == "Add another entry")
        .unwrap()
        .1;
    click(&context, &mut app, OperationKind::CustomMetadata, add);
    assert_eq!(app.operation.meta_new.len(), 2);

    let context = egui::Context::default();
    let mut app = ZargApp {
        operation: form(OperationKind::NewArchive, ""),
        ..Default::default()
    };
    app.operation
        .input_paths
        .push(directory.path().join("input.txt"));
    app.operation.new_archive_tab = NewArchiveTab::Encryption;
    app.operation.password_is_set = true;
    run_frame(&context, |ui| {
        app.render_operation_fields(ui, OperationKind::NewArchive)
    });
    select(
        &context,
        &mut app,
        OperationKind::NewArchive,
        "AES-256-GCM",
        "ChaCha20-Poly1305",
    );
    select(
        &context,
        &mut app,
        OperationKind::NewArchive,
        "Header and data",
        "Header only",
    );
    app.operation.new_archive_tab = NewArchiveTab::General;
    app.operation.compression_level = "5".into();
    app.operation.block_size = "8M".into();
    select(&context, &mut app, OperationKind::NewArchive, "5", "-7");
    select(
        &context,
        &mut app,
        OperationKind::NewArchive,
        "8 MB",
        "16 MB",
    );

    let context = egui::Context::default();
    let mut app = ZargApp {
        operation: form(OperationKind::AddToArchive, archive.to_str().unwrap()),
        ..Default::default()
    };
    app.operation.input_archive_folder = Some(ArchivePath::new("source").unwrap());
    app.operation.add_archive_tab = AddArchiveTab::Files;
    app.operation
        .input_paths
        .push(directory.path().join("input.txt"));
    run_frame(&context, |ui| {
        app.render_operation_fields(ui, OperationKind::AddToArchive)
    });
    app.operation.add_archive_tab = AddArchiveTab::Compression;
    run_frame(&context, |ui| {
        app.render_operation_fields(ui, OperationKind::AddToArchive)
    });

    let context = egui::Context::default();
    let mut app = ZargApp {
        operation: form(OperationKind::RemoveEntries, archive.to_str().unwrap()),
        ..Default::default()
    };
    run_frame(&context, |ui| {
        app.render_operation_fields(ui, OperationKind::RemoveEntries)
    });
}

#[test]
fn commit_details_editor_and_operation_actions_render_validation_states() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("archive.zar");
    std::fs::write(&archive, b"archive").unwrap();
    let context = egui::Context::default();
    let mut app = ZargApp {
        operation: form(OperationKind::ChangeCommits, archive.to_str().unwrap()),
        ..Default::default()
    };
    app.operation.transform_action = 3;
    app.operation.commit_ids = vec!["00000001".into()];
    app.operation.details_commit_id = "00000001".into();
    app.operation.encrypted_commit_ids.insert("00000001".into());
    app.operation.commit_details.insert(
        "00000001".into(),
        (Some("release".into()), Some("Notes".into())),
    );

    fn field_texts(context: &egui::Context, app: &mut ZargApp, kind: OperationKind) -> Vec<String> {
        let output = context.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000.0, 900.0),
                )),
                ..Default::default()
            },
            |ui| app.render_operation_fields(ui, kind),
        );
        let mut texts = Vec::new();
        for shape in &output.shapes {
            collect_text(&shape.shape, &mut texts);
        }
        output.drop_without_applying_deltas();
        texts
    }

    fn frame_positions(context: &egui::Context, app: &mut ZargApp) -> Vec<(String, egui::Pos2)> {
        let output = context.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000.0, 900.0),
                )),
                ..Default::default()
            },
            |ui| app.render_operation_fields(ui, OperationKind::ChangeCommits),
        );
        let mut texts = Vec::new();
        for shape in &output.shapes {
            collect_text_positions(&shape.shape, &mut texts);
        }
        output.drop_without_applying_deltas();
        texts
    }

    fn click(context: &egui::Context, app: &mut ZargApp, position: egui::Pos2) {
        for pressed in [true, false] {
            let output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1000.0, 900.0),
                    )),
                    events: vec![
                        egui::Event::PointerMoved(position),
                        egui::Event::PointerButton {
                            pos: position,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                    ..Default::default()
                },
                |ui| app.render_operation_fields(ui, OperationKind::ChangeCommits),
            );
            output.drop_without_applying_deltas();
        }
    }

    let texts = field_texts(&context, &mut app, OperationKind::ChangeCommits);
    assert!(
        texts
            .iter()
            .any(|text| text.contains("Unlock this commit to view"))
    );
    app.operation.details_commit_id.clear();
    let texts = field_texts(&context, &mut app, OperationKind::ChangeCommits);
    assert!(
        texts
            .iter()
            .any(|text| text.contains("Select a commit to edit"))
    );
    app.operation
        .archive_passwords
        .insert(1_u32.to_le_bytes(), "verified".into());
    let position = frame_positions(&context, &mut app)
        .into_iter()
        .find(|(text, _)| text == "Select commit")
        .unwrap()
        .1;
    click(&context, &mut app, position);
    let position = frame_positions(&context, &mut app)
        .into_iter()
        .find(|(text, _)| text == "00000001")
        .unwrap()
        .1;
    click(&context, &mut app, position);
    assert_eq!(app.operation.details_commit_id, "00000001");
    assert_eq!(app.operation.commit_name, "release");
    assert_eq!(app.operation.commit_description, "Notes");

    app.operation.details_commit_id = "00000001".into();
    app.operation.commit_name = "release".into();
    app.operation.commit_description = "Notes".into();
    let texts = field_texts(&context, &mut app, OperationKind::ChangeCommits);
    assert!(texts.iter().any(|text| text == "No changes to apply."));
    app.operation.commit_name = "invalid name".into();
    app.operation.commit_description = "x".repeat(129);
    let texts = field_texts(&context, &mut app, OperationKind::ChangeCommits);
    assert!(texts.iter().any(|text| text.contains("Name must be 1-64")));
    assert!(
        texts
            .iter()
            .any(|text| text.contains("Description allows up to 8 lines"))
    );

    fn action_texts(app: &mut ZargApp, kind: OperationKind) -> Vec<String> {
        let context = egui::Context::default();
        let output = context.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000.0, 400.0),
                )),
                ..Default::default()
            },
            |ui| {
                app.render_operation_actions(ui, kind);
            },
        );
        let mut texts = Vec::new();
        for shape in &output.shapes {
            collect_text(&shape.shape, &mut texts);
        }
        output.drop_without_applying_deltas();
        texts
    }

    app.operation = form(OperationKind::NewArchive, "");
    app.operation.password_is_set = true;
    app.operation.password = "first".into();
    app.operation.password_confirm = "different".into();
    app.operation.commit_name = "invalid name".into();
    app.operation.commit_description = "x".repeat(129);
    let texts = action_texts(&mut app, OperationKind::NewArchive);
    assert!(
        texts
            .iter()
            .any(|text| text.contains("Passwords do not match"))
    );
    assert!(texts.iter().any(|text| text.contains("Invalid name")));
    assert!(
        texts
            .iter()
            .any(|text| text.contains("Invalid description"))
    );
    app.operation.password.clear();
    app.operation.password_confirm.clear();
    let texts = action_texts(&mut app, OperationKind::NewArchive);
    assert!(texts.iter().any(|text| text.contains("Enter a password")));

    app.operation = form(OperationKind::AddToArchive, archive.to_str().unwrap());
    app.operation.commit_unlocks.push(CommitUnlock {
        id: 1_u32.to_le_bytes(),
        selected: true,
        password: String::new(),
    });
    app.operation.commit_name = "invalid name".into();
    app.operation.password_is_set = true;
    let texts = action_texts(&mut app, OperationKind::AddToArchive);
    assert!(texts.iter().any(|text| text.contains("Invalid name")));
    assert!(
        texts
            .iter()
            .any(|text| text.contains("Enter a password for every selected commit"))
    );

    app.operation = form(OperationKind::ListArchive, archive.to_str().unwrap());
    app.operation.first_commit = "last".into();
    app.operation.to = "first".into();
    let texts = action_texts(&mut app, OperationKind::ListArchive);
    assert!(
        texts
            .iter()
            .any(|text| text.contains("Last commit must not precede"))
    );
    app.operation.commit_pattern = Some("[".into());
    let texts = action_texts(&mut app, OperationKind::ListArchive);
    assert!(texts.iter().any(|text| text.contains("pattern")));
}

#[test]
fn standalone_operation_dialogs_render_progress_and_escape_states() {
    fn render_texts(
        app: &mut ZargApp,
        mut render: impl FnMut(&mut ZargApp, &mut egui::Ui),
    ) -> Vec<String> {
        let context = egui::Context::default();
        let output = context.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 400.0),
                )),
                ..Default::default()
            },
            |ui| render(app, ui),
        );
        let mut texts = Vec::new();
        for shape in &output.shapes {
            collect_text(&shape.shape, &mut texts);
        }
        output.drop_without_applying_deltas();
        texts
    }

    let mut app = ZargApp {
        operation: form(OperationKind::ExtractArchive, "archive.zar"),
        ..Default::default()
    };
    app.archive = "archive.zar".into();
    app.busy = true;
    app.progress = 0.5;
    app.progress_known = true;
    app.progress_message = "Extracting files".into();
    app.progress_done = 50;
    app.progress_total = 100;
    app.progress_summary = operations::InputSummary {
        files: 2,
        total_bytes: 100,
        ..Default::default()
    };
    app.progress_started = Some(Instant::now() - Duration::from_secs(5));
    let texts = render_texts(&mut app, |app, ui| app.render_extract_here_dialog(ui));
    assert!(
        texts
            .iter()
            .any(|text| text.contains("Extracting archive.zar")),
        "{texts:?}"
    );
    assert!(texts.iter().any(|text| text == "Extracting files"));
    assert!(texts.iter().any(|text| text == "Elapsed time:"));
    assert!(texts.iter().any(|text| text == "Remaining time:"));
    assert!(texts.iter().any(|text| text == "Files:"));
    assert!(!texts.iter().any(|text| text == "Warnings:"));

    app.warnings.push("Warning: incomplete archive data".into());
    let texts = render_texts(&mut app, |app, ui| app.render_extract_here_dialog(ui));
    assert!(texts.iter().any(|text| text == "Warnings:"));
    assert!(
        texts
            .iter()
            .any(|text| text.contains("Warning: incomplete archive data"))
    );

    app.progress_known = false;
    app.progress_message.clear();
    app.busy = false;
    let texts = render_texts(&mut app, |app, ui| app.render_extract_here_dialog(ui));
    assert!(texts.iter().any(|text| text == "Done"));

    let texts = render_texts(&mut app, |app, ui| app.render_convert_to_zar_dialog(ui));
    assert!(texts.iter().any(|text| text == "Converting to ZAR..."));
    assert!(texts.iter().any(|text| text == "Done"));
    assert!(texts.iter().any(|text| text == "Close"));

    let context = egui::Context::default();
    let mut escape = egui::RawInput::default();
    escape.events.push(egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    });

    context
        .run_ui(escape, |ui| app.render_standalone_extract_dialog(ui))
        .drop_without_applying_deltas();
    assert!(app.exit_requested);
    assert!(app.operation.kind.is_none());

    let texts = render_texts(&mut app, |app, ui| app.render_standalone_extract_dialog(ui));
    assert!(texts.iter().any(|text| text == "Destination:"));
}

#[test]
fn standalone_progress_shows_finished_errors_in_the_warning_pane() {
    let (events_tx, events_rx) = mpsc::channel();
    let (answer_tx, _answer_rx) = mpsc::channel();
    let mut app = ZargApp {
        extract_here_mode: true,
        archive: "archive.zip".into(),
        ..Default::default()
    };
    app.begin_worker(events_rx, answer_tx, "Extracting...");
    events_tx
        .send(UiEvent::Finished(Err("archive data is corrupt".into())))
        .unwrap();
    app.poll_worker(&egui::Context::default());
    assert_eq!(app.warnings, ["Error: archive data is corrupt".to_owned()]);

    let context = egui::Context::default();
    let output = context.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 400.0),
            )),
            ..Default::default()
        },
        |ui| app.render_extract_here_dialog(ui),
    );
    let mut texts = Vec::new();
    for shape in &output.shapes {
        collect_text(&shape.shape, &mut texts);
    }
    output.drop_without_applying_deltas();
    assert!(texts.iter().any(|text| text == "Warnings:"));
    assert!(
        texts
            .iter()
            .any(|text| text.contains("Error: archive data is corrupt"))
    );
    assert!(texts.iter().any(|text| text == "Close"));
}

#[test]
fn standalone_progress_keeps_successful_warnings_open() {
    let (events_tx, events_rx) = mpsc::channel();
    let (answer_tx, _answer_rx) = mpsc::channel();
    let mut app = ZargApp {
        extract_here_mode: true,
        archive: "archive.zip".into(),
        ..Default::default()
    };
    app.begin_worker(events_rx, answer_tx, "Extracting...");
    events_tx
        .send(UiEvent::Warning("Warning: archive has extra data".into()))
        .unwrap();
    events_tx
        .send(UiEvent::Finished(Ok("Extraction completed.".into())))
        .unwrap();
    app.poll_worker(&egui::Context::default());
    assert!(!app.exit_requested);
    assert_eq!(app.warnings, ["Warning: archive has extra data".to_owned()]);
}
