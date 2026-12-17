use super::super::*;

impl OpenPasswordDialog {
    fn copy_first_password(&mut self) {
        copy_first_password(&mut self.rows);
    }

    pub(in crate::ui) fn passwords(&self) -> BTreeMap<[u8; 4], String> {
        entered_passwords(&self.rows)
    }
}

impl UnlockCommitsDialog {
    fn copy_first_password(&mut self) {
        copy_first_password(&mut self.rows);
    }

    fn passwords(&self) -> BTreeMap<[u8; 4], String> {
        entered_passwords(&self.rows)
    }
}

fn copy_first_password(rows: &mut [OpenPasswordRow]) {
    let Some(password) = rows
        .iter()
        .find(|row| row.encrypted)
        .map(|row| row.password.clone())
        .filter(|password| !password.is_empty())
    else {
        return;
    };
    for row in rows.iter_mut().filter(|row| row.encrypted).skip(1) {
        row.password.clone_from(&password);
    }
}

fn entered_passwords(rows: &[OpenPasswordRow]) -> BTreeMap<[u8; 4], String> {
    rows.iter()
        .filter(|row| row.encrypted && !row.password.is_empty())
        .map(|row| (row.id, row.password.clone()))
        .collect()
}

#[cfg(test)]
fn verify_unlock_passwords(
    archive: &str,
    passwords: BTreeMap<[u8; 4], String>,
) -> Result<BTreeMap<[u8; 4], String>, String> {
    verify_unlock_passwords_with_overlay(archive, None, passwords)
}

fn verify_unlock_passwords_with_overlay(
    archive: &str,
    overlay: Option<&str>,
    passwords: BTreeMap<[u8; 4], String>,
) -> Result<BTreeMap<[u8; 4], String>, String> {
    let set = password_set(&passwords, None);
    let result = if let Some(overlay) = overlay {
        operations::list_archive_with_overlay_and_passwords(archive, overlay, &set)
    } else {
        operations::list_archive_with_details_and_passwords(archive, None, &set)
    };
    result.map(|_| passwords).map_err(|error| error.to_string())
}

fn render_rows(
    ui: &mut egui::Ui,
    rows: &mut [OpenPasswordRow],
    busy: bool,
    show_names: bool,
    wrong_password: bool,
) -> egui::Response {
    let name_width = ((ui.available_width() - 150.0).max(0.0) * 0.4).min(140.0);
    egui::Grid::new("open-password-commits")
        .num_columns(if show_names { 3 } else { 2 })
        .spacing([16.0, 6.0])
        .show(ui, |ui| {
            for row in rows.iter_mut() {
                ui.label(format!("Commit {:08x}", u32::from_le_bytes(row.id)));
                if show_names {
                    let name = row.name.as_deref().unwrap_or_default();
                    ui.allocate_ui_with_layout(
                        egui::vec2(name_width, ui.spacing().interact_size.y),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.set_min_width(name_width);
                            let response = ui.add(egui::Label::new(name).truncate());
                            if !name.is_empty() {
                                response.on_hover_text(name);
                            }
                        },
                    );
                }
                if row.encrypted {
                    let show_wrong_password = wrong_password && !row.password.is_empty();
                    let mut edit = egui::TextEdit::singleline(&mut row.password)
                        .password(true)
                        .hint_text("Password");
                    if show_names {
                        edit = edit.desired_width(160.0);
                    }
                    if show_wrong_password {
                        ui.vertical(|ui| {
                            ui.add_enabled(!busy, edit);
                            ui.colored_label(ui.visuals().error_fg_color, WRONG_PASSWORD_MESSAGE);
                        });
                    } else {
                        ui.add_enabled(!busy, edit);
                    }
                } else {
                    ui.weak("Not encrypted");
                }
                ui.end_row();
            }
        });
    ui.add_space(8.0);
    let enabled = !busy
        && rows
            .iter()
            .find(|row| row.encrypted)
            .is_some_and(|row| !row.password.is_empty());
    ui.add_enabled(
        enabled,
        egui::Button::new("Same password for all encrypted commits"),
    )
}

