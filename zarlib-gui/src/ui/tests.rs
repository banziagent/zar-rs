use super::*;
use dialogs::benchmark::{BenchmarkSettings, run_benchmark};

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

#[test]
fn about_dialog_renders_product_and_version() {
    let context = egui::Context::default();
    let mut app = ZargApp {
        show_about: true,
        ..Default::default()
    };
    let input = || egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1000.0, 800.0),
        )),
        ..Default::default()
    };
    context
        .run_ui(input(), |ui| app.render_about_dialog(ui.ctx()))
        .drop_without_applying_deltas();
    let output = context.run_ui(input(), |ui| app.render_about_dialog(ui.ctx()));
    let mut texts = Vec::new();
    for shape in &output.shapes {
        collect_text(&shape.shape, &mut texts);
    }
    assert!(texts.iter().any(|text| text == "ZAR Archive Manager"));
    assert!(
        texts
            .iter()
            .any(|text| text == &format!("Version {}", env!("CARGO_PKG_VERSION")))
    );
    assert!(app.show_about);
}

#[test]
fn open_password_window_waits_for_main_window_and_retries_focus_once() {
    let context = egui::Context::default();
    context.set_embed_viewports(false);
    let viewport_id = egui::ViewportId::from_hash_of("open-archive-passwords");
    let (answers, _receiver) = mpsc::channel();
    let mut app = ZargApp {
        open_password_dialog: Some(OpenPasswordDialog {
            rows: Vec::new(),
            answers,
            error: None,
            busy: false,
            presentation_started: None,
            presented_at: None,
            delayed_focus_done: false,
            centered: false,
        }),
        ..Default::default()
    };

    for (time, shown, refocused) in [
        (0.0, false, false),
        (0.29, false, false),
        (0.31, true, false),
        (0.62, true, true),
        (0.9, true, false),
    ] {
        let mut input = egui::RawInput {
            time: Some(time),
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .focused = Some(true);
        input.viewports.insert(
            viewport_id,
            egui::ViewportInfo {
                focused: Some(true),
                ..Default::default()
            },
        );
        let output = context.run_ui(input, |ui| {
            app.render_open_password_dialog(ui.ctx());
            ui.ctx().show_viewport_deferred(
                viewport_id,
                egui::ViewportBuilder::default(),
                |_, _| {},
            );
        });
        let focus_requested = output.viewport_output[&viewport_id]
            .commands
            .iter()
            .any(|command| matches!(command, egui::ViewportCommand::Focus));
        output.drop_without_applying_deltas();
        assert_eq!(
            app.open_password_dialog
                .as_ref()
                .unwrap()
                .presented_at
                .is_some(),
            shown
        );
        assert_eq!(focus_requested, refocused, "time {time}");
    }
}

#[test]
fn open_password_window_skips_delayed_focus_when_app_is_unfocused() {
    let context = egui::Context::default();
    context.set_embed_viewports(false);
    let viewport_id = egui::ViewportId::from_hash_of("open-archive-passwords");
    let (answers, _receiver) = mpsc::channel();
    let mut app = ZargApp {
        open_password_dialog: Some(OpenPasswordDialog {
            rows: Vec::new(),
            answers,
            error: None,
            busy: false,
            presentation_started: Some(0.0),
            presented_at: Some(0.3),
            delayed_focus_done: false,
            centered: false,
        }),
        ..Default::default()
    };
    let mut input = egui::RawInput {
        time: Some(0.7),
        ..Default::default()
    };
    input
        .viewports
        .get_mut(&egui::ViewportId::ROOT)
        .unwrap()
        .focused = Some(false);
    input.viewports.insert(
        viewport_id,
        egui::ViewportInfo {
            focused: Some(false),
            ..Default::default()
        },
    );
    let output = context.run_ui(input, |ui| {
        app.render_open_password_dialog(ui.ctx());
        ui.ctx()
            .show_viewport_deferred(viewport_id, egui::ViewportBuilder::default(), |_, _| {});
    });
    let focus_requested = output.viewport_output[&viewport_id]
        .commands
        .iter()
        .any(|command| matches!(command, egui::ViewportCommand::Focus));
    output.drop_without_applying_deltas();
    assert!(!focus_requested);
    assert!(
        app.open_password_dialog
            .as_ref()
            .unwrap()
            .delayed_focus_done
    );
}

#[test]
fn menu_navigation_changes_view_and_opens_dialogs() {
    fn text_positions(shape: &egui::Shape, texts: &mut Vec<(String, egui::Pos2)>) {
        match shape {
            egui::Shape::Text(text) => texts.push((
                text.galley.job.text.clone(),
                text.pos + text.galley.size() * 0.5,
            )),
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    text_positions(shape, texts);
                }
            }
            _ => {}
        }
    }

    fn frame(
        context: &egui::Context,
        app: &mut ZargApp,
        events: Vec<egui::Event>,
    ) -> Vec<(String, egui::Pos2)> {
        let output = context.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000.0, 800.0),
                )),
                events,
                ..Default::default()
            },
            |ui| app.render_menus(ui),
        );
        let mut texts = Vec::new();
        for shape in &output.shapes {
            text_positions(&shape.shape, &mut texts);
        }
        output.drop_without_applying_deltas();
        texts
    }

    fn click(context: &egui::Context, app: &mut ZargApp, label: &str) {
        let texts = frame(context, app, Vec::new());
        let position = texts
            .iter()
            .find_map(|(text, position)| (text == label).then_some(*position))
            .unwrap_or_else(|| panic!("missing menu label {label:?}: {texts:?}"));
        for pressed in [true, false] {
            frame(
                context,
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
    }

    let context = egui::Context::default();
    let mut app = ZargApp {
        archive: "archive.zar".into(),
        read_archive: "archive.zar".into(),
        commit_ids: vec!["00000001".into(), "00000002".into()],
        entries: vec![
            ("first.txt".into(), EntryData::File(3)),
            ("second.txt".into(), EntryData::File(7)),
        ],
        visible_entry_indices: vec![0, 1],
        ..Default::default()
    };
    click(&context, &mut app, "File");
    let texts = frame(&context, &mut app, Vec::new());
    assert!(texts.iter().any(|(text, _)| text == "New archive"));
    assert!(texts.iter().any(|(text, _)| text == "Recent archives"));
    click(&context, &mut app, "New archive");
    assert_eq!(app.operation.kind, Some(OperationKind::NewArchive));
    app.operation = OperationForm::default();
    click(&context, &mut app, "Edit");
    click(&context, &mut app, "Select all");
    assert_eq!(app.selected.len(), 2);
    click(&context, &mut app, "Edit");
    click(&context, &mut app, "Invert selection");
    assert!(app.selected.is_empty());
    click(&context, &mut app, "Edit");
    click(&context, &mut app, "Select all");
    click(&context, &mut app, "Edit");
    click(&context, &mut app, "Clear selection");
    assert!(app.selected.is_empty());
    click(&context, &mut app, "View");
    click(&context, &mut app, "Details");
    assert_eq!(app.archive_view, ArchiveView::Details);
    assert!(
        app.icons
            .textures
            .borrow()
            .contains_key(&UiIcon::ViewDetails)
    );
    for (view, icon, label) in [
        (ArchiveView::Normal, UiIcon::ViewNormal, "Normal"),
        (ArchiveView::Compact, UiIcon::ViewCompact, "Compact"),
        (ArchiveView::Details, UiIcon::ViewDetails, "Details"),
        (
            ArchiveView::Structured,
            UiIcon::ViewStructured,
            "Structured",
        ),
    ] {
        click(&context, &mut app, "View");
        click(&context, &mut app, label);
        assert_eq!(app.archive_view, view);
        assert!(app.icons.textures.borrow().contains_key(&icon));
    }
    click(&context, &mut app, "View");
    click(&context, &mut app, "Uncompressed size");
    assert_eq!(app.sort_by, SortBy::UncompressedSize);
    click(&context, &mut app, "Tools");
    let tools = frame(&context, &mut app, Vec::new());
    let join_position = tools
        .iter()
        .find_map(|(text, position)| (text == "Join commits").then_some(*position))
        .unwrap();
    let diff_position = tools
        .iter()
        .find_map(|(text, position)| (text == "Diff commits").then_some(*position))
        .unwrap();
    assert!(diff_position.y > join_position.y);
    click(&context, &mut app, "Diff commits");
    assert!(app.diff_dialog.open);
    assert!(
        app.icons
            .textures
            .borrow()
            .contains_key(&UiIcon::DiffCommits)
    );
    assert_eq!(app.diff_dialog.from_id, "00000001");
    assert_eq!(app.diff_dialog.to_id, "00000002");
    app.diff_dialog.open = false;
    click(&context, &mut app, "Tools");
    click(&context, &mut app, "Settings...");
    assert!(app.show_settings);
    click(&context, &mut app, "Help");
    click(&context, &mut app, "About zarg");
    assert!(app.show_about);
}

#[test]
fn about_dialog_takes_focus_only_when_opened() {
    let context = egui::Context::default();
    let mut app = ZargApp {
        show_about: true,
        ..Default::default()
    };
    let other = egui::Id::unique("other-widget");
    context
        .run_ui(egui::RawInput::default(), |ui| {
            ui.memory_mut(|memory| memory.request_focus(other));
            app.render_about_dialog(ui.ctx());
            assert_ne!(ui.memory(|memory| memory.focused()), Some(other));
        })
        .drop_without_applying_deltas();
    context
        .run_ui(egui::RawInput::default(), |ui| {
            ui.memory_mut(|memory| memory.request_focus(other));
            app.render_about_dialog(ui.ctx());
            assert_eq!(ui.memory(|memory| memory.focused()), Some(other));
        })
        .drop_without_applying_deltas();
}

#[test]
fn closing_operation_error_dialog_clears_report() {
    let context = egui::Context::default();
    let mut app = ZargApp {
        report: Some("Archive could not be opened".to_owned()),
        ..Default::default()
    };
    let mut input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1000.0, 800.0),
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
        .run_ui(input, |ui| app.render_operation_error_dialog(ui.ctx()))
        .drop_without_applying_deltas();
    assert!(app.report.is_none());
}

#[test]
fn alt_c_closes_dialogs_and_cancels_their_actions() {
    fn frame(
        context: &egui::Context,
        app: &mut ZargApp,
        modifiers: egui::Modifiers,
        mut render: impl FnMut(&mut ZargApp, &egui::Context),
    ) {
        context
            .run_ui(egui::RawInput::default(), |ui| render(app, ui.ctx()))
            .drop_without_applying_deltas();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1000.0, 800.0),
            )),
            events: vec![egui::Event::Key {
                key: egui::Key::C,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            }],
            ..Default::default()
        };
        context
            .run_ui(input, |ui| render(app, ui.ctx()))
            .drop_without_applying_deltas();
    }

    let mut app = ZargApp {
        show_settings: true,
        ..Default::default()
    };
    frame(
        &egui::Context::default(),
        &mut app,
        egui::Modifiers::ALT | egui::Modifiers::CTRL,
        ZargApp::render_settings_dialog,
    );
    assert!(app.show_settings);
    frame(
        &egui::Context::default(),
        &mut app,
        egui::Modifiers::ALT,
        ZargApp::render_settings_dialog,
    );
    assert!(!app.show_settings);

    app.show_about = true;
    frame(
        &egui::Context::default(),
        &mut app,
        egui::Modifiers::ALT,
        ZargApp::render_about_dialog,
    );
    assert!(!app.show_about);
    app.report = Some("error".into());
    frame(
        &egui::Context::default(),
        &mut app,
        egui::Modifiers::ALT,
        ZargApp::render_operation_error_dialog,
    );
    assert!(app.report.is_none());

    app.show_operation(OperationKind::NewArchive);
    frame(
        &egui::Context::default(),
        &mut app,
        egui::Modifiers::ALT,
        ZargApp::render_operation_dialog,
    );
    assert!(app.operation.kind.is_none());

    app.pending_archive_switch = Some(ArchiveSwitchAction::New);
    frame(
        &egui::Context::default(),
        &mut app,
        egui::Modifiers::ALT,
        ZargApp::render_unsaved_archive_dialog,
    );
    assert!(app.pending_archive_switch.is_none());

    let (events_tx, events_rx) = mpsc::channel();
    let (answers_tx, answers_rx) = mpsc::channel();
    let cancellation = Arc::new(AtomicBool::new(false));
    app.worker = Some(WorkerChannels {
        events: events_rx,
        answers: answers_tx,
        cancellation: Some(Arc::clone(&cancellation)),
    });
    app.confirmation = Some("Overwrite?".into());
    frame(
        &egui::Context::default(),
        &mut app,
        egui::Modifiers::ALT,
        ZargApp::render_confirmation_dialog,
    );
    assert!(app.confirmation.is_none());
    assert_eq!(answers_rx.try_recv().unwrap(), None);
    assert!(cancellation.load(Ordering::Relaxed));
    drop(events_tx);
    app.worker = None;

    let (answers, receiver) = mpsc::channel();
    app.open_password_dialog = Some(OpenPasswordDialog {
        rows: Vec::new(),
        answers,
        error: None,
        busy: true,
        presentation_started: None,
        presented_at: None,
        delayed_focus_done: false,
        centered: false,
    });
    frame(
        &egui::Context::default(),
        &mut app,
        egui::Modifiers::ALT,
        ZargApp::render_open_password_dialog,
    );
    assert!(app.open_password_dialog.is_some());
    assert!(receiver.try_recv().is_err());
    app.open_password_dialog.as_mut().unwrap().busy = false;
    frame(
        &egui::Context::default(),
        &mut app,
        egui::Modifiers::ALT,
        ZargApp::render_open_password_dialog,
    );
    assert!(app.open_password_dialog.is_none());
    assert!(receiver.try_recv().unwrap().is_none());

    app.unlock_commits_dialog = Some(UnlockCommitsDialog {
        rows: Vec::new(),
        result: None,
        error: None,
        busy: false,
    });
    frame(
        &egui::Context::default(),
        &mut app,
        egui::Modifiers::ALT,
        ZargApp::render_unlock_commits_dialog,
    );
    assert!(app.unlock_commits_dialog.is_none());

    app.info_view = Some(ArchiveInfoView {
        archive: "archive.zar".into(),
        commits: Vec::new(),
        metadata: Vec::new(),
    });
    app.info_unlock_prompt = Some(ArchiveInfoUnlockPrompt {
        commit_id: [0; 4],
        password: String::new(),
        error: None,
        busy: false,
    });
    frame(
        &egui::Context::default(),
        &mut app,
        egui::Modifiers::ALT,
        ZargApp::render_archive_info,
    );
    assert!(app.info_view.is_some());
    assert!(app.info_unlock_prompt.is_none());
    frame(
        &egui::Context::default(),
        &mut app,
        egui::Modifiers::ALT,
        ZargApp::render_archive_info,
    );
    assert!(app.info_view.is_none());

    app.show_operation(OperationKind::NewArchive);
    app.file_dialog.open_for_selection(None);
    frame(
        &egui::Context::default(),
        &mut app,
        egui::Modifiers::ALT,
        |app, context| {
            app.render_operation_dialog(context);
            app.render_file_picker_dialog(context);
        },
    );
    assert!(!app.file_dialog.open);
    assert_eq!(app.operation.kind, Some(OperationKind::NewArchive));
}

#[test]
fn operation_dialog_action_shortcuts_respect_enabled_and_modal_states() {
    fn press(
        context: &egui::Context,
        app: &mut ZargApp,
        key: egui::Key,
        modifiers: egui::Modifiers,
    ) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1000.0, 800.0),
            )),
            events: [true, false]
                .into_iter()
                .map(|pressed| egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers,
                })
                .collect(),
            ..Default::default()
        };
        context
            .run_ui(input, |ui| app.render_operation_dialog(ui.ctx()))
            .drop_without_applying_deltas();
    }

    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("input.txt");
    let destination = directory.path().join("extracted");
    std::fs::write(&source, b"contents").unwrap();
    let context = egui::Context::default();
    let mut app = ZargApp::default();

    app.show_operation(OperationKind::NewArchive);
    app.operation.password = "mismatch".into();
    press(&context, &mut app, egui::Key::N, egui::Modifiers::ALT);
    assert_eq!(app.operation.kind, Some(OperationKind::NewArchive));
    app.operation.password.clear();
    press(
        &context,
        &mut app,
        egui::Key::N,
        egui::Modifiers::ALT | egui::Modifiers::CTRL,
    );
    assert_eq!(app.operation.kind, Some(OperationKind::NewArchive));
    app.file_dialog.open_for_selection(None);
    press(&context, &mut app, egui::Key::N, egui::Modifiers::ALT);
    assert_eq!(app.operation.kind, Some(OperationKind::NewArchive));
    app.file_dialog.open = false;
    app.report = Some("error".into());
    press(&context, &mut app, egui::Key::N, egui::Modifiers::ALT);
    assert_eq!(app.operation.kind, Some(OperationKind::NewArchive));
    app.report = None;
    press(&context, &mut app, egui::Key::N, egui::Modifiers::ALT);
    assert!(app.busy);
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);

    app.show_operation(OperationKind::AddToArchive);
    press(&context, &mut app, egui::Key::A, egui::Modifiers::ALT);
    assert_eq!(app.operation.kind, Some(OperationKind::AddToArchive));
    app.operation.input_paths.push(source);
    press(&context, &mut app, egui::Key::N, egui::Modifiers::ALT);
    assert_eq!(app.operation.kind, Some(OperationKind::AddToArchive));
    press(&context, &mut app, egui::Key::A, egui::Modifiers::ALT);
    assert!(app.busy);
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert!(app.entries.iter().any(|(path, _)| path == "input.txt"));

    app.show_operation(OperationKind::ExtractArchive);
    app.operation.destination.clear();
    press(&context, &mut app, egui::Key::E, egui::Modifiers::ALT);
    assert_eq!(app.operation.kind, Some(OperationKind::ExtractArchive));
    app.operation.destination = destination.to_string_lossy().into_owned();
    press(&context, &mut app, egui::Key::E, egui::Modifiers::ALT);
    assert!(app.busy);
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert_eq!(
        std::fs::read(destination.join("input.txt")).unwrap(),
        b"contents"
    );
}

#[test]
fn delayed_default_password_is_applied_when_ready() {
    let mut app = ZargApp::default();
    let (sender, receiver) = mpsc::channel();
    app.default_password_loading = Some(receiver);

    app.poll_default_password();
    assert!(app.default_password_loading.is_some());

    sender.send(Ok(Some("saved password".to_owned()))).unwrap();
    app.poll_default_password();
    assert_eq!(app.default_password, "saved password");
    assert_eq!(app.default_password_input, "saved password");
    assert!(app.default_password_loading.is_none());
}

#[test]
fn delayed_default_password_does_not_replace_user_input_or_status() {
    for (input, status) in [("new password", None), ("", Some("removed"))] {
        let mut app = ZargApp {
            default_password_input: input.to_owned(),
            default_password_status: status.map(str::to_owned),
            ..Default::default()
        };
        let (sender, receiver) = mpsc::channel();
        app.default_password_loading = Some(receiver);
        sender.send(Ok(Some("old password".to_owned()))).unwrap();

        app.poll_default_password();
        assert!(app.default_password.is_empty());
        assert_eq!(app.default_password_input, input);
        assert_eq!(app.default_password_status.as_deref(), status);
    }
}

#[test]
fn delayed_default_password_reports_store_errors() {
    let mut app = ZargApp::default();
    let (sender, receiver) = mpsc::channel();
    app.default_password_loading = Some(receiver);
    sender.send(Err("store unavailable".to_owned())).unwrap();

    app.poll_default_password();
    assert!(
        app.default_password_status
            .unwrap()
            .contains("store unavailable")
    );
}

#[derive(Debug)]
struct TestDroppedFile(std::path::PathBuf);

impl egui::DroppedFile for TestDroppedFile {
    fn path(&self) -> &std::path::Path {
        &self.0
    }

    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|error| error.to_string())
    }
}

#[test]
fn save_destination_has_zar_extension() {
    for (input, expected) in [
        ("archive", "archive.zar"),
        ("archive.zip", "archive.zip.zar"),
        ("archive.zar", "archive.zar"),
        ("archive.ZAR", "archive.ZAR"),
        ("folder.zar/archive", "folder.zar/archive.zar"),
    ] {
        assert_eq!(
            ensure_zar_extension(Path::new(input)),
            PathBuf::from(expected)
        );
    }
}

#[test]
fn save_as_default_filename_prefers_current_archive_name() {
    assert_eq!(
        default_save_as_filename("/archives/current.zar", Some("entry.txt")),
        Some("current.zar".to_owned())
    );
}

#[test]
fn save_as_default_filename_uses_first_entry_stem_when_archive_is_unnamed() {
    assert_eq!(
        default_save_as_filename("", Some("folder/first-entry.txt")),
        Some("first-entry".to_owned())
    );
}

#[test]
fn long_add_progress_message_keeps_path_start_and_end() {
    let shortened = truncate_adding_message("Adding ABCDEFGHIJKLMNOPQRSTUVWXYZ", 20.0, |text| {
        text.chars().count() as f32
    });

    assert!(shortened.starts_with("Adding ABCDE"));
    assert!(shortened.ends_with("VWXYZ"));
    assert!(shortened.contains("..."));
    assert!(shortened.chars().count() <= 20);
}

#[test]
fn status_messages_are_limited_to_five_per_second() {
    let start = Instant::now();
    let mut last_update = None;

    assert!(allow_status_update(&mut last_update, start));
    assert!(!allow_status_update(
        &mut last_update,
        start + Duration::from_millis(199)
    ));
    assert!(allow_status_update(
        &mut last_update,
        start + Duration::from_millis(200)
    ));
    assert!(!allow_status_update(
        &mut last_update,
        start + Duration::from_millis(399)
    ));
}

#[test]
fn convert_progress_coalesces_status_messages() {
    let (events, receiver) = mpsc::channel();
    let progress = ConvertProgress {
        events,
        cancellation: Arc::new(AtomicBool::new(false)),
        last_status_update: Mutex::new(None),
    };

    progress.message("first status");
    progress.message("second status");

    let messages: Vec<_> = receiver
        .try_iter()
        .filter_map(|event| match event {
            UiEvent::Message(message) => Some(message),
            _ => None,
        })
        .collect();
    assert_eq!(messages, ["first status"]);
}

#[test]
fn ui_progress_coalesces_enabled_status_messages() {
    let (events, receiver) = mpsc::channel();
    let (_answer_tx, answer_rx) = mpsc::channel();
    let progress = UiProgress {
        events,
        answers: Arc::new(Mutex::new(answer_rx)),
        cancellation: None,
        limit_status_updates: true,
        last_status_update: Mutex::new(None),
    };

    progress.message("first status");
    progress.message("second status");

    let messages: Vec<_> = receiver
        .try_iter()
        .filter_map(|event| match event {
            UiEvent::Message(message) => Some(message),
            _ => None,
        })
        .collect();
    assert_eq!(messages, ["first status"]);
}

#[test]
fn standalone_progress_display_coalesces_rapid_status_events() {
    let (events_tx, events_rx) = mpsc::channel();
    let (answer_tx, _answer_rx) = mpsc::channel();
    let mut app = ZargApp {
        extract_here_mode: true,
        ..Default::default()
    };
    app.begin_worker(events_rx, answer_tx, "Starting extraction...");
    events_tx
        .send(UiEvent::Message("first file".into()))
        .unwrap();
    events_tx
        .send(UiEvent::Message("second file".into()))
        .unwrap();

    app.poll_worker(&egui::Context::default());
    assert_eq!(app.progress_message, "Starting extraction...");
    assert_eq!(app.pending_progress_message.as_deref(), Some("second file"));

    app.last_progress_message_update = Some(Instant::now() - STATUS_UPDATE_INTERVAL);
    app.poll_worker(&egui::Context::default());
    assert_eq!(app.progress_message, "second file");
    assert!(app.pending_progress_message.is_none());
}

#[test]
fn dialog_placement_stays_inside_monitor_bounds() {
    let monitor = egui::Rect::from_min_size(egui::pos2(100.0, 50.0), egui::vec2(800.0, 600.0));
    let (inner_size, _, position) = ZargApp::clamp_dialog_placement(
        egui::pos2(890.0, 640.0),
        monitor,
        egui::vec2(500.0, 400.0),
    );
    let outer_rect = egui::Rect::from_min_size(position, inner_size + egui::vec2(16.0, 48.0));

    assert!(outer_rect.min.x >= monitor.min.x + 8.0);
    assert!(outer_rect.min.y >= monitor.min.y + 8.0);
    assert!(outer_rect.max.x <= monitor.max.x - 8.0);
    assert!(outer_rect.max.y <= monitor.max.y - 8.0);

    let (small_inner_size, _, _) =
        ZargApp::clamp_dialog_placement(monitor.center(), monitor, egui::vec2(1200.0, 900.0));
    assert!(small_inner_size.x < 1200.0);
    assert!(small_inner_size.y < 900.0);
}

#[test]
fn dialog_geometry_snaps_to_device_pixels() {
    let pixels_per_point = 1.5;
    let first = ZargApp::snap_to_device_pixel(560.00006, pixels_per_point);
    let second = ZargApp::snap_to_device_pixel(560.1, pixels_per_point);

    assert_eq!(first, second);
    assert_eq!((first * pixels_per_point).round(), first * pixels_per_point);
}

#[test]
fn existing_dialog_builder_does_not_reset_position() {
    let context = egui::Context::default();
    let viewport_id = egui::ViewportId::from_hash_of("settings-dialog");
    let mut input = egui::RawInput::default();
    input
        .viewports
        .insert(viewport_id, egui::ViewportInfo::default());

    let output = context.run_ui(input, |ui| {
        let builder = ZargApp::centered_dialog_viewport_builder(
            ui.ctx(),
            viewport_id,
            "Settings",
            [560.0, 650.0],
            true,
        );
        assert_eq!(builder.position, None);
        assert_eq!(builder.inner_size, None);
        assert_eq!(builder.max_inner_size, None);
        let mut previous = egui::ViewportBuilder::default().with_inner_size([500.0, 400.0]);
        let (commands, _) = previous.patch(builder);
        assert!(
            !commands
                .iter()
                .any(|command| matches!(command, egui::ViewportCommand::InnerSize(_)))
        );
    });
    output.drop_without_applying_deltas();
}

#[test]
fn new_dialog_builder_restores_remembered_size() {
    let context = egui::Context::default();
    let viewport_id = egui::ViewportId::from_hash_of("settings-dialog");
    let mut app = ZargApp::default();
    app.record_dialog_size("settings", Some([320.0, 240.0]));

    let output = context.run_ui(egui::RawInput::default(), |ui| {
        let builder = ZargApp::centered_dialog_viewport_builder(
            ui.ctx(),
            viewport_id,
            "Settings",
            app.dialog_size("settings", [420.0, 360.0]),
            true,
        );
        assert_eq!(builder.inner_size, Some(egui::vec2(320.0, 240.0)));
        assert!(builder.position.is_some());
        assert_eq!(builder.active, Some(true));
        assert_eq!(
            builder.window_level,
            Some(egui::viewport::WindowLevel::AlwaysOnTop)
        );
    });
    output.drop_without_applying_deltas();
}

#[test]
fn context_create_opens_new_dialog_on_top_without_root_stealing_focus() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("file.txt");
    std::fs::write(&input, b"hello").unwrap();
    let mut app = ZargApp::from_context_action(
        ContextAction::Create,
        vec![input],
        &crate::settings::Settings::default(),
    )
    .unwrap();
    assert_eq!(app.operation.kind, Some(OperationKind::NewArchive));

    let context = egui::Context::default();
    context.set_embed_viewports(false);
    let mut native_frame = eframe::Frame::_new_kittest();
    let output = context.run_ui(egui::RawInput::default(), |ui| {
        eframe::App::ui(&mut app, ui, &mut native_frame);
    });

    let root_focused = output
        .viewport_output
        .get(&egui::ViewportId::ROOT)
        .is_some_and(|v| {
            v.commands
                .iter()
                .any(|c| matches!(c, egui::ViewportCommand::Focus))
        });
    output.drop_without_applying_deltas();
    assert!(!root_focused);

    let new_dialog_id = egui::ViewportId::from_hash_of("operation-dialog:New archive");
    let builder = ZargApp::centered_dialog_viewport_builder(
        &context,
        new_dialog_id,
        "New archive",
        [500.0, 300.0],
        true,
    );
    assert_eq!(
        builder.window_level,
        Some(egui::viewport::WindowLevel::AlwaysOnTop)
    );
}

#[test]
fn context_create_keeps_all_selected_files_and_folders() {
    let directory = tempfile::tempdir().unwrap();
    let paths = vec![
        directory.path().join("first file.txt"),
        directory.path().join("Grüße.txt"),
        directory.path().join("a folder"),
    ];
    std::fs::write(&paths[0], b"a").unwrap();
    std::fs::write(&paths[1], b"b").unwrap();
    std::fs::create_dir(&paths[2]).unwrap();
    let app = ZargApp::from_context_action(
        ContextAction::Create,
        paths.clone(),
        &crate::settings::Settings::default(),
    )
    .unwrap();
    assert_eq!(app.operation.kind, Some(OperationKind::NewArchive));
    assert_eq!(app.operation.input_paths, paths);
    assert!(app.operation.show_context_files_tab);
    assert_eq!(
        app.operation.new_archive_tab,
        dialogs::operation::NewArchiveTab::Files
    );
}

#[test]
fn context_create_dialog_waits_for_main_window_before_showing() {
    let directory = tempfile::tempdir().unwrap();
    let input_path = directory.path().join("input.txt");
    std::fs::write(&input_path, b"test").unwrap();
    let mut app = ZargApp::from_context_action(
        ContextAction::Create,
        vec![input_path],
        &crate::settings::Settings::default(),
    )
    .unwrap();
    let context = egui::Context::default();

    for (time, should_render) in [(0.0, false), (0.29, false), (0.31, true)] {
        let mut rendered = false;
        let output = context.run_ui(
            egui::RawInput {
                time: Some(time),
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1200.0, 680.0),
                )),
                ..Default::default()
            },
            |ui| rendered = app.should_render_operation_dialog(ui.ctx()),
        );
        output.drop_without_applying_deltas();
        assert_eq!(
            rendered, should_render,
            "unexpected dialog readiness at time {time}"
        );
    }
}

#[test]
fn dialog_focus_is_requested_on_open_and_reopen_but_not_while_open() {
    let context = egui::Context::default();
    context.set_embed_viewports(false);
    let viewport_id = egui::ViewportId::from_hash_of("settings-dialog");

    for exists in [false, true, false] {
        let mut input = egui::RawInput::default();
        if exists {
            input
                .viewports
                .insert(viewport_id, egui::ViewportInfo::default());
        }
        let output = context.run_ui(input, |ui| {
            let builder = ZargApp::centered_dialog_viewport_builder(
                ui.ctx(),
                viewport_id,
                "Settings",
                [480.0, 360.0],
                true,
            );
            assert_eq!(builder.active, (!exists).then_some(true));
            ui.ctx()
                .show_viewport_deferred(viewport_id, builder, |_, _| {});
        });
        let focused = output
            .viewport_output
            .get(&viewport_id)
            .unwrap()
            .commands
            .iter()
            .any(|command| matches!(command, egui::ViewportCommand::Focus));
        assert_eq!(focused, !exists);
        output.drop_without_applying_deltas();
    }
}

#[test]
fn dialog_focus_retries_after_mapping_then_stops_on_focus_or_timeout() {
    let context = egui::Context::default();
    context.set_embed_viewports(false);
    let viewport_id = egui::ViewportId::from_hash_of("settings-dialog");

    for (time, exists, focused, expect_focus) in [
        (0.0, false, false, true),
        (0.05, true, false, false),
        (0.11, true, false, true),
        (0.22, true, true, false),
        (0.33, true, false, false),
        (1.0, false, false, true),
        (2.01, true, false, false),
    ] {
        let mut input = egui::RawInput {
            time: Some(time),
            ..Default::default()
        };
        if exists {
            input.viewports.insert(
                viewport_id,
                egui::ViewportInfo {
                    focused: Some(focused),
                    ..Default::default()
                },
            );
        }
        let output = context.run_ui(input, |ui| {
            let builder = ZargApp::centered_dialog_viewport_builder(
                ui.ctx(),
                viewport_id,
                "Settings",
                [480.0, 360.0],
                true,
            );
            ui.ctx()
                .show_viewport_deferred(viewport_id, builder, |_, _| {});
        });
        let requested = output.viewport_output[&viewport_id]
            .commands
            .iter()
            .any(|command| matches!(command, egui::ViewportCommand::Focus));
        assert_eq!(requested, expect_focus, "time {time}");
        output.drop_without_applying_deltas();
    }
}

#[test]
fn startup_focus_stops_retrying_when_a_dialog_opens() {
    let context = egui::Context::default();
    context.set_embed_viewports(false);
    let dialog = egui::ViewportId::from_hash_of("settings-dialog");
    let output = context.run_ui(
        egui::RawInput {
            time: Some(0.0),
            ..Default::default()
        },
        |ui| ZargApp::focus_new_window(ui.ctx(), egui::ViewportId::ROOT, false),
    );
    assert!(
        output.viewport_output[&egui::ViewportId::ROOT]
            .commands
            .iter()
            .any(|command| matches!(command, egui::ViewportCommand::Focus))
    );
    output.drop_without_applying_deltas();

    let output = context.run_ui(
        egui::RawInput {
            time: Some(0.11),
            ..Default::default()
        },
        |ui| {
            ZargApp::focus_new_window(ui.ctx(), dialog, false);
            ui.ctx()
                .show_viewport_deferred(dialog, egui::ViewportBuilder::default(), |_, _| {});
        },
    );
    assert!(
        output.viewport_output[&dialog]
            .commands
            .iter()
            .any(|command| matches!(command, egui::ViewportCommand::Focus))
    );
    output.drop_without_applying_deltas();

    let output = context.run_ui(
        egui::RawInput {
            time: Some(0.22),
            ..Default::default()
        },
        |ui| {
            ZargApp::focus_new_window(ui.ctx(), egui::ViewportId::ROOT, true);
            ui.ctx()
                .show_viewport_deferred(dialog, egui::ViewportBuilder::default(), |_, _| {});
        },
    );
    assert!(
        !output.viewport_output[&egui::ViewportId::ROOT]
            .commands
            .iter()
            .any(|command| matches!(command, egui::ViewportCommand::Focus))
    );
    output.drop_without_applying_deltas();
}

#[test]
fn window_and_file_list_columns_survive_settings_round_trip() {
    let context = egui::Context::default();
    let mut app = ZargApp {
        geometry_monitor_count: 2,
        ..Default::default()
    };
    let mut input = egui::RawInput::default();
    let viewport = input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
    viewport.inner_rect = Some(egui::Rect::from_min_size(
        egui::pos2(105.0, 130.0),
        egui::vec2(1000.0, 700.0),
    ));
    viewport.outer_rect = Some(egui::Rect::from_min_size(
        egui::pos2(100.0, 100.0),
        egui::vec2(1010.0, 735.0),
    ));
    let output = context.run_ui(input, |ui| app.track_window_geometry(ui.ctx()));
    output.drop_without_applying_deltas();
    app.store_column_widths("details", &["Name", "Compressed"], &[321.5, 177.0]);
    app.store_column_widths("structured", &["Name", "Size"], &[450.0, 130.0]);
    let saved = app.current_settings_with_monitor_count(2);
    let loaded = crate::settings::Settings::parse(&saved.render());
    assert_eq!(loaded.geometry_for_startup(2), saved.window);
    assert_eq!(
        loaded.geometry_for_startup(1),
        Some(crate::settings::WindowGeometry {
            size: [1000.0, 700.0],
            position: None,
        })
    );
    let mut restored = ZargApp::default();
    restored.apply_settings(&loaded);
    assert_eq!(
        restored.column_widths_for("details", &["Name", "Compressed"], &[1.0, 1.0]),
        [321.5, 177.0]
    );
    assert_eq!(
        restored.column_widths_for("structured", &["Name", "Size"], &[1.0, 1.0]),
        [450.0, 130.0]
    );
    assert_eq!(
        app.current_settings_with_monitor_count(1)
            .window
            .unwrap()
            .position,
        None
    );
}

#[test]
fn pre_extraction_validation_setting_round_trips_through_app() {
    let mut app = ZargApp::default();
    assert!(!app.validate_blocks_before_extraction);
    assert_eq!(app.validate_blocks_on_extraction, ExtractionChecksum::Auto);
    app.validate_blocks_before_extraction = true;
    app.validate_blocks_on_extraction = ExtractionChecksum::Never;
    let settings =
        crate::settings::Settings::parse(&app.current_settings_with_monitor_count(0).render());
    let mut restored = ZargApp::default();
    restored.apply_settings(&settings);
    assert!(restored.validate_blocks_before_extraction);
    assert_eq!(
        restored.validate_blocks_on_extraction,
        ExtractionChecksum::Never
    );
    assert!(!crate::settings::Settings::parse("").validate_blocks_before_extraction);
    assert_eq!(
        crate::settings::Settings::parse("").validate_blocks_on_extraction,
        ExtractionChecksum::Auto
    );
}

#[test]
fn maximized_window_does_not_replace_normal_window_geometry() {
    let context = egui::Context::default();
    let geometry = crate::settings::WindowGeometry {
        size: [900.0, 600.0],
        position: Some([10.0, 20.0]),
    };
    let mut app = ZargApp {
        window_geometry: Some(geometry),
        ..Default::default()
    };
    let mut input = egui::RawInput::default();
    let viewport = input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
    viewport.maximized = Some(true);
    viewport.inner_rect = Some(egui::Rect::from_min_size(
        egui::Pos2::ZERO,
        egui::vec2(1920.0, 1080.0),
    ));
    let output = context.run_ui(input, |ui| app.track_window_geometry(ui.ctx()));
    output.drop_without_applying_deltas();
    assert_eq!(app.window_geometry, Some(geometry));
}

