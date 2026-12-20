use std::io::{self, IsTerminal, Seek, Write};
use std::process::ExitCode;
mod args;
mod config;
mod grep_shell;
use args::{Cli, Command};
use indicatif::{ProgressBar, ProgressDrawTarget, ProgressStyle};
use std::path::{Path, PathBuf};
#[cfg(feature = "mimalloc")]
#[global_allocator]
static GLOBAL_ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;
#[cfg(unix)]
use std::os::fd::AsRawFd;
#[cfg(test)]
use std::{collections::HashMap, fs::File};
use zarlib::operations::*;
#[cfg(test)]
use zarlib::*;
use zarlib::{ArchivePath, CommitValidationLimits, ContentAead, EncryptionScope, TocChange};
use zeroize::Zeroizing;

#[cfg(unix)]
struct TerminalEchoGuard {
    fd: libc::c_int,
    original: libc::termios,
}

#[cfg(unix)]
impl Drop for TerminalEchoGuard {
    fn drop(&mut self) {
        // Best-effort restoration also runs when reading the password fails.
        unsafe {
            libc::tcsetattr(self.fd, libc::TCSAFLUSH, &self.original);
        }
    }
}

#[cfg(unix)]
fn prompt_password(prompt: &str) -> Result<String, Box<dyn std::error::Error>> {
    if !io::stdin().is_terminal() {
        return Err("password entry requires an interactive terminal".into());
    }
    let fd = io::stdin().as_raw_fd();
    let mut original = std::mem::MaybeUninit::<libc::termios>::uninit();
    if unsafe { libc::tcgetattr(fd, original.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error().into());
    }
    let original = unsafe { original.assume_init() };
    let mut hidden = original;
    hidden.c_lflag &= !libc::ECHO;
    if unsafe { libc::tcsetattr(fd, libc::TCSAFLUSH, &hidden) } != 0 {
        return Err(io::Error::last_os_error().into());
    }
    let _echo_guard = TerminalEchoGuard { fd, original };
    eprint!("{prompt}");
    io::stderr().flush()?;
    let mut password = String::new();
    io::stdin().read_line(&mut password)?;
    eprintln!();
    while password.ends_with(['\n', '\r']) {
        password.pop();
    }
    if password.is_empty() {
        return Err("password must not be empty".into());
    }
    Ok(password)
}

#[cfg(not(unix))]
fn prompt_password(_prompt: &str) -> Result<String, Box<dyn std::error::Error>> {
    Err("password entry without terminal echo is not supported on this platform".into())
}

fn read_password_stdin() -> Result<String, Box<dyn std::error::Error>> {
    if io::stdin().is_terminal() {
        return Err("password from standard input requires redirected input".into());
    }
    let mut password = String::new();
    io::stdin().read_line(&mut password)?;
    while password.ends_with(['\n', '\r']) {
        password.pop();
    }
    if password.is_empty() {
        return Err("password must not be empty".into());
    }
    Ok(password)
}

fn prompt_password_set(
    default_prompt: bool,
    commit_ids: &[String],
) -> Result<PasswordSet, Box<dyn std::error::Error>> {
    let commit_ids = parse_password_commit_ids(commit_ids)?;
    let default = default_prompt
        .then(|| prompt_password("Default archive password: "))
        .transpose()?
        .map(String::into_bytes);
    let mut passwords = PasswordSet::new(default);
    for (id, value) in commit_ids {
        let password = prompt_password(&format!("Password for commit {value}: "))?;
        passwords.insert_for_commit(id, password.into_bytes());
    }
    Ok(passwords)
}

#[allow(clippy::type_complexity)]
fn parse_password_commit_ids(
    commit_ids: &[String],
) -> Result<Vec<([u8; 4], &str)>, Box<dyn std::error::Error>> {
    let mut seen = std::collections::BTreeSet::new();
    commit_ids
        .iter()
        .map(|value| {
            let id = parse_commit_id(value)?;
            if !seen.insert(id) {
                return Err(
                    format!("password for commit {value} was specified more than once").into(),
                );
            }
            Ok((id, value.as_str()))
        })
        .collect::<Result<Vec<_>, Box<dyn std::error::Error>>>()
}

struct ReplacedFile {
    path: ArchivePath,
    previous_commit: [u8; 4],
    replacing_commit: [u8; 4],
}

#[derive(Default)]
struct ListDiagnostics {
    replaced_files: Vec<ReplacedFile>,
    skipped_commits: Vec<[u8; 4]>,
}

fn list_diagnostics(
    archive: &str,
    to: Option<&str>,
    passwords: &PasswordSet,
) -> Result<ListDiagnostics, Box<dyn std::error::Error>> {
    list_diagnostics_selected(archive, to, passwords, None)
}

fn list_diagnostics_selected(
    archive: &str,
    to: Option<&str>,
    passwords: &PasswordSet,
    selected: Option<&[[u8; 4]]>,
) -> Result<ListDiagnostics, Box<dyn std::error::Error>> {
    let requested_id = to.map(parse_commit_id).transpose()?;
    let mut file = std::fs::File::open(archive)?;
    let mut header_offset = zarlib::ContainerHeader::read_from(&mut file)?.first_header_offset;
    let limits = CommitValidationLimits::default();
    let mut matches = 0_u32;
    let mut stopped_at_to = false;
    let mut active_files = std::collections::BTreeMap::<ArchivePath, [u8; 4]>::new();
    let mut diagnostics = ListDiagnostics::default();

    while header_offset != 0 {
        let (commit_header, _, next_header_offset) =
            read_commit_at_offset(&mut file, header_offset, limits)?;
        if requested_id == Some(commit_header.commit_id) {
            matches += 1;
            if matches > 1 {
                return Err("--to commit ID is ambiguous".into());
            }
        }
        if !stopped_at_to {
            file.seek(std::io::SeekFrom::Start(header_offset))?;
            let (validated, _) = read_header_with_passwords(&mut file, limits, passwords)?;
            if selected.is_some_and(|ids| !ids.contains(&validated.commit_header.commit_id)) {
                header_offset = next_header_offset;
                continue;
            }
            if let Some(header) = validated.logical_header {
                for change in header.changes {
                    match change {
                        TocChange::PutFile { path, .. } | TocChange::PutHardLink { path, .. } => {
                            if let Some(previous_commit) =
                                active_files.insert(path.clone(), validated.commit_header.commit_id)
                                && previous_commit != validated.commit_header.commit_id
                            {
                                diagnostics.replaced_files.push(ReplacedFile {
                                    path,
                                    previous_commit,
                                    replacing_commit: validated.commit_header.commit_id,
                                });
                            }
                        }
                        TocChange::PutDirectory { path }
                        | TocChange::PutSymlink { path, .. }
                        | TocChange::PutWindowsReparsePoint { path, .. }
                        | TocChange::PutNamedPipe { path }
                        | TocChange::PutUnixSocket { path }
                        | TocChange::PutDevice { path, .. }
                        | TocChange::RemoveFile { path } => {
                            active_files.remove(&path);
                        }
                        TocChange::RemoveDirectory { path } => {
                            active_files.retain(|existing, _| {
                                existing != &path
                                    && !existing
                                        .as_str()
                                        .strip_prefix(path.as_str())
                                        .is_some_and(|suffix| suffix.starts_with('/'))
                            });
                        }
                    }
                }
            } else if validated.encryption.is_header_encrypted() {
                diagnostics
                    .skipped_commits
                    .push(validated.commit_header.commit_id);
            } else {
                return Err("commit header is missing its logical header".into());
            }
        }
        if requested_id == Some(commit_header.commit_id) {
            stopped_at_to = true;
        }
        header_offset = next_header_offset;
    }

    if requested_id.is_some() && matches == 0 {
        return Err("--to commit ID was not found".into());
    }
    Ok(diagnostics)
}

fn render_list_diagnostics(diagnostics: &ListDiagnostics) -> String {
    let mut output = String::new();
    if !diagnostics.replaced_files.is_empty() {
        output.push_str("Files replaced by newer commits:\n");
        for replaced in &diagnostics.replaced_files {
            output.push_str(&format!(
                "  {} (commit {} replaced by commit {})",
                replaced.path,
                format_commit_id(&replaced.previous_commit),
                format_commit_id(&replaced.replacing_commit)
            ));
            output.push('\n');
        }
    }
    if !diagnostics.skipped_commits.is_empty() {
        output.push_str("Ignored commits (password not provided):\n");
        for commit_id in &diagnostics.skipped_commits {
            output.push_str(&format!("  {}\n", format_commit_id(commit_id)));
        }
    }
    output
}

fn parse_content_aead(value: &str) -> Result<ContentAead, Box<dyn std::error::Error>> {
    match value {
        "aes-256-gcm" => Ok(ContentAead::Aes256Gcm),
        "chacha20-poly1305" => Ok(ContentAead::ChaCha20Poly1305),
        _ => Err(format!("unsupported AEAD algorithm: {value}").into()),
    }
}

fn parse_encryption_scope(value: &str) -> Result<EncryptionScope, Box<dyn std::error::Error>> {
    match value {
        "data" => Ok(EncryptionScope::Data),
        "header" => Ok(EncryptionScope::Header),
        "header-and-data" => Ok(EncryptionScope::HeaderAndData),
        _ => Err(format!("unsupported encryption scope: {value}").into()),
    }
}

