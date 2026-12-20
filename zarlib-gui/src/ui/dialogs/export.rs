use super::super::*;
use zeroize::Zeroizing;

pub(in crate::ui) struct ExportDialog {
    destination: String,
    format: operations::ExportFormat,
    compression_method: operations::ExportCompressionMethod,
    seven_zip_filter: Option<operations::SevenZipFilter>,
    compression_level: u8,
    collision: usize,
    existing: usize,
    password: Zeroizing<String>,
    browse_receiver: Option<std::sync::mpsc::Receiver<Option<PathBuf>>>,
}

impl ExportDialog {
    pub(in crate::ui) fn new(archive: &str) -> Self {
        let format = operations::ExportFormat::Zip;
        let compression_method = operations::ExportCompressionMethod::default_for(format);
        let destination = path_with_format(Path::new(archive), format, compression_method)
            .to_string_lossy()
            .into_owned();
        Self {
            destination,
            format,
            compression_method,
            seven_zip_filter: None,
            compression_level: 6,
            collision: 0,
            existing: 0,
            password: Zeroizing::new(String::new()),
            browse_receiver: None,
        }
    }

    fn validation_error(&self) -> Option<&'static str> {
        if self.destination.trim().is_empty() {
            Some("Choose a destination file.")
        } else if operations::ExportFormat::from_path(Path::new(self.destination.trim())).ok()
            != Some(self.format)
        {
            Some("The destination suffix must match the selected archive type.")
        } else if !self.compression_method.is_supported_for(self.format) {
            Some("The selected compression method is not supported by this archive type.")
        } else if !self
            .compression_method
            .matches_output_path(self.format, Path::new(self.destination.trim()))
        {
            Some("The destination suffix must match the selected compression method.")
        } else if self.seven_zip_filter.is_some()
            && self.format != operations::ExportFormat::SevenZip
        {
            Some("Preprocessing filters are available only for 7-Zip archives.")
        } else if !self.password.is_empty() && !self.format.supports_password() {
            Some("Password encryption is available only for ZIP, 7-Zip, and RAR archives.")
        } else {
            None
        }
    }

    fn destination_exists(&self) -> bool {
        Path::new(self.destination.trim()).is_file()
    }

    fn existing_destination_message(&self) -> Option<&'static str> {
        if !self.destination_exists() {
            return None;
        }
        Some(match existing_policy(self.existing) {
            ExistingPolicy::Overwrite => "This file already exists and will be overwritten.",
            ExistingPolicy::Skip => "This file already exists; export will be skipped.",
            ExistingPolicy::Error => "This file already exists; export will fail.",
            ExistingPolicy::Ask => {
                "This file already exists; you will be asked before overwriting."
            }
        })
    }
}

fn path_with_format(
    path: &Path,
    format: operations::ExportFormat,
    method: operations::ExportCompressionMethod,
) -> PathBuf {
    let filename = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("archive");
    let lowercase = filename.to_ascii_lowercase();
    let suffixes = [
        ".tar.gz",
        ".tar.bz2",
        ".tar.xz",
        ".tar.lzma",
        ".tar.zst",
        ".tar",
        ".zip",
        ".7z",
        ".rar",
    ];
    let stem = suffixes
        .iter()
        .find_map(|suffix| {
            lowercase
                .ends_with(suffix)
                .then(|| &filename[..filename.len() - suffix.len()])
        })
        .or_else(|| path.file_stem().and_then(|name| name.to_str()))
        .unwrap_or("archive");
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new(""))
        .join(format!("{stem}{}", method.output_suffix(format)))
}