#[test]
fn window_size_is_tracked_without_a_window_position() {
    let context = egui::Context::default();
    let mut app = ZargApp {
        geometry_monitor_count: 1,
        ..Default::default()
    };
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1234.0, 765.0),
        )),
        ..Default::default()
    };
    assert!(
        input.viewports[&egui::ViewportId::ROOT]
            .inner_rect
            .is_none()
    );
    let output = context.run_ui(input, |ui| app.track_window_geometry(ui.ctx()));
    output.drop_without_applying_deltas();
    assert_eq!(
        app.window_geometry,
        Some(crate::settings::WindowGeometry {
            size: [1234.0, 765.0],
            position: None,
        })
    );
    let saved = app.current_settings_with_monitor_count(1);
    let loaded = crate::settings::Settings::parse(&saved.render());
    assert_eq!(loaded.geometry_for_startup(1), app.window_geometry);

    let input = egui::RawInput {
        screen_rect: None,
        ..Default::default()
    };
    let output = context.run_ui(input, |ui| app.track_window_geometry(ui.ctx()));
    output.drop_without_applying_deltas();
    assert_eq!(app.window_geometry, loaded.window);
}

#[test]
fn window_title_tracks_logical_archive_and_resets() {
    let mut app = ZargApp::default();
    let context = egui::Context::default();
    let title_commands = |app: &mut ZargApp| {
        let output = context.run_ui(egui::RawInput::default(), |ui| {
            app.update_window_title(ui.ctx());
        });
        let commands = output.viewport_output[&egui::ViewportId::ROOT]
            .commands
            .iter()
            .filter_map(|command| match command {
                egui::ViewportCommand::Title(title) => Some(title.clone()),
                _ => None,
            })
            .collect::<Vec<_>>();
        output.drop_without_applying_deltas();
        commands
    };
    assert_eq!(title_commands(&mut app), ["ZAR Archive Manager"]);
    assert!(title_commands(&mut app).is_empty());
    app.archive = "/archives/a file.zar".to_owned();
    app.read_archive = "/tmp/working.zar".to_owned();
    assert_eq!(
        title_commands(&mut app),
        ["a file.zar - ZAR Archive Manager"]
    );
    app.archive = "/archives/import.zip".to_owned();
    assert_eq!(
        title_commands(&mut app),
        ["import.zip - ZAR Archive Manager"]
    );
    app.archive = "/archives/saved.zar".to_owned();
    assert_eq!(
        title_commands(&mut app),
        ["saved.zar - ZAR Archive Manager"]
    );
    app.discard_current_archive();
    assert_eq!(title_commands(&mut app), ["ZAR Archive Manager"]);
    app.read_archive = "/tmp/unsaved.zar".to_owned();
    assert!(title_commands(&mut app).is_empty());
}

#[test]
fn metadata_changes_require_an_edited_pair() {
    let mut form = OperationForm::new(OperationKind::CustomMetadata, "");
    assert!(!form.has_metadata_changes());

    form.meta_new.push(("key".to_owned(), String::new()));
    assert!(form.has_metadata_changes());
    form.meta_new.clear();

    form.meta_items
        .push(("key".to_owned(), "old".to_owned(), "old".to_owned(), false));
    assert!(!form.has_metadata_changes());
    form.meta_items[0].2 = "new".to_owned();
    assert!(form.has_metadata_changes());
    form.meta_items[0].2 = "old".to_owned();
    form.meta_items[0].3 = true;
    assert!(form.has_metadata_changes());
}

#[test]
fn custom_metadata_validates_keys_and_value_length() {
    assert!(metadata_key_is_valid("key_1.test"));
    assert!(metadata_key_is_valid(
        &"a".repeat(CUSTOM_METADATA_KEY_LIMIT)
    ));
    assert!(!metadata_key_is_valid(""));
    assert!(!metadata_key_is_valid("zar.custom"));
    assert!(!metadata_key_is_valid(
        &"a".repeat(CUSTOM_METADATA_KEY_LIMIT + 1)
    ));
    assert!(!metadata_key_is_valid("non-ascii-é"));
    assert!(!metadata_key_is_valid("has-hyphen"));

    let mut form = OperationForm::new(OperationKind::CustomMetadata, "archive.zar");
    form.meta_new.push((
        "new_key".to_owned(),
        "x".repeat(CUSTOM_METADATA_VALUE_LIMIT),
    ));
    assert!(form.valid_metadata_changes());

    form.meta_new[0].1.push('x');
    assert!(form.has_invalid_metadata_value());
    assert!(!form.valid_metadata_changes());

    form.meta_new[0] = ("zar.custom".to_owned(), "valid".to_owned());
    assert!(form.has_invalid_metadata_key());
    assert!(!form.valid_metadata_changes());
}

#[test]
fn custom_metadata_ignores_unsubmitted_empty_rows_and_removed_values() {
    let mut form = OperationForm::new(OperationKind::CustomMetadata, "archive.zar");
    form.meta_new
        .push((String::new(), "x".repeat(CUSTOM_METADATA_VALUE_LIMIT + 1)));
    form.meta_items.push((
        "old_key".to_owned(),
        "old".to_owned(),
        "x".repeat(CUSTOM_METADATA_VALUE_LIMIT + 1),
        true,
    ));

    assert!(form.valid_metadata_changes());
}

#[test]
fn join_requires_to_commit_after_from_commit() {
    let commits = vec!["first".to_owned(), "middle".to_owned(), "last".to_owned()];
    assert!(join_range_is_valid(&commits, "first", "middle"));
    assert!(join_range_is_valid(&commits, "first", "last"));
    assert!(!join_range_is_valid(&commits, "middle", "middle"));
    assert!(!join_range_is_valid(&commits, "last", "first"));
    assert!(!join_range_is_valid(&commits, "missing", "last"));
}

#[test]
fn encryption_transform_ranges_allow_one_or_more_commits_and_reject_bad_ranges() {
    let commits = vec!["first".to_owned(), "middle".to_owned(), "last".to_owned()];
    assert!(commit_range_is_valid(&commits, "first", "first"));
    assert!(commit_range_is_valid(&commits, "first", "last"));
    assert!(!commit_range_is_valid(&commits, "last", "first"));
    assert!(!commit_range_is_valid(&commits, "missing", "last"));
}

#[test]
fn encryption_operation_forms_prefill_commit_range_and_password() {
    let mut app = ZargApp {
        archive: "archive.zar".to_owned(),
        commit_ids: vec!["00000001".to_owned(), "00000002".to_owned()],
        archive_password: Some("existing password".to_owned()),
        ..ZargApp::default()
    };

    app.show_operation(OperationKind::ChangeCommits);

    assert_eq!(app.operation.from_id, "00000001");
    assert_eq!(app.operation.to_id, "00000002");
    assert_eq!(app.operation.existing_password, "existing password");
    assert!(app.operation.transform_strict);
}

#[test]
fn archive_operation_forms_use_saved_defaults_without_enabling_encryption() {
    let settings = crate::settings::Settings {
        default_block_size: "16M".to_owned(),
        default_compression_level: 9,
        default_encryption_method: crate::settings::DefaultEncryptionMethod::ChaCha20Poly1305,
        archive_defaults: crate::settings::ArchiveDefaults {
            metadata: true,
            dates: true,
            creation_time: true,
            access_time: true,
            special_files: true,
            strict: true,
            save_user: true,
            include_files: "*.rs\n*.txt".to_owned(),
            exclude_files: "*.tmp".to_owned(),
            include_folders: "src/**".to_owned(),
            exclude_folders: "target".to_owned(),
        },
        ..crate::settings::Settings::default()
    };
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("archive.zar");
    operations::create_archive(archive.to_str().unwrap(), &[]).unwrap();
    let mut app = ZargApp {
        archive: archive.to_string_lossy().into_owned(),
        ..Default::default()
    };
    app.apply_settings(&settings);

    for kind in [OperationKind::NewArchive, OperationKind::AddToArchive] {
        app.show_operation(kind);
        assert_eq!(app.operation.block_size, "16M");
        assert_eq!(app.operation.compression_level, "9");
        assert_eq!(app.operation.aead, 1);
        assert!(!app.operation.password_is_set);
        assert!(
            app.operation.metadata
                && app.operation.dates
                && app.operation.creation_time
                && app.operation.access_time
                && app.operation.special_files
                && app.operation.strict
        );
        assert_eq!(app.operation.save_user, kind == OperationKind::NewArchive);
        assert_eq!(app.operation.include_files, "*.rs\n*.txt");
        assert_eq!(app.operation.exclude_files, "*.tmp");
        assert_eq!(app.operation.include_folders, "src/**");
        assert_eq!(app.operation.exclude_folders, "target");
        let filters = app.operation.filters().unwrap();
        assert!(filters.includes("src/main.rs", false));
        assert!(!filters.includes("src/cache.tmp", false));
        assert!(!filters.includes("target/main.rs", false));
    }
    let extract = app.new_operation_form(OperationKind::ExtractArchive, "archive.zar");
    assert!(extract.include_files.is_empty());
    assert!(!extract.metadata);
    assert_eq!(
        app.current_settings().archive_defaults,
        settings.archive_defaults
    );
}

#[test]
fn new_archive_seeds_add_settings_and_later_dialogs_remember_edits() {
    let directory = tempfile::tempdir().unwrap();
    let mut app = ZargApp {
        default_block_size: "16M".to_owned(),
        default_compression_level: 9,
        ..Default::default()
    };
    app.archive_defaults.include_files = "*.rs".to_owned();
    app.show_operation(OperationKind::NewArchive);
    assert_eq!(app.operation.block_size, "16M");
    assert_eq!(app.operation.compression_level, "9");
    assert_eq!(app.operation.include_files, "*.rs");

    app.operation.block_size = "4M".to_owned();
    app.operation.compression_level = "5".to_owned();
    app.operation.metadata = true;
    app.operation.dates = true;
    app.operation.special_files = true;
    app.operation.strict = true;
    app.operation.verbose = true;
    app.operation.aead = 1;
    app.operation.encryption_scope = 1;
    app.operation.include_files = "*.txt".to_owned();
    app.operation.exclude_files = "*.tmp".to_owned();
    app.operation.include_folders = "src/**".to_owned();
    app.operation.exclude_folders = "target".to_owned();
    let expected = AddArchiveSettings::from_form(&app.operation);
    let form = std::mem::take(&mut app.operation);
    app.start_operation(form);
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);

    app.show_operation(OperationKind::AddToArchive);
    assert_eq!(AddArchiveSettings::from_form(&app.operation), expected);
    app.operation.block_size = "2M".to_owned();
    app.operation
        .filelists
        .push(directory.path().join("filters.txt"));
    app.operation
        .input_paths
        .push(directory.path().join("input.txt"));
    app.operation.password_is_set = true;
    app.operation.password = "secret".to_owned();
    app.operation.password_confirm = "secret".to_owned();
    app.operation.commit_unlocks.push(CommitUnlock {
        id: 1u32.to_le_bytes(),
        selected: true,
        password: "old secret".to_owned(),
    });
    let remembered = AddArchiveSettings::from_form(&app.operation);
    app.close_operation();

    app.show_operation(OperationKind::AddToArchive);
    assert_eq!(AddArchiveSettings::from_form(&app.operation), remembered);
    assert!(app.operation.input_paths.is_empty());
    assert!(app.operation.password.is_empty());
    assert!(app.operation.password_confirm.is_empty());
    assert!(app.operation.commit_unlocks.is_empty());

    app.show_operation_now(OperationKind::NewArchive);
    assert_eq!(app.operation.block_size, "16M");
    assert_eq!(app.operation.include_files, "*.rs");
    app.close_operation();
    app.show_operation(OperationKind::AddToArchive);
    assert_eq!(AddArchiveSettings::from_form(&app.operation), remembered);
}

#[test]
fn archive_switches_reset_session_settings_only_on_successful_creation() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("input.txt");
    let archive = directory.path().join("opened.zar");
    std::fs::write(&input, b"contents").unwrap();
    operations::create_archive(archive.to_str().unwrap(), &[input]).unwrap();

    let mut app = ZargApp {
        default_compression_level: 8,
        ..Default::default()
    };
    let mut first = app.new_operation_form(OperationKind::NewArchive, "");
    first.compression_level = "4".to_owned();
    app.start_operation(first);
    wait_for_worker(&mut app);
    app.show_operation(OperationKind::AddToArchive);
    assert_eq!(app.operation.compression_level, "4");
    app.operation.compression_level = "6".to_owned();
    app.close_operation();

    let mut failed = app.new_operation_form(OperationKind::NewArchive, "");
    failed.block_size = "invalid".to_owned();
    app.start_operation(failed);
    if app.busy {
        wait_for_worker(&mut app);
    }
    app.show_operation(OperationKind::AddToArchive);
    assert_eq!(app.operation.compression_level, "6");

    // A successful new archive starts a fresh session even if another form was open.
    app.close_operation();
    let mut second = app.new_operation_form(OperationKind::NewArchive, "");
    second.compression_level = "2".to_owned();
    app.start_operation(second);
    wait_for_worker(&mut app);
    app.show_operation(OperationKind::AddToArchive);
    assert_eq!(app.operation.compression_level, "2");

    app.open_archive_now(archive, None);
    wait_for_worker(&mut app);
    assert!(app.operation.kind.is_none());
    app.show_operation(OperationKind::AddToArchive);
    assert_eq!(app.operation.compression_level, "8");
    app.operation.compression_level = "3".to_owned();
    app.close_operation();
    app.show_operation(OperationKind::AddToArchive);
    assert_eq!(app.operation.compression_level, "3");
    app.discard_current_archive();
    assert!(app.add_archive_settings.is_none());
}

#[test]
fn context_created_archive_seeds_add_settings_from_global_defaults() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("input.txt");
    std::fs::write(&input, b"contents").unwrap();
    let settings = crate::settings::Settings {
        default_compression_level: 6,
        ..Default::default()
    };
    let mut app =
        ZargApp::from_context_action(ContextAction::CreateNamed, vec![input], &settings).unwrap();
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    app.show_operation(OperationKind::AddToArchive);
    assert_eq!(app.operation.compression_level, "6");
}

#[test]
fn extract_dialog_detects_encryption_for_main_and_context_actions() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("input.txt");
    std::fs::write(&input, b"content").unwrap();
    for (name, scope) in [
        ("plain.zar", None),
        ("header.zar", Some(EncryptionScope::HeaderAndData)),
        ("data.zar", Some(EncryptionScope::Data)),
    ] {
        let archive = directory.path().join(name);
        operations::create_archive_with_password_progress_and_filters_and_encryption(
            archive.to_str().unwrap(),
            std::slice::from_ref(&input),
            false,
            EncodingOptions::default(),
            scope.map(|scope| (b"password".as_slice(), ContentAead::Aes256Gcm, scope)),
            None,
            CreateFilterOptions {
                input: CreateInputOptions::default(),
                filters: &FilterSet::default(),
            },
        )
        .unwrap();
        let mut app = ZargApp::default();
        app.open_archive(archive.clone(), scope.map(|_| "password".to_owned()));
        if scope.is_some() {
            wait_for_open_password_dialog(&mut app);
            let dialog = app.open_password_dialog.as_mut().unwrap();
            dialog.answers.send(Some(dialog.passwords())).unwrap();
            dialog.busy = true;
        }
        wait_for_worker(&mut app);
        assert!(app.report.is_none(), "{:?}", app.report);
        app.show_operation(OperationKind::ExtractArchive);
        assert_eq!(app.operation.kind, Some(OperationKind::ExtractArchive));
        assert_eq!(app.operation.extract_has_encrypted_commits, scope.is_some());
        assert_eq!(
            app.operation.encrypted_commit_ids.len(),
            if scope.is_some() { 1 } else { 0 }
        );
        assert_eq!(
            app.operation.destination,
            directory.path().to_string_lossy()
        );
        assert_eq!(
            app.operation.destination,
            Path::new(&app.read_archive)
                .parent()
                .unwrap()
                .to_string_lossy()
        );

        let context_app = ZargApp::from_context_action(
            ContextAction::ExtractTo,
            vec![archive],
            &crate::settings::Settings::default(),
        )
        .unwrap();
        assert!(context_app.is_extract_to_mode());
        assert_eq!(
            context_app.operation.destination,
            directory.path().to_string_lossy()
        );
        assert_eq!(
            context_app.operation.extract_has_encrypted_commits,
            scope.is_some()
        );
        assert!(!context_app.operation.commit_ids.is_empty());
        assert_eq!(
            context_app.operation.encrypted_commit_ids.len(),
            if scope.is_some() { 1 } else { 0 }
        );
        assert_eq!(
            context_app.operation.to,
            *context_app.operation.commit_ids.last().unwrap()
        );
    }
}

#[test]
fn extract_to_standalone_dialog_cancel_requests_exit() {
    let mut app = ZargApp {
        extract_to_mode: true,
        last_extract_destination: Some("previous".to_owned()),
        ..Default::default()
    };
    app.operation = app.new_operation_form(OperationKind::ExtractArchive, "sample.zar");
    app.operation.destination = "cancelled".to_owned();
    assert_eq!(app.operation.kind, Some(OperationKind::ExtractArchive));

    let context = egui::Context::default();
    let mut cancel_input = egui::RawInput::default();
    cancel_input.events.push(egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    });
    context
        .run_ui(cancel_input, |ui| {
            app.render_standalone_extract_dialog(ui);
        })
        .drop_without_applying_deltas();
    assert_eq!(app.operation.kind, None);
    assert!(app.exit_requested);
    assert_eq!(app.last_extract_destination.as_deref(), Some("previous"));
    assert!(!app.extract_destination_changed);
}

#[test]
fn extract_to_standalone_dialog_extracts_and_requests_exit_when_finished() {
    let directory = tempfile::tempdir().unwrap();
    let archive_dir = directory.path().join("sub");
    std::fs::create_dir_all(&archive_dir).unwrap();
    let input = archive_dir.join("sample.txt");
    std::fs::write(&input, b"extract to content").unwrap();
    let archive = archive_dir.join("sample.zar");
    operations::create_archive(archive.to_str().unwrap(), std::slice::from_ref(&input)).unwrap();
    std::fs::remove_file(&input).unwrap();
    assert!(!input.exists());

    let dest_dir = directory.path().join("output");
    std::fs::create_dir_all(&dest_dir).unwrap();

    let mut app = ZargApp::from_context_action(
        ContextAction::ExtractTo,
        vec![archive.clone()],
        &crate::settings::Settings::default(),
    )
    .unwrap();
    assert!(app.is_extract_to_mode());
    assert!(!app.busy);
    assert_eq!(app.operation.kind, Some(OperationKind::ExtractArchive));

    app.operation.destination = dest_dir.to_string_lossy().into_owned();

    let context = egui::Context::default();
    let mut extract_input = egui::RawInput::default();
    extract_input.events.push(egui::Event::Key {
        key: egui::Key::E,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::ALT,
    });
    context
        .run_ui(extract_input, |ui| {
            app.render_standalone_extract_dialog(ui);
        })
        .drop_without_applying_deltas();

    assert!(app.busy);
    assert_eq!(app.operation.kind, None);
    assert_eq!(
        app.last_extract_destination.as_deref(),
        Some(dest_dir.to_str().unwrap())
    );
    assert!(app.extract_destination_changed);

    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert!(app.exit_requested);

    let extracted = dest_dir.join("sample.txt");
    assert!(extracted.exists());
    assert_eq!(std::fs::read(&extracted).unwrap(), b"extract to content");

    app.extract_to_mode = false;
    app.show_operation(OperationKind::ExtractArchive);
    assert_eq!(app.operation.destination, dest_dir.to_string_lossy());
    app.operation.destination = "cancelled destination".to_owned();
    app.close_operation();
    app.show_operation(OperationKind::ExtractArchive);
    assert_eq!(app.operation.destination, dest_dir.to_string_lossy());

    let restored = crate::settings::Settings::parse(&app.current_settings().render());
    let next =
        ZargApp::from_context_action(ContextAction::ExtractTo, vec![archive], &restored).unwrap();
    assert_eq!(next.operation.destination, dest_dir.to_string_lossy());
}

#[test]
fn extract_destination_defaults_to_archive_parent_or_current_directory() {
    let app = ZargApp::default();
    for (archive, expected) in [
        ("/tmp/my archives/test.zar", "/tmp/my archives"),
        ("relative/test.zar", "relative"),
        ("test.zar", "."),
        ("", "."),
    ] {
        assert_eq!(
            app.new_operation_form(OperationKind::ExtractArchive, archive)
                .destination,
            expected
        );
    }

    let mut unsaved = ZargApp::default();
    unsaved.create_default_archive();
    wait_for_worker(&mut unsaved);
    unsaved.show_operation(OperationKind::ExtractArchive);
    assert_eq!(unsaved.operation.destination, ".");
    unsaved.apply_settings(&crate::settings::Settings {
        last_extract_destination: Some("/saved destination".to_owned()),
        ..Default::default()
    });
    unsaved.show_operation(OperationKind::ExtractArchive);
    assert_eq!(unsaved.operation.destination, "/saved destination");
}

#[test]
fn extract_here_context_action_extracts_and_requests_exit_when_finished() {
    let directory = tempfile::tempdir().unwrap();
    let archive_dir = directory.path().join("sub");
    std::fs::create_dir_all(&archive_dir).unwrap();
    let input = archive_dir.join("extracted_file.txt");
    std::fs::write(&input, b"extract here content").unwrap();
    let archive = archive_dir.join("sample.zar");
    operations::create_archive(archive.to_str().unwrap(), std::slice::from_ref(&input)).unwrap();
    std::fs::remove_file(&input).unwrap();
    assert!(!input.exists());

    let mut app = ZargApp::from_context_action(
        ContextAction::ExtractHere,
        vec![archive],
        &crate::settings::Settings {
            last_extract_destination: Some(
                directory
                    .path()
                    .join("elsewhere")
                    .to_string_lossy()
                    .into_owned(),
            ),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(app.is_extract_here_mode());
    assert!(app.busy);

    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert!(app.exit_requested);
    assert!(input.exists());
    assert_eq!(std::fs::read(&input).unwrap(), b"extract here content");
}

#[test]
fn foreign_context_extraction_avoids_zar_conversion() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("sample.gz");
    std::fs::write(
        &archive,
        [
            0x1f, 0x8b, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x03, 0x4b, 0xcb, 0x2f, 0x4a,
            0xcd, 0x4c, 0xcf, 0x53, 0x48, 0xce, 0xcf, 0x2b, 0x49, 0xcd, 0x2b, 0x01, 0x00, 0xfd,
            0x1b, 0xdb, 0x11, 0x0f, 0x00, 0x00, 0x00,
        ],
    )
    .unwrap();
    let settings = crate::settings::Settings::default();
    let mut here =
        ZargApp::from_context_action(ContextAction::ExtractHere, vec![archive.clone()], &settings)
            .unwrap();
    wait_for_worker(&mut here);
    assert!(here.report.is_none(), "{:?}", here.report);
    assert_eq!(
        std::fs::read(directory.path().join("sample")).unwrap(),
        b"foreign content"
    );

    let mut to =
        ZargApp::from_context_action(ContextAction::ExtractTo, vec![archive.clone()], &settings)
            .unwrap();
    let destination = directory.path().join("output");
    to.operation.destination = destination.to_string_lossy().into_owned();
    let form = std::mem::take(&mut to.operation);
    to.start_operation(form);
    wait_for_worker(&mut to);
    assert!(to.report.is_none(), "{:?}", to.report);
    assert_eq!(
        std::fs::read(destination.join("sample")).unwrap(),
        b"foreign content"
    );

    let mut direct =
        ZargApp::from_context_action(ContextAction::ExtractTo, vec![archive], &settings).unwrap();
    direct.operation.destination = directory
        .path()
        .join("direct")
        .to_string_lossy()
        .into_owned();
    let (events, received) = std::sync::mpsc::channel();
    let (_answers, answer_receiver) = std::sync::mpsc::channel();
    let progress = UiProgress {
        events: events.clone(),
        answers: Arc::new(Mutex::new(answer_receiver)),
        cancellation: None,
        limit_status_updates: false,
        last_status_update: Mutex::new(None),
    };
    build_job(
        OperationKind::ExtractArchive,
        std::mem::take(&mut direct.operation),
        events,
        progress,
        None,
        ExtractionChecksum::Never,
    )
    .unwrap()()
    .unwrap();
    let messages: Vec<_> = received
        .try_iter()
        .filter_map(|event| match event {
            UiEvent::Message(message) => Some(message),
            _ => None,
        })
        .collect();
    assert!(
        messages
            .iter()
            .any(|message| message == "Unpacking archive")
    );
    assert!(messages.iter().any(|message| message == "Extracting files"));
    assert!(
        !messages
            .iter()
            .any(|message| message == "Reading archive headers")
    );
}

#[test]
fn extract_to_archive_folder_ignores_remembered_destination() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("input.txt");
    let archive = directory.path().join("archive.zar");
    std::fs::write(&input, b"content").unwrap();
    operations::create_archive(archive.to_str().unwrap(), std::slice::from_ref(&input)).unwrap();
    let elsewhere = directory.path().join("elsewhere");
    let settings = crate::settings::Settings {
        last_extract_destination: Some(elsewhere.to_string_lossy().into_owned()),
        ..Default::default()
    };

    let mut app =
        ZargApp::from_context_action(ContextAction::ExtractToFolder, vec![archive], &settings)
            .unwrap();
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert_eq!(
        std::fs::read(directory.path().join("archive/input.txt")).unwrap(),
        b"content"
    );
    assert!(!elsewhere.exists());
    assert_eq!(
        app.last_extract_destination,
        settings.last_extract_destination
    );
}

#[test]
fn extract_here_dialog_renders_progress_and_cancel_requests_exit() {
    let cancellation = Arc::new(AtomicBool::new(false));
    let (_events_tx, events_rx) = mpsc::channel();
    let (answer_tx, _answer_rx) = mpsc::channel();
    drop(_answer_rx);
    let mut app = ZargApp {
        extract_here_mode: true,
        archive: "my_archive.zar".to_owned(),
        ..Default::default()
    };
    app.begin_worker_with_cancellation(
        events_rx,
        answer_tx,
        "Extracting entries...",
        Some(cancellation.clone()),
    );
    app.progress = 0.42;
    app.progress_known = true;

    let context = egui::Context::default();
    let input = egui::RawInput::default();
    context
        .run_ui(input, |ui| {
            app.render_extract_here_dialog(ui);
        })
        .drop_without_applying_deltas();
    assert!(!cancellation.load(Ordering::Relaxed));
    assert!(!app.exit_requested);

    let mut cancel_input = egui::RawInput::default();
    cancel_input.events.push(egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    });
    context
        .run_ui(cancel_input, |ui| {
            app.render_extract_here_dialog(ui);
        })
        .drop_without_applying_deltas();
    assert!(cancellation.load(Ordering::Relaxed));
    assert!(app.exit_requested);
}

#[test]
fn center_extract_here_window_positions_window_when_outer_rect_is_known() {
    let mut app = ZargApp {
        extract_here_mode: true,
        ..Default::default()
    };
    let context = egui::Context::default();
    let mut input = egui::RawInput::default();
    let viewport = input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
    viewport.outer_rect = Some(egui::Rect::from_min_size(
        egui::pos2(100.0, 100.0),
        egui::vec2(460.0, 160.0),
    ));
    context
        .run_ui(input, |ui| {
            app.center_extract_here_window(ui.ctx());
        })
        .drop_without_applying_deltas();
    #[cfg(not(all(target_os = "linux", target_env = "musl")))]
    if display_info::DisplayInfo::from_point(200, 200).is_ok() {
        assert!(app.centered_extract_here);
    }
}

#[test]
fn extract_here_encrypted_commits_shows_password_dialog_first_and_extracts_when_unlocked() {
    let directory = tempfile::tempdir().unwrap();
    let archive_dir = directory.path().join("sub");
    std::fs::create_dir_all(&archive_dir).unwrap();
    let input = archive_dir.join("secret.txt");
    std::fs::write(&input, b"secret data").unwrap();
    let archive = archive_dir.join("encrypted.zar");
    operations::create_archive_with_password_progress_and_filters_and_encryption(
        archive.to_str().unwrap(),
        std::slice::from_ref(&input),
        false,
        EncodingOptions::default(),
        Some((
            b"correct_pass".as_slice(),
            ContentAead::Aes256Gcm,
            EncryptionScope::HeaderAndData,
        )),
        None,
        CreateFilterOptions {
            input: CreateInputOptions::default(),
            filters: &FilterSet::default(),
        },
    )
    .unwrap();
    std::fs::remove_file(&input).unwrap();
    assert!(!input.exists());

    let mut app = ZargApp::from_context_action(
        ContextAction::ExtractHere,
        vec![archive],
        &crate::settings::Settings::default(),
    )
    .unwrap();
    assert!(app.is_extract_here_mode());
    assert!(app.has_encrypted_commits());
    assert!(!app.busy);

    let context = egui::Context::default();

    // 1. Enter wrong password
    {
        let state = app.extract_here_password.as_mut().unwrap();
        state.rows[0].password = "wrong_pass".to_owned();
    }
    let mut enter_input = egui::RawInput::default();
    enter_input.events.push(egui::Event::Key {
        key: egui::Key::Enter,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    });
    context
        .run_ui(enter_input, |ui| {
            app.render_extract_here_password_dialog(ui);
        })
        .drop_without_applying_deltas();

    for _ in 0..100 {
        std::thread::sleep(std::time::Duration::from_millis(20));
        let frame_input = egui::RawInput::default();
        context
            .run_ui(frame_input, |ui| {
                app.render_extract_here_password_dialog(ui);
            })
            .drop_without_applying_deltas();
        if app
            .extract_here_password
            .as_ref()
            .and_then(|s| s.error.as_ref())
            .is_some()
        {
            break;
        }
    }
    assert!(app.extract_here_password.as_ref().unwrap().error.is_some());
    assert!(!app.busy);
    assert!(!input.exists());

    // 2. Enter correct password
    {
        let state = app.extract_here_password.as_mut().unwrap();
        state.rows[0].password = "correct_pass".to_owned();
    }
    let mut enter_input2 = egui::RawInput::default();
    enter_input2.events.push(egui::Event::Key {
        key: egui::Key::Enter,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    });
    context
        .run_ui(enter_input2, |ui| {
            app.render_extract_here_password_dialog(ui);
        })
        .drop_without_applying_deltas();

    for _ in 0..100 {
        std::thread::sleep(std::time::Duration::from_millis(20));
        let frame_input = egui::RawInput::default();
        context
            .run_ui(frame_input, |ui| {
                app.render_extract_here_password_dialog(ui);
            })
            .drop_without_applying_deltas();
        if app.extract_here_password.is_none() {
            break;
        }
    }
    assert!(app.extract_here_password.is_none());
    assert!(app.busy);

    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert!(app.exit_requested);
    assert!(input.exists());
    assert_eq!(std::fs::read(&input).unwrap(), b"secret data");
}

#[test]
fn extract_here_encrypted_commits_cancel_password_dialog_requests_exit() {
    let directory = tempfile::tempdir().unwrap();
    let archive_dir = directory.path().join("sub");
    std::fs::create_dir_all(&archive_dir).unwrap();
    let input = archive_dir.join("secret.txt");
    std::fs::write(&input, b"secret data").unwrap();
    let archive = archive_dir.join("encrypted.zar");
    operations::create_archive_with_password_progress_and_filters_and_encryption(
        archive.to_str().unwrap(),
        std::slice::from_ref(&input),
        false,
        EncodingOptions::default(),
        Some((
            b"pass".as_slice(),
            ContentAead::Aes256Gcm,
            EncryptionScope::HeaderAndData,
        )),
        None,
        CreateFilterOptions {
            input: CreateInputOptions::default(),
            filters: &FilterSet::default(),
        },
    )
    .unwrap();

    let mut app = ZargApp::from_context_action(
        ContextAction::ExtractHere,
        vec![archive],
        &crate::settings::Settings::default(),
    )
    .unwrap();
    assert!(app.has_encrypted_commits());
    assert!(!app.busy);

    let context = egui::Context::default();
    let mut cancel_input = egui::RawInput::default();
    cancel_input.events.push(egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    });
    context
        .run_ui(cancel_input, |ui| {
            app.render_extract_here_password_dialog(ui);
        })
        .drop_without_applying_deltas();

    assert!(app.extract_here_password.is_none());
    assert!(app.exit_requested);
}

#[test]
fn default_password_enables_dialog_encryption_but_not_startup_archive() {
    let mut app = ZargApp {
        default_password: "default password".into(),
        ..Default::default()
    };
    app.create_default_archive();
    wait_for_worker(&mut app);
    let commits = operations::info_archive(&app.read_archive, false).unwrap();
    assert!(!commits[0].header_encrypted && !commits[0].data_encrypted);

    app.show_operation(OperationKind::AddToArchive);
    assert!(app.operation.password_is_set);
    app.operation.password_is_set = false;
    app.operation.add_archive_tab = dialogs::operation::AddArchiveTab::Encryption;
    egui::__run_test_ui(|ui| app.render_operation_dialog(ui.ctx()));
    assert!(!app.operation.password_is_set);
    app.close_operation();
    app.show_operation(OperationKind::AddToArchive);
    assert!(app.operation.password_is_set);
    app.close_operation();
    app.show_operation_now(OperationKind::NewArchive);
    assert!(app.operation.password_is_set);

    app.default_password.clear();
    app.show_operation_now(OperationKind::NewArchive);
    assert!(!app.operation.password_is_set);
}

#[test]
fn loaded_password_enables_existing_creation_form_without_overwriting_input() {
    let mut app = ZargApp::default();
    app.operation = app.new_operation_form(OperationKind::NewArchive, "");
    app.apply_default_password("saved password".into());
    assert!(app.operation.password_is_set);
    assert_eq!(app.operation.password, "saved password");
    assert_eq!(app.operation.password_confirm, "saved password");
    app.operation.password = "user input".into();
    app.operation.password_is_set = false;
    app.apply_default_password("another password".into());
    assert_eq!(app.operation.password, "user input");
    assert!(!app.operation.password_is_set);
}

#[test]
fn default_password_encrypts_added_commit() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("input.txt");
    std::fs::write(&input, b"contents").unwrap();
    let mut app = ZargApp {
        default_password: "default password".into(),
        ..Default::default()
    };
    app.create_default_archive();
    wait_for_worker(&mut app);
    app.show_operation(OperationKind::AddToArchive);
    app.operation.input_paths.push(input);
    click_add_archive_action(&mut app);
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    let commits = operations::info_archive(&app.read_archive, false).unwrap();
    assert!(commits.last().unwrap().data_encrypted);
    assert!(app.entries.iter().any(|(path, _)| path == "input.txt"));
}

#[test]
fn new_encrypted_archive_remembers_existing_commit_password() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("input.txt");
    std::fs::write(&input, b"contents").unwrap();
    let mut app = ZargApp::default();
    let mut form = app.new_operation_form(OperationKind::NewArchive, "");
    form.password_is_set = true;
    form.password = "GoodPassword9!".to_owned();
    form.password_confirm = form.password.clone();
    form.aead = 1;
    app.start_operation(form);
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);

    app.show_operation(OperationKind::AddToArchive);
    assert!(app.operation.password_is_set);
    assert_eq!(app.operation.aead, 1);
    assert!(app.operation.password.is_empty());
    assert!(app.operation.password_confirm.is_empty());
    app.operation.input_paths.push(input);
    app.operation.password = "GoodPassword9!".to_owned();
    app.operation.password_confirm = app.operation.password.clone();
    assert_eq!(app.operation.commit_unlocks.len(), 1);
    assert!(app.operation.commit_unlocks[0].selected);
    assert_eq!(app.operation.commit_unlocks[0].password, "GoodPassword9!");
    click_add_archive_action(&mut app);
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert!(app.entries.iter().any(|(path, _)| path == "input.txt"));
}

#[test]
fn add_unlocks_multiple_encrypted_commits_with_individual_passwords() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("archive.zar");
    let first = directory.path().join("first.txt");
    let second = directory.path().join("second.txt");
    let third = directory.path().join("third.txt");
    for path in [&first, &second, &third] {
        std::fs::write(path, path.file_name().unwrap().as_encoded_bytes()).unwrap();
    }
    let archive = archive.to_str().unwrap();
    operations::create_archive_with_password_progress_and_filters_and_encryption(
        archive,
        &[first],
        false,
        EncodingOptions::default(),
        Some((
            b"first password",
            ContentAead::Aes256Gcm,
            EncryptionScope::HeaderAndData,
        )),
        None,
        CreateFilterOptions {
            input: CreateInputOptions::default(),
            filters: &FilterSet::default(),
        },
    )
    .unwrap();
    operations::add_archive_with_encoding_progress_and_filters_and_encryption(
        archive,
        &[second],
        EncodingOptions::default(),
        None,
        AddInputOptions::default(),
        &FilterSet::default(),
        Some((
            b"second password",
            ContentAead::Aes256Gcm,
            EncryptionScope::HeaderAndData,
        )),
        &PasswordSet::new(Some(b"first password".to_vec())),
    )
    .unwrap();
    let mut app = ZargApp {
        archive: archive.to_owned(),
        read_archive: archive.to_owned(),
        ..Default::default()
    };
    app.show_operation(OperationKind::AddToArchive);
    assert_eq!(app.operation.commit_unlocks.len(), 2);
    let ids = operations::info_archive(archive, false).unwrap();
    assert_eq!(
        app.operation
            .commit_unlocks
            .iter()
            .map(|row| row.id)
            .collect::<Vec<_>>(),
        ids.iter().map(|commit| commit.id).collect::<Vec<_>>()
    );
    for (row, password) in app
        .operation
        .commit_unlocks
        .iter_mut()
        .zip(["first password", "second password"])
    {
        row.selected = true;
        row.password = password.to_owned();
    }
    app.operation.input_paths.push(third);
    app.operation.password_is_set = true;
    app.operation.password = "third password".to_owned();
    app.operation.password_confirm = app.operation.password.clone();
    let form = std::mem::take(&mut app.operation);
    app.start_operation(form);
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert_eq!(app.commit_ids.len(), 3);
    for name in ["first.txt", "second.txt", "third.txt"] {
        assert!(app.entries.iter().any(|(path, _)| path == name), "{name}");
    }
    app.show_operation(OperationKind::AddToArchive);
    assert_eq!(app.operation.commit_unlocks.len(), 3);
    for (row, password) in app.operation.commit_unlocks.iter().zip([
        "first password",
        "second password",
        "third password",
    ]) {
        assert!(row.selected);
        assert_eq!(row.password, password);
    }
}