fn render_open_password_scroll_area(
    ui: &mut egui::Ui,
    dialog: &mut OpenPasswordDialog,
) -> egui::scroll_area::ScrollAreaOutput<()> {
    egui::ScrollArea::vertical()
        .auto_shrink([false, true])
        .show(ui, |ui| {
            let wrong_password = dialog.error.as_deref() == Some(WRONG_PASSWORD_MESSAGE);
            if render_rows(ui, &mut dialog.rows, dialog.busy, true, wrong_password).clicked() {
                dialog.copy_first_password();
            }
            if let Some(error) = &dialog.error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            if dialog.busy {
                ui.weak("Checking passwords...");
            }
        })
}

fn render_unlock_commits_scroll_area(
    ui: &mut egui::Ui,
    dialog: &mut UnlockCommitsDialog,
) -> egui::scroll_area::ScrollAreaOutput<()> {
    egui::ScrollArea::vertical()
        .auto_shrink([false, true])
        .show(ui, |ui| {
            if render_rows(ui, &mut dialog.rows, dialog.busy, true, false).clicked() {
                dialog.copy_first_password();
            }
            if let Some(error) = &dialog.error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            if dialog.busy {
                ui.weak("Checking passwords...");
            }
        })
}

fn centered_window_position(
    parent: egui::Rect,
    window_size: egui::Vec2,
    monitor: Option<egui::Rect>,
) -> egui::Pos2 {
    let position = parent.center() - window_size * 0.5;
    let Some(monitor) = monitor else {
        return position;
    };
    let margin = egui::vec2(8.0, 8.0);
    let min = monitor.min + margin;
    let max = (monitor.max - margin - window_size).max(min);
    position.clamp(min, max)
}

impl ZargApp {
    pub(in crate::ui) fn render_open_password_dialog(&mut self, context: &egui::Context) {
        let Some(dialog) = &mut self.open_password_dialog else {
            return;
        };
        let viewport_id = egui::ViewportId::from_hash_of("open-archive-passwords");
        let native = !context.embed_viewports();
        let now = context.input(|input| input.time);
        let started = *dialog.presentation_started.get_or_insert(now);
        // Let the parent map before the compositor sees the separate password window.
        let show_at = started + 0.3;
        if native && now < show_at {
            context.request_repaint_after(Duration::from_secs_f64(show_at - now));
            return;
        }
        let presented_at = *dialog.presented_at.get_or_insert(now);
        let mut cancel = false;
        let mut submit = false;
        context.show_viewport_immediate(
            viewport_id,
            Self::centered_dialog_viewport_builder(
                context,
                viewport_id,
                "Open encrypted archive",
                [550.0, 220.0],
                true,
            ),
            |ui, _class| {
                ui.painter().rect_filled(
                    ui.max_rect(),
                    0.0,
                    ui.visuals().window_fill().to_opaque(),
                );
                if ui.ctx().input(|input| input.viewport().close_requested()) {
                    if dialog.busy {
                        ui.ctx().send_viewport_cmd(egui::ViewportCommand::CancelClose);
                    } else {
                        cancel = true;
                    }

                }
                egui::Panel::bottom("open-password-actions")
                    .frame(egui::Frame::new().inner_margin(6))
                    .show(ui, |ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            cancel |= close_or_cancel(icon_button(ui, &self.icons, UiIcon::Cancel, "Cancel", !dialog.busy), true);
                            submit |= icon_button(ui, &self.icons, UiIcon::Confirm, "Open", !dialog.busy).clicked();
                        });
                    });
                egui::CentralPanel::default().show(ui, |ui| {
                    ui.label("Enter passwords for the commits to unlock. Leave a field empty to keep that commit locked.");
                    ui.add_space(8.0);
                    render_open_password_scroll_area(ui, dialog);
                });
                if cancel {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                }
            },
        );
        if native && !dialog.centered {
            let rects = context.input(|input| {
                let parent = input
                    .raw
                    .viewports
                    .get(&egui::ViewportId::ROOT)?
                    .outer_rect?;
                let window = input.raw.viewports.get(&viewport_id)?.outer_rect?;
                (parent.is_positive() && window.is_positive()).then_some((parent, window))
            });
            if let Some((parent, window)) = rects {
                let position = centered_window_position(
                    parent,
                    window.size(),
                    Self::dialog_monitor_rect(context, parent),
                );
                let scale = context.pixels_per_point();
                context.send_viewport_cmd_to(
                    viewport_id,
                    egui::ViewportCommand::OuterPosition(egui::pos2(
                        Self::snap_to_device_pixel(position.x, scale),
                        Self::snap_to_device_pixel(position.y, scale),
                    )),
                );
                dialog.centered = true;
            } else if now < presented_at + 1.0 {
                context.request_repaint_after(Duration::from_millis(100));
            }
        }
        if native && !dialog.delayed_focus_done {
            // Retry after the child has had a chance to map, without raising an inactive app.
            let focus_at = presented_at + 0.3;
            if now < focus_at {
                context.request_repaint_after(Duration::from_secs_f64(focus_at - now));
            } else {
                let app_focused = context.input(|input| {
                    let focused = [egui::ViewportId::ROOT, viewport_id].map(|id| {
                        input
                            .raw
                            .viewports
                            .get(&id)
                            .and_then(|viewport| viewport.focused)
                    });
                    focused.contains(&Some(true)) || focused.iter().all(Option::is_none)
                });
                if app_focused && !cancel {
                    context.send_viewport_cmd_to(viewport_id, egui::ViewportCommand::Focus);
                }
                dialog.delayed_focus_done = true;
            }
        }
        if cancel {
            if dialog.answers.send(None).is_err() {
                self.status = "Could not cancel opening the archive: worker stopped.".to_owned();
                self.report = Some(self.status.clone());
            }
            self.open_password_dialog = None;
        } else if submit {
            if dialog.answers.send(Some(dialog.passwords())).is_err() {
                dialog.error = Some("Could not open the archive: worker stopped.".to_owned());
            } else {
                dialog.error = None;
                dialog.busy = true;
            }
        }
    }
}