fn recheck_block_checksums(
    mode: args::ChecksumRecheck,
    archive: &std::path::Path,
    progress: &dyn Progress,
) -> bool {
    match mode {
        args::ChecksumRecheck::Always => true,
        args::ChecksumRecheck::Never => false,
        args::ChecksumRecheck::Auto => match extraction_needs_checksum_recheck(archive) {
            Ok(recheck) => recheck,
            Err(error) => {
                progress.warning(&format!(
                    "Cannot determine filesystem for {}: {error}; rechecking block checksums",
                    archive.display()
                ));
                true
            }
        },
    }
}

fn main() -> ExitCode {
    match args::parse_from_env() {
        Ok(cli) => match execute(cli) {
            Ok(code) => ExitCode::from(code),
            Err(error) => {
                eprintln!("zarc: {error}");
                ExitCode::from(classify_exit_code(error.as_ref()))
            }
        },
        Err(error) => {
            let code = error.exit_code() as u8;
            let is_help = matches!(
                error.kind(),
                clap::error::ErrorKind::DisplayHelp | clap::error::ErrorKind::DisplayVersion
            );
            let _ = error.print();
            if is_help {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(code)
            }
        }
    }
}

fn error_chain_contains<T: std::error::Error + 'static>(
    error: &(dyn std::error::Error + 'static),
) -> bool {
    let mut current = Some(error);
    while let Some(error) = current {
        if error.downcast_ref::<T>().is_some() {
            return true;
        }
        current = error.source();
    }
    false
}