#[test]
fn add_form_detects_data_only_encryption_and_reports_inspection_errors() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("archive.zar");
    let first = directory.path().join("first.txt");
    let second = directory.path().join("second.txt");
    std::fs::write(&first, b"one").unwrap();
    std::fs::write(&second, b"two").unwrap();
    let path = archive.to_str().unwrap();
    operations::create_archive(path, &[first]).unwrap();
    let mut app = ZargApp {
        archive: path.to_owned(),
        read_archive: path.to_owned(),
        ..Default::default()
    };
    app.show_operation(OperationKind::AddToArchive);
    assert!(app.operation.commit_unlocks.is_empty());
    app.close_operation();

    operations::add_archive_with_encoding_progress_and_filters_and_encryption(
        path,
        &[second],
        EncodingOptions::default(),
        None,
        AddInputOptions::default(),
        &FilterSet::default(),
        Some((b"password", ContentAead::Aes256Gcm, EncryptionScope::Data)),
        &PasswordSet::default(),
    )
    .unwrap();
    app.show_operation(OperationKind::AddToArchive);
    let commits = operations::info_archive(path, false).unwrap();
    assert_eq!(commits.len(), 2);
    assert!(!commits[1].header_encrypted && commits[1].data_encrypted);
    assert_eq!(app.operation.commit_unlocks.len(), 1);
    assert_eq!(app.operation.commit_unlocks[0].id, commits[1].id);
    app.close_operation();
    app.read_archive = directory
        .path()
        .join("missing.zar")
        .to_string_lossy()
        .into_owned();
    app.show_operation(OperationKind::AddToArchive);
    assert!(app.operation.kind.is_none());
    assert!(app.status.contains("Cannot inspect archive commits"));
}

#[test]
fn change_commits_encrypt_job_writes_to_requested_archive() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source.txt");
    let archive = directory.path().join("source.zar");
    let output = directory.path().join("encrypted.zar");
    std::fs::write(&source, b"secret contents").unwrap();
    operations::create_archive(archive.to_str().unwrap(), &[source]).unwrap();
    let commits = operations::info_archive(archive.to_str().unwrap(), false).unwrap();
    let commit_id = format!("{:08x}", u32::from_le_bytes(commits[0].id));

    let mut form = OperationForm::new(OperationKind::ChangeCommits, archive.to_str().unwrap());
    form.commit_ids = vec![commit_id.clone()];
    form.from_id.clone_from(&commit_id);
    form.to_id.clone_from(&commit_id);
    form.transform_output = output.to_string_lossy().into_owned();
    form.password = "GoodPassword9!".to_owned();
    form.password_confirm = form.password.clone();
    form.transform_strict = true;
    form.transform_action = 0;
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
        form,
        events.clone(),
        progress,
        None,
        ExtractionChecksum::Always,
    )
    .unwrap();
    job().unwrap();

    assert!(!commits[0].header_encrypted);
    let encrypted = operations::info_archive(output.to_str().unwrap(), false).unwrap();
    assert!(encrypted[0].header_encrypted);
    assert!(encrypted[0].data_encrypted);
    let password_set = PasswordSet::new(Some(b"GoodPassword9!".to_vec()));
    operations::list_archive_with_passwords(output.to_str().unwrap(), None, &password_set).unwrap();

    let changed = directory.path().join("changed.zar");
    let decrypted = directory.path().join("decrypted.zar");
    for (action, input, result, old_password, new_password) in [
        (2, &output, &changed, "GoodPassword9!", "Replacement9!"),
        (1, &changed, &decrypted, "Replacement9!", ""),
    ] {
        let mut form = OperationForm::new(OperationKind::ChangeCommits, input.to_str().unwrap());
        form.commit_ids = vec![commit_id.clone()];
        form.from_id.clone_from(&commit_id);
        form.to_id.clone_from(&commit_id);
        form.transform_output = result.to_string_lossy().into_owned();
        form.existing_password = old_password.to_owned();
        form.password = new_password.to_owned();
        form.transform_strict = true;
        form.transform_action = action;
        let (_answers, answer_rx) = mpsc::channel();
        let progress = UiProgress {
            events: events.clone(),
            answers: Arc::new(Mutex::new(answer_rx)),
            cancellation: None,
            limit_status_updates: false,
            last_status_update: Mutex::new(None),
        };
        let message = build_job(
            OperationKind::ChangeCommits,
            form,
            events.clone(),
            progress,
            None,
            ExtractionChecksum::Always,
        )
        .unwrap()()
        .unwrap();
        assert!(message.contains(if action == 2 { "Changed" } else { "Decrypted" }));
    }
    let changed_info = operations::info_archive(changed.to_str().unwrap(), false).unwrap();
    assert!(changed_info[0].header_encrypted && changed_info[0].data_encrypted);
    let changed_password = PasswordSet::new(Some(b"Replacement9!".to_vec()));
    let changed_contents =
        operations::list_archive_with_passwords(changed.to_str().unwrap(), None, &changed_password)
            .unwrap();
    assert!(
        changed_contents
            .iter()
            .any(|(path, _)| path.as_str() == "source.txt")
    );
    let decrypted_info = operations::info_archive(decrypted.to_str().unwrap(), false).unwrap();
    assert!(!decrypted_info[0].header_encrypted && !decrypted_info[0].data_encrypted);
    let decrypted_contents = operations::list_archive_with_passwords(
        decrypted.to_str().unwrap(),
        None,
        &PasswordSet::default(),
    )
    .unwrap();
    assert!(
        decrypted_contents
            .iter()
            .any(|(path, _)| path.as_str() == "source.txt")
    );
    let mut app = ZargApp {
        read_archive: output.to_string_lossy().into_owned(),
        archive_password: Some("GoodPassword9!".to_owned()),
        has_unsaved_changes: true,
        ..Default::default()
    };
    app.show_operation(OperationKind::NewArchive);
    wait_for_worker(&mut app);
    assert!(matches!(
        app.pending_archive_switch,
        Some(ArchiveSwitchAction::New)
    ));
    assert!(app.report.is_none(), "{:?}", app.report);
}

#[test]
fn operation_jobs_check_list_edit_metadata_and_extract_selected_files() {
    let directory = tempfile::tempdir().unwrap();
    let first = directory.path().join("first.txt");
    let second = directory.path().join("second.txt");
    let archive = directory.path().join("archive.zar");
    let destination = directory.path().join("output");
    std::fs::write(&first, b"first").unwrap();
    std::fs::write(&second, b"second").unwrap();
    let archive = archive.to_str().unwrap();
    operations::create_archive(archive, &[first, second]).unwrap();

    let run = |kind, form| {
        let (events, _event_rx) = mpsc::channel();
        let (_answers, answer_rx) = mpsc::channel();
        let progress = UiProgress {
            events: events.clone(),
            answers: Arc::new(Mutex::new(answer_rx)),
            cancellation: None,
            limit_status_updates: false,
            last_status_update: Mutex::new(None),
        };
        build_job(
            kind,
            form,
            events,
            progress,
            None,
            ExtractionChecksum::Always,
        )
        .unwrap()()
        .unwrap()
    };

    let kind = OperationKind::ListArchive;
    assert!(run(kind, OperationForm::new(kind, archive)).contains("Loaded 2 entries"));
    let kind = OperationKind::TestArchive;
    assert!(run(kind, OperationForm::new(kind, archive)).contains("Validated 1 commit(s)"));

    let kind = OperationKind::CustomMetadata;
    let mut form = OperationForm::new(kind, archive);
    form.meta_new.push(("project".into(), "test".into()));
    assert!(run(kind, form).contains("1 set, 0 removed"));
    assert_eq!(
        operations::read_custom_metadata(archive)
            .unwrap()
            .get("project"),
        Some(&zarlib::MetadataType::String("test".into()))
    );

    let kind = OperationKind::ExtractArchive;
    for dry_run in [true, false] {
        let mut form = OperationForm::new(kind, archive);
        form.destination = destination.to_string_lossy().into_owned();
        form.extract_selected_only = true;
        form.extract_selected_paths.insert("first.txt".into());
        form.dry_run = dry_run;
        let message = run(kind, form);
        assert!(message.contains(if dry_run { "planned" } else { "extracted" }));
        assert_eq!(destination.join("first.txt").exists(), !dry_run);
        assert!(!destination.join("second.txt").exists());
    }
    assert_eq!(
        std::fs::read(destination.join("first.txt")).unwrap(),
        b"first"
    );
}

#[test]
fn archive_contents_default_to_normal_view() {
    assert_eq!(ArchiveView::default(), ArchiveView::Normal);
}

#[test]
fn destination_path_requires_existing_directory_or_parent() {
    let directory =
        std::env::temp_dir().join(format!("zarg-destination-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).unwrap();
    assert!(valid_destination_path(directory.to_str().unwrap()));
    assert!(valid_destination_path(
        directory.join("new-output").to_str().unwrap()
    ));
    assert!(valid_destination_path(
        directory.join("missing-parent/output").to_str().unwrap()
    ));
    let file = directory.join("existing-file");
    std::fs::write(&file, b"test").unwrap();
    assert!(!valid_destination_path(file.to_str().unwrap()));
    assert!(!valid_destination_path(""));
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn named_archive_uses_selected_item_stem_and_parent() {
    let parent = std::env::temp_dir();
    assert_eq!(
        named_archive_path(&parent.join("a file.txt")).unwrap(),
        parent.join("a file.zar")
    );
    assert_eq!(
        named_archive_path(std::path::Path::new("relative-folder")).unwrap(),
        PathBuf::from("relative-folder.zar")
    );
}

#[test]
fn archive_folder_destination_uses_archive_name_and_parent() {
    let parent = std::env::temp_dir();
    assert_eq!(
        archive_folder_destination(&parent.join("foo.zar")).unwrap(),
        parent.join("foo")
    );
    assert_eq!(
        archive_folder_destination(std::path::Path::new("foo.zar")).unwrap(),
        PathBuf::from("foo")
    );
}

#[test]
fn saving_archive_copies_staged_contents_and_replaces_target() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("working.zar");
    let target = directory.path().join("archive.zar");
    std::fs::write(&source, b"updated archive").unwrap();
    std::fs::write(&target, b"old archive").unwrap();

    save_archive_copy(source.to_str().unwrap(), target.to_str().unwrap()).unwrap();

    assert_eq!(std::fs::read(target).unwrap(), b"updated archive");
}

#[test]
fn undo_cache_is_empty_and_detects_external_base_changes() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("input.txt");
    let archive = directory.path().join("archive.zar");
    std::fs::write(&input, b"base").unwrap();
    operations::create_archive(archive.to_str().unwrap(), &[input]).unwrap();
    let before = std::fs::read(&archive).unwrap();
    let cache = OverlayCache::new(&archive).unwrap();
    assert!(
        operations::list_archive(cache.path().to_str().unwrap(), None, None)
            .unwrap()
            .is_empty()
    );
    assert_eq!(std::fs::read(&archive).unwrap(), before);
    cache.verify_base(&archive).unwrap();
    std::fs::write(&archive, b"externally modified").unwrap();
    assert!(cache.verify_base(&archive).is_err());
}

#[test]
fn cached_add_stages_entries_without_copying_base() {
    let directory = tempfile::tempdir().unwrap();
    let base_input = directory.path().join("base.txt");
    let added = directory.path().join("added.txt");
    let archive = directory.path().join("base.zar");
    std::fs::write(&base_input, b"base").unwrap();
    std::fs::write(&added, b"added").unwrap();
    operations::create_archive(archive.to_str().unwrap(), &[base_input]).unwrap();
    let before = std::fs::read(&archive).unwrap();
    let mut app = ZargApp::default();
    app.open_archive(archive.clone(), None);
    wait_for_worker(&mut app);
    app.show_operation(OperationKind::AddToArchive);
    app.operation.input_paths.push(added);
    let form = std::mem::take(&mut app.operation);
    app.start_cached_add(form);
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert!(app.has_unsaved_changes);
    assert!(app.entries.iter().any(|(path, _)| path == "added.txt"));
    assert_eq!(std::fs::read(&archive).unwrap(), before);
    assert_eq!(app.read_archive, archive.to_string_lossy());
    assert!(app.overlay_cache.is_some());
}

#[test]
fn cached_undo_restores_each_staged_state() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("base.zar");
    let original = directory.path().join("original.txt");
    std::fs::write(&original, b"original").unwrap();
    operations::create_archive(archive.to_str().unwrap(), &[original]).unwrap();
    let before = std::fs::read(&archive).unwrap();
    let mut app = ZargApp::default();
    app.open_archive(archive.clone(), None);
    wait_for_worker(&mut app);
    for name in ["first.txt", "second.txt"] {
        let input = directory.path().join(name);
        std::fs::write(&input, name).unwrap();
        app.show_operation(OperationKind::AddToArchive);
        app.operation.input_paths.push(input);
        let form = std::mem::take(&mut app.operation);
        app.start_cached_add(form);
        wait_for_worker(&mut app);
        assert!(app.report.is_none(), "{:?}", app.report);
    }
    app.start_cached_undo(1);
    wait_for_worker(&mut app);
    assert!(app.entries.iter().any(|(path, _)| path == "first.txt"));
    assert!(!app.entries.iter().any(|(path, _)| path == "second.txt"));
    assert!(app.has_unsaved_changes);
    app.start_cached_undo(1);
    wait_for_worker(&mut app);
    assert!(!app.has_unsaved_changes);
    assert_eq!(app.commit_ids.len(), 1);
    assert!(!app.entries.iter().any(|(path, _)| path == "first.txt"));
    assert_eq!(std::fs::read(&archive).unwrap(), before);
}

#[test]
fn cached_history_selection_shows_each_revision() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("base.zar");
    let original = directory.path().join("original.txt");
    std::fs::write(&original, b"original").unwrap();
    operations::create_archive(archive.to_str().unwrap(), &[original]).unwrap();
    let mut app = ZargApp::default();
    app.open_archive(archive, None);
    wait_for_worker(&mut app);
    for name in ["first.txt", "second.txt"] {
        let input = directory.path().join(name);
        std::fs::write(&input, name).unwrap();
        app.show_operation(OperationKind::AddToArchive);
        app.operation.input_paths.push(input);
        app.operation.commit_name = name.replace(".txt", "");
        let form = std::mem::take(&mut app.operation);
        app.start_cached_add(form);
        wait_for_worker(&mut app);
    }
    let base_id = app.commit_ids[0].clone();
    let first_id = app.commit_ids[1].clone();
    app.select_commit(base_id);
    wait_for_worker(&mut app);
    assert!(!app.entries.iter().any(|(path, _)| path == "first.txt"));
    app.select_commit(first_id.clone());
    wait_for_worker(&mut app);
    assert!(app.entries.iter().any(|(path, _)| path == "first.txt"));
    assert!(!app.entries.iter().any(|(path, _)| path == "second.txt"));
    app.select_commit(app.commit_ids.last().unwrap().clone());
    wait_for_worker(&mut app);
    app.select_first_commit(first_id);
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert!(!app.entries.iter().any(|(path, _)| path == "original.txt"));
    assert!(app.entries.iter().any(|(path, _)| path == "first.txt"));
    assert!(app.entries.iter().any(|(path, _)| path == "second.txt"));
    let output = directory.path().join("range-output");
    app.show_operation(OperationKind::ExtractArchive);
    app.operation.destination = output.to_string_lossy().into_owned();
    let form = std::mem::take(&mut app.operation);
    app.start_operation(form);
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert!(!output.join("original.txt").exists());
    assert_eq!(
        std::fs::read(output.join("first.txt")).unwrap(),
        b"first.txt"
    );
    assert_eq!(
        std::fs::read(output.join("second.txt")).unwrap(),
        b"second.txt"
    );
    app.select_commit_pattern("second*".into());
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert_eq!(app.entries.len(), 1);
    assert_eq!(app.entries[0].0, "second.txt");
    let output = directory.path().join("pattern-output");
    app.show_operation(OperationKind::ExtractArchive);
    app.operation.destination = output.to_string_lossy().into_owned();
    let form = std::mem::take(&mut app.operation);
    app.start_operation(form);
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert_eq!(
        std::fs::read(output.join("second.txt")).unwrap(),
        b"second.txt"
    );
    assert!(!output.join("first.txt").exists());
}

#[test]
fn temporary_archive_view_keeps_cache_and_original_intact() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("base.zar");
    let original = directory.path().join("original.txt");
    let added = directory.path().join("added.txt");
    std::fs::write(&original, b"original").unwrap();
    std::fs::write(&added, b"added").unwrap();
    operations::create_archive(archive.to_str().unwrap(), &[original]).unwrap();
    let before = std::fs::read(&archive).unwrap();
    let mut app = ZargApp::default();
    app.open_archive(archive.clone(), None);
    wait_for_worker(&mut app);
    app.show_operation(OperationKind::AddToArchive);
    app.operation.input_paths.push(added);
    let form = std::mem::take(&mut app.operation);
    app.start_cached_add(form);
    wait_for_worker(&mut app);
    let view = app.temporary_archive_view().unwrap().unwrap();
    let path = view.path().join("view.zar");
    let output = directory.path().join("extracted.txt");
    operations::extract_single_file(
        path.to_str().unwrap(),
        "added.txt",
        &output,
        &PasswordSet::default(),
    )
    .unwrap();
    assert_eq!(std::fs::read(output).unwrap(), b"added");
    assert_eq!(std::fs::read(archive).unwrap(), before);
    assert!(app.overlay_cache.is_some());
    assert_eq!(app.rewrite_snapshots.len(), 1);
}

#[test]
fn extracting_staged_selection_preserves_cache_until_save() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("base.zar");
    let original = directory.path().join("original.txt");
    let added = directory.path().join("added.txt");
    std::fs::write(&original, b"original").unwrap();
    std::fs::write(&added, b"added").unwrap();
    operations::create_archive(archive.to_str().unwrap(), &[original]).unwrap();
    let before = std::fs::read(&archive).unwrap();
    let mut app = ZargApp::default();
    app.open_archive(archive.clone(), None);
    wait_for_worker(&mut app);
    app.show_operation(OperationKind::AddToArchive);
    app.operation.input_paths.push(added);
    let form = std::mem::take(&mut app.operation);
    app.start_operation(form);
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);

    app.selected = ["added.txt".to_owned()].into_iter().collect();
    app.show_operation_now(OperationKind::ExtractArchive);
    app.operation.extract_selected_only = true;
    let output = directory.path().join("output");
    app.operation.destination = output.to_string_lossy().into_owned();
    let form = std::mem::take(&mut app.operation);
    app.start_operation(form);
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert_eq!(std::fs::read(output.join("added.txt")).unwrap(), b"added");
    assert!(!output.join("original.txt").exists());
    assert_eq!(std::fs::read(&archive).unwrap(), before);
    assert!(app.overlay_cache.is_some());
    assert_eq!(app.rewrite_snapshots.len(), 1);

    app.save_archive();
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert_eq!(
        operations::info_archive(archive.to_str().unwrap(), false)
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn saving_cached_additions_appends_one_commit() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("base.zar");
    let original = directory.path().join("original.txt");
    std::fs::write(&original, b"original").unwrap();
    operations::create_archive(archive.to_str().unwrap(), &[original]).unwrap();
    let mut app = ZargApp::default();
    app.open_archive(archive.clone(), None);
    wait_for_worker(&mut app);
    for name in ["first.txt", "second.txt"] {
        let input = directory.path().join(name);
        std::fs::write(&input, name).unwrap();
        app.show_operation(OperationKind::AddToArchive);
        app.operation.input_paths.push(input);
        app.operation.commit_name = if name == "first.txt" {
            "first"
        } else {
            "second"
        }
        .into();
        if name == "first.txt" {
            app.operation.commit_description = "First addition".into();
        }
        let form = std::mem::take(&mut app.operation);
        app.start_cached_add(form);
        wait_for_worker(&mut app);
        assert!(app.report.is_none(), "{:?}", app.report);
    }
    app.save_archive();
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert!(!app.has_unsaved_changes);
    assert!(app.overlay_cache.is_none());
    let commits = operations::info_archive(archive.to_str().unwrap(), false).unwrap();
    assert_eq!(commits.len(), 2);
    assert_eq!(commits[1].name.as_deref(), Some("second"));
    assert_eq!(commits[1].description.as_deref(), Some("First addition"));
    assert_eq!(app.commit_ids.len(), 2);
    let toc = operations::list_archive(archive.to_str().unwrap(), None, None).unwrap();
    assert!(toc.get(&ArchivePath::new("first.txt").unwrap()).is_some());
    assert!(toc.get(&ArchivePath::new("second.txt").unwrap()).is_some());
}

#[test]
fn encrypted_cached_additions_save_as_one_encrypted_commit() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("base.zar");
    let original = directory.path().join("original.txt");
    std::fs::write(&original, b"original").unwrap();
    operations::create_archive(archive.to_str().unwrap(), &[original]).unwrap();
    let mut app = ZargApp::default();
    app.open_archive(archive.clone(), None);
    wait_for_worker(&mut app);
    for name in ["first.txt", "second.txt"] {
        let input = directory.path().join(name);
        std::fs::write(&input, name).unwrap();
        app.show_operation(OperationKind::AddToArchive);
        app.operation.input_paths.push(input);
        app.operation.password_is_set = true;
        app.operation.password = "secret".to_owned();
        app.operation.password_confirm = "secret".to_owned();
        app.operation.encryption_scope = 0;
        if name == "first.txt" {
            app.operation.commit_name = "encrypted".into();
            app.operation.commit_description = "Private".into();
        }
        click_add_archive_action(&mut app);
        wait_for_worker(&mut app);
        assert!(app.report.is_none(), "{:?}", app.report);
    }
    app.save_archive();
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    let commits = operations::info_archive(archive.to_str().unwrap(), false).unwrap();
    assert_eq!(commits.len(), 2);
    assert!(commits[1].header_encrypted && commits[1].data_encrypted);
    let passwords = PasswordSet::new(Some(b"secret".to_vec()));
    let unlocked =
        operations::info_archive_with_passwords(archive.to_str().unwrap(), false, &passwords)
            .unwrap();
    assert_eq!(unlocked[1].name.as_deref(), Some("encrypted"));
    assert_eq!(unlocked[1].description.as_deref(), Some("Private"));
    let output = directory.path().join("extracted.txt");
    operations::extract_single_file(
        archive.to_str().unwrap(),
        "second.txt",
        &output,
        &PasswordSet::new(Some(b"secret".to_vec())),
    )
    .unwrap();
    assert_eq!(std::fs::read(output).unwrap(), b"second.txt");
}

#[test]
fn cached_save_as_preserves_original_and_rejects_changed_base() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("base.zar");
    let saved = directory.path().join("saved.zar");
    let original = directory.path().join("original.txt");
    let added = directory.path().join("added.txt");
    std::fs::write(&original, b"original").unwrap();
    std::fs::write(&added, b"added").unwrap();
    operations::create_archive(archive.to_str().unwrap(), &[original]).unwrap();
    let before = std::fs::read(&archive).unwrap();
    let mut app = ZargApp::default();
    app.open_archive(archive.clone(), None);
    wait_for_worker(&mut app);
    app.show_operation(OperationKind::AddToArchive);
    app.operation.input_paths.push(added);
    let form = std::mem::take(&mut app.operation);
    app.start_cached_add(form);
    wait_for_worker(&mut app);
    app.archive_lock = None;
    std::fs::write(&archive, b"changed externally").unwrap();
    assert!(!app.save_archive_to(saved.to_string_lossy().into_owned()));
    assert!(app.has_unsaved_changes);
    assert!(!saved.exists());
    std::fs::write(&archive, &before).unwrap();
    let metadata = std::fs::metadata(&archive).unwrap();
    let cache = app.overlay_cache.as_mut().unwrap();
    cache.base_length = metadata.len();
    cache.base_modified = metadata.modified().unwrap();
    assert!(app.save_archive_to(saved.to_string_lossy().into_owned()));
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert_eq!(std::fs::read(&archive).unwrap(), before);
    assert_eq!(
        operations::info_archive(saved.to_str().unwrap(), false)
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn materializing_cache_preserves_undo_states() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("base.zar");
    let original = directory.path().join("original.txt");
    std::fs::write(&original, b"original").unwrap();
    operations::create_archive(archive.to_str().unwrap(), &[original]).unwrap();
    let mut app = ZargApp::default();
    app.open_archive(archive.clone(), None);
    wait_for_worker(&mut app);
    for name in ["first.txt", "second.txt"] {
        let input = directory.path().join(name);
        std::fs::write(&input, name).unwrap();
        app.show_operation(OperationKind::AddToArchive);
        app.operation.input_paths.push(input);
        let form = std::mem::take(&mut app.operation);
        app.start_cached_add(form);
        wait_for_worker(&mut app);
    }
    app.materialize_overlay().unwrap();
    assert!(app.overlay_cache.is_none());
    assert_eq!(
        operations::info_archive(&app.read_archive, false)
            .unwrap()
            .len(),
        3
    );
    assert_eq!(app.rewrite_snapshots.len(), 2);
    assert_eq!(
        operations::info_archive(
            app.rewrite_snapshots[0]
                .directory
                .path()
                .join("before.zar")
                .to_str()
                .unwrap(),
            false
        )
        .unwrap()
        .len(),
        1
    );
    assert_eq!(
        operations::info_archive(
            app.rewrite_snapshots[1]
                .directory
                .path()
                .join("before.zar")
                .to_str()
                .unwrap(),
            false
        )
        .unwrap()
        .len(),
        2
    );
    assert_eq!(
        operations::info_archive(archive.to_str().unwrap(), false)
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn cached_removal_is_compacted_with_additions() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("base.zar");
    let original = directory.path().join("original.txt");
    let added = directory.path().join("added.txt");
    std::fs::write(&original, b"original").unwrap();
    std::fs::write(&added, b"added").unwrap();
    operations::create_archive(archive.to_str().unwrap(), &[original]).unwrap();
    let mut app = ZargApp::default();
    app.open_archive(archive.clone(), None);
    wait_for_worker(&mut app);
    app.show_operation(OperationKind::AddToArchive);
    app.operation.input_paths.push(added);
    let form = std::mem::take(&mut app.operation);
    app.start_cached_add(form);
    wait_for_worker(&mut app);
    let mut form = app.new_operation_form(OperationKind::RemoveEntries, &app.archive);
    form.remove_text = "original.txt".into();
    app.start_cached_removal(form);
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert!(!app.entries.iter().any(|(path, _)| path == "original.txt"));
    app.save_archive();
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert_eq!(
        operations::info_archive(archive.to_str().unwrap(), false)
            .unwrap()
            .len(),
        2
    );
    let toc = operations::list_archive(archive.to_str().unwrap(), None, None).unwrap();
    assert!(
        toc.get(&ArchivePath::new("original.txt").unwrap())
            .is_none()
    );
    assert!(toc.get(&ArchivePath::new("added.txt").unwrap()).is_some());
}

#[test]
fn cached_move_is_undoable_and_saved() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("base.zar");
    let source = directory.path().join("original.txt");
    std::fs::write(&source, b"original contents").unwrap();
    operations::create_archive(archive.to_str().unwrap(), &[source]).unwrap();
    let mut app = ZargApp::default();
    app.open_archive(archive.clone(), None);
    wait_for_worker(&mut app);
    let from = ArchivePath::new("original.txt").unwrap();
    let to = ArchivePath::new("renamed.txt").unwrap();
    app.start_cached_move(vec![(from.clone(), to.clone())]);
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert!(app.entries.iter().any(|(path, _)| path == "renamed.txt"));
    assert_eq!(app.rewrite_snapshots.len(), 1);
    app.save_archive();
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    let toc = operations::list_archive(archive.to_str().unwrap(), None, None).unwrap();
    assert!(toc.get(&from).is_none());
    assert!(toc.get(&to).is_some());
    let output = directory.path().join("output.txt");
    operations::extract_single_file(
        archive.to_str().unwrap(),
        to.as_str(),
        &output,
        &PasswordSet::default(),
    )
    .unwrap();
    assert_eq!(std::fs::read(output).unwrap(), b"original contents");
}

#[test]
fn alt_s_opens_settings_even_with_text_focus_or_a_busy_worker() {
    for (modifiers, opens) in [
        (egui::Modifiers::ALT, true),
        (egui::Modifiers::NONE, false),
        (egui::Modifiers::ALT | egui::Modifiers::CTRL, false),
        (egui::Modifiers::ALT | egui::Modifiers::SHIFT, false),
    ] {
        let context = egui::Context::default();
        let mut app = ZargApp {
            busy: true,
            ..Default::default()
        };
        let mut text = String::new();
        context
            .run_ui(egui::RawInput::default(), |ui| {
                ui.text_edit_singleline(&mut text).request_focus();
            })
            .drop_without_applying_deltas();
        let input = egui::RawInput {
            events: vec![
                egui::Event::ModifiersChanged(modifiers),
                egui::Event::Key {
                    key: egui::Key::S,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers,
                },
                egui::Event::ModifiersChanged(egui::Modifiers::NONE),
            ],
            ..Default::default()
        };
        context
            .run_ui(input, |ui| {
                app.handle_global_shortcuts(ui.ctx());
                if opens {
                    assert!(!ui.input(|input| input.key_pressed(egui::Key::S)));
                }
            })
            .drop_without_applying_deltas();
        assert_eq!(app.show_settings, opens);
    }
}