impl ZargApp {
    pub(in crate::ui) fn render_export_dialog(&mut self, context: &egui::Context) {
        self.poll_export_browse(context);
        let can_export_archive = self.can_export_archive() && !self.busy;
        let viewport_id = egui::ViewportId::from_hash_of("export-dialog");
        let size_key = "export";
        let size = self.dialog_size(size_key, [600.0, 450.0]);
        let Some(dialog) = self.export_dialog.as_mut() else {
            return;
        };
        let mut actual_size = None;
        let mut open = true;
        let mut browse = false;
        let mut export = false;
        let icons = &self.icons;
        let validation_error = dialog.validation_error();
        let browse_pending = dialog.browse_receiver.is_some();
        let can_submit = can_export_archive && !browse_pending && validation_error.is_none();
        context.show_viewport_immediate(
            viewport_id,
            Self::centered_dialog_viewport_builder_with_topmost(
                context,
                viewport_id,
                "Export",
                size,
                true,
                false,
            )
            .with_app_id("zarg-export"),
            |ui, _class| {
                ui.painter().rect_filled(
                    ui.max_rect(),
                    0.0,
                    ui.visuals().window_fill().to_opaque(),
                );
                actual_size = Self::viewport_inner_size(ui.ctx());
                if ui.ctx().input(|input| input.viewport().close_requested())
                    || ui.ctx().input(|input| input.key_pressed(egui::Key::Escape))
                {
                    open = false;
                }
                egui::Panel::bottom("export-actions")
                    .frame(egui::Frame::new().inner_margin(3))
                    .show_separator_line(false)
                    .show(ui, |ui| {
                        ui.separator();
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if close_or_cancel(
                                icon_button(ui, icons, UiIcon::Cancel, "Cancel", true),
                                true,
                            ) {
                                open = false;
                            }
                            if icon_button(ui, icons, UiIcon::Confirm, "Export", can_submit)
                                .clicked()
                            {
                                export = true;
                            }
                        });
                    });
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().inner_margin(8))
                    .show(ui, |ui| {
                        egui::ScrollArea::vertical()
                            .id_salt("export-form-scroll")
                            .show(ui, |ui| {
                                ui.add_enabled_ui(can_export_archive, |ui| {
                                    ui.label("Destination file");
                                    ui.horizontal(|ui| {
                                        let width = (ui.available_width() - 108.0).max(80.0);
                                        ui.add_sized(
                                            [width, ui.spacing().interact_size.y],
                                            egui::TextEdit::singleline(&mut dialog.destination),
                                        );
                                        if icon_button(
                                            ui,
                                            icons,
                                            UiIcon::Browse,
                                            "Browse...",
                                            !browse_pending,
                                        )
                                        .clicked()
                                        {
                                            browse = true;
                                        }
                                    });
                                    if let Some(message) = dialog.existing_destination_message() {
                                        ui.colored_label(ui.visuals().warn_fg_color, message);
                                    }
                                    ui.add_space(6.0);
                                    let mut format_changed = false;
                                    Self::render_combo_row(ui, "Archive type", |ui| {
                                        egui::ComboBox::from_id_salt("export-format")
                                            .selected_text(dialog.format.label())
                                            .show_ui(ui, |ui| {
                                                for format in operations::ExportFormat::ALL {
                                                    format_changed |= ui
                                                        .selectable_value(
                                                            &mut dialog.format,
                                                            format,
                                                            format.label(),
                                                        )
                                                        .changed();
                                                }
                                            });
                                    });
                                    if format_changed {
                                        dialog.compression_method =
                                            operations::ExportCompressionMethod::default_for(
                                                dialog.format,
                                            );
                                        if !dialog.destination.trim().is_empty() {
                                            dialog.destination = path_with_format(
                                                Path::new(dialog.destination.trim()),
                                                dialog.format,
                                                dialog.compression_method,
                                            )
                                            .to_string_lossy()
                                            .into_owned();
                                        }
                                        if dialog.format != operations::ExportFormat::SevenZip {
                                            dialog.seven_zip_filter = None;
                                        }
                                    }
                                    if format_changed && !dialog.format.supports_password() {
                                        dialog.password.clear();
                                    }
                                    let mut compression_changed = false;
                                    Self::render_combo_row(ui, "Compression method", |ui| {
                                        egui::ComboBox::from_id_salt("export-compression-method")
                                            .selected_text(dialog.compression_method.label())
                                            .show_ui(ui, |ui| {
                                                for method in
                                                    operations::ExportCompressionMethod::choices(
                                                        dialog.format,
                                                    )
                                                {
                                                    compression_changed |= ui
                                                        .selectable_value(
                                                            &mut dialog.compression_method,
                                                            *method,
                                                            method.label(),
                                                        )
                                                        .changed();
                                                }
                                            });
                                    });
                                    if compression_changed && !dialog.destination.trim().is_empty()
                                    {
                                        dialog.destination = path_with_format(
                                            Path::new(dialog.destination.trim()),
                                            dialog.format,
                                            dialog.compression_method,
                                        )
                                        .to_string_lossy()
                                        .into_owned();
                                    }
                                    if dialog.format == operations::ExportFormat::SevenZip {
                                        let mut selected_filter = dialog.seven_zip_filter;
                                        Self::render_combo_row(ui, "7z filter", |ui| {
                                            egui::ComboBox::from_id_salt("export-7z-filter")
                                                .selected_text(
                                                    selected_filter
                                                        .map_or("None", |filter| filter.label()),
                                                )
                                                .show_ui(ui, |ui| {
                                                    ui.selectable_value(
                                                        &mut selected_filter,
                                                        None,
                                                        "None",
                                                    );
                                                    for filter in operations::SevenZipFilter::ALL {
                                                        ui.selectable_value(
                                                            &mut selected_filter,
                                                            Some(filter),
                                                            filter.label(),
                                                        );
                                                    }
                                                });
                                        });
                                        dialog.seven_zip_filter = selected_filter;
                                    }
                                    Self::render_combo_row(ui, "Compression level", |ui| {
                                        egui::ComboBox::from_id_salt("export-compression-level")
                                            .selected_text(dialog.compression_level.to_string())
                                            .show_ui(ui, |ui| {
                                                for level in 0..=9 {
                                                    ui.selectable_value(
                                                        &mut dialog.compression_level,
                                                        level,
                                                        level.to_string(),
                                                    );
                                                }
                                            });
                                    });
                                    Self::render_combo_row(ui, "Case collision policy", |ui| {
                                        egui::ComboBox::from_id_salt(
                                            "export-case-collision-policy",
                                        )
                                        .selected_text(
                                            ["Error", "Latest", "First", "Rename", "Ask"]
                                                [dialog.collision],
                                        )
                                        .show_ui(
                                            ui,
                                            |ui| {
                                                for (index, label) in
                                                    ["Error", "Latest", "First", "Rename", "Ask"]
                                                        .into_iter()
                                                        .enumerate()
                                                {
                                                    ui.selectable_value(
                                                        &mut dialog.collision,
                                                        index,
                                                        label,
                                                    );
                                                }
                                            },
                                        );
                                    });
                                    Self::render_combo_row(ui, "Existing file policy", |ui| {
                                        egui::ComboBox::from_id_salt("export-existing-file-policy")
                                            .selected_text(
                                                ["Overwrite", "Skip", "Error", "Ask"]
                                                    [dialog.existing],
                                            )
                                            .show_ui(ui, |ui| {
                                                for (index, label) in
                                                    ["Overwrite", "Skip", "Error", "Ask"]
                                                        .into_iter()
                                                        .enumerate()
                                                {
                                                    ui.selectable_value(
                                                        &mut dialog.existing,
                                                        index,
                                                        label,
                                                    );
                                                }
                                            });
                                    });
                                    ui.label("Password");
                                    ui.add_enabled_ui(dialog.format.supports_password(), |ui| {
                                        ui.add(
                                            egui::TextEdit::singleline(&mut *dialog.password)
                                                .desired_width(ui.available_width())
                                                .password(true)
                                                .hint_text("Optional password"),
                                        );
                                    });
                                    if !dialog.format.supports_password() {
                                        ui.weak("TAR archives do not support password encryption.");
                                    }
                                    if let Some(error) = validation_error {
                                        ui.colored_label(ui.visuals().error_fg_color, error);
                                    }
                                });
                            });
                        if !can_export_archive {
                            ui.colored_label(
                                ui.visuals().error_fg_color,
                                "An idle, open ZAR archive is required.",
                            );
                        }
                    });
            },
        );
        self.record_dialog_size(size_key, actual_size);
        if !open {
            self.export_dialog = None;
            return;
        }
        if browse {
            self.browse_export_destination(context);
        }
        if export && let Some(dialog) = self.export_dialog.take() {
            self.start_export(
                PathBuf::from(dialog.destination),
                dialog.compression_level,
                dialog.compression_method,
                dialog.seven_zip_filter,
                dialog.password,
                (
                    collision_policy(dialog.collision),
                    existing_policy(dialog.existing),
                ),
            );
        }
    }

    fn poll_export_browse(&mut self, context: &egui::Context) {
        let Some(dialog) = self.export_dialog.as_mut() else {
            return;
        };
        let Some(receiver) = &dialog.browse_receiver else {
            return;
        };
        match receiver.try_recv() {
            Ok(Some(path)) => {
                dialog.destination =
                    path_with_format(&path, dialog.format, dialog.compression_method)
                        .to_string_lossy()
                        .into_owned();
                dialog.browse_receiver = None;
            }
            Ok(None) | Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                dialog.browse_receiver = None;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                context.request_repaint_after(std::time::Duration::from_millis(100));
            }
        }
    }

    fn browse_export_destination(&mut self, context: &egui::Context) {
        let Some(dialog) = self.export_dialog.as_mut() else {
            return;
        };
        if dialog.browse_receiver.is_some() {
            return;
        }
        let format = dialog.format;
        let method = dialog.compression_method;
        let current = PathBuf::from(dialog.destination.trim());
        let directory = current
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .map(Path::to_path_buf);
        let filename = current
            .file_name()
            .and_then(|name| name.to_str())
            .map(str::to_owned);
        let label = format.label().to_owned();
        let extension = method
            .output_suffix(format)
            .trim_start_matches('.')
            .to_owned();
        let (sender, receiver) = std::sync::mpsc::channel();
        dialog.browse_receiver = Some(receiver);
        let context = context.clone();
        std::thread::spawn(move || {
            let mut picker = rfd::FileDialog::new().add_filter(&label, &[extension.as_str()]);
            if let Some(directory) = directory {
                picker = picker.set_directory(directory);
            }
            if let Some(filename) = filename {
                picker = picker.set_file_name(filename);
            }
            let _ = sender.send(picker.save_file());
            context.request_repaint();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn selecting_export_type_replaces_compound_suffix() {
        assert_eq!(
            path_with_format(
                Path::new("backup.tar.gz"),
                operations::ExportFormat::SevenZip,
                operations::ExportCompressionMethod::Lzma2,
            ),
            PathBuf::from("backup.7z")
        );
        assert_eq!(
            path_with_format(
                Path::new("backup.zip"),
                operations::ExportFormat::Tar,
                operations::ExportCompressionMethod::Xz,
            ),
            PathBuf::from("backup.tar.xz")
        );
        assert_eq!(
            path_with_format(
                Path::new("backup.tar.gz"),
                operations::ExportFormat::Tar,
                operations::ExportCompressionMethod::Lzma,
            ),
            PathBuf::from("backup.tar.lzma")
        );
        assert_eq!(
            path_with_format(
                Path::new("backup.rar"),
                operations::ExportFormat::Zip,
                operations::ExportCompressionMethod::Deflate,
            ),
            PathBuf::from("backup.zip")
        );
    }

    #[test]
    fn tar_export_rejects_a_password() {
        let mut dialog = ExportDialog::new("archive.zar");
        dialog.format = operations::ExportFormat::Tar;
        dialog.compression_method = operations::ExportCompressionMethod::Gzip;
        dialog.destination = "archive.tar.gz".to_owned();
        dialog.password.push_str("secret");
        assert!(dialog.validation_error().unwrap().contains("only for ZIP"));
    }

    #[test]
    fn destination_exists_only_for_existing_files() {
        let directory = tempfile::tempdir().unwrap();
        let destination = directory.path().join("archive.zip");
        let mut dialog = ExportDialog::new("archive.zar");
        dialog.destination = destination.to_string_lossy().into_owned();
        assert!(!dialog.destination_exists());

        std::fs::write(&destination, b"existing archive").unwrap();
        assert!(dialog.destination_exists());
    }

    #[test]
    fn export_policy_defaults_mappings_and_destination_messages() {
        let mut dialog = ExportDialog::new("archive.zar");
        assert_eq!(collision_policy(dialog.collision), CollisionPolicy::Error);
        assert_eq!(existing_policy(dialog.existing), ExistingPolicy::Overwrite);

        dialog.collision = 3;
        dialog.existing = 1;
        assert_eq!(collision_policy(dialog.collision), CollisionPolicy::Rename);
        assert_eq!(existing_policy(dialog.existing), ExistingPolicy::Skip);

        let directory = tempfile::tempdir().unwrap();
        let destination = directory.path().join("existing.zip");
        std::fs::write(&destination, b"existing").unwrap();
        dialog.destination = destination.to_string_lossy().into_owned();
        assert_eq!(
            dialog.existing_destination_message(),
            Some("This file already exists; export will be skipped.")
        );
        dialog.existing = 2;
        assert_eq!(
            dialog.existing_destination_message(),
            Some("This file already exists; export will fail.")
        );
        dialog.existing = 3;
        assert_eq!(
            dialog.existing_destination_message(),
            Some("This file already exists; you will be asked before overwriting.")
        );
        dialog.existing = 0;
        assert_eq!(
            dialog.existing_destination_message(),
            Some("This file already exists and will be overwritten.")
        );
    }

    #[test]
    fn export_dialog_renders_policy_controls_and_selected_warning() {
        let directory = tempfile::tempdir().unwrap();
        let destination = directory.path().join("existing.zip");
        std::fs::write(&destination, b"existing").unwrap();
        let mut dialog = ExportDialog::new("archive.zar");
        dialog.destination = destination.to_string_lossy().into_owned();
        dialog.collision = 3;
        dialog.existing = 1;
        let mut app = ZargApp {
            export_dialog: Some(dialog),
            ..Default::default()
        };
        let context = egui::Context::default();
        let input = || egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1000.0, 900.0),
            )),
            ..Default::default()
        };
        context
            .run_ui(input(), |ui| app.render_export_dialog(ui.ctx()))
            .drop_without_applying_deltas();
        let output = context.run_ui(input(), |ui| app.render_export_dialog(ui.ctx()));
        let mut texts = Vec::new();
        for shape in &output.shapes {
            collect_text(&shape.shape, &mut texts);
        }
        output.drop_without_applying_deltas();
        for expected in [
            "Case collision policy",
            "Existing file policy",
            "Rename",
            "Skip",
            "This file already exists; export will be skipped.",
        ] {
            assert!(
                texts.iter().any(|text| text == expected),
                "missing {expected:?}"
            );
        }
    }

    #[test]
    fn export_viewport_is_not_always_on_top() {
        let context = egui::Context::default();
        let output = context.run_ui(egui::RawInput::default(), |ui| {
            let builder = ZargApp::centered_dialog_viewport_builder_with_topmost(
                ui.ctx(),
                egui::ViewportId::from_hash_of("export-dialog-test"),
                "Export",
                [600.0, 300.0],
                true,
                false,
            );
            assert_ne!(
                builder.window_level,
                Some(egui::viewport::WindowLevel::AlwaysOnTop)
            );
        });
        output.drop_without_applying_deltas();
    }
}