impl ZargApp {
    pub(in crate::ui) fn show_unlock_commits(&mut self) {
        match operations::info_archive(&self.read_archive, false) {
            Ok(mut commits) => {
                if self.has_unsaved_changes
                    && let Some(cache) = &self.overlay_cache
                {
                    match operations::info_archive(&cache.path().to_string_lossy(), false) {
                        Ok(overlay) => commits.extend(overlay),
                        Err(error) => {
                            self.status = format!("Cannot read undo cache commits: {error}");
                            self.report = Some(self.status.clone());
                            return;
                        }
                    }
                }
                let rows = commits
                    .into_iter()
                    .map(|commit| {
                        let encrypted = commit.header_encrypted || commit.data_encrypted;
                        OpenPasswordRow {
                            id: commit.id,
                            name: commit.name,
                            encrypted,
                            password: if encrypted {
                                self.archive_passwords
                                    .get(&commit.id)
                                    .cloned()
                                    .unwrap_or_default()
                            } else {
                                String::new()
                            },
                        }
                    })
                    .collect();
                self.unlock_commits_dialog = Some(UnlockCommitsDialog {
                    rows,
                    result: None,
                    error: None,
                    busy: false,
                });
            }
            Err(error) => {
                self.status = format!("Cannot read archive commits: {error}");
                self.report = Some(self.status.clone());
            }
        }
    }