#[test]
fn archive_command_shortcuts_follow_toolbar_availability() {
    fn shortcut(app: &mut ZargApp, key: egui::Key, modifiers: egui::Modifiers) {
        let context = egui::Context::default();
        context
            .run_ui(
                egui::RawInput {
                    events: vec![egui::Event::Key {
                        key,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers,
                    }],
                    ..Default::default()
                },
                |ui| app.handle_global_shortcuts(ui.ctx()),
            )
            .drop_without_applying_deltas();
    }

    let mut app = ZargApp::default();
    for key in [
        egui::Key::A,
        egui::Key::E,
        egui::Key::I,
        egui::Key::J,
        egui::Key::F,
    ] {
        shortcut(&mut app, key, egui::Modifiers::ALT);
        assert!(app.operation.kind.is_none());
        assert!(app.info_loading.is_none());
        assert!(!app.find.open);
    }
    shortcut(
        &mut app,
        egui::Key::N,
        egui::Modifiers::ALT | egui::Modifiers::CTRL,
    );
    assert!(app.operation.kind.is_none());
    shortcut(&mut app, egui::Key::N, egui::Modifiers::ALT);
    assert_eq!(app.operation.kind, Some(OperationKind::NewArchive));
    app.close_operation();

    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("archive.zar");
    let file = directory.path().join("file.txt");
    std::fs::write(&file, b"contents").unwrap();
    operations::create_archive(archive.to_str().unwrap(), &[file]).unwrap();
    app.open_archive(archive, None);
    wait_for_worker(&mut app);
    shortcut(
        &mut app,
        egui::Key::F,
        egui::Modifiers::ALT | egui::Modifiers::CTRL,
    );
    assert!(!app.find.open);
    shortcut(&mut app, egui::Key::F, egui::Modifiers::ALT);
    assert!(app.find.open);
    app.find.open = false;
    app.selected.insert("file.txt".into());
    shortcut(&mut app, egui::Key::A, egui::Modifiers::ALT);
    assert_eq!(app.operation.kind, Some(OperationKind::AddToArchive));
    app.close_operation();
    shortcut(&mut app, egui::Key::E, egui::Modifiers::ALT);
    assert_eq!(app.operation.kind, Some(OperationKind::ExtractArchive));
    assert!(app.operation.extract_selected_paths.contains("file.txt"));
    app.close_operation();
    shortcut(&mut app, egui::Key::I, egui::Modifiers::ALT);
    assert!(app.info_loading.is_some());
    let context = egui::Context::default();
    for _ in 0..12_000 {
        app.poll_archive_info(&context);
        if app.info_loading.is_none() {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(app.info_view.is_some());
    app.clear_archive_info();

    shortcut(&mut app, egui::Key::J, egui::Modifiers::ALT);
    assert!(app.operation.kind.is_none());
    app.commit_ids.push("12345678".into());
    shortcut(&mut app, egui::Key::J, egui::Modifiers::ALT);
    assert_eq!(app.operation.kind, Some(OperationKind::JoinCommits));
    app.close_operation();

    app.imported_archive_dir = Some(tempfile::tempdir().unwrap());
    shortcut(&mut app, egui::Key::A, egui::Modifiers::ALT);
    shortcut(&mut app, egui::Key::I, egui::Modifiers::ALT);
    shortcut(&mut app, egui::Key::J, egui::Modifiers::ALT);
    assert!(app.operation.kind.is_none());
    assert!(app.info_loading.is_none());
    shortcut(&mut app, egui::Key::E, egui::Modifiers::ALT);
    assert_eq!(app.operation.kind, Some(OperationKind::ExtractArchive));
    app.close_operation();
    app.imported_archive_dir = None;

    app.busy = true;
    for key in [
        egui::Key::N,
        egui::Key::O,
        egui::Key::A,
        egui::Key::E,
        egui::Key::I,
        egui::Key::J,
        egui::Key::F,
    ] {
        shortcut(&mut app, key, egui::Modifiers::ALT);
    }
    assert!(app.operation.kind.is_none());
    assert!(app.info_loading.is_none());
    assert!(!app.find.open);
    assert!(app.pending_archive_switch.is_none());
    app.busy = false;
    app.has_unsaved_changes = true;
    app.latest_archive_empty = Some(false);
    shortcut(&mut app, egui::Key::O, egui::Modifiers::ALT);
    assert!(matches!(
        app.pending_archive_switch,
        Some(ArchiveSwitchAction::OpenDialog)
    ));
}

#[test]
fn ctrl_e_opens_export_only_when_available() {
    fn shortcut(app: &mut ZargApp, modifiers: egui::Modifiers) {
        let context = egui::Context::default();
        context
            .run_ui(
                egui::RawInput {
                    events: vec![egui::Event::Key {
                        key: egui::Key::E,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers,
                    }],
                    ..Default::default()
                },
                |ui| app.handle_global_shortcuts(ui.ctx()),
            )
            .drop_without_applying_deltas();
    }

    let mut app = ZargApp::default();
    shortcut(&mut app, egui::Modifiers::CTRL);
    assert!(app.export_dialog.is_none());

    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("archive.zar");
    let file = directory.path().join("file.txt");
    std::fs::write(&file, b"contents").unwrap();
    operations::create_archive(archive.to_str().unwrap(), &[file]).unwrap();
    app.open_archive(archive, None);
    wait_for_worker(&mut app);

    shortcut(&mut app, egui::Modifiers::CTRL | egui::Modifiers::SHIFT);
    assert!(app.export_dialog.is_none());
    shortcut(&mut app, egui::Modifiers::CTRL);
    assert!(app.export_dialog.is_some());
}

#[test]
fn ctrl_s_saves_staged_changes_and_respects_save_availability() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("archive.zar");
    let original = directory.path().join("original.txt");
    let added = directory.path().join("added.txt");
    std::fs::write(&original, b"original").unwrap();
    std::fs::write(&added, b"added").unwrap();
    operations::create_archive(archive.to_str().unwrap(), &[original]).unwrap();
    let mut app = ZargApp::default();
    app.open_archive(archive.clone(), None);
    wait_for_worker(&mut app);
    app.show_operation(OperationKind::AddToArchive);
    app.operation.input_paths.push(added);
    let form = std::mem::take(&mut app.operation);
    app.start_cached_add(form);
    wait_for_worker(&mut app);
    assert!(app.has_unsaved_changes);

    let context = egui::Context::default();
    let mut text = String::new();
    context
        .run_ui(egui::RawInput::default(), |ui| {
            ui.text_edit_singleline(&mut text).request_focus();
        })
        .drop_without_applying_deltas();
    let input = |modifiers| egui::RawInput {
        events: [true, false]
            .into_iter()
            .map(|pressed| egui::Event::Key {
                key: egui::Key::S,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers,
            })
            .collect(),
        ..Default::default()
    };
    app.busy = true;
    for modifiers in [
        egui::Modifiers::CTRL,
        egui::Modifiers::CTRL | egui::Modifiers::SHIFT,
    ] {
        context
            .run_ui(input(modifiers), |ui| {
                app.handle_global_shortcuts(ui.ctx());
                assert!(!ui.input(|input| input.key_pressed(egui::Key::S)));
            })
            .drop_without_applying_deltas();
    }
    assert!(app.has_unsaved_changes);
    app.busy = false;
    context
        .run_ui(input(egui::Modifiers::CTRL | egui::Modifiers::ALT), |ui| {
            app.handle_global_shortcuts(ui.ctx());
        })
        .drop_without_applying_deltas();
    assert!(!app.busy);
    context
        .run_ui(input(egui::Modifiers::CTRL), |ui| {
            app.handle_global_shortcuts(ui.ctx());
        })
        .drop_without_applying_deltas();
    assert!(app.busy);
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert!(!app.has_unsaved_changes);
    let entries = operations::list_archive(archive.to_str().unwrap(), None, None).unwrap();
    assert!(
        entries
            .get(&ArchivePath::new("added.txt").unwrap())
            .is_some()
    );
}

#[test]
fn ctrl_f_focuses_the_main_filter_and_allows_typing() {
    let context = egui::Context::default();
    let mut app = ZargApp {
        busy: true,
        entries: vec![
            ("match.txt".into(), EntryData::File(1)),
            ("other.txt".into(), EntryData::File(1)),
        ],
        ..Default::default()
    };
    let ctrl = egui::Modifiers {
        ctrl: true,
        command: true,
        ..Default::default()
    };
    let input = |modifiers| egui::RawInput {
        events: vec![egui::Event::Key {
            key: egui::Key::F,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }],
        ..Default::default()
    };
    context
        .run_ui(input(ctrl | egui::Modifiers::ALT), |ui| {
            app.render_toolbar(ui)
        })
        .drop_without_applying_deltas();
    assert!(!context.memory(|memory| memory.has_focus(egui::Id::unique("archive-filter"))));
    let mut other_text = String::new();
    context
        .run_ui(egui::RawInput::default(), |ui| {
            ui.text_edit_singleline(&mut other_text).request_focus();
            app.render_toolbar(ui);
        })
        .drop_without_applying_deltas();
    context
        .run_ui(input(ctrl), |ui| app.render_toolbar(ui))
        .drop_without_applying_deltas();
    assert!(context.memory(|memory| memory.has_focus(egui::Id::unique("archive-filter"))));
    context
        .run_ui(
            egui::RawInput {
                events: vec![egui::Event::Text("match".into())],
                ..Default::default()
            },
            |ui| app.render_toolbar(ui),
        )
        .drop_without_applying_deltas();
    assert_eq!(app.filter_text, "match");
    assert_eq!(app.visible_entry_indices, vec![0]);
}

#[test]
fn f2_renames_selected_row_but_not_while_editing_text() {
    let context = egui::Context::default();
    let mut app = ZargApp::default();
    app.selected.insert("folder/file.txt".into());
    context
        .run_ui(egui::RawInput::default(), |ui| {
            ui.button("row").request_focus();
        })
        .drop_without_applying_deltas();
    let key = egui::Event::Key {
        key: egui::Key::F2,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    let input = egui::RawInput {
        events: vec![key.clone()],
        ..Default::default()
    };
    context
        .run_ui(input, |ui| app.handle_archive_shortcuts(ui.ctx()))
        .drop_without_applying_deltas();
    assert_eq!(app.rename_dialog.as_ref().unwrap().1, "file.txt");
    app.rename_dialog = None;
    let mut text = String::new();
    context
        .run_ui(egui::RawInput::default(), |ui| {
            ui.text_edit_singleline(&mut text).request_focus();
        })
        .drop_without_applying_deltas();
    let input = egui::RawInput {
        events: vec![key],
        ..Default::default()
    };
    context
        .run_ui(input, |ui| app.handle_archive_shortcuts(ui.ctx()))
        .drop_without_applying_deltas();
    assert!(app.rename_dialog.is_none());
}

#[test]
fn internal_drag_moves_selected_entries_into_folder_in_each_view() {
    for (view, target_file) in [
        ArchiveView::Normal,
        ArchiveView::Compact,
        ArchiveView::Details,
        ArchiveView::Structured,
    ]
    .into_iter()
    .flat_map(|view| [(view, false), (view, true)])
    {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("source.txt");
        let source_folder = directory.path().join("source-folder");
        let target_folder = directory.path().join("target");
        let archive = directory.path().join("base.zar");
        std::fs::create_dir(&source_folder).unwrap();
        std::fs::create_dir(&target_folder).unwrap();
        std::fs::write(target_folder.join("marker.txt"), b"marker").unwrap();
        std::fs::write(&source, b"source").unwrap();
        std::fs::write(source_folder.join("child.txt"), b"child").unwrap();
        operations::create_archive(
            archive.to_str().unwrap(),
            &[source, source_folder, target_folder],
        )
        .unwrap();
        let mut app = ZargApp::default();
        app.open_archive(archive, None);
        wait_for_worker(&mut app);
        app.archive_view = view;
        if view == ArchiveView::Structured && target_file {
            app.expanded_tree_dirs.insert("target".into());
        }
        #[cfg(target_os = "linux")]
        {
            app.linux_drag_initialized = true;
        }
        app.selected = ["source.txt", "source-folder", "source-folder/child.txt"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        let context = egui::Context::default();
        let mut native_frame = eframe::Frame::_new_kittest();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 500.0));
        let mut frame = |app: &mut ZargApp, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            };
            context
                .run_ui(input, |ui| eframe::App::ui(app, ui, &mut native_frame))
                .drop_without_applying_deltas();
        };
        frame(&mut app, vec![]);
        let source_pos = app
            .archive_row_rects
            .iter()
            .find(|(path, _)| path == "source.txt")
            .unwrap()
            .1
            .center();
        let target_pos = app
            .archive_row_rects
            .iter()
            .find(|(path, _)| {
                path == if target_file {
                    "target/marker.txt"
                } else {
                    "target"
                }
            })
            .unwrap()
            .1
            .center();
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(
            &mut app,
            vec![
                egui::Event::PointerMoved(source_pos),
                button(source_pos, true),
            ],
        );
        frame(&mut app, vec![egui::Event::PointerMoved(target_pos)]);
        assert!(app.internal_drag, "drag did not start in {view:?}");
        assert_eq!(app.drop_target.as_deref(), Some("target"), "{view:?}");
        frame(&mut app, vec![button(target_pos, false)]);
        assert!(app.busy, "move did not start in {view:?}");
        wait_for_worker(&mut app);
        assert!(app.report.is_none(), "{view:?}: {:?}", app.report);
        assert_eq!(
            app.expanded_tree_dirs.contains("target"),
            view == ArchiveView::Structured
        );
        if view == ArchiveView::Structured {
            frame(&mut app, vec![]);
            assert!(
                app.structured_rows_cache
                    .iter()
                    .any(|row| row.path == "target/source.txt")
            );
        }
        for path in [
            "target/source.txt",
            "target/source-folder",
            "target/source-folder/child.txt",
        ] {
            assert!(
                app.entries.iter().any(|(entry, _)| entry == path),
                "missing {path} in {view:?}"
            );
        }
        assert!(
            !app.entries
                .iter()
                .any(|(entry, _)| entry == "source.txt" || entry == "source-folder")
        );
        assert_eq!(app.rewrite_snapshots.len(), 1);
        let view_archive = app.temporary_archive_view().unwrap().unwrap();
        let output = directory.path().join("output");
        operations::extract_single_file(
            view_archive.path().join("view.zar").to_str().unwrap(),
            "target/source-folder/child.txt",
            &output,
            &PasswordSet::default(),
        )
        .unwrap();
        assert_eq!(std::fs::read(output).unwrap(), b"child");
        let mut undo = app.new_operation_form(OperationKind::UndoCommits, &app.read_archive);
        undo.undo_commits = 1;
        app.start_operation(undo);
        wait_for_worker(&mut app);
        assert!(app.report.is_none(), "{view:?}: {:?}", app.report);
        assert!(app.entries.iter().any(|(entry, _)| entry == "source.txt"));
        assert!(
            app.entries
                .iter()
                .any(|(entry, _)| entry == "source-folder/child.txt")
        );
    }
}

#[test]
fn dropping_on_root_file_targets_archive_root() {
    let directory = tempfile::tempdir().unwrap();
    let folder = directory.path().join("folder");
    let root_file = directory.path().join("root.txt");
    let incoming = directory.path().join("incoming.txt");
    let archive = directory.path().join("base.zar");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("source.txt"), b"source").unwrap();
    std::fs::write(&root_file, b"root").unwrap();
    std::fs::write(&incoming, b"incoming").unwrap();
    operations::create_archive(archive.to_str().unwrap(), &[folder, root_file]).unwrap();
    let mut app = ZargApp::default();
    app.open_archive(archive, None);
    wait_for_worker(&mut app);
    app.selected.insert("folder/source.txt".into());
    app.internal_drag = true;
    let panel = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(300.0, 300.0));
    let row = egui::Rect::from_min_size(egui::pos2(20.0, 20.0), egui::vec2(100.0, 20.0));
    app.archive_list_rect = Some(panel);
    app.archive_row_rects = vec![("root.txt".into(), row)];
    let context = egui::Context::default();
    let button = |pressed| egui::Event::PointerButton {
        pos: row.center(),
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    context
        .run_ui(
            egui::RawInput {
                events: vec![egui::Event::PointerMoved(row.center()), button(true)],
                ..Default::default()
            },
            |_| {},
        )
        .drop_without_applying_deltas();
    context
        .run_ui(
            egui::RawInput {
                events: vec![button(false)],
                ..Default::default()
            },
            |ui| app.handle_internal_archive_drag(ui.ctx(), panel, panel),
        )
        .drop_without_applying_deltas();
    assert!(app.busy);
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert!(app.entries.iter().any(|(path, _)| path == "source.txt"));
    assert!(
        !app.entries
            .iter()
            .any(|(path, _)| path == "folder/source.txt")
    );

    context
        .run_ui(
            egui::RawInput {
                events: vec![egui::Event::PointerMoved(row.center())],
                dropped_files: vec![std::sync::Arc::new(TestDroppedFile(incoming))],
                ..Default::default()
            },
            |ui| app.handle_dropped_files(ui.ctx()),
        )
        .drop_without_applying_deltas();
    assert!(app.operation.input_archive_folder.is_none());
    click_add_archive_action(&mut app);
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert!(app.entries.iter().any(|(path, _)| path == "incoming.txt"));
    assert!(app.entries.iter().any(|(path, _)| path == "root.txt"));
}

#[test]
fn internal_drag_rejects_descendant_targets() {
    let directory = tempfile::tempdir().unwrap();
    let source_folder = directory.path().join("source");
    let archive = directory.path().join("base.zar");
    std::fs::create_dir_all(source_folder.join("child")).unwrap();
    std::fs::write(source_folder.join("file.txt"), b"content").unwrap();
    operations::create_archive(archive.to_str().unwrap(), &[source_folder]).unwrap();
    let mut app = ZargApp::default();
    app.open_archive(archive, None);
    wait_for_worker(&mut app);
    app.selected.insert("source".into());
    app.archive_view = ArchiveView::Structured;
    app.structured_rows_cache = vec![StructuredRow {
        path: "source/child".into(),
        data: EntryData::Directory,
        depth: 1,
        has_children: false,
        expanded: false,
        child_count: 0,
    }];
    let rect = egui::Rect::from_min_size(egui::pos2(20.0, 20.0), egui::vec2(100.0, 20.0));
    let panel = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(300.0, 300.0));
    let context = egui::Context::default();
    let button = |pressed| egui::Event::PointerButton {
        pos: rect.center(),
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    for (target, invalid_move) in [("source/file.txt", true), ("source/child", true)] {
        app.archive_list_rect = Some(panel);
        app.archive_row_rects = vec![(target.to_owned(), rect)];
        app.internal_drag = true;
        context
            .run_ui(
                egui::RawInput {
                    events: vec![egui::Event::PointerMoved(rect.center()), button(true)],
                    ..Default::default()
                },
                |_| {},
            )
            .drop_without_applying_deltas();
        context
            .run_ui(
                egui::RawInput {
                    events: vec![button(false)],
                    ..Default::default()
                },
                |ui| app.handle_internal_archive_drag(ui.ctx(), panel, panel),
            )
            .drop_without_applying_deltas();
        assert_eq!(app.busy, invalid_move);
        if invalid_move {
            wait_for_worker(&mut app);
            assert!(
                app.report
                    .as_deref()
                    .is_some_and(|error| error.contains("outside the source"))
            );
        }
        assert!(
            app.entries
                .iter()
                .any(|(entry, _)| entry == "source/file.txt")
        );
        assert!(app.rewrite_snapshots.is_empty());
        assert!(app.expanded_tree_dirs.is_empty());
    }
}

#[test]
fn internal_drag_preview_follows_pointer_and_disappears_on_release() {
    let context = egui::Context::default();
    let mut app = ZargApp {
        internal_drag: true,
        ..Default::default()
    };
    let window = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(300.0, 300.0));
    let position = egui::pos2(100.0, 120.0);
    let button = |pressed| egui::Event::PointerButton {
        pos: position,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let output = context.run_ui(
        egui::RawInput {
            screen_rect: Some(window),
            events: vec![egui::Event::PointerMoved(position), button(true)],
            ..Default::default()
        },
        |ui| app.handle_internal_archive_drag(ui.ctx(), window, window),
    );
    let texture = app.icons.textures.borrow()[&UiIcon::Application].id();
    assert!(output.shapes.iter().any(|shape| {
        matches!(&shape.shape, egui::Shape::Mesh(mesh) if mesh.texture_id == texture
            && mesh.calc_bounds().min == position + egui::vec2(12.0, 12.0))
    }));
    output.drop_without_applying_deltas();
    let moved = egui::pos2(150.0, 160.0);
    let output = context.run_ui(
        egui::RawInput {
            screen_rect: Some(window),
            events: vec![egui::Event::PointerMoved(moved)],
            ..Default::default()
        },
        |ui| app.handle_internal_archive_drag(ui.ctx(), window, window),
    );
    assert!(output.shapes.iter().any(|shape| {
        matches!(&shape.shape, egui::Shape::Mesh(mesh) if mesh.texture_id == texture
            && mesh.calc_bounds().min == moved + egui::vec2(12.0, 12.0))
    }));
    output.drop_without_applying_deltas();
    let output = context.run_ui(
        egui::RawInput {
            screen_rect: Some(window),
            events: vec![egui::Event::PointerMoved(egui::pos2(400.0, 400.0))],
            ..Default::default()
        },
        |ui| app.handle_internal_archive_drag(ui.ctx(), window, window),
    );
    assert!(!output.shapes.iter().any(|shape| {
        matches!(&shape.shape, egui::Shape::Mesh(mesh) if mesh.texture_id == texture)
    }));
    output.drop_without_applying_deltas();
    let output = context.run_ui(
        egui::RawInput {
            screen_rect: Some(window),
            events: vec![button(false)],
            ..Default::default()
        },
        |ui| app.handle_internal_archive_drag(ui.ctx(), window, window),
    );
    assert!(!output.shapes.iter().any(|shape| {
        matches!(&shape.shape, egui::Shape::Mesh(mesh) if mesh.texture_id == texture)
    }));
    assert!(!app.internal_drag);
    output.drop_without_applying_deltas();
}

#[test]
fn icon_view_folder_is_a_drop_target_over_its_label() {
    let context = egui::Context::default();
    let mut app = ZargApp {
        entries: vec![
            ("first".into(), EntryData::Directory),
            ("folder".into(), EntryData::Directory),
        ],
        visible_entry_indices: vec![0, 1],
        internal_drag: true,
        ..Default::default()
    };
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(500.0, 300.0));
    let mut target = egui::Pos2::ZERO;
    let input = egui::RawInput {
        screen_rect: Some(screen),
        ..Default::default()
    };
    context
        .run_ui(input, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                let width = ui.available_width();
                let gap = ui.spacing().item_spacing.x;
                let columns = ((width + gap) / (112.0 + gap)).floor().max(1.0) as usize;
                let cell =
                    ((width - gap * columns.saturating_sub(1) as f32) / columns as f32).max(112.0);
                target = ui.cursor().min + egui::vec2(cell + gap + cell / 2.0, 75.0);
                app.render_icon_archive_list(ui, &context);
            });
        })
        .drop_without_applying_deltas();
    let input = egui::RawInput {
        screen_rect: Some(screen),
        events: vec![egui::Event::PointerMoved(target)],
        ..Default::default()
    };
    context
        .run_ui(input, |ui| {
            egui::CentralPanel::default().show(ui, |ui| app.render_icon_archive_list(ui, &context));
        })
        .drop_without_applying_deltas();
    assert_eq!(app.drop_target.as_deref(), Some("folder"));
}

#[test]
fn moving_an_unsaved_working_archive_can_be_undone() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("original.txt");
    std::fs::write(&source, b"original contents").unwrap();
    let mut app = ZargApp::default();
    let mut create = app.new_operation_form(OperationKind::NewArchive, "");
    create.input_paths.push(source);
    app.start_operation(create);
    wait_for_worker(&mut app);
    app.start_cached_move(vec![(
        ArchivePath::new("original.txt").unwrap(),
        ArchivePath::new("renamed.txt").unwrap(),
    )]);
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert!(app.entries.iter().any(|(path, _)| path == "renamed.txt"));
    let mut undo = app.new_operation_form(OperationKind::UndoCommits, &app.read_archive);
    undo.undo_commits = 1;
    app.start_operation(undo);
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert!(app.entries.iter().any(|(path, _)| path == "original.txt"));
}

#[test]
fn opening_a_renamed_staged_file_uses_overlay_contents() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("base.zar");
    let original = directory.path().join("original.txt");
    let added = directory.path().join("added.txt");
    std::fs::write(&original, b"base").unwrap();
    std::fs::write(&added, b"staged contents").unwrap();
    operations::create_archive(archive.to_str().unwrap(), &[original]).unwrap();
    let mut app = ZargApp::default();
    app.open_archive(archive, None);
    wait_for_worker(&mut app);
    app.show_operation(OperationKind::AddToArchive);
    app.operation.input_paths.push(added);
    let form = std::mem::take(&mut app.operation);
    app.start_cached_add(form);
    wait_for_worker(&mut app);
    app.start_cached_move(vec![(
        ArchivePath::new("added.txt").unwrap(),
        ArchivePath::new("renamed.txt").unwrap(),
    )]);
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    let view = app.temporary_archive_view().unwrap().unwrap();
    let output = directory.path().join("opened.txt");
    operations::extract_single_file_through(
        view.path().join("view.zar").to_str().unwrap(),
        "renamed.txt",
        &output,
        &PasswordSet::default(),
        None,
    )
    .unwrap();
    assert_eq!(std::fs::read(output).unwrap(), b"staged contents");
    app.start_cached_undo(1);
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert!(app.entries.iter().any(|(path, _)| path == "added.txt"));
}

#[test]
fn cached_metadata_and_addition_save_as_one_commit() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("base.zar");
    let original = directory.path().join("original.txt");
    let added = directory.path().join("added.txt");
    std::fs::write(&original, b"original").unwrap();
    std::fs::write(&added, b"added").unwrap();
    operations::create_archive(archive.to_str().unwrap(), &[original]).unwrap();
    let mut app = ZargApp::default();
    app.open_archive(archive.clone(), None);
    wait_for_worker(&mut app);
    app.show_operation(OperationKind::AddToArchive);
    app.operation.input_paths.push(added);
    let form = std::mem::take(&mut app.operation);
    app.start_operation(form);
    wait_for_worker(&mut app);
    app.show_operation_now(OperationKind::CustomMetadata);
    app.operation.meta_new = vec![("author".into(), "test".into())];
    let form = std::mem::take(&mut app.operation);
    app.start_operation(form);
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert_eq!(app.maximum_undo_steps(), 2);
    app.save_archive();
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert_eq!(
        operations::info_archive(archive.to_str().unwrap(), false)
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        operations::read_custom_metadata(archive.to_str().unwrap())
            .unwrap()
            .get("author"),
        Some(&zarlib::MetadataType::String("test".into()))
    );
}

#[test]
fn archive_modifications_are_staged_until_saved() {
    let directory = tempfile::tempdir().unwrap();
    let original_file = directory.path().join("original.txt");
    let added_file = directory.path().join("added.txt");
    let archive = directory.path().join("archive.zar");
    std::fs::write(&original_file, b"original").unwrap();
    std::fs::write(&added_file, b"added").unwrap();
    operations::create_archive(archive.to_str().unwrap(), &[original_file]).unwrap();

    let mut app = ZargApp::default();
    assert!(!app.can_add_to_archive());
    assert!(!app.has_current_archive());
    app.open_archive(archive.clone(), None);
    wait_for_worker(&mut app);
    assert!(app.can_add_to_archive());
    assert!(app.has_current_archive());
    assert_eq!(app.read_archive, archive.to_string_lossy());
    assert!(!app.has_unsaved_changes);

    app.show_operation(OperationKind::AddToArchive);
    app.operation.input_paths.push(added_file);
    click_add_archive_action(&mut app);
    wait_for_worker(&mut app);
    assert!(app.has_unsaved_changes);
    assert_eq!(app.read_archive, archive.to_string_lossy());
    assert!(app.report.is_none(), "{:?}", app.report);
    assert!(app.entries.iter().any(|(path, _)| path == "added.txt"));

    let original_contents =
        operations::list_archive(archive.to_str().unwrap(), None, None).unwrap();
    assert!(
        !original_contents
            .iter()
            .any(|(path, _)| path.as_str() == "added.txt")
    );
    let staged_contents = operations::list_archive_with_overlay_and_passwords(
        &app.read_archive,
        &app.overlay_cache.as_ref().unwrap().path().to_string_lossy(),
        &PasswordSet::default(),
    )
    .unwrap()
    .0;
    assert!(
        staged_contents
            .iter()
            .any(|(path, _)| path.as_str() == "added.txt")
    );

    let working = app.overlay_cache.as_ref().unwrap().path();
    app.save_archive();
    wait_for_worker(&mut app);
    assert!(!app.has_unsaved_changes);
    assert!(!working.exists());
    assert_eq!(app.read_archive, archive.to_string_lossy());
    let saved_contents = operations::list_archive(archive.to_str().unwrap(), None, None).unwrap();
    assert!(
        saved_contents
            .iter()
            .any(|(path, _)| path.as_str() == "added.txt")
    );
}

fn rewrite_fixture() -> (tempfile::TempDir, ZargApp, PathBuf) {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("archive.zar");
    let first = directory.path().join("first.txt");
    let second = directory.path().join("second.txt");
    std::fs::write(&first, b"first").unwrap();
    std::fs::write(&second, b"second").unwrap();
    operations::create_archive(archive.to_str().unwrap(), &[first]).unwrap();
    let mut app = ZargApp::default();
    app.open_archive(archive.clone(), None);
    wait_for_worker(&mut app);
    app.show_operation(OperationKind::AddToArchive);
    app.operation.input_paths.push(second);
    let form = std::mem::take(&mut app.operation);
    app.start_operation(form);
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    app.materialize_overlay().unwrap();
    (directory, app, archive)
}

fn run_join(app: &mut ZargApp, output: Option<&Path>) {
    app.show_operation(OperationKind::JoinCommits);
    app.operation.from_id = app.commit_ids.first().unwrap().clone();
    app.operation.to_id = app.commit_ids.last().unwrap().clone();
    app.operation.join_output =
        output.map_or_else(String::new, |path| path.to_string_lossy().into_owned());
    let form = std::mem::take(&mut app.operation);
    app.start_operation(form);
    if app.busy {
        wait_for_worker(app);
    }
}

fn run_encrypt(app: &mut ZargApp, output: Option<&Path>) {
    app.show_operation(OperationKind::ChangeCommits);
    app.operation.from_id = app.commit_ids.first().unwrap().clone();
    app.operation.to_id = app.commit_ids.last().unwrap().clone();
    app.operation.transform_output =
        output.map_or_else(String::new, |path| path.to_string_lossy().into_owned());
    app.operation.password = "GoodPassword9!".to_owned();
    app.operation.password_confirm = app.operation.password.clone();
    let form = std::mem::take(&mut app.operation);
    app.start_operation(form);
    if app.busy {
        wait_for_worker(app);
    }
}

fn run_undo(app: &mut ZargApp, steps: usize) {
    app.show_operation(OperationKind::UndoCommits);
    app.operation.undo_commits = steps;
    let form = std::mem::take(&mut app.operation);
    app.start_operation(form);
    if app.busy {
        wait_for_worker(app);
    }
}

#[test]
fn cached_add_then_history_rewrite_undoes_in_order() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("archive.zar");
    let first = directory.path().join("first.txt");
    let second = directory.path().join("second.txt");
    std::fs::write(&first, b"first").unwrap();
    std::fs::write(&second, b"second").unwrap();
    operations::create_archive(archive.to_str().unwrap(), &[first]).unwrap();
    let before = std::fs::read(&archive).unwrap();
    let mut app = ZargApp::default();
    app.open_archive(archive.clone(), None);
    wait_for_worker(&mut app);
    app.show_operation(OperationKind::AddToArchive);
    app.operation.input_paths.push(second);
    let form = std::mem::take(&mut app.operation);
    app.start_operation(form);
    wait_for_worker(&mut app);
    assert!(app.overlay_cache.is_some());
    run_join(&mut app, None);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert!(app.overlay_cache.is_none());
    run_undo(&mut app, 1);
    assert!(app.entries.iter().any(|(path, _)| path == "second.txt"));
    run_undo(&mut app, 1);
    assert!(!app.entries.iter().any(|(path, _)| path == "second.txt"));
    assert!(!app.has_unsaved_changes);
    assert_eq!(std::fs::read(archive).unwrap(), before);
}

fn run_remove_commits(app: &mut ZargApp, from: &str, to: &str, output: Option<&Path>) {
    app.show_operation(OperationKind::RemoveCommits);
    app.operation.from_id = from.to_owned();
    app.operation.to_id = to.to_owned();
    app.operation.remove_commits_output =
        output.map_or_else(String::new, |path| path.to_string_lossy().into_owned());
    let form = std::mem::take(&mut app.operation);
    app.start_operation(form);
    if app.busy {
        wait_for_worker(app);
    }
}

#[test]
fn removing_commits_stages_change_and_undo_stops_at_saved_state() {
    let (directory, mut app, archive) = rewrite_fixture();
    let third = directory.path().join("third.txt");
    std::fs::write(&third, b"third").unwrap();
    app.show_operation(OperationKind::AddToArchive);
    app.operation.input_paths.push(third);
    let form = std::mem::take(&mut app.operation);
    app.start_operation(form);
    wait_for_worker(&mut app);
    assert!(app.save_archive());
    wait_for_worker(&mut app);
    assert!(!app.can_undo());
    let original = std::fs::read(&archive).unwrap();
    let ids = app.commit_ids.clone();
    run_remove_commits(&mut app, &ids[1], &ids[1], None);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert_eq!(app.commit_ids, vec![ids[0].clone(), ids[2].clone()]);
    assert!(app.entries.iter().all(|(path, _)| path != "second.txt"));
    assert!(app.entries.iter().any(|(path, _)| path == "third.txt"));
    assert_eq!(std::fs::read(&archive).unwrap(), original);
    assert!(app.can_undo());
    run_undo(&mut app, 1);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert_eq!(app.commit_ids, ids);
    assert_eq!(std::fs::read(&app.read_archive).unwrap(), original);
    assert!(!app.has_unsaved_changes);
    assert!(!app.can_undo());
    run_undo(&mut app, 1);
    assert!(!app.busy);
    assert_eq!(std::fs::read(&archive).unwrap(), original);
}

#[test]
fn removing_commits_to_output_preserves_current_archive_and_undo_history() {
    let (directory, mut app, _archive) = rewrite_fixture();
    let before = std::fs::read(&app.read_archive).unwrap();
    let before_ids = app.commit_ids.clone();
    let steps = app.maximum_undo_steps();
    let output = directory.path().join("removed.zar");
    run_remove_commits(&mut app, &before_ids[0], &before_ids[0], Some(&output));
    assert!(app.report.is_none(), "{:?}", app.report);
    assert_eq!(std::fs::read(&app.read_archive).unwrap(), before);
    assert_eq!(app.commit_ids, before_ids);
    assert_eq!(app.maximum_undo_steps(), steps);
    let commits = operations::info_archive(output.to_str().unwrap(), false).unwrap();
    assert_eq!(commits.len(), 1);
    assert_eq!(
        format!("{:08x}", u32::from_le_bytes(commits[0].id)),
        before_ids[1]
    );
}

#[test]
fn removing_commits_validates_retained_history_with_remembered_passwords() {
    let (_directory, mut app, _archive) = rewrite_fixture();
    let first = app.commit_ids[0].clone();
    let last = app.commit_ids[1].clone();
    app.show_operation(OperationKind::ChangeCommits);
    app.operation.from_id = first.clone();
    app.operation.to_id = first;
    app.operation.password = "FirstPassword9!".to_owned();
    app.operation.password_confirm = app.operation.password.clone();
    let form = std::mem::take(&mut app.operation);
    app.start_operation(form);
    wait_for_worker(&mut app);
    let passwords = app.archive_passwords.clone();
    run_remove_commits(&mut app, &last, &last, None);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert!(!app.status.contains("Warning:"));
    assert_eq!(app.archive_passwords, passwords);
    run_undo(&mut app, 1);
    assert_eq!(app.archive_passwords, passwords);
    assert_eq!(app.commit_ids.len(), 2);
}

#[test]
fn non_strict_encryption_preserves_skipped_commit_passwords_and_undo_restores_them() {
    let (_directory, mut app, _archive) = rewrite_fixture();
    let first = app.commit_ids[0].clone();
    let last = app.commit_ids[1].clone();

    app.show_operation(OperationKind::ChangeCommits);
    app.operation.from_id = first.clone();
    app.operation.to_id = first.clone();
    app.operation.password = "FirstPassword9!".to_owned();
    app.operation.password_confirm = app.operation.password.clone();
    let form = std::mem::take(&mut app.operation);
    app.start_operation(form);
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    let first_passwords = app.archive_passwords.clone();
    assert_eq!(first_passwords.len(), 1);

    app.show_operation(OperationKind::ChangeCommits);
    app.operation.from_id = first;
    app.operation.to_id = last;
    app.operation.existing_password.clear();
    app.operation.transform_strict = false;
    app.operation.password = "SecondPassword9!".to_owned();
    app.operation.password_confirm = app.operation.password.clone();
    let form = std::mem::take(&mut app.operation);
    app.start_operation(form);
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert_eq!(app.archive_passwords.len(), 2);
    assert!(
        first_passwords
            .iter()
            .all(|(id, password)| { app.archive_passwords.get(id) == Some(password) })
    );
    assert!(
        app.archive_passwords
            .values()
            .any(|password| password == "SecondPassword9!")
    );

    run_undo(&mut app, 1);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert_eq!(app.archive_passwords, first_passwords);
}

#[test]
fn successive_commit_encryption_uses_each_remembered_password() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("history.zar");
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../testdata/archive_with_history.zar");
    std::fs::copy(fixture, &archive).unwrap();
    let original = std::fs::read(&archive).unwrap();
    let extracted = directory.path().join("Cargo.toml");
    operations::extract_single_file_through(
        archive.to_str().unwrap(),
        "Cargo.toml",
        &extracted,
        &PasswordSet::default(),
        None,
    )
    .unwrap();
    let original_cargo = std::fs::read(&extracted).unwrap();
    let mut app = ZargApp::default();
    app.open_archive(archive.clone(), None);
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    let ids = app.commit_ids.clone();
    assert!(ids.len() > 3);
    for (id, password) in [
        (&ids[0], "FirstPassword9!"),
        (&ids[2], "ThirdPassword9!"),
        (ids.last().unwrap(), "LastPassword9!"),
    ] {
        app.show_operation(OperationKind::ChangeCommits);
        app.operation.from_id.clone_from(id);
        app.operation.to_id.clone_from(id);
        app.operation.password = password.to_owned();
        app.operation.password_confirm = password.to_owned();
        let form = std::mem::take(&mut app.operation);
        app.start_operation(form);
        wait_for_worker(&mut app);
        assert!(app.report.is_none(), "{:?}", app.report);
    }
    assert_eq!(std::fs::read(&archive).unwrap(), original);
    assert_eq!(app.archive_passwords.len(), 3);
    let passwords = password_set(&app.archive_passwords, None);
    app.save_archive();
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    let commits = operations::info_archive(archive.to_str().unwrap(), false).unwrap();
    assert_eq!(commits.len(), ids.len());
    for index in [0, 2, ids.len() - 1] {
        assert!(commits[index].header_encrypted || commits[index].data_encrypted);
    }
    operations::extract_single_file_through(
        archive.to_str().unwrap(),
        "Cargo.toml",
        &extracted,
        &passwords,
        None,
    )
    .unwrap();
    assert_eq!(std::fs::read(extracted).unwrap(), original_cargo);
}

#[test]
fn encryption_uses_entered_password_for_selected_commit() {
    let (_directory, mut app, _archive) = rewrite_fixture();
    run_encrypt(&mut app, None);
    assert!(app.report.is_none(), "{:?}", app.report);
    let before = std::fs::read(&app.read_archive).unwrap();
    app.show_operation(OperationKind::ChangeCommits);
    app.operation.from_id = app.commit_ids[0].clone();
    app.operation.to_id = app.commit_ids[0].clone();
    app.operation.existing_password = "WrongPassword9!".to_owned();
    app.operation.password = "Replacement9!".to_owned();
    app.operation.password_confirm = app.operation.password.clone();
    let form = std::mem::take(&mut app.operation);
    app.start_operation(form);
    wait_for_worker(&mut app);
    assert!(
        app.report
            .as_deref()
            .unwrap_or_default()
            .contains("authentication failed"),
        "{:?}",
        app.report
    );
    assert_eq!(std::fs::read(&app.read_archive).unwrap(), before);
}

#[test]
fn staged_rewrites_undo_multiple_steps_and_restore_previous_changes() {
    let (_directory, mut app, archive) = rewrite_fixture();
    let original = std::fs::read(&archive).unwrap();
    let before_join = std::fs::read(&app.read_archive).unwrap();
    run_join(&mut app, None);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert_eq!(app.commit_ids.len(), 1);
    assert!(app.can_undo());
    run_encrypt(&mut app, None);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert!(app.archive_password.is_some());
    assert_eq!(app.archive_passwords.len(), 1);
    assert_eq!(app.maximum_undo_steps(), 3);
    run_undo(&mut app, 2);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert_eq!(std::fs::read(&app.read_archive).unwrap(), before_join);
    assert_eq!(std::fs::read(&archive).unwrap(), original);
    assert!(app.has_unsaved_changes);
    assert!(app.archive_password.is_none());
    assert!(app.archive_passwords.is_empty());
    assert_eq!(app.commit_ids.len(), 2);
    assert_eq!(app.rewrite_snapshots.len(), 1);
}

#[test]
fn unnamed_archive_rewrite_can_be_undone_from_tools() {
    let directory = tempfile::tempdir().unwrap();
    let first = directory.path().join("first.txt");
    let second = directory.path().join("second.txt");
    std::fs::write(&first, b"first").unwrap();
    std::fs::write(&second, b"second").unwrap();
    let mut app = ZargApp::default();
    let mut create = app.new_operation_form(OperationKind::NewArchive, "");
    create.input_paths.push(first);
    app.start_operation(create);
    wait_for_worker(&mut app);
    app.show_operation(OperationKind::AddToArchive);
    app.operation.input_paths.push(second);
    let form = std::mem::take(&mut app.operation);
    app.start_operation(form);
    wait_for_worker(&mut app);
    run_join(&mut app, None);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert!(app.can_undo());
    run_undo(&mut app, 1);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert_eq!(app.commit_ids.len(), 2);
}

#[test]
fn undo_of_first_rewrite_restores_clean_state() {
    let (_directory, mut app, archive) = rewrite_fixture();
    assert!(app.save_archive());
    wait_for_worker(&mut app);
    let saved = std::fs::read(&archive).unwrap();
    run_join(&mut app, None);
    assert!(app.has_unsaved_changes);
    run_undo(&mut app, 1);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert!(!app.has_unsaved_changes);
    assert_eq!(std::fs::read(&app.read_archive).unwrap(), saved);
    assert_eq!(std::fs::read(&archive).unwrap(), saved);
}

#[test]
fn staged_rewrites_undo_can_continue_into_earlier_commits() {
    let (_directory, mut app, _archive) = rewrite_fixture();
    run_join(&mut app, None);
    assert!(app.report.is_none(), "{:?}", app.report);
    run_undo(&mut app, 2);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert_eq!(app.commit_ids.len(), 1);
    assert!(app.entries.iter().all(|(path, _)| path != "second.txt"));
}

#[test]
fn staged_rewrite_followed_by_add_undoes_in_action_order() {
    let (directory, mut app, _archive) = rewrite_fixture();
    let before_join = std::fs::read(&app.read_archive).unwrap();
    run_join(&mut app, None);
    let joined = std::fs::read(&app.read_archive).unwrap();
    let third = directory.path().join("third.txt");
    std::fs::write(&third, b"third").unwrap();
    app.show_operation(OperationKind::AddToArchive);
    app.operation.input_paths.push(third);
    let form = std::mem::take(&mut app.operation);
    app.start_operation(form);
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    run_undo(&mut app, 1);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert_eq!(std::fs::read(&app.read_archive).unwrap(), joined);
    run_undo(&mut app, 1);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert_eq!(std::fs::read(&app.read_archive).unwrap(), before_join);
}