fn classify_exit_code(error: &(dyn std::error::Error + 'static)) -> u8 {
    if error
        .downcast_ref::<zarlib::operations::StrictModeWarning>()
        .is_some()
    {
        return 6;
    }
    if error_chain_contains::<io::Error>(error) {
        return 3;
    }
    if error_chain_contains::<zarlib::FramingError>(error) {
        return 4;
    }
    if error.downcast_ref::<clap::Error>().is_some() {
        return 2;
    }
    let message = error.to_string();
    if message.starts_with("usage:")
        || message.starts_with("unsupported ")
        || message.starts_with("invalid ")
        || message.starts_with("duplicate option")
        || message.contains(" requires ")
    {
        2
    } else {
        4
    }
}

#[cfg(test)]
fn run(args: impl Iterator<Item = String>) -> Result<u8, Box<dyn std::error::Error>> {
    use clap::Parser;
    let cli = Cli::try_parse_from(std::iter::once("zarc".to_owned()).chain(args))?;
    execute(cli)
}

struct CliProgress {
    enabled: bool,
    bar: std::sync::Mutex<Option<ProgressBar>>,
    total_bytes: std::sync::atomic::AtomicU64,
    summary_action: &'static str,
}

impl CliProgress {
    fn new(enabled: bool) -> Self {
        Self {
            enabled,
            bar: std::sync::Mutex::new(enabled.then(|| Self::make_bar(false))),
            total_bytes: std::sync::atomic::AtomicU64::new(0),
            summary_action: "Add",
        }
    }

    fn new_labelled(prefix: &str) -> Self {
        let progress = Self::make_bar(true);
        progress.set_prefix(prefix.to_owned());
        Self {
            enabled: true,
            bar: std::sync::Mutex::new(Some(progress)),
            total_bytes: std::sync::atomic::AtomicU64::new(0),
            summary_action: "Convert",
        }
    }

    fn make_bar(labelled: bool) -> ProgressBar {
        let progress = ProgressBar::with_draw_target(Some(0), ProgressDrawTarget::hidden());
        progress.set_style(
            ProgressStyle::with_template(
                if labelled {
                    "{prefix:<22} [{elapsed_precise}] [{bar:40.cyan}] {binary_bytes}/{binary_total_bytes} ({binary_bytes_per_sec}, {eta})"
                } else {
                    "[{elapsed_precise}] [{bar:40.cyan}] {binary_bytes}/{binary_total_bytes} ({binary_bytes_per_sec}, {eta})"
                },
            )
            .expect("static progress template is valid")
            .progress_chars("##>-"),
        );
        progress
    }

    fn bar(&self) -> Option<ProgressBar> {
        self.bar.lock().ok().and_then(|bar| bar.clone())
    }

    /// Finishes the current phase bar (keeping it visible) and starts a new one.
    fn next_phase(&self, message: &str, total: u64) -> Option<ProgressBar> {
        let mut guard = self.bar.lock().ok()?;
        let previous = guard.take()?;
        if previous.position() > 0 {
            previous.set_position(previous.length().unwrap_or(0));
            previous.finish();
        } else {
            previous.finish_and_clear();
        }
        let progress = Self::make_bar(true);
        progress.set_prefix(message.to_owned());
        progress.set_length(total);
        if message != "Planning extraction" {
            progress.set_draw_target(ProgressDrawTarget::stderr_with_hz(5));
            progress.enable_steady_tick(std::time::Duration::from_millis(200));
        }
        *guard = Some(progress.clone());
        Some(progress)
    }

    fn total_bytes(&self) -> u64 {
        self.total_bytes.load(std::sync::atomic::Ordering::Relaxed)
    }

    fn print_summary(&self, action: &str, summary: &InputSummary) {
        if self.enabled {
            for line in format_summary_lines(action, summary) {
                eprintln!("{line}");
            }
        }
    }
}

fn parse_overwrite_decision(answer: &str) -> OverwriteDecision {
    match answer.trim().to_ascii_lowercase().as_str() {
        "y" | "yes" => OverwriteDecision::Yes,
        "a" | "always" => OverwriteDecision::Always,
        "n" | "no" => OverwriteDecision::No,
        "never" => OverwriteDecision::Never,
        _ => OverwriteDecision::No,
    }
}

fn format_summary_lines(action: &str, summary: &InputSummary) -> Vec<String> {
    let mut lines = Vec::new();
    if summary.files > 0 || summary.directories > 0 {
        lines.push(format!(
            "{action}: {} file(s) and {} dir(s) with {} total",
            summary.files,
            summary.directories,
            display_size(summary.total_bytes)
        ));
    }
    if summary.empty_files > 0
        || summary.tiny_files > 0
        || summary.small_files > 0
        || summary.big_files > 0
    {
        lines.push(format!(
            "File Groups: {} empty, {} tiny, {} small, {} big",
            summary.empty_files, summary.tiny_files, summary.small_files, summary.big_files,
        ));
    }
    if summary.symlinks > 0 || summary.named_pipes > 0 || summary.devices > 0 {
        lines.push(format!(
            "Special Files: {} symlinks, {} pipes, {} devices",
            summary.symlinks, summary.named_pipes, summary.devices
        ));
    }
    lines
}
impl Progress for CliProgress {
    fn message(&self, message: &str) {
        if let Some(progress) = self.bar() {
            progress.set_message(message.to_owned());
        }
    }
    fn add_summary(&self, summary: &InputSummary) {
        self.total_bytes
            .store(summary.total_bytes, std::sync::atomic::Ordering::Relaxed);
        self.print_summary(self.summary_action, summary);
    }
    fn extract_summary(&self, summary: &InputSummary) {
        self.print_summary("Extract", summary);
    }
    fn set_total(&self, total: u64) {
        self.total_bytes
            .store(total, std::sync::atomic::Ordering::Relaxed);
        if let Some(progress) = self.bar() {
            progress.set_length(total);
            if total > 0 {
                progress.set_draw_target(ProgressDrawTarget::stderr_with_hz(5));
                progress.enable_steady_tick(std::time::Duration::from_millis(200));
            }
        }
    }
    fn start_phase(&self, message: &str, total: u64) {
        self.total_bytes
            .store(total, std::sync::atomic::Ordering::Relaxed);
        self.next_phase(message, total);
    }
    fn reset_phase(&self, message: &str, total: u64) {
        self.next_phase(message, total);
    }
    fn advance(&self, amount: u64) {
        if amount == 0 {
            return;
        }
        if let Some(progress) = self.bar() {
            progress.inc(amount);
        }
    }
    fn warning(&self, message: &str) {
        eprintln!("{message}");
    }
    fn is_interactive(&self) -> bool {
        io::stdin().is_terminal()
    }
    fn confirm_overwrite(
        &self,
        prompt: &str,
    ) -> Result<OverwriteDecision, Box<dyn std::error::Error>> {
        eprint!("{prompt}");
        io::stderr().flush()?;
        let mut answer = String::new();
        io::stdin().read_line(&mut answer)?;
        Ok(parse_overwrite_decision(&answer))
    }
    fn confirm(&self, prompt: &str) -> Result<bool, Box<dyn std::error::Error>> {
        eprint!("{prompt}");
        io::stderr().flush()?;
        let mut answer = String::new();
        io::stdin().read_line(&mut answer)?;
        Ok(matches!(
            answer.trim().to_ascii_lowercase().as_str(),
            "y" | "yes"
        ))
    }
}
impl Drop for CliProgress {
    fn drop(&mut self) {
        if let Some(progress) = self.bar() {
            progress.finish_and_clear();
        }
    }
}

fn format_commit_id(bytes: &[u8; 4]) -> String {
    format!("{:08x}", u32::from_le_bytes(*bytes))
}

fn render_cross_commit_references(
    references: &[&CrossCommitReference],
    show_all: bool,
    total_available: bool,
) -> String {
    let printed = if show_all {
        references.len()
    } else {
        references.len().min(10)
    };
    let mut output = String::new();
    for reference in references.iter().take(printed) {
        output.push_str(&format!(
            "  {} -> {}: {}\n",
            format_commit_id(&reference.referencing_commit),
            format_commit_id(&reference.source_commit),
            reference.path.as_str()
        ));
    }
    let not_printed = references.len() - printed;
    if not_printed > 0 {
        let known = if total_available { "" } else { "known " };
        output.push_str(&format!(
            "  {not_printed} {known}cross-commit reference(s) not printed\n"
        ));
    }
    output
}

struct InfoJsonCommit {
    id: String,
    size: u64,
    header_size: u32,
    data_size: u64,
    header_encrypted: bool,
    data_encrypted: bool,
    encryption_algorithm: Option<&'static str>,
    header_changes: Option<HeaderChangeStats>,
    cross_commit_reference_count: Option<usize>,
    created_unix_millis: Option<i64>,
    user: Option<String>,
    name: Option<String>,
    description: Option<String>,
}

fn render_info_json(commits: &[InfoJsonCommit]) -> String {
    let entries = commits
        .iter()
        .map(|commit| {
            format!(
                "{{\"id\":\"{}\",\"size\":{},\"header_size\":{},\"data_size\":{},\"header_encrypted\":{},\"data_encrypted\":{},\"encryption_algorithm\":{},\"header_changes\":{},\"cross_commit_reference_count\":{},\"created_at\":{},\"created_unix_millis\":{},\"user\":{},\"name\":{},\"description\":{}}}",
                commit.id,
                commit.size,
                commit.header_size,
                commit.data_size,
                commit.header_encrypted,
                commit.data_encrypted,
                commit.encryption_algorithm.map_or_else(
                    || "null".to_owned(),
                    |value| format!("\"{value}\"")
                ),
                render_header_changes_json(commit.header_changes.as_ref()),
                commit.cross_commit_reference_count.map_or_else(|| "null".to_owned(), |count| count.to_string()),
                commit.created_unix_millis.map_or_else(
                    || "null".to_owned(),
                    |value| render_json_string(&format_unix_millis(value))
                ),
                commit.created_unix_millis.map_or_else(
                    || "null".to_owned(),
                    |value| value.to_string()
                ),
                commit.user.as_deref().map_or_else(
                    || "null".to_owned(),
                    render_json_string
                ),
                commit.name.as_deref().map_or_else(|| "null".to_owned(), render_json_string),
                commit.description.as_deref().map_or_else(|| "null".to_owned(), render_json_string)
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let total: Option<usize> = commits
        .iter()
        .map(|commit| commit.cross_commit_reference_count)
        .sum();
    format!(
        "{{\"commit_count\":{},\"cross_commit_reference_count\":{},\"commits\":[{entries}]}}",
        commits.len(),
        total.map_or_else(|| "null".to_owned(), |count| count.to_string())
    )
}

fn render_json_string(value: &str) -> String {
    let mut rendered = String::from("\"");
    for character in value.chars() {
        match character {
            '"' => rendered.push_str("\\\""),
            '\\' => rendered.push_str("\\\\"),
            '\u{08}' => rendered.push_str("\\b"),
            '\u{0c}' => rendered.push_str("\\f"),
            '\n' => rendered.push_str("\\n"),
            '\r' => rendered.push_str("\\r"),
            '\t' => rendered.push_str("\\t"),
            character if character.is_control() => {
                rendered.push_str(&format!("\\u{:04x}", character as u32));
            }
            character => rendered.push(character),
        }
    }
    rendered.push('"');
    rendered
}

fn render_header_changes_json(changes: Option<&HeaderChangeStats>) -> String {
    let Some(changes) = changes else {
        return "null".to_owned();
    };
    format!(
        "{{\"files_added_or_updated\":{},\"directories_added_or_updated\":{},\"symlinks_added_or_updated\":{},\"named_pipes_added_or_updated\":{},\"unix_sockets_added_or_updated\":{},\"devices_added_or_updated\":{},\"files_removed\":{},\"directories_removed\":{}}}",
        changes.files_added_or_updated,
        changes.directories_added_or_updated,
        changes.symlinks_added_or_updated,
        changes.named_pipes_added_or_updated,
        changes.unix_sockets_added_or_updated,
        changes.devices_added_or_updated,
        changes.files_removed,
        changes.directories_removed
    )
}

fn render_header_changes(changes: Option<&HeaderChangeStats>) -> String {
    let Some(changes) = changes else {
        return "  header content changes: unavailable (encrypted header)\n".to_owned();
    };
    let rows = [
        ("files added or updated", changes.files_added_or_updated),
        (
            "directories added or updated",
            changes.directories_added_or_updated,
        ),
        (
            "symlinks added or updated",
            changes.symlinks_added_or_updated,
        ),
        (
            "named pipes added or updated",
            changes.named_pipes_added_or_updated,
        ),
        (
            "Unix sockets added or updated",
            changes.unix_sockets_added_or_updated,
        ),
        ("devices added or updated", changes.devices_added_or_updated),
        ("file entries removed", changes.files_removed),
        ("directories removed", changes.directories_removed),
    ];
    let mut output = String::from("  header content changes:\n");
    let mut has_changes = false;
    for (label, count) in rows {
        if count == 0 {
            continue;
        }
        has_changes = true;
        output.push_str(&format!("    {label}: {count}\n"));
    }
    if !has_changes {
        output.push_str("    content changes: none\n");
    }
    output
}

fn format_commit_summary(commit: &CommitInfo) -> String {
    let scope = match (commit.header_encrypted, commit.data_encrypted) {
        (false, false) => "none",
        (false, true) => "data",
        (true, false) => "header",
        (true, true) => "header-and-data",
    };
    let algorithm = commit
        .encryption_algorithm
        .map_or("none", |algorithm| match algorithm {
            ContentAead::Aes256Gcm => "aes-256-gcm",
            ContentAead::ChaCha20Poly1305 => "chacha20-poly1305",
        });
    format!(
        "commit {} size={} header={} data={} uncompressed={} ratio={} encryption={} algorithm={}",
        format_commit_id(&commit.id),
        display_size(commit.size),
        display_size(u64::from(commit.header_size)),
        display_size(commit.data_size),
        commit
            .uncompressed_size
            .map(display_size)
            .unwrap_or_else(|| "unavailable (encrypted header)".to_owned()),
        commit
            .ratio_percent
            .map(|ratio| format!("{ratio:.2}%"))
            .unwrap_or_else(|| "n/a".to_owned()),
        scope,
        algorithm,
    )
}

fn render_commit_description(description: &str, verbosity: u8) -> String {
    let max_lines = match verbosity {
        0 => 1,
        1 => 4,
        _ => usize::MAX,
    };
    let lines = description.split('\n').collect::<Vec<_>>();
    let mut output = String::new();
    let rendered_lines = lines.len().min(max_lines);
    for (index, line) in lines.iter().take(rendered_lines).enumerate() {
        if index == 0 {
            output.push_str("  description: ");
        } else {
            output.push_str("               ");
        }
        output.push_str(line.strip_suffix('\r').unwrap_or(line));
        if index + 1 == max_lines && lines.len() > max_lines {
            output.push_str("...");
        }
        output.push('\n');
    }
    output
}

fn render_commit_metadata(commit: &CommitInfo, verbosity: u8) -> String {
    let mut output = String::new();
    if let Some(created) = commit.created_unix_millis {
        output.push_str(&format!("  created: {}\n", format_unix_millis(created)));
    }
    if let Some(user) = &commit.user {
        output.push_str(&format!("  user: {user}\n"));
    }
    if let Some(name) = &commit.name {
        output.push_str(&format!("  name: {name}\n"));
    }
    if let Some(description) = &commit.description {
        output.push_str(&render_commit_description(description, verbosity));
    }
    output
}

fn render_block_summaries(blocks: &[BlockInfo]) -> String {
    let mut output = format!("  blocks: {}\n", blocks.len());
    for block in blocks {
        output.push_str(&format!(
            "    block {:08x} files={} compressed={} ratio={} groups={}\n",
            block.index,
            block.file_count,
            display_size(block.compressed_size),
            block
                .ratio_percent
                .map(|ratio| format!("{ratio:.2}%"))
                .unwrap_or_else(|| "n/a".to_owned()),
            if block.file_groups.is_empty() {
                "unavailable".to_owned()
            } else {
                block.file_groups.join(", ")
            }
        ));
    }
    output
}

fn display_size(size: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = size as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{size} B")
    } else {
        format!("{value:.2} {}", UNITS[unit])
    }
}

fn display_size_delta(size: i128) -> String {
    let magnitude = size.unsigned_abs();
    let mut value = magnitude as f64;
    let units = ["B", "KiB", "MiB", "GiB", "TiB", "PiB", "EiB", "ZiB", "YiB"];
    let mut unit = 0;
    while value >= 1024.0 && unit < units.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    let sign = if size < 0 {
        "-"
    } else if size > 0 {
        "+"
    } else {
        ""
    };
    if unit == 0 {
        format!("{sign}{magnitude} B")
    } else {
        format!("{sign}{value:.2} {}", units[unit])
    }
}

fn render_diff(diff: &DiffResult, color: bool) -> String {
    let mut output = String::new();
    let mut total = 0_i128;
    for (symbol, entries, ansi) in [
        ('+', &diff.added, Some("32")),
        ('-', &diff.removed, Some("31")),
        ('*', &diff.changed, None),
    ] {
        for (path, entry) in entries {
            let delta =
                i128::from(entry.new_size.unwrap_or(0)) - i128::from(entry.old_size.unwrap_or(0));
            total += delta;
            let size = if symbol == '*' {
                display_size_delta(delta)
            } else {
                display_size(entry.new_size.or(entry.old_size).unwrap_or(0))
            };
            let line = format!("{symbol} {size} {path}");
            if color && let Some(code) = ansi {
                output.push_str(&format!("\x1b[{code}m{line}\x1b[0m\n"));
            } else {
                output.push_str(&line);
                output.push('\n');
            }
        }
    }
    output.push_str(&format!(
        "Added: {}, removed: {}, changed: {}; size change: {}\n",
        diff.added.len(),
        diff.removed.len(),
        diff.changed.len(),
        display_size_delta(total)
    ));
    output
}

fn format_extraction_plan(plan: &ExtractionPlan) -> Vec<String> {
    let mut lines = vec!["final TOC:".to_owned()];
    for (path, entry) in plan.toc.iter() {
        match entry {
            zarlib::TocEntry::Directory => lines.push(format!("  {path}/")),
            zarlib::TocEntry::File(file) => lines.push(format!("  {path}\t{} bytes", file.size)),
            zarlib::TocEntry::Symlink { target } => lines.push(format!("  {path} -> {target}")),
            zarlib::TocEntry::WindowsReparsePoint { tag, .. } => {
                lines.push(format!("  {path} [Windows reparse point {tag:#010x}]"));
            }
            zarlib::TocEntry::NamedPipe => lines.push(format!("  {path} [named pipe]")),
            zarlib::TocEntry::UnixSocket => lines.push(format!("  {path} [unix socket]")),
            zarlib::TocEntry::Device { kind, major, minor } => {
                lines.push(format!("  {path} [{kind:?} device {major}:{minor}]"));
            }
        }
    }
    lines.extend(
        plan.directories
            .iter()
            .map(|path| format!("create directory {}", path.display())),
    );
    lines.extend(plan.files.iter().map(|(path, entry, kind)| match kind {
        ExtractedKind::File => format!("write {} ({} bytes)", path.display(), entry.size),
        ExtractedKind::Symlink(target) => {
            format!("create symlink {} -> {target}", path.display())
        }
        ExtractedKind::WindowsReparsePoint { tag, .. } => format!(
            "create Windows reparse point {} ({tag:#010x})",
            path.display()
        ),
        ExtractedKind::NamedPipe => format!("create named pipe {}", path.display()),
        ExtractedKind::UnixSocket => format!("create unix socket {}", path.display()),
        ExtractedKind::Device { kind, major, minor } => format!(
            "create {kind:?} device {} ({major}:{minor})",
            path.display()
        ),
    }));
    lines
}

fn render_commit_stats(stats: &CommitFileStats) -> String {
    let mut output = String::from("  file groups:\n");
    for name in [
        "empty files",
        "tiny files",
        "small files",
        "big files",
        "files (block size unknown)",
    ] {
        let Some(group) = stats.groups.get(name) else {
            continue;
        };
        let ratio = if group.uncompressed_size == 0 {
            "n/a".to_owned()
        } else {
            format!(
                "{:.2}%",
                group.compressed_size as f64 * 100.0 / group.uncompressed_size as f64
            )
        };
        let suffix = if group.has_encrypted_blocks {
            " (some encrypted sizes unavailable)"
        } else {
            ""
        };
        output.push_str(&format!(
            "    {name}: {} file(s), compressed {}, uncompressed {}, ratio {ratio}{suffix}\n",
            group.files,
            display_size(group.compressed_size),
            display_size(group.uncompressed_size),
        ));
    }
    if stats.deduplicated_files > 0 {
        output.push_str(&format!(
            "  deduplicated files: {}, saved uncompressed space: {}\n",
            stats.deduplicated_files,
            display_size(stats.deduplicated_uncompressed_size)
        ));
    }
    if stats.symlinks > 0 || stats.named_pipes > 0 || stats.unix_sockets > 0 || stats.devices > 0 {
        output.push_str(&format!(
            "  special entries: {} symlinks, {} pipes, {} Unix sockets, {} devices\n",
            stats.symlinks, stats.named_pipes, stats.unix_sockets, stats.devices
        ));
    }
    let metadata = &stats.entry_metadata;
    let saved = [
        ("owner", metadata.owner),
        ("group", metadata.group),
        ("permissions", metadata.permissions),
        ("modification time", metadata.modification_times),
        ("creation time", metadata.creation_times),
        ("access time", metadata.access_times),
    ]
    .iter()
    .filter(|(_, count)| *count > 0)
    .map(|(name, count)| format!("{name} ({count})"))
    .collect::<Vec<_>>();
    output.push_str(&format!(
        "  saved metadata: {}\n",
        if saved.is_empty() {
            "none".to_owned()
        } else {
            saved.join(", ")
        }
    ));
    output
}

fn parse_cli_collision_policy(value: &str) -> Result<CollisionPolicy, Box<dyn std::error::Error>> {
    match value {
        "error" => Ok(CollisionPolicy::Error),
        "latest" => Ok(CollisionPolicy::Latest),
        "first" => Ok(CollisionPolicy::First),
        "rename" => Ok(CollisionPolicy::Rename),
        "ask" => Ok(CollisionPolicy::Ask),
        _ => Err(format!("invalid collision policy `{value}`").into()),
    }
}

fn parse_cli_existing_policy(value: &str) -> Result<ExistingPolicy, Box<dyn std::error::Error>> {
    match value {
        "overwrite" => Ok(ExistingPolicy::Overwrite),
        "skip" => Ok(ExistingPolicy::Skip),
        "error" => Ok(ExistingPolicy::Error),
        "ask" => Ok(ExistingPolicy::Ask),
        _ => Err(format!("invalid existing-file policy `{value}`").into()),
    }
}

fn parse_cli_block_size(value: &str) -> Result<usize, Box<dyn std::error::Error>> {
    if value == "auto" {
        return Ok(0);
    }
    let (digits, multiplier) = match value.as_bytes().last().copied() {
        Some(b'k' | b'K') => (&value[..value.len() - 1], 1024_usize),
        Some(b'm' | b'M') => (&value[..value.len() - 1], 1024 * 1024),
        _ => (value, 1),
    };
    let size = digits
        .parse::<usize>()
        .map_err(|_| format!("invalid block size `{value}`"))?
        .checked_mul(multiplier)
        .ok_or_else(|| format!("invalid block size `{value}`"))?;
    if !(MIN_CREATE_BLOCK_SIZE..=MAX_CREATE_BLOCK_SIZE).contains(&size) {
        return Err(format!(
            "invalid block size: choose 64 KiB to 32 MiB or `auto` (got `{value}`)"
        )
        .into());
    }
    Ok(size)
}

fn parse_cli_compression_level(value: &str) -> Result<i32, Box<dyn std::error::Error>> {
    let level = value
        .parse::<i32>()
        .map_err(|_| format!("invalid compression level `{value}`"))?;
    if !(-7..=22).contains(&level) {
        return Err("invalid compression level: choose a value from -7 to 22".into());
    }
    Ok(level)
}

fn cli_encoding_options(
    block_size: Option<&str>,
    compression_level: Option<&str>,
) -> Result<EncodingOptions, Box<dyn std::error::Error>> {
    let mut options = EncodingOptions::default();
    if let Some(block_size) = block_size {
        options.block_size = parse_cli_block_size(block_size)?;
    }
    if let Some(level) = compression_level {
        options.compression_level = parse_cli_compression_level(level)?;
    }
    Ok(options)
}

fn zar_output_filename(filename: &str) -> Option<String> {
    let lowercase = filename.to_ascii_lowercase();
    let suffix = [
        ".tar.bz2", ".tbz2", ".tar.xz", ".txz", ".tar.zst", ".tzst", ".tar.gz", ".tgz", ".zip",
        ".7z", ".rar", ".iso", ".tar", ".bz2", ".xz", ".zst", ".gz",
    ]
    .into_iter()
    .find(|suffix| lowercase.ends_with(suffix))?;
    Some(format!(
        "{}.zar",
        &filename[..filename.len() - suffix.len()]
    ))
}

fn conversion_sources(
    input_paths: &[std::path::PathBuf],
    filters: &FilterSet,
) -> Result<Vec<(std::path::PathBuf, String)>, Box<dyn std::error::Error>> {
    let mut sources = Vec::new();
    for input_path in input_paths {
        let input_path = input_path.canonicalize()?;
        if input_path.is_dir() {
            let mut entries = std::fs::read_dir(&input_path)?.collect::<Result<Vec<_>, _>>()?;
            entries.sort_by_key(std::fs::DirEntry::file_name);
            for entry in entries {
                if !entry.file_type()?.is_file() {
                    continue;
                }
                let filename = entry.file_name();
                let Some(filename) = filename.to_str() else {
                    continue;
                };
                let source = entry.path();
                if !is_supported_import_archive(&source) || !filters.includes(filename, false) {
                    continue;
                }
                let output_filename = zar_output_filename(filename)
                    .ok_or_else(|| format!("cannot determine ZAR output name for {filename:?}"))?;
                sources.push((source, output_filename));
            }
        } else if input_path.is_file() {
            let Some(filename) = input_path.file_name().and_then(|name| name.to_str()) else {
                return Err(format!(
                    "input filename must be valid UTF-8: {}",
                    input_path.display()
                )
                .into());
            };
            if !filters.includes(filename, false) {
                continue;
            }
            if !is_supported_import_archive(&input_path) {
                return Err(format!(
                    "unsupported external archive format: {}",
                    input_path.display()
                )
                .into());
            }
            let output_filename = zar_output_filename(filename)
                .ok_or_else(|| format!("cannot determine ZAR output name for {filename:?}"))?;
            sources.push((input_path, output_filename));
        } else {
            return Err(format!(
                "input path is neither a file nor a folder: {}",
                input_path.display()
            )
            .into());
        }
    }
    Ok(sources)
}

fn conversion_destination(
    source: &std::path::Path,
    output_folder: Option<&std::path::Path>,
    filename: &str,
) -> Result<std::path::PathBuf, Box<dyn std::error::Error>> {
    let output_folder = output_folder
        .or_else(|| source.parent())
        .ok_or("cannot determine output folder for source archive")?;
    Ok(output_folder.join(filename))
}

fn input_archive_passwords(
    requested_paths: &[PathBuf],
    input_paths: &[PathBuf],
    canonicalize: bool,
) -> Result<InputArchivePasswords, Box<dyn std::error::Error>> {
    let mut passwords = InputArchivePasswords::default();
    let mut seen = std::collections::BTreeSet::new();
    for requested in requested_paths {
        let path = if canonicalize {
            requested.canonicalize()?
        } else {
            requested.clone()
        };
        if !input_paths.contains(&path) {
            return Err(format!(
                "--import-password-for path is not a selected input archive: {}",
                requested.display()
            )
            .into());
        }
        let is_password_protected_format = path.extension().is_some_and(|extension| {
            extension.eq_ignore_ascii_case("zip")
                || extension.eq_ignore_ascii_case("7z")
                || extension.eq_ignore_ascii_case("rar")
        });
        if !is_password_protected_format {
            return Err(format!(
                "--import-password-for only applies to ZIP, 7z, and RAR inputs: {}",
                requested.display()
            )
            .into());
        }
        if !seen.insert(path.clone()) {
            return Err(format!(
                "import password was specified more than once for {}",
                requested.display()
            )
            .into());
        }
        let password = prompt_password(&format!(
            "Password for source archive {}: ",
            requested.display()
        ))?;
        passwords.insert(path, password.as_bytes());
    }
    Ok(passwords)
}

fn convert_archive_inputs(
    input_paths: &[std::path::PathBuf],
    import_password_for: &[std::path::PathBuf],
    output_folder: Option<&std::path::Path>,
    filter: &str,
    overwrite: bool,
    block_size: Option<&str>,
    compression_level: Option<&str>,
) -> Result<u8, Box<dyn std::error::Error>> {
    let include_patterns = [filter.to_owned()];
    let empty_patterns: [String; 0] = [];
    let empty_filelists: [std::path::PathBuf; 0] = [];
    let filters = FilterSet::from_patterns(
        &include_patterns,
        &empty_patterns,
        &empty_patterns,
        &empty_patterns,
        &empty_filelists,
    )?;

    let sources = conversion_sources(input_paths, &filters)?;

    if sources.is_empty() {
        eprintln!(
            "no supported archives matched fnmatch filter `{filter}` in the provided input paths"
        );
        return Ok(1);
    }
    let source_paths = sources
        .iter()
        .map(|(source, _)| source.clone())
        .collect::<Vec<_>>();
    let import_passwords = input_archive_passwords(import_password_for, &source_paths, true)?;

    let output_folder = match output_folder {
        Some(path) => {
            std::fs::create_dir_all(path)?;
            Some(path.canonicalize()?)
        }
        None => None,
    };
    if output_folder
        .as_ref()
        .is_some_and(|path| path.to_str().is_none())
    {
        return Err("output folder path must be valid UTF-8".into());
    }

    let mut output_counts = std::collections::HashMap::new();
    for (source, filename) in &sources {
        let destination = conversion_destination(source, output_folder.as_deref(), filename)?;
        *output_counts
            .entry(destination.to_string_lossy().to_lowercase())
            .or_insert(0usize) += 1;
    }

    let options = cli_encoding_options(block_size, compression_level)?;
    let total = sources.len();
    let mut converted = 0;
    let mut failures = 0;
    let mut warnings = false;
    for (index, (source, filename)) in sources.into_iter().enumerate() {
        let step = index + 1;
        let destination = conversion_destination(&source, output_folder.as_deref(), &filename)?;
        let destination_key = destination.to_string_lossy().to_lowercase();
        if output_counts[&destination_key] > 1 {
            eprintln!(
                "cannot convert [{step}/{total}] {}: multiple selected archives map to {}",
                source.display(),
                destination.display()
            );
            failures += 1;
            continue;
        }
        let archive = destination
            .to_str()
            .ok_or("output archive path must be valid UTF-8")?;
        eprintln!(
            "Converting archive [{step}/{total}]: {} -> {}",
            source.display(),
            destination.display()
        );
        let source_name = source
            .file_name()
            .map(|name| name.to_string_lossy())
            .unwrap_or_else(|| source.as_os_str().to_string_lossy());
        let progress_callback =
            CliProgress::new_labelled(&format!("[{step}/{total}] {source_name}"));
        let paths = [source.clone()];
        match create_archive_with_commit_details_and_input_passwords(
            archive,
            &paths,
            false,
            options,
            None,
            Some(&progress_callback as &dyn Progress),
            CreateFilterOptions {
                input: CreateInputOptions {
                    overwrite_existing: overwrite,
                    ..CreateInputOptions::default()
                },
                filters: &FilterSet::default(),
            },
            CommitDetails::default(),
            &import_passwords,
        ) {
            Ok(report) => {
                converted += 1;
                for warning in report.warnings {
                    eprintln!("{}: {warning}", source.display());
                    warnings = true;
                }
            }
            Err(error) => {
                eprintln!("cannot convert {}: {error}", source.display());
                failures += 1;
            }
        }
    }

    println!("Converted {converted} of {total} matching archive(s).");
    if failures > 0 {
        eprintln!("{failures} archive(s) failed to convert.");
        Ok(1)
    } else {
        Ok(u8::from(warnings))
    }
}

fn format_duration(duration: std::time::Duration) -> String {
    let secs = duration.as_secs_f64();
    if secs < 60.0 {
        format!("{secs:.2}s")
    } else {
        let mins = (secs / 60.0) as u64;
        let rem = secs % 60.0;
        format!("{mins}m {rem:.2}s")
    }
}

fn direct_create_format(path: &str) -> Option<ExportFormat> {
    let filename = Path::new(path).file_name()?.to_str()?.to_ascii_lowercase();
    if filename.ends_with(".zip") {
        Some(ExportFormat::Zip)
    } else if filename.ends_with(".7z") {
        Some(ExportFormat::SevenZip)
    } else if filename.ends_with(".rar") {
        Some(ExportFormat::Rar)
    } else if [".tar", ".tar.gz", ".tgz", ".tar.xz", ".txz"]
        .iter()
        .any(|suffix| filename.ends_with(suffix))
    {
        Some(ExportFormat::Tar)
    } else {
        None
    }
}

fn format_compression_ratio(compressed: u64, uncompressed: u64) -> String {
    if uncompressed == 0 {
        "n/a".to_owned()
    } else {
        format!("{:.2}%", compressed as f64 * 100.0 / uncompressed as f64)
    }
}

fn write_grep_line(
    output: &mut impl Write,
    path: &zarlib::ArchivePath,
    line: &GrepLine,
    terminal_raw: bool,
) -> io::Result<()> {
    let separator = if line.is_match { ':' } else { '-' };
    write!(output, "{path}{separator}{}{separator}", line.line_number)?;
    output.write_all(&line.bytes)?;
    output.write_all(if terminal_raw { b"\r\n" } else { b"\n" })?;
    output.flush()
}

fn execute(cli: Cli) -> Result<u8, Box<dyn std::error::Error>> {
    let start = std::time::Instant::now();
    match cli.command {
        Command::Create {
            archive,
            paths,
            strict,
            verbose,
            metadata,
            modification_time,
            creation_time,
            access_time,
            user,
            commit_name,
            commit_description,
            special_files,
            include_files,
            exclude_files,
            include_folders,
            exclude_folders,
            filelist,
            overwrite,
            no_progress,
            password: encrypt,
            password_stdin,
            import_password_for,
            aead,
            encryption_scope,
            block_size,
            compression_level,
            compression_method,
            filter,
        } => {
            let options =
                cli_encoding_options(block_size.as_deref(), compression_level.as_deref())?;
            let filters = FilterSet::from_patterns(
                &include_files,
                &exclude_files,
                &include_folders,
                &exclude_folders,
                &filelist,
            )?;
            let direct_format = direct_create_format(&archive);
            if direct_format.is_some()
                && (metadata
                    || modification_time
                    || creation_time
                    || access_time
                    || user
                    || commit_name.is_some()
                    || commit_description.is_some()
                    || special_files
                    || strict
                    || verbose
                    || block_size.is_some()
                    || !import_password_for.is_empty()
                    || aead != "aes-256-gcm"
                    || encryption_scope != "header-and-data"
                    || encrypt && direct_format == Some(ExportFormat::Tar))
            {
                return Err(
                    "ZAR-only create options cannot be used when creating ZIP, 7z, RAR, or TAR directly"
                        .into(),
                );
            }
            if direct_format.is_some() && compression_level.is_some() {
                let level = parse_cli_compression_level(compression_level.as_deref().unwrap())?;
                if !(0..=9).contains(&level) {
                    return Err(
                        "direct external archive compression level must be between 0 and 9".into(),
                    );
                }
            }
            if direct_format.is_none() && (compression_method.is_some() || filter.is_some()) {
                return Err(
                    "--compression-method and --filter are only valid for direct external archives"
                        .into(),
                );
            }
            let progress_callback = CliProgress::new(!no_progress);
            if let Some(format) = direct_format {
                if password_stdin && format == ExportFormat::Tar {
                    return Err("TAR archives do not support password encryption".into());
                }
                let output_password = if password_stdin {
                    Some(Zeroizing::new(read_password_stdin()?))
                } else if encrypt {
                    Some(Zeroizing::new(prompt_password(
                        "Output archive password: ",
                    )?))
                } else {
                    None
                };
                let compression_level = match compression_level.as_deref() {
                    Some(level) => u8::try_from(parse_cli_compression_level(level)?)?,
                    None => 6,
                };
                let compression_method = compression_method.map(Into::into);
                create_external_archive_with_progress(
                    Path::new(&archive),
                    &paths,
                    ExternalCreateOptions {
                        compression_level,
                        compression_method,
                        seven_zip_filter: filter.map(Into::into),
                        password: output_password.as_ref().map(|value| value.as_str()),
                        overwrite,
                    },
                    Some(&progress_callback as &dyn Progress),
                    &filters,
                )?;
                let elapsed = start.elapsed();
                let total_bytes = progress_callback.total_bytes();
                let final_size = std::fs::metadata(&archive)?.len();
                println!(
                    "Archive size: {}, compression ratio: {}",
                    display_size(final_size),
                    format_compression_ratio(final_size, total_bytes)
                );
                println!("Time: {}", format_duration(elapsed));
                return Ok(0);
            }
            let password = if password_stdin {
                Some(read_password_stdin()?)
            } else {
                encrypt
                    .then(|| prompt_password("Archive password: "))
                    .transpose()?
            };
            let input_passwords = input_archive_passwords(&import_password_for, &paths, false)?;
            let aead = parse_content_aead(&aead)?;
            let encryption_scope = parse_encryption_scope(&encryption_scope)?;
            let report = create_archive_with_commit_details_and_input_passwords(
                &archive,
                &paths,
                strict,
                options,
                password
                    .as_ref()
                    .map(|value| (value.as_bytes(), aead, encryption_scope)),
                Some(&progress_callback as &dyn Progress),
                CreateFilterOptions {
                    input: CreateInputOptions {
                        save_metadata: metadata,
                        save_modification_time: modification_time,
                        save_creation_time: creation_time,
                        save_access_time: access_time,
                        save_user: user,
                        include_special_files: special_files,
                        overwrite_existing: overwrite,
                        verbose,
                    },
                    filters: &filters,
                },
                CommitDetails {
                    name: commit_name.as_deref(),
                    description: commit_description.as_deref(),
                },
                &input_passwords,
            )?;
            let has_warnings = !report.warnings.is_empty();
            for warning in report.warnings {
                eprintln!("{warning}");
            }
            if let Some(block_size) = block_size
                && block_size == "auto"
            {
                eprintln!("using automatic block size: {} bytes", report.block_size);
            }
            let elapsed = start.elapsed();
            let total_bytes = progress_callback.total_bytes();
            let speed =
                (total_bytes as f64 / (1024.0 * 1024.0)) / elapsed.as_secs_f64().max(0.000_001);
            let final_size = std::fs::metadata(&archive).map(|m| m.len()).unwrap_or(0);
            let ratio = format_compression_ratio(final_size, total_bytes);
            println!(
                "Archive size: {}, compression ratio: {}",
                display_size(final_size),
                ratio
            );
            if no_progress {
                println!("Time: {}", format_duration(elapsed));
            } else {
                println!("Time: {} ({:.2} MB/s)", format_duration(elapsed), speed);
            }
            Ok(u8::from(has_warnings))
        }
        Command::Add {
            archive,
            paths,
            no_progress,
            metadata,
            modification_time,
            creation_time,
            access_time,
            user,
            commit_name,
            commit_description,
            special_files,
            password: encrypt,
            import_password_for,
            aead,
            encryption_scope,
            password_for,
            strict,
            verbose,
            include_files,
            exclude_files,
            include_folders,
            exclude_folders,
            filelist,
            block_size,
            compression_level,
        } => {
            let progress_callback = CliProgress::new(!no_progress);
            let filters = FilterSet::from_patterns(
                &include_files,
                &exclude_files,
                &include_folders,
                &exclude_folders,
                &filelist,
            )?;
            let old_size = std::fs::metadata(&archive).map(|m| m.len()).unwrap_or(0);
            let new_password = encrypt
                .then(|| prompt_password("New commit password: "))
                .transpose()?;
            let mut passwords = PasswordSet::new(
                new_password
                    .as_ref()
                    .map(|password| password.as_bytes().to_vec()),
            );
            let mut seen_password_ids = std::collections::BTreeSet::new();
            for id in &password_for {
                let parsed = parse_commit_id(id)?;
                if !seen_password_ids.insert(parsed) {
                    return Err(
                        format!("password for commit {id} was specified more than once").into(),
                    );
                }
                let specific = prompt_password(&format!("Password for commit {id}: "))?;
                passwords.insert_for_commit(parsed, specific.into_bytes());
            }
            let encryption: Option<(&[u8], ContentAead, EncryptionScope)> =
                if let Some(password) = &new_password {
                    Some((
                        password.as_bytes(),
                        parse_content_aead(&aead)?,
                        parse_encryption_scope(&encryption_scope)?,
                    ))
                } else {
                    None
                };
            let input_passwords = input_archive_passwords(&import_password_for, &paths, false)?;
            add_archive_with_commit_details_and_input_passwords(
                &archive,
                &paths,
                cli_encoding_options(block_size.as_deref(), compression_level.as_deref())?,
                Some(&progress_callback as &dyn Progress),
                AddInputOptions {
                    save_metadata: metadata,
                    save_modification_time: modification_time,
                    save_creation_time: creation_time,
                    save_access_time: access_time,
                    save_user: user,
                    include_special_files: special_files,
                    strict,
                    verbose,
                },
                &filters,
                encryption,
                &passwords,
                CommitDetails {
                    name: commit_name.as_deref(),
                    description: commit_description.as_deref(),
                },
                &input_passwords,
            )?;
            let elapsed = start.elapsed();
            let total_bytes = progress_callback.total_bytes();
            let speed =
                (total_bytes as f64 / (1024.0 * 1024.0)) / elapsed.as_secs_f64().max(0.000_001);
            let final_size = std::fs::metadata(&archive).map(|m| m.len()).unwrap_or(0);
            let added_bytes = final_size.saturating_sub(old_size);
            let ratio = format_compression_ratio(added_bytes, total_bytes);
            println!(
                "Archive size: {}, compression ratio: {}",
                display_size(final_size),
                ratio
            );
            if no_progress {
                println!("Time: {}", format_duration(elapsed));
            } else {
                println!("Time: {} ({:.2} MB/s)", format_duration(elapsed), speed);
            }
            Ok(0)
        }
        Command::Convert {
            inputs,
            import_password_for,
            output_folder,
            filter,
            overwrite,
            block_size,
            compression_level,
        } => convert_archive_inputs(
            &inputs,
            &import_password_for,
            output_folder.as_deref(),
            &filter,
            overwrite,
            block_size.as_deref(),
            compression_level.as_deref(),
        ),
        Command::Remove {
            archive,
            paths,
            no_progress,
        } => {
            let progress_callback = CliProgress::new(!no_progress);
            remove_archive_with_progress(
                &archive,
                &paths,
                Some(&progress_callback as &dyn Progress),
            )?;
            let elapsed = start.elapsed();
            println!("Time: {}", format_duration(elapsed));
            Ok(0)
        }
        Command::Rename {
            archive,
            source,
            destination,
            password,
            password_for,
        } => {
            let passwords = prompt_password_set(password, &password_for)?;
            rename_archive_entry_with_encryption(
                &archive,
                &ArchivePath::new(source)?,
                &ArchivePath::new(destination)?,
                None,
                &passwords,
            )?;
            Ok(0)
        }
        Command::RemoveCommits {
            archive,
            commits,
            output,
            password,
            password_for,
        } => {
            let passwords = prompt_password_set(password, &password_for)?;
            let result = remove_archive_commits_with_passwords(
                &archive,
                &commits,
                output.as_deref(),
                &passwords,
            )?;
            if !result.replay_validated {
                eprintln!(
                    "Warning: retained encrypted headers prevented validation of the remaining history."
                );
            }
            println!("Removed {} commit(s)", commits.len());
            Ok(0)
        }
        Command::References {
            archive,
            password,
            password_for,
        } => {
            let passwords = prompt_password_set(password, &password_for)?;
            for reference in cross_commit_references_with_passwords(&archive, &passwords)? {
                println!(
                    "{:08x}\t{:08x}\t{}",
                    u32::from_le_bytes(reference.referencing_commit),
                    u32::from_le_bytes(reference.source_commit),
                    reference.path
                );
            }
            Ok(0)
        }
        Command::CommitDetails {
            archive,
            commit,
            name,
            remove_name,
            description,
            remove_description,
            password,
        } => {
            let passwords = prompt_password_set(password, &[])?;
            update_commit_details(
                &archive,
                &commit,
                CommitDetailsUpdate {
                    name: if remove_name {
                        CommitField::Remove
                    } else {
                        name.as_deref()
                            .map_or(CommitField::Unchanged, CommitField::Set)
                    },
                    description: if remove_description {
                        CommitField::Remove
                    } else {
                        description
                            .as_deref()
                            .map_or(CommitField::Unchanged, CommitField::Set)
                    },
                },
                &passwords,
            )?;
            Ok(0)
        }
        Command::Meta {
            archive,
            set,
            remove,
        } => {
            if set.is_empty() && remove.is_empty() {
                for (key, value) in read_custom_metadata(&archive)? {
                    println!("{key}={}", format_metadata_value(&value));
                }
            } else {
                let set = set
                    .iter()
                    .map(|item| {
                        item.split_once('=')
                            .map(|(key, value)| (key.to_owned(), parse_metadata_value(value)))
                            .ok_or_else(|| format!("expected KEY=VALUE, got `{item}`"))
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                update_custom_metadata(&archive, &set, &remove)?;
            }
            Ok(0)
        }
        Command::Join {
            archive,
            from,
            to,
            no_progress,
            block_size,
            compression_level,
        } => {
            let progress_callback = CliProgress::new(!no_progress);
            join_archive_with_encoding_progress(
                &archive,
                &from,
                &to,
                cli_encoding_options(block_size.as_deref(), compression_level.as_deref())?,
                Some(&progress_callback as &dyn Progress),
            )?;
            let elapsed = start.elapsed();
            println!("Time: {}", format_duration(elapsed));
            Ok(0)
        }
        Command::Encrypt {
            archive,
            from,
            to,
            output,
            password,
            password_for,
            aead,
            encryption_scope,
            strict,
        } => {
            parse_commit_id(&from)?;
            parse_commit_id(&to)?;
            let aead = parse_content_aead(&aead)?;
            let encryption_scope = parse_encryption_scope(&encryption_scope)?;
            let new_password = prompt_password("New encryption password: ")?;
            let passwords = prompt_password_set(password, &password_for)?;
            encrypt_archive_commits(
                &archive,
                CommitRangeOptions {
                    from_id: &from,
                    to_id: &to,
                    output: output.as_deref(),
                    passwords: &passwords,
                    strict,
                },
                new_password.as_bytes(),
                aead,
                encryption_scope,
            )?;
            println!("Commit range transformation completed.");
            Ok(0)
        }
        Command::Decrypt {
            archive,
            from,
            to,
            output,
            password,
            password_for,
            strict,
        } => {
            parse_commit_id(&from)?;
            parse_commit_id(&to)?;
            let passwords = prompt_password_set(password, &password_for)?;
            decrypt_archive_commits(
                &archive,
                CommitRangeOptions {
                    from_id: &from,
                    to_id: &to,
                    output: output.as_deref(),
                    passwords: &passwords,
                    strict,
                },
            )?;
            println!("Commit range transformation completed.");
            Ok(0)
        }
        Command::Check {
            archive,
            recover,
            password,
            password_for,
            no_progress,
        } => {
            let passwords = prompt_password_set(password, &password_for)?;
            let progress_callback = CliProgress::new(!no_progress);
            let report = check_archive_with_recovery_and_passwords_progress(
                &archive,
                recover,
                &passwords,
                Some(&progress_callback as &dyn Progress),
            )?;
            println!(
                "valid framing: {} commit(s); content-checked {} unencrypted block(s)",
                report.commits, report.checked_blocks
            );
            for message in report.recovery_messages {
                eprintln!("{message}");
            }
            if report.recoveries > 0 {
                println!(
                    "recovery scan found {} damaged framing gap(s)",
                    report.recoveries
                );
            }
            if report.encrypted_blocks > 0 {
                println!(
                    "content not checked: {} encrypted block(s)",
                    report.encrypted_blocks
                );
            }
            if !report.logical_state_readable {
                println!("logical TOC consistency not fully checked: encrypted header present");
            }
            let elapsed = start.elapsed();
            println!("Time: {}", format_duration(elapsed));
            Ok(u8::from(report.recoveries > 0))
        }
        Command::Info {
            archive,
            verbose,
            json,
            meta,
            password,
            password_for,
        } => {
            if meta {
                for (key, value) in read_custom_metadata(&archive)? {
                    println!("{key}={}", format_metadata_value(&value));
                }
                return Ok(0);
            }
            let passwords = prompt_password_set(password, &password_for)?;
            let commits = if verbose >= 2 {
                info_archive_with_blocks_and_passwords(&archive, true, &passwords)?
            } else {
                info_archive_with_passwords(&archive, verbose > 0, &passwords)?
                    .into_iter()
                    .map(|commit| CommitInfoWithBlocks {
                        commit,
                        blocks: Vec::new(),
                    })
                    .collect()
            };
            if json {
                let json_commits = commits
                    .iter()
                    .map(|info| {
                        let commit = &info.commit;
                        InfoJsonCommit {
                            id: format_commit_id(&commit.id),
                            size: commit.size,
                            header_size: commit.header_size,
                            data_size: commit.data_size,
                            header_encrypted: commit.header_encrypted,
                            data_encrypted: commit.data_encrypted,
                            encryption_algorithm: commit.encryption_algorithm.map(|algorithm| {
                                match algorithm {
                                    ContentAead::Aes256Gcm => "aes-256-gcm",
                                    ContentAead::ChaCha20Poly1305 => "chacha20-poly1305",
                                }
                            }),
                            header_changes: commit.header_changes.clone(),
                            cross_commit_reference_count: commit
                                .cross_commit_references
                                .as_ref()
                                .map(Vec::len),
                            created_unix_millis: commit.created_unix_millis,
                            user: commit.user.clone(),
                            name: commit.name.clone(),
                            description: commit.description.clone(),
                        }
                    })
                    .collect::<Vec<_>>();
                println!("{}", render_info_json(&json_commits));
            } else {
                for info in &commits {
                    let commit = &info.commit;
                    println!("{}", format_commit_summary(commit));
                    print!("{}", render_commit_metadata(commit, verbose));
                    print!("{}", render_header_changes(commit.header_changes.as_ref()));
                    println!(
                        "  cross-commit references: {}",
                        commit.cross_commit_references.as_ref().map_or_else(
                            || "unavailable (encrypted header)".to_owned(),
                            |references| references.len().to_string()
                        )
                    );
                    if let Some(header) = &commit.header_compression {
                        println!(
                            "  header: compressed {}, uncompressed {}, ratio {}",
                            display_size(header.compressed_size),
                            header
                                .uncompressed_size
                                .map(display_size)
                                .unwrap_or_else(|| "unavailable (encrypted)".to_owned()),
                            header
                                .ratio_percent
                                .map(|ratio| format!("{ratio:.2}%"))
                                .unwrap_or_else(|| "n/a".to_owned())
                        );
                    }
                    if let Some(details) = &commit.details {
                        print!("{}", render_commit_stats(details));
                    } else if commit.header_encrypted {
                        println!(
                            "  detailed file statistics unavailable: commit header is encrypted"
                        );
                    }
                    if verbose >= 2 {
                        print!("{}", render_block_summaries(&info.blocks));
                    }
                }
                println!("{} commit(s)", commits.len());
                let total: Option<usize> = commits
                    .iter()
                    .map(|info| info.commit.cross_commit_references.as_ref().map(Vec::len))
                    .sum();
                println!(
                    "Cross-commit references: {}",
                    total.map_or_else(
                        || "unavailable (encrypted header)".to_owned(),
                        |count| count.to_string()
                    )
                );
                let references = commits
                    .iter()
                    .flat_map(|info| info.commit.cross_commit_references.iter().flatten())
                    .collect::<Vec<_>>();
                print!(
                    "{}",
                    render_cross_commit_references(&references, verbose >= 2, total.is_some())
                );
            }
            let elapsed = start.elapsed();
            if json {
                eprintln!("Time: {}", format_duration(elapsed));
            } else {
                println!("Time: {}", format_duration(elapsed));
            }
            Ok(0)
        }
        Command::Diff {
            archive,
            start,
            end,
            password,
            password_for,
        } => {
            let passwords = prompt_password_set(password, &password_for)?;
            let diff = diff_archive_with_passwords(&archive, &start, &end, &passwords)?;
            print!("{}", render_diff(&diff, io::stdout().is_terminal()));
            Ok(0)
        }
        Command::Grep {
            archive,
            pattern,
            shell,
            file_filter,
            before,
            after,
            to,
            password,
            password_for,
        } => {
            let passwords = prompt_password_set(password, &password_for)?;
            let options = GrepOptions {
                before,
                after,
                to: to.as_deref(),
                passwords: Some(&passwords),
            };
            if shell {
                return grep_shell::run(&archive, &passwords, &options);
            }
            let prepared = PreparedGrep::new(&archive, options.to, &passwords, None)?;
            let found = std::sync::atomic::AtomicBool::new(false);
            prepared.search(
                &file_filter,
                pattern.as_deref().ok_or("missing regular expression")?,
                before,
                after,
                None,
                &|path, line| {
                    if line.is_match {
                        found.store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                    write_grep_line(&mut io::stdout().lock(), path, &line, false)
                },
            )?;
            Ok(u8::from(!found.load(std::sync::atomic::Ordering::Relaxed)))
        }
        Command::List {
            archive,
            to,
            from,
            commit_names,
            password,
            password_for,
            verbose,
            include_files,
            exclude_files,
            include_folders,
            exclude_folders,
            filelist,
        } => {
            let passwords = prompt_password_set(password, &password_for)?;
            let selection = CommitSelection {
                from: from.as_deref(),
                to: to.as_deref(),
                names: &commit_names,
            };
            let is_selected = from.is_some() || !commit_names.is_empty();
            let toc = if is_selected {
                list_archive_with_selection(&archive, selection, &passwords)?
            } else {
                list_archive_with_passwords(&archive, to.as_deref(), &passwords)?
            };
            let filters = FilterSet::from_patterns(
                &include_files,
                &exclude_files,
                &include_folders,
                &exclude_folders,
                &filelist,
            )?;
            for (archive_path, entry) in toc.iter() {
                if !filters.includes(
                    archive_path.as_str(),
                    matches!(entry, zarlib::TocEntry::Directory),
                ) {
                    continue;
                }

                match entry {
                    zarlib::TocEntry::Directory => println!("{}/", archive_path),
                    zarlib::TocEntry::File(file) => {
                        println!("{}\t{} bytes", archive_path, file.size)
                    }
                    zarlib::TocEntry::Symlink { target } => {
                        println!("{} -> {}", archive_path, target)
                    }
                    zarlib::TocEntry::WindowsReparsePoint { tag, .. } => {
                        println!("{} [Windows reparse point {tag:#010x}]", archive_path)
                    }
                    zarlib::TocEntry::NamedPipe => println!("{} [named pipe]", archive_path),
                    zarlib::TocEntry::UnixSocket => {
                        println!("{} [unix socket]", archive_path)
                    }
                    zarlib::TocEntry::Device { kind, major, minor } => {
                        println!("{} [{kind:?} device {major}:{minor}]", archive_path)
                    }
                }
            }
            if verbose {
                let selected = if is_selected {
                    Some(selected_commit_ids(&archive, selection, &passwords)?)
                } else {
                    None
                };
                let diagnostics = if let Some(selected) = selected.as_deref() {
                    list_diagnostics_selected(&archive, to.as_deref(), &passwords, Some(selected))?
                } else {
                    list_diagnostics(&archive, to.as_deref(), &passwords)?
                };
                print!("{}", render_list_diagnostics(&diagnostics));
            }
            let elapsed = start.elapsed();
            println!("Time: {}", format_duration(elapsed));
            Ok(0)
        }
        Command::Extract {
            archive,
            output: destination,
            to,
            from,
            commit_names,
            collision,
            existing,
            dry_run,
            metadata,
            password,
            password_stdin,
            password_for,
            rar_password,
            no_progress,
            recheck_block_checksums: checksum_recheck,
            symlinks,
            allow_external_link_targets,
            devices,
            strip_top_level,
            include_files,
            exclude_files,
            include_folders,
            exclude_folders,
            filelist,
        } => {
            let collision = parse_cli_collision_policy(&collision)?;
            let existing = parse_cli_existing_policy(&existing)?;
            if rar_password
                && !Path::new(&archive)
                    .extension()
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("rar"))
            {
                return Err("--rar-password only applies to RAR archives".into());
            }
            if rar_password && (from.is_some() || !commit_names.is_empty()) {
                return Err("commit selection is only supported for ZAR archives".into());
            }
            let passwords = if password_stdin {
                PasswordSet::new(Some(read_password_stdin()?.into_bytes()))
            } else {
                prompt_password_set(password, &password_for)?
            };
            let mut source_passwords = InputArchivePasswords::default();
            if rar_password {
                let source_password =
                    Zeroizing::new(prompt_password("RAR source archive password: ")?);
                source_passwords.insert(PathBuf::from(&archive), source_password.as_bytes());
            }
            let progress_callback = CliProgress::new(!no_progress);
            let filters = FilterSet::from_patterns(
                &include_files,
                &exclude_files,
                &include_folders,
                &exclude_folders,
                &filelist,
            )?;
            let validate_on_read = recheck_block_checksums(
                checksum_recheck,
                std::path::Path::new(&archive),
                &progress_callback,
            );
            let options = ExtractionOptions {
                dry_run,
                to: to.as_deref(),
                collision_policy: collision,
                existing_policy: existing,
                restore_metadata: metadata,
                restore_symlinks: symlinks,
                allow_external_link_targets,
                restore_devices: devices,
                strip_top_level,
            };
            let validation = ExtractionFrameValidation {
                validate_on_read,
                ..Default::default()
            };
            let plan = if from.is_some() || !commit_names.is_empty() {
                extract_archive_with_selection(
                    &archive,
                    &destination,
                    options,
                    CommitSelection {
                        from: from.as_deref(),
                        to: to.as_deref(),
                        names: &commit_names,
                    },
                    &passwords,
                    Some(&progress_callback as &dyn Progress),
                    &filters,
                    validation,
                )?
            } else {
                extract_archive_with_source_passwords_progress_and_filters(
                    &archive,
                    &destination,
                    options,
                    &passwords,
                    &source_passwords,
                    Some(&progress_callback as &dyn Progress),
                    &filters,
                )?
            };
            if dry_run {
                for line in format_extraction_plan(&plan) {
                    println!("{line}");
                }
            }
            let elapsed = start.elapsed();
            println!("Time: {}", format_duration(elapsed));
            Ok(0)
        }
        Command::Export {
            archive,
            output,
            to,
            compression_level,
            compression_method,
            filter,
            password,
            password_stdin,
            password_for,
            output_password,
            output_password_stdin,
            collision,
            existing,
            overwrite,
            no_progress,
        } => {
            let collision = parse_cli_collision_policy(&collision)?;
            let existing = match existing {
                Some(value) => parse_cli_existing_policy(&value)?,
                None if overwrite => ExistingPolicy::Overwrite,
                None => ExistingPolicy::Error,
            };
            let passwords = if password_stdin {
                PasswordSet::new(Some(read_password_stdin()?.into_bytes()))
            } else {
                prompt_password_set(password, &password_for)?
            };
            let output_password = if output_password_stdin {
                Some(Zeroizing::new(read_password_stdin()?))
            } else if output_password {
                Some(Zeroizing::new(prompt_password(
                    "Output archive password: ",
                )?))
            } else {
                None
            };
            let progress_callback = CliProgress::new(!no_progress);
            let outcome = export_archive_with_progress_outcome(
                &archive,
                &output,
                ExportOptions {
                    to: to.as_deref(),
                    compression_level,
                    compression_method: compression_method.map(Into::into),
                    seven_zip_filter: filter.map(Into::into),
                    password: output_password.as_ref().map(|password| password.as_str()),
                    overwrite,
                    collision_policy: collision,
                    existing_policy: existing,
                },
                &passwords,
                Some(&progress_callback as &dyn Progress),
            )?;
            match outcome {
                ExportOutcome::Exported => println!("Exported {} to {}", archive, output.display()),
                ExportOutcome::Skipped => {
                    println!("Skipped export; destination exists: {}", output.display())
                }
            }
            let elapsed = start.elapsed();
            println!("Time: {}", format_duration(elapsed));
            Ok(0)
        }
    }
}

#[cfg(test)]
mod tests;