    pub(in crate::ui) fn render_unlock_commits_dialog(&mut self, context: &egui::Context) {
        let Some(dialog) = &mut self.unlock_commits_dialog else {
            return;
        };
        let result = dialog.result.as_ref().map(Receiver::try_recv);
        match result {
            Some(Ok(result)) => {
                dialog.result = None;
                dialog.busy = false;
                match result {
                    Ok(passwords) => {
                        self.remember_commit_passwords(&passwords);
                        self.status = format!("Unlocked {} commit(s).", passwords.len());
                        self.unlock_commits_dialog = None;
                        return;
                    }
                    Err(error) => dialog.error = Some(error),
                }
            }
            Some(Err(mpsc::TryRecvError::Disconnected)) => {
                dialog.result = None;
                dialog.busy = false;
                dialog.error = Some("Unlock worker stopped unexpectedly.".to_owned());
            }
            Some(Err(mpsc::TryRecvError::Empty)) | None => {}
        }

        let mut cancel = false;
        let mut submit = false;
        let viewport_id = egui::ViewportId::from_hash_of("unlock-commits");
        context.show_viewport_immediate(
            viewport_id,
            Self::centered_dialog_viewport_builder(
                context,
                viewport_id,
                "Unlock commits",
                [550.0, 220.0],
                true,
            ),
            |ui, _class| {
                ui.painter().rect_filled(
                    ui.max_rect(),
                    0.0,
                    ui.visuals().window_fill().to_opaque(),
                );
                if ui.ctx().input(|input| input.viewport().close_requested()) {
                    if dialog.busy {
                        ui.ctx().send_viewport_cmd(egui::ViewportCommand::CancelClose);
                    } else {
                        cancel = true;
                    }
                }
                egui::Panel::bottom("unlock-commits-actions")
                    .frame(egui::Frame::new().inner_margin(6))
                    .show(ui, |ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            cancel |= close_or_cancel(icon_button(
                                ui,
                                &self.icons,
                                UiIcon::Cancel,
                                "Cancel",
                                !dialog.busy,
                            ), true);
                            submit |= icon_button(
                                ui,
                                &self.icons,
                                UiIcon::Unlock,
                                "Unlock",
                                !dialog.busy
                                    && dialog.rows.iter().any(|row| {
                                        row.encrypted && !row.password.is_empty()
                                    }),
                            )
                            .clicked();
                        });
                    });
                egui::CentralPanel::default().show(ui, |ui| {
                    ui.label("Enter passwords for the commits to unlock. Leave a field empty to keep that commit locked.");
                    ui.add_space(8.0);
                    render_unlock_commits_scroll_area(ui, dialog);
                });
                if cancel {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                }
            },
        );
        if cancel {
            self.unlock_commits_dialog = None;
        } else if submit {
            let passwords = dialog.passwords();
            let archive = self.read_archive.clone();
            let overlay = self
                .overlay_cache
                .as_ref()
                .filter(|_| self.has_unsaved_changes)
                .map(|cache| cache.path().to_string_lossy().into_owned());
            let (sender, receiver) = mpsc::channel();
            dialog.result = Some(receiver);
            dialog.error = None;
            dialog.busy = true;
            std::thread::spawn(move || {
                let result =
                    verify_unlock_passwords_with_overlay(&archive, overlay.as_deref(), passwords);
                let _ = sender.send(result);
            });
        }
        if self.unlock_commits_dialog.is_some() {
            context.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }

    pub(in crate::ui) fn render_extract_here_password_dialog(&mut self, ui: &mut egui::Ui) {
        let Some(state) = &mut self.extract_here_password else {
            return;
        };

        let result = state.result.as_ref().map(Receiver::try_recv);
        match result {
            Some(Ok(result)) => {
                state.result = None;
                state.busy = false;
                match result {
                    Ok(passwords) => {
                        self.remember_commit_passwords(&passwords);
                        self.extract_here_password = None;
                        ui.ctx()
                            .send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(
                                460.0, 160.0,
                            )));
                        let mut form =
                            self.new_operation_form(OperationKind::ExtractArchive, &self.archive);
                        form.archive_passwords = passwords;
                        self.start_operation(form);
                        return;
                    }
                    Err(error) => state.error = Some(error),
                }
            }
            Some(Err(mpsc::TryRecvError::Disconnected)) => {
                state.result = None;
                state.busy = false;
                state.error = Some("Password check stopped unexpectedly.".to_owned());
            }
            Some(Err(mpsc::TryRecvError::Empty)) | None => {}
        }

        ui.painter()
            .rect_filled(ui.max_rect(), 0.0, ui.visuals().window_fill().to_opaque());

        let busy = self.extract_here_password.as_ref().is_some_and(|s| s.busy);
        let can_submit = !busy
            && self
                .extract_here_password
                .as_ref()
                .is_some_and(|s| s.rows.iter().any(|r| r.encrypted && !r.password.is_empty()));
        let mut cancel = false;
        let mut submit = false;

        egui::Panel::bottom("extract-here-password-actions")
            .frame(egui::Frame::new().inner_margin(3))
            .show_separator_line(false)
            .show(ui, |ui| {
                ui.separator();
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let cancel_btn = icon_button(ui, &self.icons, UiIcon::Cancel, "Cancel", !busy);
                    cancel |= close_or_cancel(cancel_btn, true)
                        || ui.input(|i| i.key_pressed(egui::Key::Escape));
                    let extract_btn =
                        icon_button(ui, &self.icons, UiIcon::Unlock, "Extract", can_submit);
                    submit |= extract_btn.clicked()
                        || (!busy && can_submit && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                });
            });

        egui::CentralPanel::default()
            .frame(egui::Frame::new().inner_margin(12))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let icon = icon_texture(ui.ctx(), &self.icons, UiIcon::Lock);
                    ui.add(egui::Image::new(&icon).fit_to_exact_size(egui::vec2(48.0, 48.0)));
                    ui.add_space(8.0);
                    ui.vertical(|ui| {
                        let archive_name = Path::new(&self.archive)
                            .file_name()
                            .map(|name| name.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        let heading_text = if archive_name.is_empty() {
                            "Encrypted Archive".to_owned()
                        } else {
                            format!("{archive_name} is encrypted")
                        };
                        ui.heading(heading_text);
                        ui.add_space(4.0);
                        ui.label("Enter password to extract:");
                        ui.add_space(6.0);

                        let Some(state) = &mut self.extract_here_password else {
                            return;
                        };
                        let encrypted_count = state.rows.iter().filter(|r| r.encrypted).count();
                        if encrypted_count <= 1 {
                            for row in &mut state.rows {
                                if row.encrypted {
                                    let edit = ui.add_enabled(
                                        !busy,
                                        egui::TextEdit::singleline(&mut row.password)
                                            .password(true)
                                            .hint_text("Password")
                                            .desired_width(ui.available_width()),
                                    );
                                    if !ui.memory(|m| m.areas().visible_last_frame(&ui.layer_id()))
                                    {
                                        edit.request_focus();
                                    }
                                    if edit.lost_focus()
                                        && ui.input(|i| i.key_pressed(egui::Key::Enter))
                                    {
                                        submit = true;
                                    }
                                }
                            }
                        } else {
                            egui::ScrollArea::vertical()
                                .max_height(80.0)
                                .show(ui, |ui| {
                                    if render_rows(ui, &mut state.rows, busy, false, false)
                                        .clicked()
                                    {
                                        copy_first_password(&mut state.rows);
                                    }
                                });
                        }

                        if let Some(state) = &self.extract_here_password {
                            if let Some(error) = &state.error {
                                ui.add_space(4.0);
                                ui.colored_label(ui.visuals().error_fg_color, error);
                            }
                            if state.busy {
                                ui.add_space(4.0);
                                ui.horizontal(|ui| {
                                    ui.spinner();
                                    ui.weak("Checking password...");
                                });
                            }
                        }
                    });
                });
            });

        if cancel {
            self.extract_here_password = None;
            self.exit_requested = true;
        } else if submit {
            let Some(state) = &mut self.extract_here_password else {
                return;
            };
            let passwords = state.passwords();
            let archive = self.archive.clone();
            let (sender, receiver) = mpsc::channel();
            state.result = Some(receiver);
            state.error = None;
            state.busy = true;
            let context = ui.ctx().clone();
            std::thread::spawn(move || {
                let result = verify_unlock_passwords_with_overlay(&archive, None, passwords);
                let _ = sender.send(result);
                context.request_repaint();
            });
        }
        if self.extract_here_password.as_ref().is_some_and(|s| s.busy) {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(50));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_window_centers_using_its_actual_outer_size() {
        let parent = egui::Rect::from_min_size(egui::pos2(100.0, 80.0), egui::vec2(900.0, 700.0));
        let size = egui::vec2(580.0, 260.0);
        assert_eq!(
            centered_window_position(parent, size, None),
            egui::pos2(260.0, 300.0)
        );
        let monitor = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 400.0));
        assert_eq!(
            centered_window_position(parent, size, Some(monitor)),
            egui::pos2(12.0, 132.0)
        );
    }

    #[test]
    fn password_window_is_repositioned_once_after_geometry_arrives() {
        let context = egui::Context::default();
        context.set_embed_viewports(false);
        let viewport_id = egui::ViewportId::from_hash_of("open-archive-passwords");
        let (answers, _) = mpsc::channel();
        let mut app = ZargApp {
            open_password_dialog: Some(OpenPasswordDialog {
                rows: Vec::new(),
                answers,
                error: None,
                busy: false,
                presentation_started: Some(0.0),
                presented_at: Some(0.3),
                delayed_focus_done: true,
                centered: false,
            }),
            ..Default::default()
        };
        for (outer_rect, expected_position) in [
            (None, false),
            (
                Some(egui::Rect::from_min_size(
                    egui::pos2(200.0, 100.0),
                    egui::vec2(580.0, 260.0),
                )),
                true,
            ),
            (
                Some(egui::Rect::from_min_size(
                    egui::pos2(300.0, 200.0),
                    egui::vec2(580.0, 260.0),
                )),
                false,
            ),
        ] {
            let mut input = egui::RawInput {
                time: Some(0.5),
                ..Default::default()
            };
            input
                .viewports
                .get_mut(&egui::ViewportId::ROOT)
                .unwrap()
                .outer_rect = Some(egui::Rect::from_min_size(
                egui::pos2(100.0, 80.0),
                egui::vec2(900.0, 700.0),
            ));
            input.viewports.insert(
                viewport_id,
                egui::ViewportInfo {
                    outer_rect,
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
            let positioned = output.viewport_output[&viewport_id]
                .commands
                .iter()
                .any(|command| matches!(command, egui::ViewportCommand::OuterPosition(_)));
            output.drop_without_applying_deltas();
            assert_eq!(positioned, expected_position);
        }
    }

    #[test]
    fn password_dialog_names_share_a_column_without_moving_password_fields() {
        fn collect_text(shape: &egui::Shape, texts: &mut Vec<(String, egui::Pos2)>) {
            match shape {
                egui::Shape::Text(text) => texts.push((text.galley.job.text.clone(), text.pos)),
                egui::Shape::Vec(shapes) => {
                    for shape in shapes {
                        collect_text(shape, texts);
                    }
                }
                _ => {}
            }
        }

        let context = egui::Context::default();
        let (answers, _) = mpsc::channel();
        let rows = || {
            vec![
                OpenPasswordRow {
                    id: 1u32.to_le_bytes(),
                    name: Some("short".to_owned()),
                    encrypted: true,
                    password: String::new(),
                },
                OpenPasswordRow {
                    id: 2u32.to_le_bytes(),
                    name: Some("a_much_longer_commit_name".to_owned()),
                    encrypted: false,
                    password: String::new(),
                },
                OpenPasswordRow {
                    id: 3u32.to_le_bytes(),
                    name: None,
                    encrypted: true,
                    password: String::new(),
                },
            ]
        };
        let mut dialog = OpenPasswordDialog {
            rows: rows(),
            answers,
            error: None,
            busy: false,
            presentation_started: None,
            presented_at: None,
            delayed_focus_done: false,
            centered: false,
        };
        let mut unlock_dialog = UnlockCommitsDialog {
            rows: rows(),
            result: None,
            error: None,
            busy: false,
        };
        for (unlock, width, zoom, dark) in [
            (false, 400.0, 1.0, false),
            (false, 700.0, 2.0, true),
            (true, 400.0, 1.0, false),
            (true, 700.0, 1.0, true),
            (true, 400.0, 2.0, true),
            (true, 700.0, 2.0, false),
        ] {
            context.set_zoom_factor(zoom);
            context.set_visuals(if dark {
                egui::Visuals::dark()
            } else {
                egui::Visuals::light()
            });
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 300.0));
            for frame in 0..3 {
                let output = context.run_ui(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        ..Default::default()
                    },
                    |ui| {
                        if unlock {
                            render_unlock_commits_scroll_area(ui, &mut unlock_dialog);
                        } else {
                            render_open_password_scroll_area(ui, &mut dialog);
                        }
                    },
                );
                if frame == 2 {
                    let mut texts = Vec::new();
                    for shape in &output.shapes {
                        collect_text(&shape.shape, &mut texts);
                    }
                    let position =
                        |text: &str| texts.iter().find(|(value, _)| value == text).unwrap().1;
                    let short = position("short");
                    let long = position("a_much_longer_commit_name");
                    let password = position("Password");
                    let unencrypted = position("Not encrypted");
                    assert!((short.x - long.x).abs() <= 1.0, "{short:?} {long:?}");
                    assert!(short.x > position("Commit 00000001").x);
                    assert!(password.x > short.x);
                    assert!(
                        (password.x - unencrypted.x).abs() <= 8.0,
                        "{password:?} {unencrypted:?}"
                    );
                }
                output.drop_without_applying_deltas();
            }
        }
    }

    #[test]
    fn unlock_dialog_loads_available_commit_name() {
        let directory = tempfile::tempdir().unwrap();
        let archive = directory.path().join("named.zar");
        let input = directory.path().join("input.txt");
        std::fs::write(&input, b"contents").unwrap();
        let archive = archive.to_string_lossy().into_owned();
        operations::create_archive_with_commit_details(
            &archive,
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
        let mut app = ZargApp {
            read_archive: archive,
            ..Default::default()
        };
        app.show_unlock_commits();
        let dialog = app.unlock_commits_dialog.as_ref().unwrap();
        assert!(dialog.rows[0].encrypted);
        assert_eq!(dialog.rows[0].name.as_deref(), Some("named_commit"));
    }

    #[test]
    fn wrong_password_is_marked_only_on_filled_encrypted_fields() {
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

        let context = egui::Context::default();
        let mut rows = vec![
            OpenPasswordRow {
                id: 1u32.to_le_bytes(),
                name: None,
                encrypted: true,
                password: "wrong".to_owned(),
            },
            OpenPasswordRow {
                id: 2u32.to_le_bytes(),
                name: None,
                encrypted: true,
                password: String::new(),
            },
        ];
        let output = context.run_ui(egui::RawInput::default(), |ui| {
            render_rows(ui, &mut rows, false, false, true);
        });
        let mut texts = Vec::new();
        for shape in &output.shapes {
            collect_text(&shape.shape, &mut texts);
        }
        assert_eq!(
            texts
                .iter()
                .filter(|text| text.as_str() == WRONG_PASSWORD_MESSAGE)
                .count(),
            1
        );
        output.drop_without_applying_deltas();
    }

    #[test]
    fn open_password_scrollbar_aligns_with_dialog_edge() {
        let context = egui::Context::default();
        context.all_styles_mut(|style| style.animation_time = 0.0);
        let (answers, _) = mpsc::channel();
        let mut dialog = OpenPasswordDialog {
            rows: (0..20u32)
                .map(|id| OpenPasswordRow {
                    id: id.to_le_bytes(),
                    name: None,
                    encrypted: id == 0,
                    password: String::new(),
                })
                .collect(),
            answers,
            error: None,
            busy: false,
            presentation_started: None,
            presented_at: None,
            delayed_focus_done: false,
            centered: false,
        };
        for width in [500.0, 700.0] {
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 150.0));
            for frame in 0..3 {
                context
                    .run_ui(
                        egui::RawInput {
                            screen_rect: Some(screen),
                            ..Default::default()
                        },
                        |ui| {
                            let right = ui.available_rect_before_wrap().right();
                            let output = render_open_password_scroll_area(ui, &mut dialog);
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
                        },
                    )
                    .drop_without_applying_deltas();
            }
        }
    }

    #[test]
    fn unlock_commits_scrollbar_aligns_with_dialog_edge() {
        let context = egui::Context::default();
        context.all_styles_mut(|style| style.animation_time = 0.0);
        let mut dialog = UnlockCommitsDialog {
            rows: (0..20u32)
                .map(|id| OpenPasswordRow {
                    id: id.to_le_bytes(),
                    name: None,
                    encrypted: id == 0,
                    password: String::new(),
                })
                .collect(),
            result: None,
            error: None,
            busy: false,
        };
        for width in [500.0, 700.0] {
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 150.0));
            for frame in 0..3 {
                context
                    .run_ui(
                        egui::RawInput {
                            screen_rect: Some(screen),
                            ..Default::default()
                        },
                        |ui| {
                            let right = ui.available_rect_before_wrap().right();
                            let output = render_unlock_commits_scroll_area(ui, &mut dialog);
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
                        },
                    )
                    .drop_without_applying_deltas();
            }
        }
    }

    #[test]
    fn unlock_dialog_lists_commits_and_validates_passwords() {
        let directory = tempfile::tempdir().unwrap();
        let archive = directory.path().join("encrypted.zar");
        let input = directory.path().join("input.txt");
        std::fs::write(&input, b"contents").unwrap();
        let archive = archive.to_string_lossy().into_owned();
        operations::create_archive_with_password_progress_and_filters_and_encryption(
            &archive,
            std::slice::from_ref(&input),
            false,
            EncodingOptions::default(),
            Some((
                b"correct password",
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

        let mut app = ZargApp {
            archive: archive.clone(),
            read_archive: archive.clone(),
            ..Default::default()
        };
        app.show_unlock_commits();
        let dialog = app.unlock_commits_dialog.as_ref().unwrap();
        assert_eq!(dialog.rows.len(), 1);
        assert!(dialog.rows[0].encrypted);

        let id = dialog.rows[0].id;
        assert!(
            verify_unlock_passwords(
                &archive,
                BTreeMap::from([(id, "wrong password".to_owned())])
            )
            .is_err()
        );
        assert_eq!(
            verify_unlock_passwords(
                &archive,
                BTreeMap::from([(id, "correct password".to_owned())])
            )
            .unwrap()
            .get(&id)
            .map(String::as_str),
            Some("correct password")
        );
    }

    #[test]
    fn unlock_dialog_includes_encrypted_overlay_commits() {
        let directory = tempfile::tempdir().unwrap();
        let archive = directory.path().join("base.zar");
        let original = directory.path().join("original.txt");
        let added = directory.path().join("added.txt");
        std::fs::write(&original, b"original").unwrap();
        std::fs::write(&added, b"added").unwrap();
        operations::create_archive(archive.to_str().unwrap(), &[original]).unwrap();
        let cache = OverlayCache::new(&archive).unwrap();
        let overlay = cache.path().to_string_lossy().into_owned();
        let archive = archive.to_string_lossy().into_owned();
        let passwords = PasswordSet::new(Some(b"secret".to_vec()));
        operations::add_overlay_with_encoding_progress_and_filters_and_encryption(
            &archive,
            &overlay,
            &[added],
            EncodingOptions::default(),
            None,
            AddInputOptions::default(),
            &FilterSet::default(),
            Some((
                b"secret",
                ContentAead::Aes256Gcm,
                EncryptionScope::HeaderAndData,
            )),
            &passwords,
        )
        .unwrap();
        let mut app = ZargApp {
            archive: archive.clone(),
            read_archive: archive.clone(),
            overlay_cache: Some(cache),
            has_unsaved_changes: true,
            ..Default::default()
        };
        app.show_unlock_commits();
        let dialog = app.unlock_commits_dialog.as_ref().unwrap();
        assert_eq!(dialog.rows.len(), 2);
        let id = dialog.rows[1].id;
        assert!(dialog.rows[1].encrypted);
        assert!(
            verify_unlock_passwords_with_overlay(
                &archive,
                Some(&overlay),
                BTreeMap::from([(id, "wrong".to_owned())]),
            )
            .is_err()
        );
        assert!(
            verify_unlock_passwords_with_overlay(
                &archive,
                Some(&overlay),
                BTreeMap::from([(id, "secret".to_owned())]),
            )
            .is_ok()
        );
    }

    #[test]
    fn same_password_button_is_enabled_only_by_first_encrypted_field() {
        let context = egui::Context::default();
        let (answers, _) = mpsc::channel();
        let mut dialog = OpenPasswordDialog {
            rows: vec![
                OpenPasswordRow {
                    id: 1u32.to_le_bytes(),
                    name: None,
                    encrypted: false,
                    password: String::new(),
                },
                OpenPasswordRow {
                    id: 2u32.to_le_bytes(),
                    name: None,
                    encrypted: true,
                    password: String::new(),
                },
                OpenPasswordRow {
                    id: 3u32.to_le_bytes(),
                    name: None,
                    encrypted: true,
                    password: "other".to_owned(),
                },
            ],
            answers,
            error: None,
            busy: false,
            presentation_started: None,
            presented_at: None,
            delayed_focus_done: false,
            centered: false,
        };
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 400.0));
        fn frame(
            context: &egui::Context,
            dialog: &mut OpenPasswordDialog,
            screen: egui::Rect,
            events: Vec<egui::Event>,
        ) -> egui::Response {
            let mut response = None;
            context
                .run_ui(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        response =
                            Some(render_rows(ui, &mut dialog.rows, dialog.busy, false, false));
                        if response.as_ref().is_some_and(egui::Response::clicked) {
                            dialog.copy_first_password();
                        }
                    },
                )
                .drop_without_applying_deltas();
            response.unwrap()
        }
        assert!(!frame(&context, &mut dialog, screen, vec![]).enabled());
        dialog.rows[1].password = "first".to_owned();
        let response = frame(&context, &mut dialog, screen, vec![]);
        assert!(response.enabled());
        let pos = response.rect.center();
        for pressed in [true, false] {
            frame(
                &context,
                &mut dialog,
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
        assert_eq!(dialog.rows[2].password, "first");
        assert!(dialog.rows[0].password.is_empty());
        assert_eq!(dialog.passwords().len(), 2);
    }
}