#[test]
fn explicit_rewrite_outputs_leave_current_archive_untouched() {
    let (directory, mut app, archive) = rewrite_fixture();
    let before = std::fs::read(&app.read_archive).unwrap();
    let output = directory.path().join("joined.zar");
    run_join(&mut app, Some(&output));
    assert!(app.report.is_none(), "{:?}", app.report);
    assert_eq!(
        operations::info_archive(output.to_str().unwrap(), false)
            .unwrap()
            .len(),
        1
    );
    let encrypted = directory.path().join("encrypted.zar");
    run_encrypt(&mut app, Some(&encrypted));
    assert!(app.report.is_none(), "{:?}", app.report);
    assert!(
        operations::info_archive(encrypted.to_str().unwrap(), false).unwrap()[0].header_encrypted
    );
    assert_eq!(app.archive, archive.to_string_lossy());
    assert_eq!(std::fs::read(&app.read_archive).unwrap(), before);
    assert!(app.archive_password.is_none());
    assert!(app.has_unsaved_changes);
    assert_eq!(app.rewrite_snapshots.len(), 1);
    run_join(&mut app, Some(&archive));
    assert!(!app.busy);
    assert!(app.status.contains("different archive"));
}

#[test]
fn failed_explicit_join_preserves_existing_output() {
    let (directory, mut app, _archive) = rewrite_fixture();
    let output = directory.path().join("existing.zar");
    std::fs::write(&output, b"existing output").unwrap();
    app.show_operation(OperationKind::JoinCommits);
    app.operation.from_id = "ffffffff".to_owned();
    app.operation.to_id = app.commit_ids.last().unwrap().clone();
    app.operation.join_output = output.to_string_lossy().into_owned();
    let form = std::mem::take(&mut app.operation);
    app.start_operation(form);
    wait_for_worker(&mut app);
    assert!(app.report.is_some());
    assert_eq!(std::fs::read(output).unwrap(), b"existing output");
}

#[test]
fn saving_without_extension_writes_zar_and_updates_current_path() {
    let (directory, mut app, _) = rewrite_fixture();
    let destination = directory.path().join("saved-archive");
    let expected = directory.path().join("saved-archive.zar");
    assert!(app.save_archive_to(destination.to_string_lossy().into_owned()));
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert!(expected.is_file());
    assert!(!destination.exists());
    assert_eq!(app.archive, expected.to_string_lossy());
    assert!(operations::info_archive(expected.to_str().unwrap(), false).is_ok());
}

#[test]
fn save_cleans_rewrite_state_and_next_rewrite_is_staged() {
    let (directory, mut app, archive) = rewrite_fixture();
    run_join(&mut app, None);
    let working = PathBuf::from(&app.read_archive);
    let snapshot = app.rewrite_snapshots[0].directory.path().to_path_buf();
    assert!(!app.save_archive_to(working.to_string_lossy().into_owned()));
    assert!(app.status.contains("outside the temporary archive storage"));
    let missing = directory.path().join("missing").join("failed.zar");
    assert!(app.save_archive_to(missing.to_string_lossy().into_owned()));
    wait_for_worker(&mut app);
    assert!(app.report.is_some());
    assert!(working.exists() && snapshot.exists());
    let saved_as = directory.path().join("saved-as.zar");
    assert!(app.save_archive_to(saved_as.to_string_lossy().into_owned()));
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert!(!working.exists() && !snapshot.exists());
    assert!(app.rewrite_snapshots.is_empty());
    assert_eq!(app.read_archive, saved_as.to_string_lossy());
    assert!(!app.has_unsaved_changes);
    let saved = std::fs::read(&saved_as).unwrap();
    run_encrypt(&mut app, None);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert_ne!(app.read_archive, saved_as.to_string_lossy());
    assert_eq!(std::fs::read(&saved_as).unwrap(), saved);
    assert_ne!(std::fs::read(&archive).unwrap(), saved);
}

#[test]
fn commit_names_are_indexed_by_commit_id_and_omit_unnamed_commits() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("named.txt");
    let archive = directory.path().join("archive.zar");
    std::fs::write(&input, b"commit name").unwrap();
    operations::create_archive(archive.to_str().unwrap(), &[input]).unwrap();

    let mut commits = operations::info_archive(archive.to_str().unwrap(), false).unwrap();
    assert!(commit_names(&commits).is_empty());

    commits[0].name = Some("release_1".to_owned());
    let id = format!("{:08x}", u32::from_le_bytes(commits[0].id));
    assert_eq!(commit_names(&commits).get(&id).unwrap(), "release_1");
    let names = commit_names(&commits);
    assert_eq!(commit_display_label(&id, &names), format!("{id} release_1"));
    assert_eq!(commit_display_label("000000ff", &names), "000000ff");
    commits[0].description = Some("Release snapshot".to_owned());
    assert_eq!(
        commit_descriptions(&commits).get(&id).unwrap(),
        "Release snapshot"
    );
}

#[test]
fn commit_selector_tracks_history_and_archive_changes() {
    let directory = tempfile::tempdir().unwrap();
    let first = directory.path().join("first.txt");
    let second = directory.path().join("second.txt");
    let third = directory.path().join("third.txt");
    let archive = directory.path().join("archive.zar");
    std::fs::write(&first, b"first revision").unwrap();
    std::fs::write(&second, b"second").unwrap();
    std::fs::write(&third, b"third").unwrap();
    operations::create_archive(archive.to_str().unwrap(), &[first]).unwrap();

    let mut app = ZargApp::default();
    app.open_archive(archive, None);
    wait_for_worker(&mut app);
    let first_id = app.commit_ids[0].clone();
    assert_eq!(app.selected_commit, first_id);
    app.show_operation(OperationKind::AddToArchive);
    app.operation.input_paths.push(second);
    app.operation.commit_name = "release_1".to_owned();
    app.operation.commit_description = "Second snapshot".to_owned();
    click_add_archive_action(&mut app);
    wait_for_worker(&mut app);
    let second_id = app.commit_ids.last().unwrap().clone();
    assert_ne!(second_id, first_id);
    assert_eq!(app.selected_commit, second_id);
    assert_eq!(app.commit_names.get(&second_id).unwrap(), "release_1");
    assert_eq!(
        app.commit_descriptions.get(&second_id).unwrap(),
        "Second snapshot"
    );
    let expanded_label = commit_display_label(&second_id, &app.commit_names);
    assert_eq!(expanded_label, format!("{second_id} release_1"));

    app.select_commit(first_id.clone());
    wait_for_worker(&mut app);
    assert_eq!(app.selected_commit, first_id);
    assert!(app.entries.iter().any(|(path, _)| path == "first.txt"));
    assert!(!app.entries.iter().any(|(path, _)| path == "second.txt"));
    assert_eq!(app.entry_summary.uncompressed, Some(14));
    assert!(
        app.entry_summary
            .display(app.entries.len(), app.commit_ids.len())
            .ends_with("2 commits")
    );
    app.show_operation_now(OperationKind::ExtractArchive);
    assert_eq!(app.operation.to, first_id);

    let output = directory.path().join("extracted");
    operations::extract_single_file_through(
        &app.read_archive,
        "first.txt",
        &output,
        &PasswordSet::default(),
        Some(&first_id),
    )
    .unwrap();
    assert_eq!(std::fs::read(output).unwrap(), b"first revision");
    assert!(
        operations::extract_single_file_through(
            &app.read_archive,
            "second.txt",
            &directory.path().join("missing"),
            &PasswordSet::default(),
            Some(&first_id),
        )
        .is_err()
    );

    app.select_commit(second_id.clone());
    wait_for_worker(&mut app);
    assert_eq!(app.selected_commit, second_id);
    assert!(app.entries.iter().any(|(path, _)| path == "second.txt"));
    app.selected.insert("second.txt".to_owned());
    let working = std::mem::replace(&mut app.read_archive, "/nonexistent/archive.zar".to_owned());
    app.select_commit(first_id.clone());
    wait_for_worker(&mut app);
    assert_eq!(app.selected_commit, second_id);
    assert!(app.entries.iter().any(|(path, _)| path == "second.txt"));
    assert!(app.selected.contains("second.txt"));
    assert!(app.report.is_some());
    app.read_archive = working;

    app.select_commit(first_id.clone());
    wait_for_worker(&mut app);
    app.show_operation(OperationKind::AddToArchive);
    app.operation.input_paths.push(third);
    click_add_archive_action(&mut app);
    wait_for_worker(&mut app);
    assert_eq!(app.selected_commit, *app.commit_ids.last().unwrap());
    assert!(app.entries.iter().any(|(path, _)| path == "second.txt"));
    assert!(app.entries.iter().any(|(path, _)| path == "third.txt"));

    let mut form = app.new_operation_form(OperationKind::RemoveEntries, &app.archive);
    form.remove_text = "first.txt".to_owned();
    app.start_operation(form);
    wait_for_worker(&mut app);
    assert_eq!(app.selected_commit, *app.commit_ids.last().unwrap());
    assert!(!app.entries.iter().any(|(path, _)| path == "first.txt"));
    assert_eq!(app.entry_summary.uncompressed, Some(11));
    app.select_commit(first_id);
    wait_for_worker(&mut app);
    assert!(app.entries.iter().any(|(path, _)| path == "first.txt"));
}

#[test]
fn first_commit_selector_filters_view_extraction_and_drag() {
    let directory = tempfile::tempdir().unwrap();
    let first = directory.path().join("first.txt");
    let copy = directory.path().join("copy.txt");
    let last = directory.path().join("last.txt");
    let archive = directory.path().join("archive.zar");
    std::fs::write(&first, b"shared").unwrap();
    std::fs::write(&copy, b"shared").unwrap();
    std::fs::write(&last, b"last").unwrap();
    operations::create_archive(archive.to_str().unwrap(), &[first]).unwrap();
    operations::add_archive(archive.to_str().unwrap(), &[copy]).unwrap();
    operations::add_archive(archive.to_str().unwrap(), &[last]).unwrap();
    assert_eq!(
        operations::cross_commit_references(archive.to_str().unwrap())
            .unwrap()
            .len(),
        1
    );

    let mut app = ZargApp::default();
    app.open_archive(archive, None);
    wait_for_worker(&mut app);
    let first_id = app.commit_ids[0].clone();
    let second_id = app.commit_ids[1].clone();
    let last_id = app.commit_ids[2].clone();
    app.select_first_commit(second_id.clone());
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert_eq!(app.selected_first_commit, second_id);
    assert!(!app.entries.iter().any(|(path, _)| path == "first.txt"));
    assert!(app.entries.iter().any(|(path, _)| path == "copy.txt"));
    assert!(app.entries.iter().any(|(path, _)| path == "last.txt"));
    assert!(!app.can_find());

    app.select_commit(second_id.clone());
    wait_for_worker(&mut app);
    assert_eq!(app.entries.len(), 1);
    assert_eq!(app.entries[0].0, "copy.txt");
    assert_eq!(app.entry_summary.uncompressed, Some(6));
    app.selected.insert("copy.txt".to_owned());
    assert!(!app.can_remove_selected_entries());
    let prepared = prepare_drag(
        &app.read_archive,
        &app.selected,
        (Some(&second_id), Some(&second_id), &[]),
        &PasswordSet::default(),
        None,
        (None, true),
    )
    .unwrap();
    assert_eq!(std::fs::read(&prepared.paths[0]).unwrap(), b"shared");

    app.show_operation_now(OperationKind::ExtractArchive);
    assert_eq!(app.operation.first_commit, second_id);
    let output = directory.path().join("output");
    app.operation.destination = output.to_string_lossy().into_owned();
    let form = std::mem::take(&mut app.operation);
    app.start_operation(form);
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert_eq!(std::fs::read(output.join("copy.txt")).unwrap(), b"shared");
    assert!(!output.join("first.txt").exists());
    assert_eq!(app.selected_first_commit, second_id);
    assert_eq!(app.entries.len(), 1);

    app.select_first_commit(last_id.clone());
    assert!(!app.busy);
    assert_eq!(app.selected_first_commit, second_id);
    let archive_path = std::mem::replace(&mut app.read_archive, "/nonexistent/archive.zar".into());
    app.select_first_commit(first_id.clone());
    wait_for_worker(&mut app);
    assert_eq!(app.selected_first_commit, second_id);
    assert_eq!(app.entries[0].0, "copy.txt");
    assert!(app.report.is_some());
    app.read_archive = archive_path;

    app.select_commit(first_id.clone());
    wait_for_worker(&mut app);
    assert_eq!(app.selected_commit, first_id);
    assert!(app.selected_first_commit.is_empty());
    assert_eq!(app.entries[0].0, "first.txt");
    app.select_commit(last_id);
    wait_for_worker(&mut app);
    assert_eq!(app.entries.len(), 3);

    app.show_operation_now(OperationKind::ExtractArchive);
    app.operation.first_commit = second_id;
    let output = directory.path().join("dialog-range");
    app.operation.destination = output.to_string_lossy().into_owned();
    let form = std::mem::take(&mut app.operation);
    app.start_operation(form);
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert!(!output.join("first.txt").exists());
    assert_eq!(std::fs::read(output.join("copy.txt")).unwrap(), b"shared");
    assert_eq!(std::fs::read(output.join("last.txt")).unwrap(), b"last");
}

#[test]
fn commit_pattern_filters_browsing_drag_and_dialog_extraction() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("archive.zar");
    let path = archive.to_str().unwrap();
    for (index, name) in ["base.txt", "copy.txt", "unnamed.txt", "last.txt"]
        .into_iter()
        .enumerate()
    {
        let input = directory.path().join(name);
        std::fs::write(&input, if index < 2 { b"shared" } else { b"other!" }).unwrap();
        if index == 0 {
            operations::create_archive(path, &[input]).unwrap();
        } else {
            operations::add_archive(path, &[input]).unwrap();
        }
    }
    for (id, name) in [("00000002", "build_one"), ("00000004", "build_two")] {
        operations::update_commit_details(
            path,
            id,
            operations::CommitDetailsUpdate {
                name: operations::CommitField::Set(name),
                description: operations::CommitField::Unchanged,
            },
            &PasswordSet::default(),
        )
        .unwrap();
    }
    let mut app = ZargApp::default();
    app.open_archive(archive.clone(), None);
    wait_for_worker(&mut app);
    app.select_commit_pattern("build_*".into());
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert_eq!(app.selected_commit_pattern.as_deref(), Some("build_*"));
    assert_eq!(app.entries.len(), 2);
    assert!(app.entries.iter().any(|(path, _)| path == "copy.txt"));
    assert!(app.entries.iter().any(|(path, _)| path == "last.txt"));
    assert!(!app.can_find());
    app.selected.insert("copy.txt".into());
    assert!(!app.can_remove_selected_entries());
    let names = vec!["build_*".to_owned()];
    let drag = prepare_drag(
        &app.read_archive,
        &app.selected,
        (None, None, &names),
        &PasswordSet::default(),
        None,
        (None, true),
    )
    .unwrap();
    assert_eq!(std::fs::read(&drag.paths[0]).unwrap(), b"shared");
    app.show_operation_now(OperationKind::ExtractArchive);
    assert_eq!(app.operation.commit_pattern.as_deref(), Some("build_*"));
    app.operation.commit_pattern = Some("build_one".into());
    let output = directory.path().join("pattern-output");
    app.operation.destination = output.to_string_lossy().into_owned();
    let form = std::mem::take(&mut app.operation);
    app.start_operation(form);
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert_eq!(std::fs::read(output.join("copy.txt")).unwrap(), b"shared");
    assert!(!output.join("base.txt").exists());
    assert!(!output.join("last.txt").exists());
    assert_eq!(app.entries.len(), 2);
    assert_eq!(app.selected_commit_pattern.as_deref(), Some("build_*"));
    app.select_commit_pattern("no-match".into());
    wait_for_worker(&mut app);
    assert!(app.entries.is_empty());
    app.select_commit_pattern("[".into());
    assert!(!app.busy);
    assert_eq!(app.selected_commit_pattern.as_deref(), Some("no-match"));
    assert!(app.status.contains("Invalid"));
    app.select_first_commit(app.commit_ids[0].clone());
    wait_for_worker(&mut app);
    assert!(app.selected_commit_pattern.is_none());
    assert_eq!(app.entries.len(), 4);

    let mut standalone = ZargApp::from_context_action(
        ContextAction::ExtractTo,
        vec![archive],
        &crate::settings::Settings::default(),
    )
    .unwrap();
    standalone.operation.commit_pattern = Some("build_two".into());
    let output = directory.path().join("standalone-pattern");
    standalone.operation.destination = output.to_string_lossy().into_owned();
    let context = egui::Context::default();
    context
        .run_ui(
            egui::RawInput {
                events: vec![egui::Event::Key {
                    key: egui::Key::E,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::ALT,
                }],
                ..Default::default()
            },
            |ui| standalone.render_standalone_extract_dialog(ui),
        )
        .drop_without_applying_deltas();
    wait_for_worker(&mut standalone);
    assert!(standalone.report.is_none(), "{:?}", standalone.report);
    assert_eq!(std::fs::read(output.join("last.txt")).unwrap(), b"other!");
    assert!(!output.join("copy.txt").exists());
    assert!(standalone.exit_requested);
}

#[test]
fn first_commit_selector_click_updates_the_archive_view() {
    fn positions(shape: &egui::Shape, output: &mut Vec<(String, egui::Pos2)>) {
        match shape {
            egui::Shape::Text(text) => output.push((
                text.galley.job.text.clone(),
                text.pos + text.galley.size() * 0.5,
            )),
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    positions(shape, output);
                }
            }
            _ => {}
        }
    }

    let (directory, mut app, _) = rewrite_fixture();
    #[cfg(target_os = "linux")]
    {
        app.linux_drag_initialized = true;
    }
    let context = egui::Context::default();
    let mut native_frame = eframe::Frame::_new_kittest();
    let mut frame = |app: &mut ZargApp, events: Vec<egui::Event>| {
        let output = context.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000.0, 800.0),
                )),
                events,
                ..Default::default()
            },
            |ui| eframe::App::ui(app, ui, &mut native_frame),
        );
        let mut text = Vec::new();
        for shape in &output.shapes {
            positions(&shape.shape, &mut text);
        }
        output.drop_without_applying_deltas();
        text
    };
    frame(&mut app, vec![]);
    let first = frame(&mut app, vec![])
        .into_iter()
        .find(|(text, _)| text == "00000001")
        .unwrap()
        .1;
    for pressed in [true, false] {
        frame(
            &mut app,
            vec![
                egui::Event::PointerMoved(first),
                egui::Event::PointerButton {
                    pos: first,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
    }
    let options = frame(&mut app, vec![]);
    let second = options
        .iter()
        .filter(|(text, position)| text == "00000002" && position.y > first.y)
        .map(|(_, position)| *position)
        .next()
        .unwrap_or_else(|| panic!("missing first-commit option: {options:?}"));
    for pressed in [true, false] {
        frame(
            &mut app,
            vec![
                egui::Event::PointerMoved(second),
                egui::Event::PointerButton {
                    pos: second,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
    }
    wait_for_worker(&mut app);
    assert_eq!(app.selected_first_commit, "00000002");
    assert_eq!(app.entries.len(), 1);
    assert_eq!(app.entries[0].0, "second.txt");
    let first_selector = frame(&mut app, vec![])
        .iter()
        .filter(|(text, _)| text == "00000002")
        .map(|(_, pos)| *pos)
        .min_by(|a, b| a.x.total_cmp(&b.x))
        .unwrap();
    for pressed in [true, false] {
        frame(
            &mut app,
            vec![
                egui::Event::PointerMoved(first_selector),
                egui::Event::PointerButton {
                    pos: first_selector,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
    }
    let pattern = frame(&mut app, vec![])
        .iter()
        .find(|(text, _)| text == "Pattern")
        .unwrap()
        .1;
    for pressed in [true, false] {
        frame(
            &mut app,
            vec![
                egui::Event::PointerMoved(pattern),
                egui::Event::PointerButton {
                    pos: pattern,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
    }
    wait_for_worker(&mut app);
    assert_eq!(app.selected_commit_pattern.as_deref(), Some("*"));
    let input = frame(&mut app, vec![])
        .iter()
        .find(|(text, _)| text == "*")
        .unwrap()
        .1;
    for pressed in [true, false] {
        frame(
            &mut app,
            vec![
                egui::Event::PointerMoved(input),
                egui::Event::PointerButton {
                    pos: input,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
    }
    frame(&mut app, vec![egui::Event::Text("x".into())]);
    assert!(app.commit_pattern_pending());
    assert!(!app.can_extract_archive());
    frame(
        &mut app,
        vec![egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    wait_for_worker(&mut app);
    assert!(app.selected_commit_pattern.as_ref().unwrap().contains('x'));
    assert!(!app.commit_pattern_pending());
    let other = directory.path().join("other.zar");
    let input = directory.path().join("other.txt");
    std::fs::write(&input, b"other").unwrap();
    operations::create_archive(other.to_str().unwrap(), &[input]).unwrap();
    app.open_archive_now(other, None);
    wait_for_worker(&mut app);
    assert!(app.selected_first_commit.is_empty());
    assert_eq!(app.entries[0].0, "other.txt");
}

#[test]
fn first_commit_selector_is_left_of_last_in_light_and_dark_at_supported_scales() {
    fn positions(shape: &egui::Shape, output: &mut Vec<(String, egui::Pos2)>) {
        match shape {
            egui::Shape::Text(text) => output.push((text.galley.job.text.clone(), text.pos)),
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    positions(shape, output);
                }
            }
            _ => {}
        }
    }

    for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
        for dark in [false, true] {
            let context = egui::Context::default();
            context.set_visuals(if dark {
                egui::Visuals::dark()
            } else {
                egui::Visuals::light()
            });
            let mut app = ZargApp {
                archive: "archive.zar".into(),
                read_archive: "archive.zar".into(),
                commit_ids: vec!["00000001".into(), "00000002".into()],
                selected_commit: "00000002".into(),
                ui_scale: scale,
                ..Default::default()
            };
            #[cfg(target_os = "linux")]
            {
                app.linux_drag_initialized = true;
            }
            let mut native_frame = eframe::Frame::_new_kittest();
            let input = || egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1200.0, 800.0),
                )),
                ..Default::default()
            };
            context
                .run_ui(input(), |ui| {
                    eframe::App::ui(&mut app, ui, &mut native_frame)
                })
                .drop_without_applying_deltas();
            let frame = context.run_ui(input(), |ui| {
                eframe::App::ui(&mut app, ui, &mut native_frame)
            });
            let mut text = Vec::new();
            for shape in &frame.shapes {
                positions(&shape.shape, &mut text);
            }
            let first = text.iter().find(|(text, _)| text == "00000001").unwrap().1;
            let last = text.iter().find(|(text, _)| text == "00000002").unwrap().1;
            assert!(
                first.x < last.x && (first.y - last.y).abs() < 1.0,
                "selectors misplaced at scale {scale} (dark={dark}): {first:?}, {last:?}"
            );
            frame.drop_without_applying_deltas();
            app.selected_commit_pattern = Some("build*".into());
            app.commit_pattern_input = "build*".into();
            context
                .run_ui(input(), |ui| {
                    eframe::App::ui(&mut app, ui, &mut native_frame)
                })
                .drop_without_applying_deltas();
            let frame = context.run_ui(input(), |ui| {
                eframe::App::ui(&mut app, ui, &mut native_frame)
            });
            let mut text = Vec::new();
            for shape in &frame.shapes {
                positions(&shape.shape, &mut text);
            }
            let pattern = text.iter().find(|(text, _)| text == "Pattern").unwrap().1;
            let field = text.iter().find(|(text, _)| text == "build*").unwrap().1;
            assert!(
                pattern.x < field.x && (pattern.y - field.y).abs() < 5.0,
                "pattern controls misplaced at scale {scale} (dark={dark}): {pattern:?}, {field:?}"
            );
            frame.drop_without_applying_deltas();
        }
    }
}

#[test]
fn extract_selected_items_snapshots_selection_and_preserves_filters() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("input");
    let selected = input.join("[selected]");
    std::fs::create_dir_all(selected.join("nested/empty")).unwrap();
    std::fs::create_dir_all(input.join("[selected]2")).unwrap();
    std::fs::write(selected.join("nested/keep.txt"), b"keep").unwrap();
    std::fs::write(selected.join("skip.txt"), b"skip").unwrap();
    std::fs::write(input.join("[selected]2/leak.txt"), b"leak").unwrap();
    std::fs::write(input.join("file[1].txt"), b"literal").unwrap();
    std::fs::write(input.join("file1.txt"), b"unselected").unwrap();
    let archive = directory.path().join("archive.zar");
    operations::create_archive(archive.to_str().unwrap(), &[input]).unwrap();

    let mut app = ZargApp::default();
    app.open_archive(archive, None);
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    app.show_operation_now(OperationKind::ExtractArchive);
    assert!(app.operation.extract_selected_paths.is_empty());

    app.selected = [
        "input/[selected]".to_owned(),
        "input/file[1].txt".to_owned(),
    ]
    .into_iter()
    .collect();
    app.show_operation_now(OperationKind::ExtractArchive);
    assert!(!app.operation.extract_selected_only);
    let captured = app.selected.clone();
    app.selected.clear();
    assert_eq!(app.operation.extract_selected_paths, captured);

    let all_output = directory.path().join("all");
    app.operation.destination = all_output.to_string_lossy().into_owned();
    let form = std::mem::take(&mut app.operation);
    app.start_operation(form);
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert!(all_output.join("input/[selected]2/leak.txt").is_file());
    assert!(all_output.join("input/file1.txt").is_file());

    app.selected = captured;
    app.show_operation_now(OperationKind::ExtractArchive);
    app.operation.extract_selected_only = true;
    app.operation.skip_unselected_frame_validation = true;
    app.operation.exclude_files = "*/skip.txt".to_owned();
    let selected_output = directory.path().join("selected");
    app.operation.destination = selected_output.to_string_lossy().into_owned();
    let form = std::mem::take(&mut app.operation);
    app.start_operation(form);
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert_eq!(
        std::fs::read(selected_output.join("input/[selected]/nested/keep.txt")).unwrap(),
        b"keep"
    );
    assert!(
        selected_output
            .join("input/[selected]/nested/empty")
            .is_dir()
    );
    assert_eq!(
        std::fs::read(selected_output.join("input/file[1].txt")).unwrap(),
        b"literal"
    );
    assert!(!selected_output.join("input/[selected]/skip.txt").exists());
    assert!(!selected_output.join("input/[selected]2").exists());
    assert!(!selected_output.join("input/file1.txt").exists());
}

#[test]
fn background_extraction_tracks_selected_commit() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("archive.zar");
    let first = directory.path().join("first.txt");
    let second = directory.path().join("second.txt");
    std::fs::write(&first, b"first").unwrap();
    std::fs::write(&second, b"second").unwrap();
    operations::create_archive(archive.to_str().unwrap(), &[first]).unwrap();
    operations::add_archive(archive.to_str().unwrap(), &[second]).unwrap();
    let mut app = ZargApp::default();
    app.open_archive(archive.clone(), None);
    wait_for_worker(&mut app);
    let first_commit = app.commit_ids.first().unwrap().clone();
    app.select_commit(first_commit.clone());
    wait_for_worker(&mut app);
    let background = app.background_extraction.as_ref().unwrap();
    let prepared = background.wait(None).unwrap();
    assert_eq!(prepared.to(), Some(first_commit.as_str()));
    assert!(background.matches(
        archive.to_str().unwrap(),
        Some(&first_commit),
        &BTreeMap::new()
    ));
    assert!(!background.matches(archive.to_str().unwrap(), None, &BTreeMap::new()));
    assert!(
        prepared
            .toc()
            .iter()
            .any(|(path, _)| path.as_str() == "first.txt")
    );
    assert!(
        !prepared
            .toc()
            .iter()
            .any(|(path, _)| path.as_str() == "second.txt")
    );
}

#[test]
fn background_extraction_reuses_state_and_detects_archive_changes() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("input.txt");
    let archive = directory.path().join("archive.zar");
    std::fs::write(&input, b"prepared data").unwrap();
    operations::create_archive(archive.to_str().unwrap(), &[input]).unwrap();
    let mut app = ZargApp::default();
    app.open_archive(archive.clone(), None);
    wait_for_worker(&mut app);
    let background = app.background_extraction.clone().unwrap();
    background.wait(None).unwrap();
    assert!(background.matches(archive.to_str().unwrap(), None, &BTreeMap::new()));
    assert!(!background.matches(
        archive.to_str().unwrap(),
        Some("ffffffff"),
        &BTreeMap::new()
    ));

    let output = directory.path().join("output");
    let mut form = OperationForm::new(OperationKind::ExtractArchive, archive.to_str().unwrap());
    form.destination = output.to_string_lossy().into_owned();
    let (events, event_receiver) = mpsc::channel();
    let (_answers, answer_receiver) = mpsc::channel();
    let progress = UiProgress {
        events: events.clone(),
        answers: Arc::new(Mutex::new(answer_receiver)),
        cancellation: None,
        limit_status_updates: false,
        last_status_update: Mutex::new(None),
    };
    let job = build_job(
        OperationKind::ExtractArchive,
        form,
        events,
        progress,
        Some(background.clone()),
        ExtractionChecksum::Auto,
    )
    .unwrap();
    job().unwrap();
    assert!(event_receiver.try_iter().any(|event| matches!(event, UiEvent::Message(message) if message == "Waiting for background validation")));
    assert_eq!(
        std::fs::read(output.join("input.txt")).unwrap(),
        b"prepared data"
    );
    assert!(app.archive_lock.is_some());
    #[cfg(windows)]
    assert!(
        std::fs::OpenOptions::new()
            .write(true)
            .open(&archive)
            .is_err()
    );
    #[cfg(unix)]
    assert!(std::fs::File::open(&archive).unwrap().try_lock().is_err());
    app.archive_lock = None;
    std::fs::remove_file(&archive).unwrap();
    assert!(!background.matches(archive.to_str().unwrap(), None, &BTreeMap::new()));
}

#[test]
fn pre_extraction_validation_detects_changed_blocks_before_writing() {
    use std::io::{Read, Seek, SeekFrom, Write};

    let directory = tempfile::tempdir().unwrap();
    let first = directory.path().join("first.bin");
    let second = directory.path().join("second.bin");
    let archive = directory.path().join("archive.zar");
    std::fs::write(&first, vec![b'a'; 128]).unwrap();
    std::fs::write(&second, vec![b'b'; 128]).unwrap();
    operations::create_archive_with_encoding(
        archive.to_str().unwrap(),
        &[first, second],
        false,
        operations::EncodingOptions {
            block_size: 64,
            compression_level: 1,
        },
    )
    .unwrap();
    let mut app = ZargApp::default();
    app.open_archive(archive.clone(), None);
    wait_for_worker(&mut app);
    let background = app.background_extraction.as_ref().unwrap();
    background.wait(None).unwrap();
    assert!(
        app.matching_background(archive.to_str().unwrap(), None)
            .is_some()
    );

    app.validate_blocks_before_extraction = true;
    let valid_output = directory.path().join("valid-output");
    let mut form = app.new_operation_form(OperationKind::ExtractArchive, &app.archive);
    form.destination = valid_output.to_string_lossy().into_owned();
    app.start_operation(form);
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert_eq!(
        std::fs::read(valid_output.join("first.bin")).unwrap(),
        vec![b'a'; 128]
    );
    assert_eq!(
        std::fs::read(valid_output.join("second.bin")).unwrap(),
        vec![b'b'; 128]
    );
    app.validate_blocks_before_extraction = false;

    let (_, sources, _) =
        operations::load_extraction_state(archive.to_str().unwrap(), None, None).unwrap();
    let block = &sources[&ArchivePath::new("second.bin").unwrap()].blocks[0];
    let offset = block.offset + block.encoded_size - 1;
    let modified = std::fs::metadata(&archive).unwrap().modified().unwrap();
    app.archive_lock = None;
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&archive)
        .unwrap();
    file.seek(SeekFrom::Start(offset)).unwrap();
    let mut byte = [0];
    file.read_exact(&mut byte).unwrap();
    file.seek(SeekFrom::Start(offset)).unwrap();
    file.write_all(&[byte[0] ^ 1]).unwrap();
    file.set_times(std::fs::FileTimes::new().set_modified(modified))
        .unwrap();
    drop(file);
    assert!(
        app.matching_background(archive.to_str().unwrap(), None)
            .is_some()
    );

    app.validate_blocks_before_extraction = true;
    assert!(
        app.matching_background(archive.to_str().unwrap(), None)
            .is_none()
    );
    for skip_unselected in [false, true] {
        let output = directory.path().join(format!("output-{skip_unselected}"));
        let mut form = app.new_operation_form(OperationKind::ExtractArchive, &app.archive);
        form.destination = output.to_string_lossy().into_owned();
        form.skip_unselected_frame_validation = skip_unselected;
        app.start_operation(form);
        wait_for_worker(&mut app);
        assert!(app.report.is_some());
        assert!(!output.join("first.bin").exists());
        assert!(!output.join("second.bin").exists());
    }
}

#[test]
fn drag_preview_icon_is_small_png() {
    let icon = drag_preview_icon().unwrap();
    let decoded = image::load_from_memory_with_format(&icon, image::ImageFormat::Png).unwrap();
    assert_eq!((decoded.width(), decoded.height()), (48, 48));
}

#[test]
fn drag_preparation_extracts_selected_roots_and_their_children() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("input");
    std::fs::create_dir_all(input.join("folder/empty")).unwrap();
    std::fs::write(input.join("folder/child.txt"), b"child").unwrap();
    std::fs::write(input.join("other.txt"), b"other").unwrap();
    let archive = directory.path().join("archive.zar");
    operations::create_archive(archive.to_str().unwrap(), &[input]).unwrap();
    let selected = [
        "input/folder".to_owned(),
        "input/folder/child.txt".to_owned(),
    ]
    .into_iter()
    .collect();
    let prepared = prepare_drag(
        archive.to_str().unwrap(),
        &selected,
        (None, None, &[]),
        &PasswordSet::default(),
        None,
        (None, true),
    )
    .unwrap();
    assert_eq!(prepared.paths.len(), 1);
    assert_eq!(
        std::fs::read(prepared.paths[0].join("child.txt")).unwrap(),
        b"child"
    );
    assert!(prepared.paths[0].join("empty").is_dir());
    assert!(!prepared.directory.path().join("input/other.txt").exists());
    let temporary_path = prepared.directory.path().to_path_buf();
    drop(prepared);
    assert!(!temporary_path.exists());
}

#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
#[test]
fn drag_preparation_does_not_wait_for_pending_background_validation() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("input.txt");
    let archive = directory.path().join("archive.zar");
    std::fs::write(&input, b"dragged content").unwrap();
    operations::create_archive(archive.to_str().unwrap(), &[input]).unwrap();

    let metadata = std::fs::metadata(&archive).unwrap();
    let (background_sender, background_receiver) = mpsc::channel();
    let background = BackgroundExtraction {
        archive: archive.to_string_lossy().into_owned(),
        commit: None,
        to: None,
        passwords: BTreeMap::new(),
        size: metadata.len(),
        modified: metadata.modified().unwrap(),
        state: Arc::new(Mutex::new(BackgroundExtractionState {
            receiver: background_receiver,
            result: None,
        })),
    };
    let mut app = ZargApp {
        read_archive: archive.to_string_lossy().into_owned(),
        selected: ["input.txt".to_owned()].into_iter().collect(),
        background_extraction: Some(background),
        ..Default::default()
    };

    app.start_selected_drag();
    let prepared = app
        .native_drag_preparation
        .as_ref()
        .unwrap()
        .receiver
        .recv_timeout(Duration::from_secs(3))
        .unwrap()
        .unwrap();

    assert_eq!(
        std::fs::read(&prepared.paths[0]).unwrap(),
        b"dragged content"
    );
    assert!(app.background_extraction.is_none());
    drop(background_sender);
}

#[cfg(any(windows, target_os = "macos"))]
#[test]
fn native_drag_prepares_dropped_cached_file_on_worker() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("base.zar");
    let original = directory.path().join("original.txt");
    let added = directory.path().join("dropped.txt");
    std::fs::write(&original, b"original").unwrap();
    std::fs::write(&added, b"dropped").unwrap();
    operations::create_archive(archive.to_str().unwrap(), &[original]).unwrap();
    let before = std::fs::read(&archive).unwrap();
    let mut app = ZargApp::default();
    app.open_archive(archive.clone(), None);
    wait_for_worker(&mut app);
    assert!(app.add_dropped_paths(vec![added]));
    click_add_archive_action(&mut app);
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert!(app.overlay_cache.is_some());
    app.selected = ["dropped.txt".to_owned()].into_iter().collect();

    app.start_selected_drag();
    assert!(app.busy);
    let prepared = app
        .native_drag_preparation
        .as_ref()
        .unwrap()
        .receiver
        .recv_timeout(Duration::from_secs(10))
        .unwrap()
        .unwrap();
    assert_eq!(std::fs::read(&prepared.paths[0]).unwrap(), b"dropped");
    assert_eq!(std::fs::read(archive).unwrap(), before);
    assert!(app.overlay_cache.is_some());
}

#[test]
fn drag_preparation_reports_extraction_progress() {
    use std::sync::atomic::AtomicU64;

    struct RecordingProgress {
        total: AtomicU64,
        advanced: AtomicU64,
    }
    impl Progress for RecordingProgress {
        fn message(&self, _: &str) {}
        fn advance(&self, amount: u64) {
            self.advanced.fetch_add(amount, Ordering::Relaxed);
        }
        fn set_total(&self, total: u64) {
            self.total.store(total, Ordering::Relaxed);
        }
    }

    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("input");
    std::fs::create_dir_all(input.join("folder/empty")).unwrap();
    std::fs::write(input.join("folder/child.txt"), b"actual content").unwrap();
    let archive = directory.path().join("archive.zar");
    operations::create_archive(archive.to_str().unwrap(), &[input]).unwrap();
    let selected = ["input/folder".to_owned()].into_iter().collect();
    let passwords = PasswordSet::default();
    let progress = RecordingProgress {
        total: AtomicU64::new(0),
        advanced: AtomicU64::new(0),
    };
    let prepared = prepare_drag(
        archive.to_str().unwrap(),
        &selected,
        (None, None, &[]),
        &passwords,
        Some(&progress),
        (None, true),
    )
    .unwrap();
    assert_eq!(
        std::fs::read(prepared.paths[0].join("child.txt")).unwrap(),
        b"actual content"
    );
    assert!(progress.total.load(Ordering::Relaxed) > 0);
    assert!(progress.advanced.load(Ordering::Relaxed) > 0);
}

#[test]
fn drag_preparation_respects_selected_commit_and_reports_missing_entries() {
    let (_directory, app, _) = rewrite_fixture();
    let passwords = PasswordSet::default();
    let selected = ["second.txt".to_owned()].into_iter().collect();
    assert!(
        prepare_drag(
            &app.read_archive,
            &selected,
            (None, app.commit_ids.first().map(String::as_str), &[]),
            &passwords,
            None,
            (None, true),
        )
        .is_err()
    );
    let prepared = prepare_drag(
        &app.read_archive,
        &selected,
        (None, app.commit_ids.last().map(String::as_str), &[]),
        &passwords,
        None,
        (None, true),
    )
    .unwrap();
    assert_eq!(std::fs::read(&prepared.paths[0]).unwrap(), b"second");
}

#[test]
fn drag_preparation_can_be_cancelled() {
    let (_directory, app, _) = rewrite_fixture();
    let selected = ["second.txt".to_owned()].into_iter().collect();
    let (events, _event_receiver) = mpsc::channel();
    let (_answers, answer_receiver) = mpsc::channel();
    let progress = UiProgress {
        events,
        answers: Arc::new(Mutex::new(answer_receiver)),
        cancellation: Some(Arc::new(AtomicBool::new(true))),
        limit_status_updates: false,
        last_status_update: Mutex::new(None),
    };
    let error = match prepare_drag_with_overlay(
        &app.read_archive,
        Some(Path::new("missing-overlay.zar")),
        &selected,
        (None, None, &[]),
        &PasswordSet::default(),
        Some(&progress),
        (None, ExtractionChecksum::Always),
    ) {
        Ok(_) => panic!("cancelled preparation must not succeed"),
        Err(error) => error,
    };
    assert!(error.to_string().contains("cancelled"));
}

#[test]
fn drag_preparation_can_cancel_while_copying_the_base() {
    struct CancelDuringCopy(std::sync::atomic::AtomicUsize);
    impl Progress for CancelDuringCopy {
        fn message(&self, _: &str) {}
        fn advance(&self, _: u64) {}
        fn is_cancelled(&self) -> bool {
            self.0.fetch_add(1, Ordering::Relaxed) >= 1
        }
    }
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("input.txt");
    let archive = directory.path().join("archive.zar");
    let overlay = directory.path().join("overlay.zar");
    std::fs::write(&input, b"input").unwrap();
    operations::create_archive(archive.to_str().unwrap(), &[input]).unwrap();
    operations::create_overlay_archive(&archive, &overlay).unwrap();
    let before = std::fs::read(&archive).unwrap();
    let selected = ["input.txt".to_owned()].into_iter().collect();
    let progress = CancelDuringCopy(std::sync::atomic::AtomicUsize::new(0));
    let result = prepare_drag_with_overlay(
        archive.to_str().unwrap(),
        Some(&overlay),
        &selected,
        (None, None, &[]),
        &PasswordSet::default(),
        Some(&progress),
        (None, ExtractionChecksum::Always),
    );
    assert!(matches!(result, Err(error) if error.to_string().contains("cancelled")));
    assert_eq!(std::fs::read(archive).unwrap(), before);
}

#[cfg(unix)]
#[test]
fn drag_preparation_rejects_special_entries_inside_selected_folder() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("input");
    std::fs::create_dir(&input).unwrap();
    std::os::unix::fs::symlink("target", input.join("link")).unwrap();
    let archive = directory.path().join("archive.zar");
    operations::create_archive(archive.to_str().unwrap(), &[input]).unwrap();
    let selected = ["input".to_owned()].into_iter().collect();
    let known_special_entries = ["input/link".to_owned()].into_iter().collect();
    let known_error = match prepare_drag_with_known_special_entries(
        archive.to_str().unwrap(),
        &selected,
        (None, None, &[]),
        &PasswordSet::default(),
        None,
        Some(&known_special_entries),
        false,
        (None, false),
    ) {
        Ok(_) => panic!("special entry must not be silently omitted"),
        Err(error) => error,
    };
    assert!(known_error.to_string().contains("input/link"));

    let error = match prepare_drag(
        archive.to_str().unwrap(),
        &selected,
        (None, None, &[]),
        &PasswordSet::default(),
        None,
        (None, true),
    ) {
        Ok(_) => panic!("special entry must not be silently omitted"),
        Err(error) => error,
    };
    assert!(error.to_string().contains("input/link"));
}

#[cfg(unix)]
#[test]
fn drag_preparation_can_skip_special_entries_without_omitting_regular_files() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("input");
    std::fs::create_dir(&input).unwrap();
    std::fs::write(input.join("pipe1"), b"file").unwrap();
    std::os::unix::fs::symlink("pipe1", input.join("link")).unwrap();
    assert!(
        std::process::Command::new("mkfifo")
            .arg(input.join("pipe[1]"))
            .status()
            .unwrap()
            .success()
    );
    let archive = directory.path().join("archive.zar");
    operations::create_archive(archive.to_str().unwrap(), &[input]).unwrap();
    let special = ["input/link".to_owned(), "input/pipe[1]".to_owned()]
        .into_iter()
        .collect();

    for known in [None, Some(&special)] {
        for (selected, expected_paths) in [
            (vec!["input"], 1),
            (vec!["input/link", "input/pipe1"], 1),
            (vec!["input/link", "input/pipe[1]"], 0),
        ] {
            let selected = selected.into_iter().map(str::to_owned).collect();
            let prepared = prepare_drag_with_known_special_entries(
                archive.to_str().unwrap(),
                &selected,
                (None, None, &[]),
                &PasswordSet::default(),
                None,
                known,
                true,
                (None, true),
            )
            .unwrap();
            assert_eq!(prepared.paths.len(), expected_paths);
            assert!(!prepared.directory.path().join("input/link").exists());
            assert!(!prepared.directory.path().join("input/pipe[1]").exists());
            if expected_paths == 1 {
                assert_eq!(
                    std::fs::read(prepared.directory.path().join("input/pipe1")).unwrap(),
                    b"file"
                );
            }
        }

        let selected = ["input/link".to_owned(), "missing".to_owned()]
            .into_iter()
            .collect();
        let result = prepare_drag_with_known_special_entries(
            archive.to_str().unwrap(),
            &selected,
            (None, None, &[]),
            &PasswordSet::default(),
            None,
            known,
            true,
            (None, true),
        );
        assert!(matches!(result, Err(error) if error.to_string().contains("missing")));
    }
}

#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
#[test]
fn drag_with_only_unsupported_entries_finishes_without_error() {
    let (sender, receiver) = mpsc::channel();
    let (events, results) = mpsc::channel();
    sender
        .send(Ok(PreparedDrag {
            directory: tempfile::tempdir().unwrap(),
            paths: Vec::new(),
        }))
        .unwrap();
    let mut app = ZargApp {
        native_drag_preparation: Some(NativeDragPreparation {
            receiver,
            events,
            cancellation: Arc::new(AtomicBool::new(false)),
        }),
        ..Default::default()
    };
    let context = egui::Context::default();
    let frame = eframe::Frame::_new_kittest();
    context
        .run_ui(
            egui::RawInput {
                events: vec![egui::Event::PointerButton {
                    pos: egui::pos2(10.0, 10.0),
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            },
            |ui| app.poll_native_drag(ui.ctx(), &frame),
        )
        .drop_without_applying_deltas();
    assert!(matches!(
        results.try_recv().unwrap(),
        UiEvent::Finished(Ok(message)) if message == "No supported archive entries to drag"
    ));
    assert!(app.report.is_none());
}

#[test]
fn selected_extraction_uses_the_commit_chosen_in_the_dialog() {
    let (directory, mut app, _) = rewrite_fixture();
    app.select_commit(app.commit_ids[0].clone());
    wait_for_worker(&mut app);
    app.selected.insert("first.txt".to_owned());
    app.show_operation_now(OperationKind::ExtractArchive);
    app.operation.to = app.commit_ids.last().unwrap().clone();
    app.operation.extract_selected_only = true;
    let output = directory.path().join("selected-later-commit");
    app.operation.destination = output.to_string_lossy().into_owned();
    let form = std::mem::take(&mut app.operation);
    app.start_operation(form);
    wait_for_worker(&mut app);

    assert!(app.report.is_none(), "{:?}", app.report);
    assert_eq!(std::fs::read(output.join("first.txt")).unwrap(), b"first");
    assert!(!output.join("second.txt").exists());
}

#[test]
fn remove_archive_entries_is_staged_and_updates_ui() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("README");
    let archive = directory.path().join("archive.zar");
    std::fs::write(&input, b"contents").unwrap();
    operations::create_archive(archive.to_str().unwrap(), &[input]).unwrap();

    let mut app = ZargApp::default();
    app.open_archive(archive.clone(), None);
    wait_for_worker(&mut app);
    app.selected.insert("README".to_owned());
    app.selection_anchor = Some("README".to_owned());

    let mut form = app.new_operation_form(OperationKind::RemoveEntries, &app.archive);
    form.remove_text = "README".to_owned();
    app.start_operation(form);
    wait_for_worker(&mut app);

    assert!(app.has_unsaved_changes);
    assert!(app.entries.is_empty());
    assert!(!app.selected.contains("README"));
    assert!(app.selection_anchor.is_none());
    assert_eq!(app.commit_ids.len(), 2);
    assert!(
        operations::list_archive(archive.to_str().unwrap(), None, None)
            .unwrap()
            .iter()
            .any(|(path, _)| path.as_str() == "README")
    );
    assert!(
        !operations::list_archive_with_overlay_and_passwords(
            &app.read_archive,
            &app.overlay_cache.as_ref().unwrap().path().to_string_lossy(),
            &PasswordSet::default(),
        )
        .unwrap()
        .0
        .iter()
        .any(|(path, _)| path.as_str() == "README")
    );
}

#[test]
fn delete_key_removes_selected_files_and_folders_only_when_archive_list_is_focused() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("README");
    let folder = directory.path().join("folder");
    let archive = directory.path().join("archive.zar");
    std::fs::write(&input, b"contents").unwrap();
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("child.txt"), b"child").unwrap();
    operations::create_archive(archive.to_str().unwrap(), &[input, folder]).unwrap();

    let context = egui::Context::default();
    let mut app = ZargApp::default();
    app.open_archive(archive, None);
    wait_for_worker(&mut app);
    app.selected = BTreeSet::from(["README".to_owned(), "folder".to_owned()]);
    app.selected_commit = app.commit_ids.last().unwrap().clone();

    let press_delete = |app: &mut ZargApp| {
        let key = |pressed| egui::Event::Key {
            key: egui::Key::Delete,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        context
            .run_ui(
                egui::RawInput {
                    events: vec![key(true), key(false)],
                    ..Default::default()
                },
                |ui| app.handle_archive_shortcuts(ui.ctx()),
            )
            .drop_without_applying_deltas();
    };

    press_delete(&mut app);
    assert!(app.entries.iter().any(|(path, _)| path == "README"));

    app.archive_list_focused = true;
    press_delete(&mut app);
    wait_for_worker(&mut app);

    assert!(app.report.is_none(), "{:?}", app.report);
    assert!(app.has_unsaved_changes);
    assert!(app.entries.is_empty());
}

#[test]
fn testing_archive_can_be_cancelled_from_progress() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("input.txt");
    let archive = directory.path().join("archive.zar");
    std::fs::write(&input, b"contents").unwrap();
    operations::create_archive(archive.to_str().unwrap(), &[input]).unwrap();

    let mut bytes = std::fs::read(&archive).unwrap();
    let header_offset = u64::from_le_bytes(bytes[4..12].try_into().unwrap()) as usize;
    bytes[header_offset..header_offset + 4].copy_from_slice(b"BAD!");
    std::fs::write(&archive, bytes).unwrap();
    std::fs::OpenOptions::new()
        .write(true)
        .open(&archive)
        .unwrap()
        .set_len(64 * 1024 * 1024)
        .unwrap();

    let mut app = ZargApp::default();
    let mut form = app.new_operation_form(OperationKind::TestArchive, archive.to_str().unwrap());
    form.recover = true;
    app.start_operation(form);
    let cancellation = app
        .worker
        .as_ref()
        .and_then(|worker| worker.cancellation.as_ref())
        .unwrap()
        .clone();
    cancellation.store(true, std::sync::atomic::Ordering::Relaxed);
    wait_for_worker(&mut app);

    assert!(!app.busy);
    assert!(app.report.is_none());
    assert_eq!(app.status, "Operation cancelled");
}

#[test]
fn new_archive_is_created_in_temporary_storage_until_saved() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("input.txt");
    let archive = directory.path().join("new.zar");
    std::fs::write(&input, b"new archive").unwrap();

    let mut app = ZargApp::default();
    let mut form = app.new_operation_form(OperationKind::NewArchive, archive.to_str().unwrap());
    form.input_paths.push(input);
    form.save_user = true;
    form.commit_name = "initial.backup".to_owned();
    form.commit_description = "First snapshot\nwith notes.".to_owned();
    app.start_operation(form);
    wait_for_worker(&mut app);

    assert!(app.has_unsaved_changes);
    assert!(!archive.exists());
    assert!(app.archive.is_empty());
    assert_ne!(app.read_archive, archive.to_string_lossy());
    assert!(
        operations::info_archive(&app.read_archive, false).unwrap()[0]
            .user
            .is_some()
    );
    let info = operations::info_archive(&app.read_archive, false).unwrap();
    assert_eq!(info[0].name.as_deref(), Some("initial.backup"));
    assert_eq!(
        info[0].description.as_deref(),
        Some("First snapshot\nwith notes.")
    );
    app.show_operation(OperationKind::AddToArchive);
    app.operation.compression_level = "7".to_owned();
    app.close_operation();
    assert!(app.save_archive_to(archive.to_string_lossy().into_owned()));
    wait_for_worker(&mut app);
    assert!(archive.exists());
    let info = operations::info_archive(archive.to_str().unwrap(), false).unwrap();
    assert_eq!(info[0].name.as_deref(), Some("initial.backup"));
    assert_eq!(
        info[0].description.as_deref(),
        Some("First snapshot\nwith notes.")
    );
    assert_eq!(app.archive, archive.to_string_lossy());
    assert!(!app.has_unsaved_changes);
    app.show_operation(OperationKind::AddToArchive);
    assert_eq!(app.operation.compression_level, "7");
}

#[test]
fn new_archive_preserves_commit_details_with_encrypted_header() {
    let mut app = ZargApp::default();
    let mut form = app.new_operation_form(OperationKind::NewArchive, "");
    form.commit_name = "encrypted".into();
    form.commit_description = "Private notes".into();
    form.password_is_set = true;
    form.password = "secret".into();
    form.password_confirm = "secret".into();
    app.start_operation(form);
    wait_for_worker(&mut app);

    let locked = operations::info_archive(&app.read_archive, false).unwrap();
    assert!(locked[0].header_encrypted);
    assert_eq!(locked[0].name.as_deref(), Some("encrypted"));
    assert_eq!(locked[0].description, None);
    let passwords = PasswordSet::new(Some(b"secret".to_vec()));
    let unlocked =
        operations::info_archive_with_passwords(&app.read_archive, false, &passwords).unwrap();
    assert_eq!(unlocked[0].name.as_deref(), Some("encrypted"));
    assert_eq!(unlocked[0].description.as_deref(), Some("Private notes"));
}

#[test]
fn empty_new_archive_is_created_in_temporary_storage() {
    let mut app = ZargApp::default();
    let form = app.new_operation_form(OperationKind::NewArchive, "");
    app.start_operation(form);
    wait_for_worker(&mut app);

    assert!(app.has_unsaved_changes);
    assert!(app.archive.is_empty());
    assert!(!app.read_archive.is_empty());
    let info = operations::info_archive(&app.read_archive, false).unwrap();
    assert_eq!(info[0].name, None);
    assert_eq!(info[0].description, None);
    assert!(
        operations::list_archive(&app.read_archive, None, None)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn startup_archive_uses_settings_and_seeds_add_dialog() {
    let settings = crate::settings::Settings {
        default_block_size: "16M".to_owned(),
        default_compression_level: 9,
        default_encryption_method: crate::settings::DefaultEncryptionMethod::ChaCha20Poly1305,
        archive_defaults: crate::settings::ArchiveDefaults {
            metadata: true,
            dates: true,
            creation_time: true,
            access_time: true,
            special_files: true,
            strict: true,
            save_user: true,
            include_files: "*.rs".to_owned(),
            exclude_files: "*.tmp".to_owned(),
            include_folders: "src/**".to_owned(),
            exclude_folders: "target/**".to_owned(),
        },
        ..Default::default()
    };
    let mut app = ZargApp::default();
    app.apply_settings(&settings);
    app.create_default_archive();
    wait_for_worker(&mut app);

    assert!(app.has_current_archive());
    assert!(app.can_add_to_archive());
    assert!(app.has_unsaved_changes);
    assert!(app.archive.is_empty());
    assert!(
        operations::list_archive(&app.read_archive, None, None)
            .unwrap()
            .is_empty()
    );
    assert!(
        operations::info_archive(&app.read_archive, false).unwrap()[0]
            .user
            .is_some()
    );
    assert!(app.report.is_none());

    app.show_operation(OperationKind::AddToArchive);
    assert_eq!(app.operation.block_size, "16M");
    assert_eq!(app.operation.compression_level, "9");
    assert_eq!(app.operation.aead, 1);
    assert!(
        app.operation.metadata
            && app.operation.dates
            && app.operation.creation_time
            && app.operation.access_time
            && app.operation.special_files
            && app.operation.strict
    );
    assert_eq!(app.operation.include_files, "*.rs");
    assert_eq!(app.operation.exclude_files, "*.tmp");
    assert_eq!(app.operation.include_folders, "src/**");
    assert_eq!(app.operation.exclude_folders, "target/**");
    assert!(!app.operation.password_is_set);
}

#[test]
fn startup_archive_reports_invalid_defaults() {
    let mut app = ZargApp {
        default_block_size: "invalid".to_owned(),
        ..Default::default()
    };
    app.create_default_archive();
    assert!(!app.busy);
    assert!(!app.has_current_archive());
    assert!(!app.status.is_empty());
}

#[test]
#[cfg(windows)]
fn dropping_into_locked_working_archive_releases_its_own_lock() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("dropped.txt");
    let folder = directory.path().join("folder");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("nested.txt"), b"nested contents").unwrap();
    std::fs::write(&input, b"dropped contents").unwrap();
    let mut app = ZargApp::default();
    app.create_default_archive();
    wait_for_worker(&mut app);
    app.archive_lock = lock_archive(Path::new(&app.read_archive));
    assert!(app.archive_lock.is_some());
    assert!(app.add_dropped_paths(vec![input, folder]));
    click_add_archive_action(&mut app);
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert!(app.entries.iter().any(|(path, _)| path == "dropped.txt"));
    assert!(
        app.entries
            .iter()
            .any(|(path, _)| path == "folder/nested.txt")
    );
    assert!(app.archive_lock.is_some());

    app.start_cached_move(vec![(
        ArchivePath::new("dropped.txt").unwrap(),
        ArchivePath::new("folder/dropped.txt").unwrap(),
    )]);
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert!(
        app.entries
            .iter()
            .any(|(path, _)| path == "folder/dropped.txt")
    );
    assert!(app.archive_lock.is_some());

    let mut undo = app.new_operation_form(OperationKind::UndoCommits, &app.read_archive);
    undo.undo_commits = 1;
    app.start_operation(undo);
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert!(app.entries.iter().any(|(path, _)| path == "dropped.txt"));
    assert!(app.archive_lock.is_some());

    app.start_cached_move(vec![(
        ArchivePath::new("missing.txt").unwrap(),
        ArchivePath::new("folder/missing.txt").unwrap(),
    )]);
    wait_for_worker(&mut app);
    assert!(app.report.is_some());
    assert!(app.archive_lock.is_some());
    assert!(app.entries.iter().any(|(path, _)| path == "dropped.txt"));
}

#[test]
fn archive_lock_is_preserved_for_unrelated_working_copy() {
    let directory = tempfile::tempdir().unwrap();
    let original = directory.path().join("original.zar");
    let working = directory.path().join("working.zar");
    std::fs::write(&original, b"original").unwrap();
    std::fs::write(&working, b"working").unwrap();
    let mut app = ZargApp {
        archive_lock: lock_archive(&original),
        ..Default::default()
    };
    assert!(app.archive_lock.is_some());
    assert!(!app.release_archive_lock_for(&working));
    assert!(app.archive_lock.is_some());
    assert!(app.release_archive_lock_for(&original));
    assert!(app.archive_lock.is_none());
}

#[test]
fn add_to_unsaved_new_archive_uses_working_archive() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("added.txt");
    let other_input = directory.path().join("second.txt");
    std::fs::write(&input, b"added contents").unwrap();
    std::fs::write(&other_input, b"second contents").unwrap();

    let mut app = ZargApp::default();
    assert!(!app.can_add_to_archive());
    app.start_operation(app.new_operation_form(OperationKind::NewArchive, ""));
    assert!(!app.can_add_to_archive());
    wait_for_worker(&mut app);
    assert!(app.can_add_to_archive());
    assert!(app.has_current_archive());

    app.show_operation(OperationKind::AddToArchive);
    assert_eq!(app.operation.archive, app.read_archive);
    app.operation.compression_level = "6".to_owned();
    app.operation.input_paths.extend([input, other_input]);
    app.operation.commit_name = "working_add".into();
    app.operation.commit_description = "Working archive".into();
    click_add_archive_action(&mut app);
    assert!(!app.can_add_to_archive());
    wait_for_worker(&mut app);

    assert!(app.can_add_to_archive());
    assert!(app.archive.is_empty());
    assert!(app.has_unsaved_changes);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert!(app.entries.iter().any(|(path, _)| path == "added.txt"));
    assert!(app.entries.iter().any(|(path, _)| path == "second.txt"));
    let commits = operations::info_archive(&app.read_archive, false).unwrap();
    let added = commits.last().unwrap();
    assert_eq!(added.name.as_deref(), Some("working_add"));
    assert_eq!(added.description.as_deref(), Some("Working archive"));
    app.show_operation(OperationKind::AddToArchive);
    assert_eq!(app.operation.compression_level, "6");
    assert!(app.operation.input_paths.is_empty());
    let visible_paths: Vec<_> = app
        .visible_entry_indices
        .iter()
        .map(|&index| app.entries[index].0.as_str())
        .collect();
    assert!(visible_paths.contains(&"added.txt"));
    assert!(visible_paths.contains(&"second.txt"));
    assert!(
        operations::list_archive(&app.read_archive, None, None)
            .unwrap()
            .iter()
            .any(|(path, _)| path.as_str() == "added.txt")
    );
    assert!(
        operations::list_archive(&app.read_archive, None, None)
            .unwrap()
            .iter()
            .any(|(path, _)| path.as_str() == "second.txt")
    );
    app.imported_archive_dir = Some(tempfile::tempdir().unwrap());
    assert!(!app.can_add_to_archive());
}

#[test]
#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
fn dropping_own_dragged_files_does_not_open_add_dialog() {
    let drag_directory = tempfile::tempdir().unwrap();
    let dragged_file = drag_directory.path().join("dragged.txt");
    std::fs::write(&dragged_file, b"dragged").unwrap();
    let mut app = ZargApp::default();
    app.create_default_archive();
    wait_for_worker(&mut app);
    app.drag_directories.push(drag_directory);
    let context = egui::Context::default();
    let input = egui::RawInput {
        dropped_files: vec![std::sync::Arc::new(TestDroppedFile(dragged_file))],
        ..Default::default()
    };
    context
        .run_ui(input, |ui| app.handle_dropped_files(ui.ctx()))
        .drop_without_applying_deltas();
    assert!(app.operation.kind.is_none());
    assert!(!app.busy);
}

#[test]
fn dropping_into_archive_folder_adds_files_and_folders_without_replacing_root() {
    for (staged, target_file, structured) in
        [(false, false), (false, true), (true, false), (true, true)]
            .into_iter()
            .flat_map(|(staged, target_file)| {
                [(staged, target_file, false), (staged, target_file, true)]
            })
    {
        let directory = tempfile::tempdir().unwrap();
        let existing = directory.path().join("existing");
        let incoming = directory.path().join("incoming");
        std::fs::create_dir_all(existing.join("target")).unwrap();
        std::fs::write(existing.join("target/marker.txt"), b"marker").unwrap();
        std::fs::create_dir_all(incoming.join("nested")).unwrap();
        std::fs::write(existing.join("same.txt"), b"original").unwrap();
        std::fs::write(incoming.join("same.txt"), b"incoming").unwrap();
        std::fs::write(incoming.join("nested/child.txt"), b"child").unwrap();

        let mut app = ZargApp::default();
        app.create_default_archive();
        wait_for_worker(&mut app);
        assert!(app.add_dropped_paths(vec![existing.join("target"), existing.join("same.txt")]));
        click_add_archive_action(&mut app);
        wait_for_worker(&mut app);
        assert!(app.report.is_none(), "{:?}", app.report);
        if staged {
            let archive = directory.path().join("saved.zar");
            assert!(app.save_archive_to(archive.to_string_lossy().into_owned()));
            wait_for_worker(&mut app);
        }
        if structured {
            app.archive_view = ArchiveView::Structured;
            app.structured_rows_cache = vec![StructuredRow {
                path: "target".into(),
                data: EntryData::Directory,
                depth: 0,
                has_children: true,
                expanded: false,
                child_count: 1,
            }];
        }

        let rectangle = egui::Rect::from_min_size(egui::pos2(20.0, 20.0), egui::vec2(100.0, 30.0));
        app.archive_list_rect = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(300.0, 300.0),
        ));
        app.archive_row_rects = vec![(
            if target_file {
                "target/marker.txt"
            } else {
                "target"
            }
            .to_owned(),
            rectangle,
        )];
        let context = egui::Context::default();
        let input = egui::RawInput {
            events: vec![egui::Event::PointerMoved(rectangle.center())],
            dropped_files: vec![
                std::sync::Arc::new(TestDroppedFile(incoming.join("same.txt"))),
                std::sync::Arc::new(TestDroppedFile(incoming.join("nested"))),
            ],
            ..Default::default()
        };
        context
            .run_ui(input, |ui| app.handle_dropped_files(ui.ctx()))
            .drop_without_applying_deltas();
        assert_eq!(
            app.operation
                .input_archive_folder
                .as_ref()
                .map(ArchivePath::as_str),
            Some("target")
        );
        assert!(!app.add_dropped_paths(vec![existing.join("same.txt")]));
        assert_eq!(app.operation.input_paths.len(), 2);
        assert!(!app.expanded_tree_dirs.contains("target"));
        app.operation.commit_name = "folder_add".into();
        app.operation.commit_description = "Added to folder".into();
        click_add_archive_action(&mut app);
        wait_for_worker(&mut app);
        assert!(app.report.is_none(), "{:?}", app.report);
        assert_eq!(app.expanded_tree_dirs.contains("target"), structured);
        if structured {
            app.refresh_structured_rows();
            assert!(
                app.structured_rows_cache
                    .iter()
                    .any(|row| row.path == "target/same.txt")
            );
        }
        for path in [
            "same.txt",
            "target/same.txt",
            "target/nested",
            "target/nested/child.txt",
        ] {
            assert!(
                app.entries.iter().any(|(entry, _)| entry == path),
                "missing {path}, staged={staged}"
            );
        }
        let view = app.temporary_archive_view().unwrap();
        let archive = view.as_ref().map_or_else(
            || PathBuf::from(&app.read_archive),
            |directory| directory.path().join("view.zar"),
        );
        let commits = operations::info_archive(archive.to_str().unwrap(), false).unwrap();
        let added = commits.last().unwrap();
        assert_eq!(added.name.as_deref(), Some("folder_add"));
        assert_eq!(added.description.as_deref(), Some("Added to folder"));
        for (path, expected) in [
            ("same.txt", &b"original"[..]),
            ("target/same.txt", &b"incoming"[..]),
            ("target/nested/child.txt", &b"child"[..]),
        ] {
            let output = directory.path().join("verified-output");
            operations::extract_single_file_through(
                archive.to_str().unwrap(),
                path,
                &output,
                &PasswordSet::default(),
                None,
            )
            .unwrap();
            assert_eq!(std::fs::read(output).unwrap(), expected);
        }
        if staged {
            app.save_archive();
            wait_for_worker(&mut app);
            assert!(app.report.is_none(), "{:?}", app.report);
            let commits = operations::info_archive(&app.read_archive, false).unwrap();
            let added = commits.last().unwrap();
            assert_eq!(added.name.as_deref(), Some("folder_add"));
            assert_eq!(added.description.as_deref(), Some("Added to folder"));
        }
    }
}

#[test]
fn archive_drop_folder_hit_testing_resolves_files_and_ignores_clipped_rows() {
    let rectangle = egui::Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(60.0, 20.0));
    let mut app = ZargApp {
        entries: vec![
            ("file".into(), EntryData::File(1)),
            ("folder".into(), EntryData::Directory),
        ],
        archive_list_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(100.0, 100.0),
        )),
        archive_row_rects: vec![("file".into(), rectangle)],
        ..Default::default()
    };
    assert!(app.archive_folder_at(Some(rectangle.center())).is_none());
    app.archive_row_rects = vec![("folder/nested/file".into(), rectangle)];
    assert_eq!(
        app.archive_folder_at(Some(rectangle.center()))
            .as_ref()
            .map(ArchivePath::as_str),
        Some("folder/nested")
    );
    app.archive_row_rects = vec![("folder".into(), rectangle)];
    assert_eq!(
        app.archive_folder_at(Some(rectangle.center()))
            .as_ref()
            .map(ArchivePath::as_str),
        Some("folder")
    );
    app.archive_view = ArchiveView::Structured;
    app.structured_rows_cache = vec![StructuredRow {
        path: "implicit".into(),
        data: EntryData::Directory,
        depth: 0,
        has_children: true,
        expanded: false,
        child_count: 1,
    }];
    app.archive_row_rects = vec![("implicit".into(), rectangle)];
    assert_eq!(
        app.archive_folder_at(Some(rectangle.center()))
            .as_ref()
            .map(ArchivePath::as_str),
        Some("implicit")
    );
    app.archive_list_rect = Some(egui::Rect::from_min_size(
        egui::pos2(200.0, 200.0),
        egui::vec2(10.0, 10.0),
    ));
    assert!(app.archive_folder_at(Some(rectangle.center())).is_none());
}

#[test]
fn dropping_files_and_folders_prefills_add_form_for_current_archive() {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("dropped.txt");
    let folder = directory.path().join("dropped-folder");
    std::fs::write(&file, b"dropped file").unwrap();
    std::fs::create_dir(&folder).unwrap();

    let mut app = ZargApp::default();
    app.create_default_archive();
    wait_for_worker(&mut app);
    assert!(app.can_add_to_archive());

    let context = egui::Context::default();
    context.set_embed_viewports(false);
    let viewport_id = egui::ViewportId::from_hash_of(format!(
        "operation-dialog:{}",
        OperationKind::AddToArchive.title()
    ));
    let input = egui::RawInput {
        dropped_files: vec![
            std::sync::Arc::new(TestDroppedFile(file.clone())),
            std::sync::Arc::new(TestDroppedFile(folder.clone())),
        ],
        ..Default::default()
    };
    let output = context.run_ui(input, |ui| {
        app.handle_dropped_files(ui.ctx());
        ui.ctx()
            .show_viewport_deferred(viewport_id, egui::ViewportBuilder::default(), |_, _| {});
    });
    let focused = output
        .viewport_output
        .get(&viewport_id)
        .is_some_and(|viewport| {
            viewport
                .commands
                .iter()
                .any(|command| matches!(command, egui::ViewportCommand::Focus))
        });
    output.drop_without_applying_deltas();
    assert!(focused);

    assert_eq!(app.operation.kind, Some(OperationKind::AddToArchive));
    assert_eq!(app.operation.archive, app.read_archive);
    assert_eq!(
        app.operation.input_paths,
        vec![file.clone(), folder.clone()]
    );

    let input = egui::RawInput {
        dropped_files: vec![std::sync::Arc::new(TestDroppedFile(file.clone()))],
        ..Default::default()
    };
    let output = context.run_ui(input, |ui| {
        app.handle_dropped_files(ui.ctx());
        ui.ctx()
            .show_viewport_deferred(viewport_id, egui::ViewportBuilder::default(), |_, _| {});
    });
    let focused = output
        .viewport_output
        .get(&viewport_id)
        .is_some_and(|viewport| {
            viewport
                .commands
                .iter()
                .any(|command| matches!(command, egui::ViewportCommand::Focus))
        });
    output.drop_without_applying_deltas();
    assert!(focused);
    app.add_dropped_paths(vec![folder, file]);
    assert_eq!(app.operation.input_paths.len(), 2);
    click_add_archive_action(&mut app);
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert!(app.entries.iter().any(|(path, _)| path == "dropped.txt"));
    assert!(app.entries.iter().any(|(path, _)| path == "dropped-folder"));
}

#[test]
fn dropping_paths_does_not_replace_an_open_operation() {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("dropped.txt");
    std::fs::write(&file, b"contents").unwrap();
    let mut app = ZargApp::default();
    app.create_default_archive();
    wait_for_worker(&mut app);

    app.show_operation(OperationKind::ExtractArchive);
    app.operation.destination = "keep this destination".to_owned();
    let context = egui::Context::default();
    context.set_embed_viewports(false);
    let viewport_id = egui::ViewportId::from_hash_of(format!(
        "operation-dialog:{}",
        OperationKind::AddToArchive.title()
    ));
    let input = egui::RawInput {
        dropped_files: vec![std::sync::Arc::new(TestDroppedFile(file))],
        ..Default::default()
    };
    let output = context.run_ui(input, |ui| {
        app.handle_dropped_files(ui.ctx());
        ui.ctx()
            .show_viewport_deferred(viewport_id, egui::ViewportBuilder::default(), |_, _| {});
    });
    let focused = output
        .viewport_output
        .get(&viewport_id)
        .is_some_and(|viewport| {
            viewport
                .commands
                .iter()
                .any(|command| matches!(command, egui::ViewportCommand::Focus))
        });
    output.drop_without_applying_deltas();
    assert!(!focused);

    assert_eq!(app.operation.kind, Some(OperationKind::ExtractArchive));
    assert_eq!(app.operation.destination, "keep this destination");
    assert!(app.status.contains("Close the current operation"));
}

#[test]
fn dropping_paths_reports_why_they_cannot_be_added() {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("dropped.txt");
    std::fs::write(&file, b"contents").unwrap();
    let mut app = ZargApp::default();

    app.add_dropped_paths(vec![file.clone()]);
    assert!(app.status.contains("Open an archive"));
    app.create_default_archive();
    wait_for_worker(&mut app);

    app.add_dropped_paths(vec![directory.path().join("missing")]);
    assert!(app.status.contains("does not exist"));
    assert!(app.operation.kind.is_none());

    app.imported_archive_dir = Some(tempfile::tempdir().unwrap());
    app.add_dropped_paths(vec![file]);
    assert!(app.status.contains("cannot be modified"));
    assert!(app.operation.kind.is_none());
}

fn click_add_archive_action(app: &mut ZargApp) {
    let context = egui::Context::default();
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(500.0, 360.0));
    let mut button_rect = egui::Rect::NOTHING;
    for frame in 0..3 {
        let events = if frame == 0 {
            Vec::new()
        } else {
            vec![
                egui::Event::PointerMoved(button_rect.center()),
                egui::Event::PointerButton {
                    pos: button_rect.center(),
                    button: egui::PointerButton::Primary,
                    pressed: frame == 1,
                    modifiers: egui::Modifiers::NONE,
                },
            ]
        };
        let input = egui::RawInput {
            screen_rect: Some(rect),
            events,
            ..Default::default()
        };
        context
            .run_ui(input, |ui| {
                egui::Panel::bottom("operation-actions")
                    .default_size(ui.spacing().interact_size.y.max(16.0) + 24.0)
                    .frame(egui::Frame::new().inner_margin(3))
                    .show_separator_line(false)
                    .show(ui, |ui| {
                        let response = app
                            .render_operation_actions(ui, OperationKind::AddToArchive)
                            .unwrap();
                        assert!(rect.contains_rect(response.rect));
                        assert!(response.enabled());
                        button_rect = response.rect;
                    });
            })
            .drop_without_applying_deltas();
    }
}

#[test]
fn quitting_with_unsaved_changes_prompts_before_exiting() {
    let mut app = ZargApp {
        archive: "current.zar".to_owned(),
        read_archive: "current.zar".to_owned(),
        has_unsaved_changes: true,
        latest_archive_empty: Some(false),
        ..Default::default()
    };

    app.request_quit(&egui::Context::default());

    assert!(app.has_unsaved_changes);
    assert!(!app.exit_requested);
    assert!(matches!(
        app.pending_archive_switch,
        Some(ArchiveSwitchAction::Quit)
    ));
}

#[test]
fn quitting_without_unsaved_changes_requests_exit() {
    let mut app = ZargApp::default();

    app.request_quit(&egui::Context::default());

    assert!(app.exit_requested);
}

#[test]
fn archive_switch_is_deferred_when_changes_are_unsaved() {
    let mut app = ZargApp {
        archive: "current.zar".to_owned(),
        has_unsaved_changes: true,
        ..Default::default()
    };
    let target = PathBuf::from("next.zar");

    app.open_archive(target.clone(), None);

    assert_eq!(app.archive, "current.zar");
    assert!(app.has_unsaved_changes);
    assert!(matches!(
        app.pending_archive_switch,
        Some(ArchiveSwitchAction::OpenPath(path, None)) if path == target
    ));
}

#[test]
fn new_archive_skips_confirmation_only_for_empty_first_commit() {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("input.txt");
    std::fs::write(&file, b"contents").unwrap();

    let mut empty = ZargApp::default();
    empty.create_default_archive();
    wait_for_worker(&mut empty);
    empty.show_operation(OperationKind::NewArchive);
    wait_for_worker(&mut empty);
    assert!(empty.pending_archive_switch.is_none());
    assert_eq!(empty.operation.kind, Some(OperationKind::NewArchive));
    assert!(empty.has_current_archive());
    empty.close_operation();

    operations::update_custom_metadata(
        &empty.read_archive,
        &[(
            "note".to_owned(),
            zarlib::MetadataType::String("value".to_owned()),
        )],
        &[],
    )
    .unwrap();
    let mut add = empty.new_operation_form(OperationKind::AddToArchive, &empty.read_archive);
    add.input_paths.push(file.clone());
    empty.start_operation(add);
    wait_for_worker(&mut empty);
    assert!(empty.entries.iter().any(|(path, _)| path == "input.txt"));
    empty.show_operation(OperationKind::NewArchive);
    wait_for_worker(&mut empty);
    assert!(empty.pending_archive_switch.is_none());
    assert_eq!(empty.operation.kind, Some(OperationKind::NewArchive));

    let mut nonempty = ZargApp::default();
    let mut form = nonempty.new_operation_form(OperationKind::NewArchive, "");
    form.input_paths.push(file.clone());
    nonempty.start_operation(form);
    wait_for_worker(&mut nonempty);
    nonempty.show_operation(OperationKind::NewArchive);
    wait_for_worker(&mut nonempty);
    assert!(matches!(
        nonempty.pending_archive_switch,
        Some(ArchiveSwitchAction::New)
    ));
    assert!(nonempty.operation.kind.is_none());
    assert!(nonempty.has_current_archive());

    // An empty latest state no longer requires confirmation.
    nonempty.pending_archive_switch = None;
    nonempty.start_operation({
        let mut form =
            nonempty.new_operation_form(OperationKind::RemoveEntries, &nonempty.read_archive);
        form.remove_text = "input.txt".to_owned();
        form
    });
    wait_for_worker(&mut nonempty);
    assert!(nonempty.entries.is_empty());
    nonempty.show_operation(OperationKind::NewArchive);
    wait_for_worker(&mut nonempty);
    assert!(nonempty.pending_archive_switch.is_none());
    assert_eq!(nonempty.operation.kind, Some(OperationKind::NewArchive));
}

#[test]
fn empty_archives_disable_saving_and_open_without_confirmation() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("input.txt");
    let destination = directory.path().join("empty.zar");
    let existing = directory.path().join("existing.zar");
    std::fs::write(&input, b"contents").unwrap();
    operations::create_archive(existing.to_str().unwrap(), std::slice::from_ref(&input)).unwrap();

    let mut app = ZargApp::default();
    app.create_default_archive();
    wait_for_worker(&mut app);
    assert_eq!(app.latest_archive_empty, Some(true));
    assert!(!app.can_save_archive_as());
    assert!(!app.save_archive());
    assert!(!app.save_archive_as());
    assert!(!app.save_archive_to(destination.to_string_lossy().into_owned()));
    assert!(!destination.exists());
    app.open_archive(existing, None);
    assert!(app.pending_archive_switch.is_none());
    wait_for_worker(&mut app);
    assert_eq!(app.latest_archive_empty, Some(false));
    assert!(app.can_save_archive_as());
    assert!(app.entries.iter().any(|(path, _)| path == "input.txt"));
}

#[test]
fn export_requires_an_open_idle_zar_archive() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("input.txt");
    let archive = directory.path().join("archive.zar");
    std::fs::write(&input, b"contents").unwrap();
    operations::create_archive(archive.to_str().unwrap(), std::slice::from_ref(&input)).unwrap();

    let archive = archive.to_string_lossy().into_owned();
    let mut app = ZargApp {
        archive: archive.clone(),
        read_archive: archive,
        ..Default::default()
    };
    assert!(app.can_export_archive());

    app.busy = true;
    assert!(!app.can_export_archive());
    app.busy = false;
    app.imported_archive_dir = Some(tempfile::tempdir().unwrap());
    assert!(!app.can_export_archive());
}

#[test]
fn export_includes_staged_changes_after_cached_add() {
    let directory = tempfile::tempdir().unwrap();
    let original = directory.path().join("original.txt");
    let added = directory.path().join("added.txt");
    let archive = directory.path().join("archive.zar");
    let output = directory.path().join("export.tar.gz");
    let imported = directory.path().join("imported.zar");
    let extracted = directory.path().join("extracted.txt");
    std::fs::write(&original, b"original").unwrap();
    std::fs::write(&added, b"staged").unwrap();
    operations::create_archive(archive.to_str().unwrap(), &[original]).unwrap();

    let mut app = ZargApp::default();
    app.open_archive(archive, None);
    wait_for_worker(&mut app);
    app.selected_commit = app.commit_ids.last().unwrap().clone();
    app.show_operation(OperationKind::AddToArchive);
    app.operation.input_paths.push(added);
    let form = std::mem::take(&mut app.operation);
    app.start_cached_add(form);
    wait_for_worker(&mut app);
    assert!(app.has_unsaved_changes);
    assert_eq!(app.commit_ids.last(), Some(&app.selected_commit));

    app.start_export(
        output.clone(),
        6,
        operations::ExportCompressionMethod::Gzip,
        None,
        zeroize::Zeroizing::new(String::new()),
        (CollisionPolicy::Error, ExistingPolicy::Overwrite),
    );
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);

    operations::create_archive(imported.to_str().unwrap(), &[output]).unwrap();
    operations::extract_single_file(
        imported.to_str().unwrap(),
        "added.txt",
        &extracted,
        &PasswordSet::default(),
    )
    .unwrap();
    assert_eq!(std::fs::read(extracted).unwrap(), b"staged");
}

#[test]
fn export_worker_honors_existing_file_policy() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("input.txt");
    let archive = directory.path().join("archive.zar");
    let output = directory.path().join("export.zip");
    std::fs::write(&input, b"new contents").unwrap();
    operations::create_archive(archive.to_str().unwrap(), &[input]).unwrap();
    std::fs::write(&output, b"keep me").unwrap();

    let mut app = ZargApp::default();
    app.open_archive(archive, None);
    wait_for_worker(&mut app);
    app.selected_commit = app.commit_ids.last().unwrap().clone();
    app.start_export(
        output.clone(),
        6,
        operations::ExportCompressionMethod::Deflate,
        None,
        zeroize::Zeroizing::new(String::new()),
        (CollisionPolicy::Error, ExistingPolicy::Skip),
    );
    wait_for_worker(&mut app);
    assert!(app.status.contains("Export skipped"), "{}", app.status);
    assert_eq!(std::fs::read(&output).unwrap(), b"keep me");

    app.start_export(
        output.clone(),
        6,
        operations::ExportCompressionMethod::Deflate,
        None,
        zeroize::Zeroizing::new(String::new()),
        (CollisionPolicy::Error, ExistingPolicy::Overwrite),
    );
    wait_for_worker(&mut app);
    assert!(app.status.contains("Exported archive"), "{}", app.status);
    let imported = directory.path().join("imported.zar");
    operations::create_archive(imported.to_str().unwrap(), &[output]).unwrap();
    let files =
        operations::extract_archive_to_memory(imported.to_str().unwrap(), None, None, None, 0)
            .unwrap();
    assert!(files.values().any(|contents| contents == b"new contents"));
}

#[test]
fn archive_emptiness_tracks_latest_revision_not_displayed_history() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("input.txt");
    std::fs::write(&input, b"contents").unwrap();
    let mut app = ZargApp::default();
    let mut create = app.new_operation_form(OperationKind::NewArchive, "");
    create.input_paths.push(input.clone());
    app.start_operation(create);
    wait_for_worker(&mut app);
    let mut remove = app.new_operation_form(OperationKind::RemoveEntries, &app.read_archive);
    remove.remove_text = "input.txt".into();
    app.start_operation(remove);
    wait_for_worker(&mut app);
    let empty_commit = app.selected_commit.clone();
    assert_eq!(app.latest_archive_empty, Some(true));
    let mut add = app.new_operation_form(OperationKind::AddToArchive, &app.read_archive);
    add.input_paths.push(input);
    app.start_operation(add);
    wait_for_worker(&mut app);
    assert_eq!(app.latest_archive_empty, Some(false));
    assert!(app.can_save_archive_as());
    app.select_commit(empty_commit.clone());
    wait_for_worker(&mut app);
    assert!(
        app.entries.is_empty(),
        "empty_commit={empty_commit:?}, ids={:?}, selected={:?}, report={:?}, entries={:?}",
        app.commit_ids,
        app.selected_commit,
        app.report,
        app.entries.iter().map(|(path, _)| path).collect::<Vec<_>>()
    );
    assert_eq!(app.latest_archive_empty, Some(false));
    assert!(app.can_save_archive_as());
    app.open_archive(directory.path().join("another.zar"), None);
    assert!(matches!(
        app.pending_archive_switch,
        Some(ArchiveSwitchAction::OpenPath(_, None))
    ));

    app.pending_archive_switch = None;
    let latest = app.commit_ids.last().unwrap().clone();
    app.select_commit(latest);
    wait_for_worker(&mut app);
    let mut remove = app.new_operation_form(OperationKind::RemoveEntries, &app.read_archive);
    remove.remove_text = "input.txt".into();
    app.start_operation(remove);
    wait_for_worker(&mut app);
    assert_eq!(app.latest_archive_empty, Some(true));
    assert!(!app.can_save_archive_as());
    app.select_commit(app.commit_ids[0].clone());
    wait_for_worker(&mut app);
    assert!(!app.entries.is_empty());
    assert_eq!(app.latest_archive_empty, Some(true));
    assert!(!app.can_save_archive_as());
}

#[test]
fn new_archive_reports_first_commit_check_errors() {
    let mut app = ZargApp {
        has_unsaved_changes: true,
        read_archive: "/nonexistent/zarg-archive.zar".to_owned(),
        ..Default::default()
    };
    app.show_operation(OperationKind::NewArchive);
    wait_for_worker(&mut app);
    assert!(app.operation.kind.is_none());
    assert!(app.pending_archive_switch.is_none());
    assert!(app.has_unsaved_changes);
    assert!(
        app.report
            .as_deref()
            .unwrap()
            .contains("Cannot check the first archive commit")
    );
}

fn wait_for_worker(app: &mut ZargApp) {
    let context = egui::Context::default();
    for _ in 0..12_000 {
        app.poll_worker(&context);
        if !app.busy {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!(
        "archive worker did not finish in time: progress={}, confirmation={:?}",
        app.progress_message, app.confirmation
    );
}

fn wait_for_open_password_dialog(app: &mut ZargApp) {
    let context = egui::Context::default();
    for _ in 0..12_000 {
        app.poll_worker(&context);
        if app.open_password_dialog.is_some() {
            return;
        }
        assert!(app.busy, "archive worker stopped: {:?}", app.report);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("archive password dialog did not appear");
}

#[test]
fn opening_archive_shows_available_commit_names() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("named.zar");
    let input = directory.path().join("input.txt");
    std::fs::write(&input, b"contents").unwrap();
    operations::create_archive_with_commit_details(
        archive.to_str().unwrap(),
        &[input],
        false,
        EncodingOptions::default(),
        Some((b"secret", ContentAead::Aes256Gcm, EncryptionScope::Data)),
        None,
        CreateFilterOptions {
            input: CreateInputOptions::default(),
            filters: &FilterSet::default(),
        },
        operations::CommitDetails {
            name: Some("named_commit"),
            description: None,
        },
    )
    .unwrap();
    let mut app = ZargApp::default();
    app.open_archive_now(archive, None);
    wait_for_open_password_dialog(&mut app);
    let dialog = app.open_password_dialog.as_ref().unwrap();
    assert!(dialog.rows[0].encrypted);
    assert_eq!(dialog.rows[0].name.as_deref(), Some("named_commit"));
    dialog.answers.send(None).unwrap();
    wait_for_worker(&mut app);
}

#[test]
fn opening_encrypted_archive_accepts_per_commit_passwords_and_cancel() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("multiple.zar");
    let plain = directory.path().join("plain.txt");
    let first = directory.path().join("first.txt");
    let second = directory.path().join("second.txt");
    for path in [&plain, &first, &second] {
        std::fs::write(path, path.file_name().unwrap().as_encoded_bytes()).unwrap();
    }
    let path = archive.to_str().unwrap();
    operations::create_archive(path, &[plain]).unwrap();
    for (input, password, existing) in [
        (first, b"first password".as_slice(), None),
        (
            second,
            b"second password".as_slice(),
            Some(b"first password".to_vec()),
        ),
    ] {
        operations::add_archive_with_commit_details(
            path,
            &[input],
            EncodingOptions::default(),
            None,
            AddInputOptions::default(),
            &FilterSet::default(),
            Some((
                password,
                ContentAead::Aes256Gcm,
                EncryptionScope::HeaderAndData,
            )),
            &PasswordSet::new(existing),
            operations::CommitDetails {
                name: Some(if password == b"first password" {
                    "first"
                } else {
                    "second"
                }),
                description: None,
            },
        )
        .unwrap();
    }

    let mut app = ZargApp::default();
    app.archive = "previous.zar".to_owned();
    app.read_archive = app.archive.clone();
    app.open_archive_now(archive.clone(), None);
    wait_for_open_password_dialog(&mut app);
    let dialog = app.open_password_dialog.as_ref().unwrap();
    assert_eq!(dialog.rows.len(), 3);
    assert!(!dialog.rows[0].encrypted);
    assert!(dialog.rows[1].encrypted && dialog.rows[2].encrypted);
    assert_eq!(dialog.rows[0].name, None);
    assert_eq!(dialog.rows[1].name.as_deref(), Some("first"));
    assert_eq!(dialog.rows[2].name.as_deref(), Some("second"));
    dialog.answers.send(None).unwrap();
    wait_for_worker(&mut app);
    assert_eq!(app.archive, "previous.zar");
    assert!(app.open_password_dialog.is_none());

    app.open_archive_now(archive.clone(), None);
    wait_for_open_password_dialog(&mut app);
    let dialog = app.open_password_dialog.as_mut().unwrap();
    dialog.rows[1].password = "wrong password".to_owned();
    dialog.answers.send(Some(dialog.passwords())).unwrap();
    dialog.busy = true;
    let context = egui::Context::default();
    for _ in 0..12_000 {
        app.poll_worker(&context);
        if app
            .open_password_dialog
            .as_ref()
            .is_some_and(|dialog| dialog.error.is_some())
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        app.open_password_dialog.as_ref().unwrap().error.as_deref(),
        Some(WRONG_PASSWORD_MESSAGE)
    );
    assert_eq!(app.archive, "previous.zar");
    let dialog = app.open_password_dialog.as_mut().unwrap();
    dialog.rows[1].password = "first password".to_owned();
    dialog.rows[2].password = "second password".to_owned();
    dialog.answers.send(Some(dialog.passwords())).unwrap();
    dialog.busy = true;
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert_eq!(app.archive_passwords.len(), 2);
    app.show_archive_info();
    let context = egui::Context::default();
    for _ in 0..12_000 {
        app.poll_archive_info(&context);
        if app.info_loading.is_none() {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let view = app.info_view.as_ref().expect("archive info loaded");
    assert_eq!(app.info_passwords.len(), 2);
    assert!(view.commits[1].commit.details.is_some());
    assert!(view.commits[2].commit.details.is_some());
    app.clear_archive_info();
    for name in ["plain.txt", "first.txt", "second.txt"] {
        assert!(app.entries.iter().any(|(path, _)| path == name), "{name}");
    }
    let first_commit = app.commit_ids[1].clone();
    app.select_commit(first_commit);
    wait_for_worker(&mut app);
    assert!(app.entries.iter().any(|(path, _)| path == "first.txt"));
    assert!(!app.entries.iter().any(|(path, _)| path == "second.txt"));
    let last_commit = app.commit_ids[2].clone();
    app.select_commit(last_commit);
    wait_for_worker(&mut app);
    let output = directory.path().join("extracted");
    std::fs::create_dir(&output).unwrap();
    app.show_operation(OperationKind::ExtractArchive);
    app.operation.destination = output.to_string_lossy().into_owned();
    let form = std::mem::take(&mut app.operation);
    app.start_operation(form);
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert!(app.entries.iter().any(|(path, _)| path == "second.txt"));
    assert_eq!(
        std::fs::read(output.join("first.txt")).unwrap(),
        b"first.txt"
    );
    assert_eq!(
        std::fs::read(output.join("second.txt")).unwrap(),
        b"second.txt"
    );
    app.select_first_commit(app.commit_ids[2].clone());
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert_eq!(app.entries.len(), 1);
    assert_eq!(app.entries[0].0, "second.txt");
    let range_output = directory.path().join("encrypted-range");
    app.show_operation(OperationKind::ExtractArchive);
    app.operation.destination = range_output.to_string_lossy().into_owned();
    let form = std::mem::take(&mut app.operation);
    app.start_operation(form);
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert!(!range_output.join("first.txt").exists());
    assert_eq!(
        std::fs::read(range_output.join("second.txt")).unwrap(),
        b"second.txt"
    );
    app.select_commit_pattern("second".into());
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert_eq!(app.entries.len(), 1);
    assert_eq!(app.entries[0].0, "second.txt");
    let output = directory.path().join("encrypted-pattern");
    app.show_operation(OperationKind::ExtractArchive);
    app.operation.destination = output.to_string_lossy().into_owned();
    let form = std::mem::take(&mut app.operation);
    app.start_operation(form);
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert_eq!(
        std::fs::read(output.join("second.txt")).unwrap(),
        b"second.txt"
    );
    app.open_archive_now(archive, None);
    wait_for_open_password_dialog(&mut app);
    let dialog = app.open_password_dialog.as_mut().unwrap();
    assert_eq!(dialog.rows[1].password, "first password");
    assert_eq!(dialog.rows[2].password, "second password");
    for row in &mut dialog.rows {
        row.password.clear();
    }
    dialog.answers.send(Some(dialog.passwords())).unwrap();
    dialog.busy = true;
    wait_for_worker(&mut app);
    assert!(app.archive_passwords.is_empty());
    assert!(app.entries.iter().any(|(path, _)| path == "plain.txt"));
    assert!(!app.entries.iter().any(|(path, _)| path == "first.txt"));
    assert!(!app.entries.iter().any(|(path, _)| path == "second.txt"));
    app.show_operation(OperationKind::ListArchive);
    app.operation.to = app.commit_ids[1].clone();
    app.operation.password_is_set = true;
    app.operation.password = "first password".to_owned();
    let form = std::mem::take(&mut app.operation);
    app.start_operation(form);
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert_eq!(app.archive_passwords.len(), 1);
    app.show_archive_info();
    for _ in 0..12_000 {
        app.poll_archive_info(&context);
        if app.info_loading.is_none() {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let view = app.info_view.as_ref().expect("archive info loaded");
    assert!(view.commits[1].commit.details.is_some());
    assert!(view.commits[2].commit.details.is_none());
}

#[test]
fn compress_context_opens_add_dialog_after_creating_archive() {
    let directory = tempfile::tempdir().unwrap();
    let first = directory.path().join("first file.txt");
    let second = directory.path().join("folder");
    std::fs::write(&first, b"first").unwrap();
    std::fs::create_dir(&second).unwrap();

    let mut app = ZargApp::from_context_action(
        ContextAction::CompressToZar,
        vec![first.clone(), second.clone()],
        &crate::settings::Settings::default(),
    )
    .unwrap();
    wait_for_worker(&mut app);

    assert!(app.report.is_none(), "{:?}", app.report);
    assert!(!app.read_archive.is_empty());
    assert_eq!(app.operation.kind, Some(OperationKind::AddToArchive));
    assert_eq!(app.operation.input_paths, [first, second]);

    click_add_archive_action(&mut app);
    wait_for_worker(&mut app);
    assert!(app.report.is_none(), "{:?}", app.report);
    assert!(app.entries.iter().any(|(path, _)| path == "first file.txt"));
    assert!(app.entries.iter().any(|(path, _)| path == "folder"));
}

#[test]
fn compress_context_rejects_missing_selection() {
    let settings = crate::settings::Settings::default();
    assert!(ZargApp::from_context_action(ContextAction::CompressToZar, vec![], &settings).is_err());
    let directory = tempfile::tempdir().unwrap();
    assert!(
        ZargApp::from_context_action(
            ContextAction::CompressToZar,
            vec![directory.path().join("missing")],
            &settings,
        )
        .is_err()
    );
}

#[test]
fn create_context_action_prefills_archive_path_from_first_selection() {
    let directory = std::env::temp_dir().join(format!(
        "zarg-create-context-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&directory).unwrap();
    let first = directory.join("first file.txt");
    let second = directory.join("second.txt");
    std::fs::write(&first, b"first").unwrap();
    std::fs::write(&second, b"second").unwrap();

    let app = ZargApp::from_context_action(
        ContextAction::Create,
        vec![first.clone(), second.clone()],
        &crate::settings::Settings {
            archive_defaults: crate::settings::ArchiveDefaults {
                dates: true,
                include_files: "*.txt".into(),
                ..Default::default()
            },
            ..Default::default()
        },
    )
    .unwrap();
    assert!(app.operation.dates);
    assert_eq!(app.operation.include_files, "*.txt");

    assert_eq!(
        app.operation.archive,
        directory
            .join("first file.zar")
            .to_string_lossy()
            .into_owned()
    );
    assert_eq!(app.operation.input_paths, [first, second]);

    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn password_requirements_report_missing_rules() {
    assert_eq!(
        password_requirements("short"),
        vec![
            "at least 12 characters",
            "at least one uppercase letter",
            "at least one digit",
            "at least one symbol",
        ]
    );
    assert!(password_requirements("Correct-Horse9").is_empty());
}

#[test]
fn block_sizes_match_cli_limits() {
    assert_eq!(parse_block_size("64K").unwrap(), 64 * 1024);
    assert_eq!(parse_block_size("1M").unwrap(), 1024 * 1024);
    assert_eq!(parse_block_size("auto").unwrap(), 0);
    assert!(parse_block_size("63K").is_err());
    assert!(parse_block_size("33M").is_err());
}

#[test]
fn archive_list_cells_preserve_column_widths() {
    let mut row_width = 0.0;
    egui::__run_test_ui(|ui| {
        ui.horizontal(|ui| {
            left_aligned_cell(ui, 110.0, 20.0, egui::Label::new("1.2 KiB"));
            left_aligned_cell(ui, 110.0, 20.0, egui::Label::new("4.8 KiB"));
            row_width = ui.min_rect().width();
        });
    });
    assert!(row_width >= 220.0, "row width collapsed to {row_width}");
}

#[test]
fn repeated_filter_text_lines_are_parsed() {
    assert_eq!(lines(" *.rs \n\n*.toml"), ["*.rs", "*.toml"]);
}

#[test]
fn archive_list_filter_returns_matching_entry_indexes() {
    let entries = vec![
        ("docs/README.md".to_owned(), EntryData::File(12)),
        ("src/main.rs".to_owned(), EntryData::File(20)),
        ("docs/guide.md".to_owned(), EntryData::File(30)),
    ];
    assert_eq!(
        filtered_entry_indices(&entries, &EntryFilter::new("", false, false).unwrap()),
        [0, 1, 2]
    );
    assert_eq!(
        filtered_entry_indices(&entries, &EntryFilter::new("DOCS/", false, false).unwrap()),
        [0, 2]
    );
}

#[test]
fn file_size_columns_show_compressed_uncompressed_and_ratio_in_order() {
    let details = ArchiveEntryDetails {
        compressed_size: Some(200),
        compression_ratio: Some(0.2),
        ..Default::default()
    };
    assert_eq!(
        file_size_columns(1000, Some(&details)),
        (display_size(200), display_size(1000), "20.0%".to_owned())
    );
    assert_eq!(
        file_size_columns(1000, None),
        ("—".to_owned(), display_size(1000), "—".to_owned())
    );
    let empty = ArchiveEntryDetails {
        compressed_size: Some(0),
        ..Default::default()
    };
    assert_eq!(
        file_size_columns(0, Some(&empty)),
        (display_size(0), display_size(0), "—".to_owned())
    );
    let tiny = ArchiveEntryDetails {
        compressed_size: Some(0),
        compression_ratio: Some(0.1),
        ..Default::default()
    };
    assert_eq!(file_size_columns(1, Some(&tiny)).2, "10.0%");
}

#[test]
fn idle_archive_summary_uses_weighted_file_sizes_and_total_commit_count() {
    let entries = vec![
        ("dir".to_owned(), EntryData::Directory),
        ("dir/a".to_owned(), EntryData::File(1000)),
        ("dir/b".to_owned(), EntryData::File(3000)),
        ("empty".to_owned(), EntryData::File(0)),
    ];
    let details = std::collections::BTreeMap::from([
        (
            "dir/a".to_owned(),
            ArchiveEntryDetails {
                compressed_size: Some(200),
                compression_ratio: Some(0.2),
                ..Default::default()
            },
        ),
        (
            "dir/b".to_owned(),
            ArchiveEntryDetails {
                compressed_size: Some(1500),
                compression_ratio: Some(0.5),
                ..Default::default()
            },
        ),
    ]);
    let summary = EntrySummary::from_entries(&entries, &details);
    assert_eq!(
        summary.display(entries.len(), 3),
        "4 entries | Compressed: 1.66 KiB | Uncompressed: 3.91 KiB | Ratio: 42.5% | 3 commits"
    );
    assert_eq!(
        EntrySummary::from_entries(&[], &details).display(0, 1),
        "0 entries | Compressed: 0 B | Uncompressed: 0 B | Ratio: — | 1 commit"
    );
    let missing = EntrySummary::from_entries(&entries, &Default::default());
    assert_eq!(
        missing.display(entries.len(), 1),
        "4 entries | Compressed: — | Uncompressed: 3.91 KiB | Ratio: — | 1 commit"
    );
    let tiny = vec![("tiny".to_owned(), EntryData::File(1))];
    let tiny_details = std::collections::BTreeMap::from([(
        "tiny".to_owned(),
        ArchiveEntryDetails {
            compressed_size: Some(0),
            compression_ratio: Some(0.1),
            ..Default::default()
        },
    )]);
    assert_eq!(
        EntrySummary::from_entries(&tiny, &tiny_details).ratio,
        Some(0.1)
    );
    let overflow = vec![
        ("a".to_owned(), EntryData::File(u64::MAX)),
        ("b".to_owned(), EntryData::File(1)),
    ];
    assert!(
        EntrySummary::from_entries(&overflow, &Default::default())
            .uncompressed
            .is_none()
    );
}

#[test]
fn archive_entries_sort_by_requested_criterion() {
    let entries = vec![
        ("b.txt".to_owned(), EntryData::File(10)),
        ("a.rs".to_owned(), EntryData::File(100)),
        ("dir".to_owned(), EntryData::Directory),
        ("c.txt".to_owned(), EntryData::File(20)),
    ];
    let details = std::collections::BTreeMap::from([
        (
            "b.txt".to_owned(),
            ArchiveEntryDetails {
                modified_unix_millis: Some(100),
                created_unix_millis: Some(300),
                accessed_unix_millis: Some(200),
                ..ArchiveEntryDetails::default()
            },
        ),
        (
            "a.rs".to_owned(),
            ArchiveEntryDetails {
                modified_unix_millis: Some(300),
                created_unix_millis: Some(100),
                accessed_unix_millis: Some(300),
                ..ArchiveEntryDetails::default()
            },
        ),
        (
            "dir".to_owned(),
            ArchiveEntryDetails {
                modified_unix_millis: Some(200),
                created_unix_millis: Some(200),
                accessed_unix_millis: Some(100),
                ..ArchiveEntryDetails::default()
            },
        ),
    ]);
    let mut indices = (0..entries.len()).collect::<Vec<_>>();

    sort_entry_indices(&mut indices, &entries, &details, SortBy::Name);
    assert_eq!(indices, [1, 0, 3, 2]);
    sort_entry_indices(&mut indices, &entries, &details, SortBy::MTime);
    assert_eq!(indices, [1, 2, 0, 3]);
    sort_entry_indices(&mut indices, &entries, &details, SortBy::CTime);
    assert_eq!(indices, [0, 2, 1, 3]);
    sort_entry_indices(&mut indices, &entries, &details, SortBy::ATime);
    assert_eq!(indices, [1, 0, 2, 3]);
    sort_entry_indices(&mut indices, &entries, &details, SortBy::UncompressedSize);
    assert_eq!(indices, [1, 3, 0, 2]);
    sort_entry_indices(&mut indices, &entries, &details, SortBy::Type);
    assert_eq!(indices, [2, 1, 0, 3]);

    let sizes = std::collections::BTreeMap::from([
        (
            "b.txt".to_owned(),
            ArchiveEntryDetails {
                compressed_size: Some(5),
                compression_ratio: Some(0.5),
                ..ArchiveEntryDetails::default()
            },
        ),
        (
            "a.rs".to_owned(),
            ArchiveEntryDetails {
                compressed_size: Some(20),
                compression_ratio: Some(0.2),
                ..ArchiveEntryDetails::default()
            },
        ),
        (
            "c.txt".to_owned(),
            ArchiveEntryDetails {
                compressed_size: Some(18),
                compression_ratio: Some(0.9),
                ..ArchiveEntryDetails::default()
            },
        ),
    ]);
    sort_entry_indices(&mut indices, &entries, &sizes, SortBy::CompressedSize);
    assert_eq!(indices, [1, 3, 0, 2]);
    // Ratios: a.rs 20%, b.txt 50%, c.txt 90%; the folder has none.
    sort_entry_indices(&mut indices, &entries, &sizes, SortBy::Ratio);
    assert_eq!(indices, [1, 0, 3, 2]);
}

#[test]
fn time_columns_and_menu_options_follow_available_metadata() {
    for mask in 0..8 {
        let details = BTreeMap::from([(
            "entry".to_owned(),
            ArchiveEntryDetails {
                modified_unix_millis: (mask & 1 != 0).then_some(0),
                created_unix_millis: (mask & 2 != 0).then_some(-1),
                accessed_unix_millis: (mask & 4 != 0).then_some(1),
                ..Default::default()
            },
        )]);
        let times = EntryTimes::from_details(&details);
        let columns = times.columns().collect::<Vec<_>>();
        let expected = TIME_COLUMNS
            .into_iter()
            .enumerate()
            .filter_map(|(index, column)| (mask & (1 << index) != 0).then_some(column))
            .collect::<Vec<_>>();
        assert_eq!(columns, expected);
    }
}

#[test]
fn details_time_columns_and_values_follow_type() {
    let details = ArchiveEntryDetails {
        compressed_size: Some(50),
        compression_ratio: Some(0.5),
        owner: Some(42),
        owner_name: Some("alice".to_owned()),
        group: Some(7),
        group_name: Some("staff".to_owned()),
        permissions: Some(0o644),
        metadata_platform: Some("unix".to_owned()),
        modified_unix_millis: Some(0),
        created_unix_millis: Some(86_400_000),
        accessed_unix_millis: Some(172_800_000),
    };
    for mask in 0..8 {
        let times = EntryTimes {
            modified: mask & 1 != 0,
            created: mask & 2 != 0,
            accessed: mask & 4 != 0,
        };
        for has_owner in [false, true] {
            for has_permissions in [false, true] {
                let columns = details_columns(times, has_owner, has_permissions);
                let mut expected = vec![
                    ("Name", Some(SortBy::Name)),
                    ("Compressed", Some(SortBy::CompressedSize)),
                    ("Uncompressed", Some(SortBy::UncompressedSize)),
                    ("Ratio", Some(SortBy::Ratio)),
                ];
                let mut values = vec!["50 B".to_owned(), "100 B".to_owned(), "50.0%".to_owned()];
                if has_owner {
                    expected.push(("Owner", None));
                    values.push("alice:staff".to_owned());
                }
                if has_permissions {
                    expected.push(("Permissions", None));
                    values.push("0644".to_owned());
                }
                expected.push(("Type", Some(SortBy::Type)));
                values.push("File".to_owned());
                for (index, (label, _, sort)) in TIME_COLUMNS.into_iter().enumerate() {
                    if mask & (1 << index) != 0 {
                        expected.push((label, Some(sort)));
                        values.push(format_unix_millis(index as i64 * 86_400_000));
                    }
                }
                assert_eq!(
                    columns
                        .iter()
                        .map(|(label, _, sort)| (*label, *sort))
                        .collect::<Vec<_>>(),
                    expected
                );
                assert_eq!(
                    details_row_values(
                        &EntryData::File(100),
                        Some(&details),
                        times,
                        has_owner,
                        has_permissions
                    ),
                    values
                );
                let missing = details_row_values(
                    &EntryData::Directory,
                    None,
                    times,
                    has_owner,
                    has_permissions,
                );
                assert_eq!(missing.len() + 1, columns.len());
                assert_eq!(
                    missing[3 + usize::from(has_owner) + usize::from(has_permissions)],
                    "Folder"
                );
                assert!(
                    missing
                        .iter()
                        .skip(4 + usize::from(has_owner) + usize::from(has_permissions))
                        .all(|value| value == "—")
                );
            }
        }
    }
}

#[test]
fn structured_view_renders_only_available_time_columns_and_values() {
    for mask in 0..8 {
        let detail = ArchiveEntryDetails {
            modified_unix_millis: (mask & 1 != 0).then_some(0),
            created_unix_millis: (mask & 2 != 0).then_some(86_400_000),
            accessed_unix_millis: (mask & 4 != 0).then_some(172_800_000),
            ..Default::default()
        };
        let details = BTreeMap::from([("entry".to_owned(), detail)]);
        let mut app = ZargApp {
            entry_times: EntryTimes::from_details(&details),
            entries: vec![("entry".to_owned(), EntryData::Directory)],
            entry_details: details,
            structured_rows_dirty: true,
            ..Default::default()
        };
        app.rebuild_visible_entry_indices();
        let context = egui::Context::default();
        context
            .run_ui(egui::RawInput::default(), |ui| {
                app.render_structured_archive_list(ui)
            })
            .drop_without_applying_deltas();
        let output = context.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1800.0, 600.0),
                )),
                ..Default::default()
            },
            |ui| app.render_structured_archive_list(ui),
        );
        let mut texts = Vec::new();
        for shape in &output.shapes {
            collect_text(&shape.shape, &mut texts);
        }
        output.drop_without_applying_deltas();
        for (index, (label, _, _)) in TIME_COLUMNS.into_iter().enumerate() {
            assert_eq!(
                texts.iter().any(|text| text == label),
                mask & (1 << index) != 0,
                "mask {mask}, texts {texts:?}"
            );
            let value = format_unix_millis(index as i64 * 86_400_000);
            assert_eq!(
                texts.iter().any(|text| text == &value),
                mask & (1 << index) != 0,
                "mask {mask}, texts {texts:?}"
            );
        }
    }
}

#[test]
fn time_availability_tracks_archive_changes_and_preserves_saved_sort() {
    use zarlib::TocChange;

    let modified = ArchivePath::new("modified".to_owned()).unwrap();
    let created = ArchivePath::new("created".to_owned()).unwrap();
    let mut toc = Toc::default();
    toc.apply_commit(&[
        TocChange::PutDirectory {
            path: modified.clone(),
        },
        TocChange::PutDirectory {
            path: created.clone(),
        },
    ])
    .unwrap();
    let details = BTreeMap::from([
        (
            modified.clone(),
            ArchiveEntryDetails {
                modified_unix_millis: Some(1),
                ..Default::default()
            },
        ),
        (
            created.clone(),
            ArchiveEntryDetails {
                created_unix_millis: Some(2),
                ..Default::default()
            },
        ),
    ]);
    let mut app = ZargApp {
        sort_by: SortBy::CTime,
        sort_reversed: true,
        ..Default::default()
    };
    app.set_entries(toc.clone(), details);
    assert_eq!(
        app.entry_times,
        EntryTimes {
            modified: true,
            created: true,
            accessed: false
        }
    );
    assert_eq!(app.active_sort(), (SortBy::CTime, true));

    app.remove_entries(&["created".to_owned()]);
    assert_eq!(
        app.entry_times,
        EntryTimes {
            modified: true,
            created: false,
            accessed: false
        }
    );
    assert_eq!(app.active_sort(), (SortBy::Name, false));
    assert_eq!(app.sort_by, SortBy::CTime);
    app.set_entries(
        toc,
        BTreeMap::from([(
            created,
            ArchiveEntryDetails {
                created_unix_millis: Some(2),
                ..Default::default()
            },
        )]),
    );
    assert_eq!(app.active_sort(), (SortBy::CTime, true));
    app.set_entries(Toc::default(), BTreeMap::new());
    assert_eq!(app.entry_times, EntryTimes::default());
    assert_eq!(app.active_sort(), (SortBy::Name, false));
}

#[test]
fn time_sort_settings_round_trip_and_support_legacy_date() {
    for sort in [SortBy::MTime, SortBy::CTime, SortBy::ATime] {
        assert_eq!(SortBy::from_setting(sort.as_setting()), Some(sort));
    }
    assert_eq!(SortBy::from_setting("date"), Some(SortBy::MTime));
}

#[test]
fn time_sort_orders_flat_and_structured_views_and_reverses() {
    let entries = vec![
        ("a".to_owned(), EntryData::Directory),
        ("b".to_owned(), EntryData::Directory),
        ("c".to_owned(), EntryData::Directory),
        ("missing".to_owned(), EntryData::Directory),
    ];
    let details = BTreeMap::from([
        (
            "a".to_owned(),
            ArchiveEntryDetails {
                modified_unix_millis: Some(-1),
                created_unix_millis: Some(0),
                accessed_unix_millis: Some(3),
                ..Default::default()
            },
        ),
        (
            "b".to_owned(),
            ArchiveEntryDetails {
                modified_unix_millis: Some(0),
                created_unix_millis: Some(3),
                accessed_unix_millis: Some(-1),
                ..Default::default()
            },
        ),
        (
            "c".to_owned(),
            ArchiveEntryDetails {
                modified_unix_millis: Some(0),
                created_unix_millis: Some(-1),
                accessed_unix_millis: Some(0),
                ..Default::default()
            },
        ),
    ]);
    let mut app = ZargApp {
        entry_times: EntryTimes::from_details(&details),
        entries,
        entry_details: details,
        ..Default::default()
    };
    for (sort, expected) in [
        (SortBy::MTime, ["b", "c", "a", "missing"]),
        (SortBy::CTime, ["b", "a", "c", "missing"]),
        (SortBy::ATime, ["a", "c", "b", "missing"]),
    ] {
        app.apply_sort_choice(sort);
        let flat = app
            .visible_entry_indices
            .iter()
            .map(|&index| app.entries[index].0.as_str())
            .collect::<Vec<_>>();
        assert_eq!(flat, expected);
        let rows = structured_rows(
            &app.entries,
            &app.visible_entry_indices,
            &BTreeSet::new(),
            false,
            &app.entry_details,
            app.active_sort().0,
            app.active_sort().1,
        );
        assert_eq!(
            rows.iter().map(|row| row.path.as_str()).collect::<Vec<_>>(),
            expected
        );
        app.apply_sort_choice(sort);
        let flat = app
            .visible_entry_indices
            .iter()
            .map(|&index| app.entries[index].0.as_str())
            .collect::<Vec<_>>();
        assert_eq!(flat, expected.into_iter().rev().collect::<Vec<_>>());
        let rows = structured_rows(
            &app.entries,
            &app.visible_entry_indices,
            &BTreeSet::new(),
            false,
            &app.entry_details,
            app.active_sort().0,
            app.active_sort().1,
        );
        assert_eq!(
            rows.iter().map(|row| row.path.as_str()).collect::<Vec<_>>(),
            expected.into_iter().rev().collect::<Vec<_>>()
        );
    }
}

#[test]
fn modified_time_format_uses_utc_and_handles_pre_epoch_values() {
    assert_eq!(format_unix_millis(0), "1970-01-01 00:00 UTC");
    assert_eq!(format_unix_millis(-1), "1969-12-31 23:59 UTC");
}

#[test]
fn structured_rows_build_and_expand_directory_hierarchy() {
    let entries = vec![
        ("folder/a.txt".to_owned(), EntryData::File(12)),
        ("folder/sub/b.txt".to_owned(), EntryData::File(24)),
        ("loose.txt".to_owned(), EntryData::File(6)),
    ];
    let all = [0, 1, 2];
    let details = std::collections::BTreeMap::new();
    let collapsed = structured_rows(
        &entries,
        &all,
        &BTreeSet::new(),
        false,
        &details,
        SortBy::Name,
        false,
    );
    assert_eq!(
        collapsed
            .iter()
            .map(|row| row.path.as_str())
            .collect::<Vec<_>>(),
        ["folder", "loose.txt"]
    );
    let expanded = structured_rows(
        &entries,
        &all,
        &BTreeSet::from(["folder".to_owned()]),
        false,
        &details,
        SortBy::Name,
        false,
    );
    assert_eq!(
        expanded
            .iter()
            .map(|row| (row.path.as_str(), row.depth))
            .collect::<Vec<_>>(),
        [
            ("folder", 0),
            ("folder/a.txt", 1),
            ("folder/sub", 1),
            ("loose.txt", 0)
        ]
    );
}

#[test]
fn structured_filter_reveals_matching_entry_ancestors() {
    let entries = vec![
        ("folder/sub/match.txt".to_owned(), EntryData::File(12)),
        ("folder/other.txt".to_owned(), EntryData::File(24)),
    ];
    let rows = structured_rows(
        &entries,
        &[0],
        &BTreeSet::new(),
        true,
        &std::collections::BTreeMap::new(),
        SortBy::Name,
        false,
    );
    assert_eq!(
        rows.iter().map(|row| row.path.as_str()).collect::<Vec<_>>(),
        ["folder", "folder/sub", "folder/sub/match.txt"]
    );
}

#[test]
fn archive_shift_selection_preserves_other_items_and_shrinks() {
    let visible = ["a", "b", "c", "d", "e"].map(str::to_owned);
    let mut selected = BTreeSet::from(["a".to_owned(), "c".to_owned()]);
    let mut anchor = Some("c".to_owned());
    let mut current = anchor.clone();
    let mut base = None;
    let shift = egui::Modifiers {
        shift: true,
        ..Default::default()
    };
    select_archive_entry(
        &visible,
        &mut selected,
        &mut anchor,
        &mut current,
        &mut base,
        "e",
        shift,
    );
    assert_eq!(
        selected,
        BTreeSet::from(["a".into(), "c".into(), "d".into(), "e".into()])
    );
    select_archive_entry(
        &visible,
        &mut selected,
        &mut anchor,
        &mut current,
        &mut base,
        "d",
        shift,
    );
    assert_eq!(
        selected,
        BTreeSet::from(["a".into(), "c".into(), "d".into()])
    );
    assert_eq!(current.as_deref(), Some("d"));
}

#[test]
fn archive_keyboard_navigation_preserves_selection_with_control() {
    let context = egui::Context::default();
    let mut app = ZargApp {
        entries: ["a", "b", "c", "d"]
            .into_iter()
            .map(|path| (path.into(), EntryData::Directory))
            .collect(),
        visible_entry_indices: vec![0, 1, 2, 3],
        archive_view: ArchiveView::Details,
        archive_list_focused: true,
        selected: BTreeSet::from(["a".into()]),
        selection_anchor: Some("a".into()),
        selection_current: Some("a".into()),
        ..Default::default()
    };
    let key = |app: &mut ZargApp, key, modifiers| {
        let event = |pressed| egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        };
        let input = egui::RawInput {
            events: vec![
                egui::Event::ModifiersChanged(modifiers),
                event(true),
                event(false),
            ],
            ..Default::default()
        };
        context
            .run_ui(input, |ui| app.handle_archive_shortcuts(ui.ctx()))
            .drop_without_applying_deltas();
    };
    let control = egui::Modifiers {
        ctrl: true,
        command: true,
        ..Default::default()
    };
    let shift = egui::Modifiers {
        shift: true,
        ..Default::default()
    };
    key(&mut app, egui::Key::ArrowDown, control);
    assert_eq!(app.selection_current.as_deref(), Some("b"));
    assert_eq!(app.selected, BTreeSet::from(["a".into()]));
    key(&mut app, egui::Key::Space, control);
    assert_eq!(app.selected, BTreeSet::from(["a".into(), "b".into()]));
    key(&mut app, egui::Key::ArrowDown, shift);
    key(&mut app, egui::Key::ArrowDown, shift);
    key(&mut app, egui::Key::ArrowUp, shift);
    assert_eq!(
        app.selected,
        BTreeSet::from(["a".into(), "b".into(), "c".into()])
    );
    app.archive_list_focused = false;
    key(&mut app, egui::Key::A, control);
    assert_eq!(
        app.selected,
        BTreeSet::from(["a".into(), "b".into(), "c".into()])
    );
}

#[test]
fn archive_mouse_press_selects_before_drag_and_preserves_groups() {
    let context = egui::Context::default();
    let mut app = ZargApp {
        entries: ["a", "b", "c"]
            .into_iter()
            .map(|path| (path.into(), EntryData::Directory))
            .collect(),
        visible_entry_indices: vec![0, 1, 2],
        archive_view: ArchiveView::Compact,
        selected: BTreeSet::from(["a".into(), "b".into()]),
        ..Default::default()
    };
    let frame = |app: &mut ZargApp, events| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(400.0, 300.0),
            )),
            events,
            ..Default::default()
        };
        context
            .run_ui(input, |ui| {
                app.archive_row_rects.clear();
                app.render_compact_archive_list(ui, &context);
                app.handle_archive_list_pointer(&context, ui.visuals().selection.bg_fill);
            })
            .drop_without_applying_deltas();
    };
    frame(&mut app, vec![]);
    let first = app.archive_row_rects[0].1.center();
    let third = app.archive_row_rects[2].1.center();
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(
        &mut app,
        vec![egui::Event::PointerMoved(first), button(first, true)],
    );
    assert_eq!(app.selected, BTreeSet::from(["a".into(), "b".into()]));
    frame(&mut app, vec![egui::Event::PointerMoved(third)]);
    assert!(app.pending_drag);
    assert_eq!(app.selected, BTreeSet::from(["a".into(), "b".into()]));
    frame(&mut app, vec![button(third, false)]);
    app.pending_drag = false;
    frame(
        &mut app,
        vec![egui::Event::PointerMoved(third), button(third, true)],
    );
    assert_eq!(app.selected, BTreeSet::from(["c".into()]));
    frame(&mut app, vec![egui::Event::PointerMoved(first)]);
    assert!(app.pending_drag);
    frame(&mut app, vec![button(first, false)]);
    app.pending_drag = false;
    let control = egui::Modifiers {
        ctrl: true,
        command: true,
        ..Default::default()
    };
    let control_button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: control,
    };
    frame(
        &mut app,
        vec![
            egui::Event::ModifiersChanged(control),
            egui::Event::PointerMoved(first),
            control_button(first, true),
        ],
    );
    assert_eq!(app.selected, BTreeSet::from(["a".into(), "c".into()]));
    frame(&mut app, vec![control_button(first, false)]);
    frame(&mut app, vec![control_button(first, true)]);
    assert_eq!(app.selected, BTreeSet::from(["a".into(), "c".into()]));
    frame(&mut app, vec![control_button(first, false)]);
    assert_eq!(app.selected, BTreeSet::from(["c".into()]));
}

#[test]
fn archive_icon_and_tree_views_select_on_press() {
    for view in [ArchiveView::Normal, ArchiveView::Structured] {
        let context = egui::Context::default();
        let mut app = ZargApp {
            entries: vec![("file".into(), EntryData::File(1))],
            visible_entry_indices: vec![0],
            archive_view: view,
            structured_rows_dirty: true,
            ..Default::default()
        };
        let frame = |app: &mut ZargApp, events| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(400.0, 300.0),
                )),
                events,
                ..Default::default()
            };
            context
                .run_ui(input, |ui| {
                    app.archive_row_rects.clear();
                    if view == ArchiveView::Structured {
                        app.render_structured_archive_list(ui);
                    } else {
                        app.render_icon_archive_list(ui, &context);
                    }
                    app.handle_archive_list_pointer(&context, ui.visuals().selection.bg_fill);
                })
                .drop_without_applying_deltas();
        };
        frame(&mut app, vec![]);
        let position = app.archive_row_rects[0].1.center();
        frame(
            &mut app,
            vec![
                egui::Event::PointerMoved(position),
                egui::Event::PointerButton {
                    pos: position,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        assert_eq!(
            app.selected,
            BTreeSet::from(["file".into()]),
            "view: {view:?}"
        );
        assert!(app.archive_list_focused);
    }
}

#[test]
fn archive_empty_space_drag_selects_intersected_rows() {
    let context = egui::Context::default();
    let mut app = ZargApp {
        archive_list_rect: Some(egui::Rect::from_min_max(
            egui::pos2(0.0, 0.0),
            egui::pos2(200.0, 200.0),
        )),
        archive_row_rects: vec![
            (
                "a".into(),
                egui::Rect::from_min_max(egui::pos2(10.0, 10.0), egui::pos2(100.0, 30.0)),
            ),
            (
                "b".into(),
                egui::Rect::from_min_max(egui::pos2(10.0, 40.0), egui::pos2(100.0, 60.0)),
            ),
        ],
        selected: BTreeSet::from(["old".into()]),
        ..Default::default()
    };
    let origin = egui::pos2(150.0, 5.0);
    let end = egui::pos2(50.0, 65.0);
    let input = |events| egui::RawInput {
        events,
        ..Default::default()
    };
    context
        .run_ui(
            input(vec![
                egui::Event::PointerMoved(origin),
                egui::Event::PointerButton {
                    pos: origin,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ]),
            |ui| app.handle_archive_list_pointer(ui.ctx(), egui::Color32::WHITE),
        )
        .drop_without_applying_deltas();
    assert!(app.selected.is_empty());
    context
        .run_ui(input(vec![egui::Event::PointerMoved(end)]), |ui| {
            app.handle_archive_list_pointer(ui.ctx(), egui::Color32::WHITE)
        })
        .drop_without_applying_deltas();
    assert_eq!(app.selected, BTreeSet::from(["a".into(), "b".into()]));
}

#[test]
fn archive_selection_band_scrolls_and_keeps_offscreen_rows() {
    let context = egui::Context::default();
    let mut app = ZargApp {
        entries: (0..40)
            .map(|index| (format!("file-{index:02}"), EntryData::File(1)))
            .collect(),
        visible_entry_indices: (0..40).collect(),
        archive_view: ArchiveView::Compact,
        ..Default::default()
    };
    let frame = |app: &mut ZargApp, events| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(400.0, 180.0),
            )),
            events,
            ..Default::default()
        };
        context
            .run_ui(input, |ui| {
                app.archive_row_rects.clear();
                app.render_compact_archive_list(ui, &context);
                app.handle_archive_list_pointer(&context, ui.visuals().selection.bg_fill);
            })
            .drop_without_applying_deltas();
    };
    frame(&mut app, vec![]);
    let first = app.archive_row_rects[0].1;
    let second = app.archive_row_rects[1].1;
    let origin = egui::pos2(first.right() - 10.0, (first.bottom() + second.top()) / 2.0);
    let end = egui::pos2(
        first.left() + 10.0,
        app.archive_list_rect.unwrap().bottom() - 1.0,
    );
    frame(
        &mut app,
        vec![
            egui::Event::PointerMoved(origin),
            egui::Event::PointerButton {
                pos: origin,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    frame(&mut app, vec![egui::Event::PointerMoved(end)]);
    for _ in 0..15 {
        frame(&mut app, vec![]);
    }
    assert!(app.archive_scroll_offset > 0.0);
    assert!(app.selected.contains("file-01"));
    assert!(app.selected.iter().any(|path| path.as_str() > "file-08"));
}

#[test]
fn archive_structured_keyboard_expands_and_selects_children() {
    let context = egui::Context::default();
    let mut app = ZargApp {
        entries: vec![
            ("folder".into(), EntryData::Directory),
            ("folder/file".into(), EntryData::File(1)),
        ],
        visible_entry_indices: vec![0, 1],
        archive_view: ArchiveView::Structured,
        structured_rows_dirty: true,
        archive_list_focused: true,
        selected: BTreeSet::from(["folder".into()]),
        selection_current: Some("folder".into()),
        selection_anchor: Some("folder".into()),
        ..Default::default()
    };
    let key = |app: &mut ZargApp, key| {
        let event = |pressed| egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let input = egui::RawInput {
            events: vec![event(true), event(false)],
            ..Default::default()
        };
        context
            .run_ui(input, |ui| app.handle_archive_shortcuts(ui.ctx()))
            .drop_without_applying_deltas();
    };
    key(&mut app, egui::Key::ArrowRight);
    assert!(app.expanded_tree_dirs.contains("folder"));
    key(&mut app, egui::Key::ArrowRight);
    assert_eq!(app.selected, BTreeSet::from(["folder/file".into()]));
    key(&mut app, egui::Key::ArrowLeft);
    assert_eq!(app.selection_current.as_deref(), Some("folder"));
    key(&mut app, egui::Key::ArrowLeft);
    assert!(!app.expanded_tree_dirs.contains("folder"));
}

#[test]
fn control_a_selects_visible_entries_from_an_empty_selection() {
    let context = egui::Context::default();
    let mut app = ZargApp {
        entries: vec![
            ("visible".into(), EntryData::Directory),
            ("hidden".into(), EntryData::Directory),
        ],
        visible_entry_indices: vec![0],
        archive_list_focused: true,
        ..Default::default()
    };
    let modifiers = egui::Modifiers {
        ctrl: true,
        command: true,
        ..Default::default()
    };
    let input = egui::RawInput {
        events: vec![
            egui::Event::ModifiersChanged(modifiers),
            egui::Event::Key {
                key: egui::Key::A,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            },
        ],
        ..Default::default()
    };
    context
        .run_ui(input, |ui| app.handle_archive_shortcuts(ui.ctx()))
        .drop_without_applying_deltas();
    assert_eq!(app.selected, BTreeSet::from(["visible".to_owned()]));
}

#[test]
fn archive_control_i_inverts_visible_selection_only_when_focused() {
    let context = egui::Context::default();
    let mut app = ZargApp {
        entries: ["a", "b", "hidden"]
            .into_iter()
            .map(|path| (path.into(), EntryData::File(1)))
            .collect(),
        visible_entry_indices: vec![0, 1],
        archive_list_focused: true,
        selected: BTreeSet::from(["a".into(), "hidden".into()]),
        selection_anchor: Some("a".into()),
        selection_range_base: Some(BTreeSet::from(["a".into()])),
        ..Default::default()
    };
    let press = |app: &mut ZargApp, modifiers: egui::Modifiers| {
        let event = |pressed| egui::Event::Key {
            key: egui::Key::I,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        };
        context
            .run_ui(
                egui::RawInput {
                    events: vec![
                        egui::Event::ModifiersChanged(modifiers),
                        event(true),
                        event(false),
                    ],
                    ..Default::default()
                },
                |ui| app.handle_archive_shortcuts(ui.ctx()),
            )
            .drop_without_applying_deltas();
    };
    let control = egui::Modifiers {
        ctrl: true,
        ..Default::default()
    };
    press(&mut app, egui::Modifiers::NONE);
    assert_eq!(app.selected, BTreeSet::from(["a".into(), "hidden".into()]));
    press(&mut app, control);
    assert_eq!(app.selected, BTreeSet::from(["b".into(), "hidden".into()]));
    assert!(app.selection_anchor.is_none());
    assert!(app.selection_range_base.is_none());
    app.archive_list_focused = false;
    press(&mut app, control);
    assert_eq!(app.selected, BTreeSet::from(["b".into(), "hidden".into()]));
    app.archive_list_focused = true;
    app.busy = true;
    press(&mut app, control);
    assert_eq!(app.selected, BTreeSet::from(["b".into(), "hidden".into()]));
}

#[test]
fn archive_enter_opens_first_selected_visible_entry_only_when_focused() {
    let context = egui::Context::default();
    let mut app = ZargApp {
        entries: ["a", "z", "hidden"]
            .into_iter()
            .map(|path| (path.into(), EntryData::File(1)))
            .collect(),
        visible_entry_indices: vec![1, 0],
        archive_list_focused: true,
        selected: BTreeSet::from(["a".into(), "z".into(), "hidden".into()]),
        ..Default::default()
    };
    let press = |app: &mut ZargApp, modifiers: egui::Modifiers| {
        let event = |pressed| egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        };
        context
            .run_ui(
                egui::RawInput {
                    events: vec![
                        egui::Event::ModifiersChanged(modifiers),
                        event(true),
                        event(false),
                    ],
                    ..Default::default()
                },
                |ui| app.handle_archive_shortcuts(ui.ctx()),
            )
            .drop_without_applying_deltas();
    };
    app.archive_list_focused = false;
    press(&mut app, egui::Modifiers::NONE);
    assert!(app.pending_open.is_none());
    app.archive_list_focused = true;
    press(
        &mut app,
        egui::Modifiers {
            ctrl: true,
            ..Default::default()
        },
    );
    assert!(app.pending_open.is_none());
    press(&mut app, egui::Modifiers::NONE);
    assert_eq!(app.pending_open.take().as_deref(), Some("z"));
    app.selected = BTreeSet::from(["hidden".into()]);
    press(&mut app, egui::Modifiers::NONE);
    assert_eq!(app.pending_open.take().as_deref(), Some("hidden"));
    app.selected.clear();
    press(&mut app, egui::Modifiers::NONE);
    assert!(app.pending_open.is_none());
}

#[test]
fn extended_selection_supports_replace_toggle_and_ranges() {
    let visible = [1, 2, 3, 4, 5];
    let empty = BTreeSet::new();
    let plain = extended_selection(&visible, &empty, &None, &2, egui::Modifiers::NONE);
    assert_eq!(plain.selected, BTreeSet::from([2]));
    let toggled = extended_selection(
        &visible,
        &plain.selected,
        &plain.anchor,
        &4,
        egui::Modifiers {
            ctrl: true,
            ..Default::default()
        },
    );
    assert_eq!(toggled.selected, BTreeSet::from([2, 4]));
    let ranged = extended_selection(
        &visible,
        &toggled.selected,
        &Some(2),
        &5,
        egui::Modifiers {
            shift: true,
            ..Default::default()
        },
    );
    assert_eq!(ranged.selected, BTreeSet::from([2, 3, 4, 5]));
    let additive_range = extended_selection(
        &visible,
        &plain.selected,
        &Some(2),
        &4,
        egui::Modifiers {
            shift: true,
            ctrl: true,
            ..Default::default()
        },
    );
    assert_eq!(additive_range.selected, BTreeSet::from([2, 3, 4]));
}

#[test]
fn file_icons_follow_mime_type_extensions() {
    assert_eq!(file_icon("images/photo.JPEG"), UiIcon::Image);
    assert_eq!(file_icon("music/song.flac"), UiIcon::Audio);
    assert_eq!(file_icon("src/main.rs"), UiIcon::Code);
    assert_eq!(file_icon("archives/backup.ZAR"), UiIcon::ZarArchive);
    assert_eq!(file_icon("archives/backup.zip"), UiIcon::Archive);
    assert_eq!(file_icon("archives/backup.7z"), UiIcon::Archive);
    assert_eq!(file_icon("archives/backup.iso"), UiIcon::Archive);
    assert_eq!(file_icon("archives/backup.tar"), UiIcon::Archive);
    assert_eq!(file_icon("archives/backup.tar.gz"), UiIcon::Archive);
    assert_eq!(file_icon("archives/backup.tgz"), UiIcon::Archive);
    assert_eq!(file_icon("unknown.data"), UiIcon::Generic);
}

#[test]
fn bundled_icons_are_valid_in_both_themes() {
    let icons = [
        UiIcon::Application,
        UiIcon::OpenArchive,
        UiIcon::SaveArchive,
        UiIcon::NewArchive,
        UiIcon::Quit,
        UiIcon::Find,
        UiIcon::SelectAll,
        UiIcon::ClearSelection,
        UiIcon::Refresh,
        UiIcon::ListContents,
        UiIcon::Tools,
        UiIcon::Configure,
        UiIcon::TestArchive,
        UiIcon::Undo,
        UiIcon::ChangeCommits,
        UiIcon::Benchmark,
        UiIcon::Join,
        UiIcon::About,
        UiIcon::Add,
        UiIcon::AddFolder,
        UiIcon::OnlineHelp,
        UiIcon::Extract,
        UiIcon::Info,
        UiIcon::Remove,
        UiIcon::Browse,
        UiIcon::GoUp,
        UiIcon::ClearInputs,
        UiIcon::Confirm,
        UiIcon::ConfirmApply,
        UiIcon::Cancel,
        UiIcon::Close,
        UiIcon::AddFilterList,
        UiIcon::Folder,
        UiIcon::Bookmarks,
        UiIcon::Drive,
        UiIcon::Symlink,
        UiIcon::Image,
        UiIcon::Audio,
        UiIcon::Video,
        UiIcon::Archive,
        UiIcon::ZarArchive,
        UiIcon::Pdf,
        UiIcon::Code,
        UiIcon::Python,
        UiIcon::Java,
        UiIcon::Script,
        UiIcon::JavaScript,
        UiIcon::Text,
        UiIcon::Word,
        UiIcon::Spreadsheet,
        UiIcon::Presentation,
        UiIcon::Generic,
        UiIcon::SpecialData,
        UiIcon::Error,
        UiIcon::Question,
    ];
    for theme in [
        crate::settings::IconTheme::Crystal,
        crate::settings::IconTheme::Flat,
    ] {
        for icon in icons {
            image::load_from_memory(icon_bytes(icon, theme))
                .unwrap_or_else(|error| panic!("invalid {theme:?} icon {icon:?}: {error}"));
        }
    }
}

#[test]
fn find_icons_match_theme_dimensions_and_have_transparent_backgrounds() {
    let crystal = image::load_from_memory(icon_bytes(
        UiIcon::Find,
        crate::settings::IconTheme::Crystal,
    ))
    .unwrap()
    .into_rgba8();
    let flat = image::load_from_memory(icon_bytes(UiIcon::Find, crate::settings::IconTheme::Flat))
        .unwrap()
        .into_rgba8();
    assert_eq!(crystal.dimensions(), flat.dimensions());
    assert_ne!(crystal.as_raw(), flat.as_raw());
    for icon in [crystal, flat] {
        assert!(icon.pixels().any(|pixel| pixel[3] == 0));
        assert!(icon.pixels().any(|pixel| pixel[3] > 0));
    }
}

#[test]
fn icon_theme_updates_cached_textures_and_settings() {
    use crate::settings::IconTheme;

    let context = egui::Context::default();
    let mut app = ZargApp::default();
    let original = icon_texture(&context, &app.icons, UiIcon::Folder);
    assert_eq!(
        icon_texture(&context, &app.icons, UiIcon::Folder).id(),
        original.id()
    );
    app.apply_settings(&crate::settings::Settings {
        icon_theme: IconTheme::Flat,
        ..Default::default()
    });
    assert!(app.icons.textures.borrow().is_empty());
    let flat = icon_texture(&context, &app.icons, UiIcon::Folder);
    assert_ne!(original.id(), flat.id());
    assert_ne!(
        icon_bytes(UiIcon::Folder, IconTheme::Crystal),
        icon_bytes(UiIcon::Folder, IconTheme::Flat)
    );
    assert_eq!(app.current_settings().icon_theme, IconTheme::Flat);
    app.icons.set_theme(IconTheme::Flat);
    assert_eq!(
        icon_texture(&context, &app.icons, UiIcon::Folder).id(),
        flat.id()
    );
    app.icons.set_theme(IconTheme::Crystal);
    assert!(app.icons.textures.borrow().is_empty());
}

#[test]
fn error_dialog_window_icon_is_valid() {
    let icon = dialogs::operation_error::error_dialog_icon();
    assert!(icon.width > 0 && icon.height > 0);
    assert_eq!(icon.rgba.len(), (icon.width * icon.height * 4) as usize);
}

#[test]
fn invert_selection_flips_visible_entries_only() {
    let selected = BTreeSet::from(["a".to_owned(), "hidden".to_owned()]);
    let visible = ["a".to_owned(), "b".to_owned(), "c".to_owned()];
    assert_eq!(
        invert_selection(&selected, &visible),
        BTreeSet::from(["b".to_owned(), "c".to_owned(), "hidden".to_owned()])
    );
}

#[test]
fn filter_supports_wildcards_and_regex() {
    let entries = [
        ("docs/Readme.md", EntryData::File(1)),
        ("src/main.rs", EntryData::File(1)),
        ("src/lib.rs", EntryData::File(1)),
    ]
    .map(|(path, data)| (path.to_owned(), data));
    let run = |text: &str, regex: bool| {
        filtered_entry_indices(&entries, &EntryFilter::new(text, regex, false).unwrap())
    };
    assert_eq!(run("*.RS", false), [1, 2]);
    assert_eq!(run("m?in.rs", false), [1]);
    assert_eq!(run("src/*", false), [1, 2]);
    assert_eq!(run(r"^src/(main|lib)\.rs$", true), [1, 2]);
    assert_eq!(run("readme", true), [0]);
    assert!(EntryFilter::new("(", true, false).is_err());
    let case = |text: &str, regex: bool| {
        filtered_entry_indices(&entries, &EntryFilter::new(text, regex, true).unwrap())
    };
    assert!(case("*.RS", false).is_empty());
    assert!(case("README", false).is_empty());
    assert_eq!(case("Readme", false), [0]);
    assert!(case("readme", true).is_empty());
}

#[test]
fn recent_archives_are_unique_newest_first_and_capped() {
    let mut recent = Vec::new();
    for index in 0..12 {
        remember_recent_archive(&mut recent, &format!("/a{index}.zar"));
    }
    remember_recent_archive(&mut recent, "/a5.zar");
    assert_eq!(recent.len(), MAX_RECENT_ARCHIVES);
    assert_eq!(recent[0], "/a5.zar");
    assert_eq!(recent.iter().filter(|path| *path == "/a5.zar").count(), 1);
    assert_eq!(recent[1], "/a11.zar");
}

#[test]
fn benchmark_reports_sizes_and_cleans_up() {
    let dir = std::env::temp_dir().join(format!("zarg-bench-test-{}", std::process::id()));
    let data = dir.join("data");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(data.join("a.txt"), vec![b'a'; 100_000]).unwrap();
    std::fs::write(data.join("b.txt"), b"hello").unwrap();
    let archive = dir.join("in.zar").to_string_lossy().into_owned();
    operations::create_archive(&archive, &[data]).unwrap();
    let result = run_benchmark(
        &archive,
        None,
        &BenchmarkSettings::default(),
        &std::sync::atomic::AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(result.files, 2);
    assert_eq!(result.uncompressed, 100_005);
    assert!(result.archive_size > 0 && result.archive_size < result.uncompressed);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_converted_zar_path() {
    assert_eq!(
        converted_zar_path(Path::new("archive.zip")),
        PathBuf::from("archive.zar")
    );
    assert_eq!(
        converted_zar_path(Path::new("archive.tar.gz")),
        PathBuf::from("archive.zar")
    );
    assert_eq!(
        converted_zar_path(Path::new("ARCHIVE.TAR.GZ")),
        PathBuf::from("ARCHIVE.zar")
    );
    assert_eq!(
        converted_zar_path(Path::new("archive.tgz")),
        PathBuf::from("archive.zar")
    );
    assert_eq!(
        converted_zar_path(Path::new("ARCHIVE.TGZ")),
        PathBuf::from("ARCHIVE.zar")
    );
    assert_eq!(
        converted_zar_path(Path::new("archive.tar.bz2")),
        PathBuf::from("archive.zar")
    );
    assert_eq!(
        converted_zar_path(Path::new("archive.tbz2")),
        PathBuf::from("archive.zar")
    );
    assert_eq!(
        converted_zar_path(Path::new("archive.tar.xz")),
        PathBuf::from("archive.zar")
    );
    assert_eq!(
        converted_zar_path(Path::new("archive.txz")),
        PathBuf::from("archive.zar")
    );
    assert_eq!(
        converted_zar_path(Path::new("archive.tar.zst")),
        PathBuf::from("archive.zar")
    );
    assert_eq!(
        converted_zar_path(Path::new("archive.tzst")),
        PathBuf::from("archive.zar")
    );
    assert_eq!(
        converted_zar_path(Path::new("/path/to/archive.7z")),
        PathBuf::from("/path/to/archive.zar")
    );
    assert_eq!(
        converted_zar_path(Path::new("backup.txt.gz")),
        PathBuf::from("backup.txt.zar")
    );
}

#[test]
fn test_convert_to_zar_no_supported_archives() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("unsupported.txt");
    std::fs::write(&file, b"test").unwrap();
    let result = ZargApp::from_context_action(
        ContextAction::ConvertToZar,
        vec![file],
        &crate::settings::Settings::default(),
    );
    assert!(result.is_err());
    assert_eq!(
        result.err().unwrap(),
        "No supported archives found to convert."
    );
}

#[test]
fn test_convert_to_zar_rejects_zar_files() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("archive.zar");
    std::fs::write(&file, b"ZAR1fake").unwrap();
    let result = ZargApp::from_context_action(
        ContextAction::ConvertToZar,
        vec![file],
        &crate::settings::Settings::default(),
    );
    assert!(result.is_err());
    assert_eq!(
        result.err().unwrap(),
        "No supported archives found to convert."
    );
}

#[test]
fn test_convert_to_zar_converts_folder_and_ignores_subfolders() {
    let dir = tempfile::tempdir().unwrap();
    let zip_bytes: &[u8] = &[
        // Local file header (30 bytes)
        0x50, 0x4b, 0x03, 0x04, 0x14, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x86,
        0xa6, 0x10, 0x36, 0x05, 0x00, 0x00, 0x00, 0x05, 0x00, 0x00, 0x00, 0x05, 0x00, 0x00,
        0x00, // File name "a.txt" (5 bytes)
        b'a', b'.', b't', b'x', b't', // File data "hello" (5 bytes)
        b'h', b'e', b'l', b'l', b'o',
        // Central directory header (46 bytes + 5 bytes name = 51 bytes)
        0x50, 0x4b, 0x01, 0x02, 0x14, 0x00, 0x14, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x86, 0xa6, 0x10, 0x36, 0x05, 0x00, 0x00, 0x00, 0x05, 0x00, 0x00, 0x00, 0x05, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, // File name "a.txt"
        b'a', b'.', b't', b'x', b't', // End of central directory record (22 bytes)
        0x50, 0x4b, 0x05, 0x06, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x01, 0x00, 0x33, 0x00, 0x00,
        0x00, 0x28, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    let zip1 = dir.path().join("archive1.zip");
    std::fs::write(&zip1, zip_bytes).unwrap();

    let sub = dir.path().join("subdir");
    std::fs::create_dir(&sub).unwrap();
    let zip2 = sub.join("archive2.zip");
    std::fs::write(&zip2, zip_bytes).unwrap();

    let mut app = ZargApp::from_context_action(
        ContextAction::ConvertToZar,
        vec![dir.path().to_path_buf()],
        &crate::settings::Settings::default(),
    )
    .unwrap();
    assert!(app.is_convert_to_zar_mode());

    wait_for_worker(&mut app);

    assert!(app.report.is_none());
    assert!(dir.path().join("archive1.zar").exists());
    assert!(!sub.join("archive2.zar").exists());
}

#[test]
fn test_convert_to_zar_converts_multiple_files_directly() {
    let dir = tempfile::tempdir().unwrap();
    let zip_bytes: &[u8] = &[
        // Local file header (30 bytes)
        0x50, 0x4b, 0x03, 0x04, 0x14, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x86,
        0xa6, 0x10, 0x36, 0x05, 0x00, 0x00, 0x00, 0x05, 0x00, 0x00, 0x00, 0x05, 0x00, 0x00,
        0x00, // File name "a.txt" (5 bytes)
        b'a', b'.', b't', b'x', b't', // File data "hello" (5 bytes)
        b'h', b'e', b'l', b'l', b'o',
        // Central directory header (46 bytes + 5 bytes name = 51 bytes)
        0x50, 0x4b, 0x01, 0x02, 0x14, 0x00, 0x14, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x86, 0xa6, 0x10, 0x36, 0x05, 0x00, 0x00, 0x00, 0x05, 0x00, 0x00, 0x00, 0x05, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, // File name "a.txt"
        b'a', b'.', b't', b'x', b't', // End of central directory record (22 bytes)
        0x50, 0x4b, 0x05, 0x06, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x01, 0x00, 0x33, 0x00, 0x00,
        0x00, 0x28, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    let file1 = dir.path().join("first.zip");
    std::fs::write(&file1, zip_bytes).unwrap();
    let file2 = dir.path().join("second.zip");
    std::fs::write(&file2, zip_bytes).unwrap();

    let mut app = ZargApp::from_context_action(
        ContextAction::ConvertToZar,
        vec![file1.clone(), file2.clone()],
        &crate::settings::Settings::default(),
    )
    .unwrap();
    assert!(app.is_convert_to_zar_mode());

    wait_for_worker(&mut app);

    assert!(app.report.is_none());
    assert!(dir.path().join("first.zar").exists());
    assert!(dir.path().join("second.zar").exists());
}

#[test]
fn test_convert_to_zar_dialog_renders_and_cancel_requests_exit() {
    let mut app = ZargApp {
        convert_to_zar_mode: true,
        busy: true,
        progress: 0.5,
        progress_message: "archive.zip".to_owned(),
        ..Default::default()
    };
    let token = Arc::new(AtomicBool::new(false));
    let (_events_tx, events_rx) = mpsc::channel();
    let (answers_tx, _answers_rx) = mpsc::channel();
    app.begin_worker_with_cancellation(events_rx, answers_tx, "archive.zip", Some(token.clone()));

    let context = egui::Context::default();
    let output = context.run_ui(
        egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::default(),
            }],
            ..Default::default()
        },
        |ui| {
            app.render_convert_to_zar_dialog(ui);
        },
    );
    output.drop_without_applying_deltas();
    assert!(token.load(Ordering::Relaxed));
    assert!(app.exit_requested);
}
