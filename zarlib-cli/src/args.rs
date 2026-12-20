use std::path::PathBuf;

use clap::{CommandFactory, Parser, Subcommand, ValueEnum};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum)]
pub(crate) enum ChecksumRecheck {
    #[default]
    Auto,
    Always,
    Never,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub(crate) enum ExportCompressionMethodArg {
    Deflate,
    Deflate64,
    Bzip2,
    Zstandard,
    Xz,
    Ppmd,
    Lzma,
    Lzma2,
    Rar,
    Brotli,
    Lz4,
    Copy,
    Gzip,
}

impl From<ExportCompressionMethodArg> for zarlib::operations::ExportCompressionMethod {
    fn from(method: ExportCompressionMethodArg) -> Self {
        use zarlib::operations::ExportCompressionMethod as Method;
        match method {
            ExportCompressionMethodArg::Deflate => Method::Deflate,
            ExportCompressionMethodArg::Deflate64 => Method::Deflate64,
            ExportCompressionMethodArg::Bzip2 => Method::Bzip2,
            ExportCompressionMethodArg::Zstandard => Method::Zstandard,
            ExportCompressionMethodArg::Xz => Method::Xz,
            ExportCompressionMethodArg::Ppmd => Method::Ppmd,
            ExportCompressionMethodArg::Lzma => Method::Lzma,
            ExportCompressionMethodArg::Lzma2 => Method::Lzma2,
            ExportCompressionMethodArg::Rar => Method::Rar,
            ExportCompressionMethodArg::Brotli => Method::Brotli,
            ExportCompressionMethodArg::Lz4 => Method::Lz4,
            ExportCompressionMethodArg::Copy => Method::Copy,
            ExportCompressionMethodArg::Gzip => Method::Gzip,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub(crate) enum SevenZipFilterArg {
    BcjX86,
    BcjPpc,
    BcjIa64,
    BcjArm,
    BcjArm64,
    BcjArmThumb,
    BcjSparc,
    BcjRiscV,
    Bcj2,
    Delta,
}

impl From<SevenZipFilterArg> for zarlib::operations::SevenZipFilter {
    fn from(filter: SevenZipFilterArg) -> Self {
        use zarlib::operations::SevenZipFilter as Filter;
        match filter {
            SevenZipFilterArg::BcjX86 => Filter::BcjX86,
            SevenZipFilterArg::BcjPpc => Filter::BcjPpc,
            SevenZipFilterArg::BcjIa64 => Filter::BcjIa64,
            SevenZipFilterArg::BcjArm => Filter::BcjArm,
            SevenZipFilterArg::BcjArm64 => Filter::BcjArm64,
            SevenZipFilterArg::BcjArmThumb => Filter::BcjArmThumb,
            SevenZipFilterArg::BcjSparc => Filter::BcjSparc,
            SevenZipFilterArg::BcjRiscV => Filter::BcjRiscV,
            SevenZipFilterArg::Bcj2 => Filter::Bcj2,
            SevenZipFilterArg::Delta => Filter::Delta,
        }
    }
}

#[cfg(feature = "mimalloc")]
const VERSION: &str = concat!(env!("CARGO_PKG_VERSION"), " (mimalloc)");
#[cfg(not(feature = "mimalloc"))]
const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Parser)]
#[command(
    name = "zarc",
    about = "ZAR archive tool - high-performance deduplicating, compressing, and encrypting archiver",
    version = VERSION,
    author,
    disable_help_flag = true,
    help_template = "\
{name} {version}
Copyright (c) 2026 {author} - licensed under MIT OR Apache-2.0

{about-with-newline}
{usage-heading} {usage}

{all-args}{after-help}"
)]
pub(crate) struct Cli {
    #[arg(
        short = 'h',
        long = "help",
        action = clap::ArgAction::HelpLong,
        global = true,
        required = false,
        help = "Print help"
    )]
    pub(crate) help: Option<bool>,

    #[arg(long, global = true, help = "Do not read defaults from zarc.json")]
    pub(crate) no_config: bool,

    #[command(subcommand)]
    pub(crate) command: Command,
}

pub(crate) fn command_with_version_banner() -> clap::Command {
    let banner = format!(
        "zarc {VERSION}\nCopyright (c) 2026 {} - licensed under MIT OR Apache-2.0",
        env!("CARGO_PKG_AUTHORS")
    );
    Cli::command().mut_subcommands(|sub| sub.before_help(banner.clone()))
}

/// Parses the process arguments; subcommand help also shows the version banner.
pub(crate) fn parse_from_env() -> Result<Cli, clap::Error> {
    #[cfg(windows)]
    {
        let parser = std::thread::Builder::new()
            .name("zarc-argument-parser".to_owned())
            .stack_size(4 * 1024 * 1024)
            .spawn(parse_from_env_inner)
            .map_err(|error| clap::Error::raw(clap::error::ErrorKind::Io, error.to_string()))?;
        parser
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    }
    #[cfg(not(windows))]
    parse_from_env_inner()
}

fn parse_from_env_inner() -> Result<Cli, clap::Error> {
    crate::config::parse(std::env::args_os(), || {
        let mut paths = vec![std::env::current_dir()?.join("zarc.json")];
        if let Some(directory) = dirs::config_dir() {
            paths.push(directory.join("zarc.json"));
        }
        Ok(paths)
    })
}

#[derive(Debug, Subcommand)]
#[command(rename_all = "kebab-case")]
pub(crate) enum Command {
    #[command(
        alias = "c",
        about = "Create an archive from files and directories",
        long_about = "Create a new single-commit ZAR archive from specified files and directories. When ARCHIVE ends in .zip, .7z, .rar, .tar, .tar.gz/.tgz, or .tar.xz/.txz, create that format directly without an intermediate ZAR archive.\n\n\
            The pipeline scans all input paths, groups files into empty, tiny (1-8 bytes), small, \
            and big files, detects hard links by filesystem inode/identity to reuse block indices, \
            deduplicates identical contents using xxhash3 and content comparison, compresses data \
            blocks using Zstandard, and optionally encrypts block payloads and headers using AEAD \
            (AES-256-GCM or ChaCha20-Poly1305) with an Argon2id-derived key.\n\n\
            ZIP, 7z, RAR, ISO, TAR, and standalone GZ/BZ2/XZ/ZST input paths are imported using their contents; standalone compressed files use their basename without the compression suffix. \
            Protected ZIP/7z/RAR inputs require --import-password-for PATH. ZIP and 7z symbolic links and supported Windows reparse points are imported. RAR links, multi-volume archives, and special entries are not supported. TAR symbolic links, hard links, and supported special entries are imported; restoration depends on the destination filesystem. See the compatibility matrix for format details.\n\n\
            USAGE EXAMPLES:\n  \
              zarc create archive.zar docs/ src/ file.txt\n  \
              zarc create backup.zip docs/ src/\n  \
              zarc create backup.7z --compression-method lzma2 docs/\n  \
              zarc create backup.rar docs/\n  \
              zarc create backup.tar.gz docs/\n  \
              zarc create backup.tar.xz docs/\n  \
              zarc create converted.zar downloaded.zip\n  \
              zarc create converted.zar downloaded.7z\n  \
              zarc create --import-password-for downloaded.7z converted.zar downloaded.7z\n  \
              zarc create converted.zar downloaded.rar\n  \
              zarc create converted.zar disc.iso\n  \
              zarc create converted.zar downloaded.tar\n  \
              zarc create converted.zar downloaded.tar.gz\n  \
              zarc create converted.zar downloaded.tgz\n  \
              zarc create converted.zar downloaded.txt.gz\n  \
              zarc create --password archive.zar secrets/\n  \
              zarc create --password --aead chacha20-poly1305 archive.zar secrets/\n  \
              zarc create --user archive.zar docs/\n  \
              zarc create --block-size 4M --compression-level 7 archive.zar large_dataset/\n  \
              zarc create --no-progress --metadata archive.zar /var/log/\n  \
              zarc create --special-files archive.zar /dev/\n  \
                zarc create --verbose archive.zar source/\n  \
              zarc create --overwrite archive.zar updated_source/\n  \
              zarc create --include-file '*.rs' --exclude-folder target archive.zar src/"
    )]
    Create {
        #[arg(
            value_name = "ARCHIVE",
            help = "Target archive file path (.zar, .zip, .7z, .rar, .tar, .tar.gz, .tgz, .tar.xz, or .txz)"
        )]
        archive: String,
        #[arg(
            value_name = "PATH",
            required = true,
            num_args = 1..,
            help = "Input files, directories, or ZIP, 7z, RAR, ISO, TAR, TAR.GZ, TGZ, and GZ archives to include"
        )]
        paths: Vec<PathBuf>,
        #[arg(
            long,
            help = "Fail immediately if unsupported special files or symlinks are encountered"
        )]
        strict: bool,
        #[arg(long, help = "Print symbolic-link storage warnings")]
        verbose: bool,
        #[arg(
            long = "metadata",
            alias = "preserve-metadata",
            help = "Save platform-specific owner, group, and permissions"
        )]
        metadata: bool,
        #[arg(
            long = "modification-time",
            alias = "mt",
            help = "Save each entry's modification time"
        )]
        modification_time: bool,
        #[arg(
            long = "creation-time",
            alias = "ct",
            help = "Save each entry's creation time; fail if unavailable"
        )]
        creation_time: bool,
        #[arg(
            long = "access-time",
            alias = "at",
            help = "Save each entry's access time; fail if unavailable"
        )]
        access_time: bool,
        #[arg(long, help = "Save the current OS username in the commit metadata")]
        user: bool,
        #[arg(long, help = "Name of the new commit")]
        commit_name: Option<String>,
        #[arg(
            long,
            help = "Description of the new commit (up to 8 lines, 128 characters per line)"
        )]
        commit_description: Option<String>,
        #[arg(
            long,
            help = "Include named pipes, Unix sockets, and Unix device nodes found in input paths"
        )]
        special_files: bool,
        #[arg(long = "include-file", alias = "if", value_name = "PATTERN", action = clap::ArgAction::Append, help = "Include matching file fnmatch patterns; may be repeated")]
        include_files: Vec<String>,
        #[arg(long = "exclude-file", alias = "ef", value_name = "PATTERN", action = clap::ArgAction::Append, help = "Exclude matching file fnmatch patterns (overrides includes)")]
        exclude_files: Vec<String>,
        #[arg(long = "include-folder", alias = "id", value_name = "PATTERN", action = clap::ArgAction::Append, help = "Include matching folders and their contents")]
        include_folders: Vec<String>,
        #[arg(long = "exclude-folder", alias = "ed", value_name = "PATTERN", action = clap::ArgAction::Append, help = "Exclude matching folders and their contents")]
        exclude_folders: Vec<String>,
        #[arg(long, value_name = "PATH", action = clap::ArgAction::Append, help = "Read include/exclude fnmatch patterns from a text file; prefix excluded patterns with '-'")]
        filelist: Vec<PathBuf>,
        #[arg(long, help = "Replace the target archive if it already exists")]
        overwrite: bool,
        #[arg(long, help = "Suppress progress bars and transfer summaries")]
        no_progress: bool,
        #[arg(
            long,
            help = "Prompt for a default password without echoing input to encrypt the new archive"
        )]
        password: bool,
        #[arg(long = "import-password-for", value_name = "PATH", action = clap::ArgAction::Append, help = "Prompt for the password of this encrypted ZIP/7z/RAR input; repeat for each protected input")]
        import_password_for: Vec<PathBuf>,
        #[arg(
            long,
            conflicts_with = "password",
            help = "Read the encryption password from standard input"
        )]
        password_stdin: bool,
        #[arg(
            long,
            value_name = "ALGORITHM",
            default_value = "aes-256-gcm",
            value_parser = ["aes-256-gcm", "chacha20-poly1305"],
            help = "Content encryption algorithm used with --password or --password-stdin (default: aes-256-gcm)"
        )]
        aead: String,
        #[arg(
            long = "encryption-scope",
            value_name = "SCOPE",
            default_value = "header-and-data",
            value_parser = ["data", "header", "header-and-data"],
            help = "Encrypt data only, header only, or both (default: header-and-data)"
        )]
        encryption_scope: String,
        #[arg(
            long,
            value_name = "SIZE",
            help = "Block payload size (e.g. 64K, 1M, 8M) or 'auto' (default: 8M / memory budget)"
        )]
        block_size: Option<String>,
        #[arg(
            long,
            value_name = "LEVEL",
            help = "Zstandard compression level from -7 (fastest) to 22 (highest, default: 3); direct external creation accepts 0 through 9"
        )]
        compression_level: Option<String>,
        #[arg(
            long,
            value_enum,
            help = "Direct external archive compression method (format inferred from output suffix)"
        )]
        compression_method: Option<ExportCompressionMethodArg>,
        #[arg(
            long,
            value_enum,
            help = "Optional 7z preprocessing filter when creating .7z directly"
        )]
        filter: Option<SevenZipFilterArg>,
    },

    #[command(
        about = "Convert external archives to ZAR",
        long_about = "Convert supported external archives into separate ZAR archives. INPUTS may be archive files or folders; folders are scanned one level deep.\n\n\
            The optional fnmatch --filter is matched against source filenames; by default all \
            supported archive files are selected. Output filenames use the source name with its \
            archive extension replaced by `.zar`. Without --output-folder, each output is placed \
            alongside its source file.\n\n\
            Use --import-password-for PATH for each protected ZIP, 7z, or RAR source. The command reports the current source, step count, and byte progress while converting.\n\n\
            USAGE EXAMPLES:\n  \
              zarc convert downloads/\n  \
              zarc convert downloads/ --filter '*.zip'\n  \
              zarc convert downloads/ --output-folder converted/ --filter '*.tar.gz'\n  \
              zarc convert backup.zip\n  \
              zarc convert backup.zip photos.tar.xz --output-folder converted/\n  \
              zarc convert downloads/ --filter '*.gz'"
    )]
    Convert {
        #[arg(
            value_name = "INPUTS",
            num_args = 1..,
            help = "Archive files or folders containing source archives"
        )]
        inputs: Vec<PathBuf>,
        #[arg(long = "import-password-for", value_name = "PATH", action = clap::ArgAction::Append, help = "Prompt for the password of this encrypted ZIP/7z/RAR source; repeat for each protected source")]
        import_password_for: Vec<PathBuf>,
        #[arg(
            long = "output-folder",
            value_name = "FOLDER",
            help = "Destination folder (default: alongside each source file)"
        )]
        output_folder: Option<PathBuf>,
        #[arg(
            long,
            value_name = "PATTERN",
            default_value = "*",
            help = "fnmatch pattern for source filenames (default: all supported archives)"
        )]
        filter: String,
        #[arg(
            long,
            help = "Replace existing destination archives; duplicate output names are still rejected"
        )]
        overwrite: bool,
        #[arg(
            long,
            value_name = "SIZE",
            help = "Block payload size (e.g. 64K, 1M, 8M) or 'auto' (default: 8M / memory budget)"
        )]
        block_size: Option<String>,
        #[arg(
            long,
            value_name = "LEVEL",
            help = "Zstandard compression level from -7 (fastest) to 22 (highest, default: 3)"
        )]
        compression_level: Option<String>,
    },

    #[command(
        alias = "a",
        about = "Append a new commit to an existing ZAR archive",
        long_about = "Append a new commit to an existing ZAR archive without rewriting earlier commits.\n\n\
            New and modified files or directories are scanned, deduplicated, compressed with \
            Zstandard, and written to a new commit in the archive. The new commit may be encrypted \
            independently with --password, --aead, and --encryption-scope; use --password-for \
            repeatedly to unlock earlier commits that use different passwords. Existing files with matching \
            archive paths will be updated in the new commit's table of contents (TOC), while \
            untouched files from earlier commits remain preserved. ZIP, 7z, RAR, ISO, TAR, TAR.GZ, TGZ, and GZ input paths are imported \
            using their contents. Protected ZIP/7z/RAR inputs require --import-password-for PATH. ZIP and 7z symbolic links and supported Windows reparse points are imported. RAR links, multi-volume archives, and special entries are not supported. TAR symbolic links, hard links, and supported special entries are imported; restoration depends on the destination filesystem. See the compatibility matrix for format details.\n\n\
            USAGE EXAMPLES:\n  \
              zarc add archive.zar newfile.txt extra_docs/\n  \
              zarc add archive.zar downloaded.zip\n  \
              zarc add archive.zar downloaded.7z\n  \
              zarc add archive.zar downloaded.rar\n  \
              zarc add archive.zar disc.iso\n  \
              zarc add archive.zar downloaded.tar\n  \
              zarc add archive.zar downloaded.tar.gz\n  \
              zarc add archive.zar downloaded.tgz\n  \
              zarc add --metadata --no-progress archive.zar updated_src/\n  \
              zarc add --user archive.zar updated_src/\n  \
              zarc add --block-size 1M --compression-level 5 archive.zar photos/\n  \
              zarc add --special-files archive.zar /dev/\n  \
              zarc add --strict archive.zar protected-inputs/\n  \
              zarc add --verbose archive.zar source/\n  \
              zarc add --include-file '*.rs' --exclude-folder target archive.zar src/"
    )]
    Add {
        #[arg(
            value_name = "ARCHIVE",
            help = "Existing archive file path to append to (.zar)"
        )]
        archive: String,
        #[arg(long, help = "Suppress progress bars and transfer summaries")]
        no_progress: bool,
        #[arg(
            value_name = "PATH",
            required = true,
            num_args = 1..,
            help = "Input files, directories, or ZIP, 7z, RAR, ISO, TAR, TAR.GZ, TGZ, and GZ archives to add or update"
        )]
        paths: Vec<PathBuf>,
        #[arg(
            long = "metadata",
            alias = "preserve-metadata",
            help = "Save platform-specific owner, group, and permissions"
        )]
        metadata: bool,
        #[arg(
            long = "modification-time",
            alias = "mt",
            help = "Save each entry's modification time"
        )]
        modification_time: bool,
        #[arg(
            long = "creation-time",
            alias = "ct",
            help = "Save each entry's creation time; fail if unavailable"
        )]
        creation_time: bool,
        #[arg(
            long = "access-time",
            alias = "at",
            help = "Save each entry's access time; fail if unavailable"
        )]
        access_time: bool,
        #[arg(long, help = "Save the current OS username in the commit metadata")]
        user: bool,
        #[arg(long, help = "Name of the new commit")]
        commit_name: Option<String>,
        #[arg(
            long,
            help = "Description of the new commit (up to 8 lines, 128 characters per line)"
        )]
        commit_description: Option<String>,
        #[arg(
            long,
            help = "Include named pipes, Unix sockets, and Unix device nodes found in input paths"
        )]
        special_files: bool,
        #[arg(
            long,
            alias = "pw",
            help = "Prompt for the new commit encryption password"
        )]
        password: bool,
        #[arg(long = "import-password-for", value_name = "PATH", action = clap::ArgAction::Append, help = "Prompt for the password of this encrypted ZIP/7z/RAR input; repeat for each protected input")]
        import_password_for: Vec<PathBuf>,
        #[arg(
            long,
            value_name = "ALGORITHM",
            default_value = "aes-256-gcm",
            value_parser = ["aes-256-gcm", "chacha20-poly1305"],
            help = "Content encryption algorithm used with --password (default: aes-256-gcm)"
        )]
        aead: String,
        #[arg(
            long = "encryption-scope", alias = "es",
            value_name = "SCOPE",
            default_value = "header-and-data",
            value_parser = ["data", "header", "header-and-data"],
            help = "Encrypt data only, header only, or both (default: header-and-data)"
        )]
        encryption_scope: String,
        #[arg(
            long = "password-for", alias = "pwf",
            value_name = "COMMIT_ID",
            action = clap::ArgAction::Append,
            help = "Prompt for a password to unlock this commit; may be repeated"
        )]
        password_for: Vec<String>,
        #[arg(long = "include-file", alias = "if", value_name = "PATTERN", action = clap::ArgAction::Append, help = "Include matching file fnmatch patterns; may be repeated")]
        include_files: Vec<String>,
        #[arg(long = "exclude-file", alias = "ef", value_name = "PATTERN", action = clap::ArgAction::Append, help = "Exclude matching file fnmatch patterns (overrides includes)")]
        exclude_files: Vec<String>,
        #[arg(long = "include-folder", alias = "id", value_name = "PATTERN", action = clap::ArgAction::Append, help = "Include matching folders and their contents")]
        include_folders: Vec<String>,
        #[arg(long = "exclude-folder", alias = "ed", value_name = "PATTERN", action = clap::ArgAction::Append, help = "Exclude matching folders and their contents")]
        exclude_folders: Vec<String>,
        #[arg(long, value_name = "PATH", action = clap::ArgAction::Append, help = "Read include/exclude fnmatch patterns from a text file; prefix excluded patterns with '-'")]
        filelist: Vec<PathBuf>,
        #[arg(
            long,
            help = "Fail if an input file cannot be read or an unsupported input type is encountered"
        )]
        strict: bool,
        #[arg(long, help = "Print symbolic-link storage warnings")]
        verbose: bool,
        #[arg(
            long,
            alias = "bs",
            value_name = "SIZE",
            help = "Block payload size (e.g. 64K, 1M, 8M) or 'auto' (default: 8M / memory budget)"
        )]
        block_size: Option<String>,
        #[arg(
            long,
            alias = "cl",
            value_name = "LEVEL",
            help = "Zstandard compression level from -7 (fastest) to 22 (highest, default: 3)"
        )]
        compression_level: Option<String>,
    },

    #[command(
        alias = "r",
        about = "Record deletion tombstones for files or directories in a new commit",
        long_about = "Record deletion tombstones for specified files or directories in an archive.\n\n\
            Appends a new commit containing deletion records (tombstones). The specified paths \
            will no longer appear in subsequent archive listings or extractions from this commit \
            forward, while historical commits preserve previous states.\n\n\
            USAGE EXAMPLES:\n  \
              zarc remove archive.zar obsolete.log old_directory/\n  \
              zarc remove --no-progress archive.zar temp_files/"
    )]
    Remove {
        #[arg(value_name = "ARCHIVE", help = "Existing archive file path (.zar)")]
        archive: String,
        #[arg(long, help = "Suppress the real-time progress bar")]
        no_progress: bool,
        #[arg(
            value_name = "PATH",
            required = true,
            num_args = 1..,
            help = "One or more archive-relative paths to remove"
        )]
        paths: Vec<PathBuf>,
    },

    #[command(
        alias = "move",
        about = "Rename or move an archive entry in a new commit"
    )]
    Rename {
        #[arg(value_name = "ARCHIVE")]
        archive: String,
        #[arg(value_name = "SOURCE", help = "Existing archive-relative path")]
        source: String,
        #[arg(value_name = "DESTINATION", help = "New archive-relative path")]
        destination: String,
        #[arg(long, help = "Prompt for the default archive password")]
        password: bool,
        #[arg(long = "password-for", value_name = "COMMIT_ID", action = clap::ArgAction::Append)]
        password_for: Vec<String>,
    },

    #[command(
        about = "Remove selected commits from an archive",
        long_about = "Remove commits by ID while retaining all other commits in their original order.\n\n\
            At least one commit must remain. Referenced commits cannot be removed while their \
            references remain. Supply passwords to inspect retained encrypted headers. \
            The archive is replaced in place unless --output specifies a different file.\n\n\
            USAGE EXAMPLES:\n  \
              zarc remove-commits archive.zar 00000002 00000004\n  \
              zarc remove-commits archive.zar 00000001 --output reduced.zar"
    )]
    RemoveCommits {
        #[arg(value_name = "ARCHIVE", help = "Existing archive file path (.zar)")]
        archive: String,
        #[arg(
            value_name = "COMMIT_ID",
            required = true,
            num_args = 1..,
            help = "Commit IDs to remove (8 hexadecimal digits each)"
        )]
        commits: Vec<String>,
        #[arg(
            short = 'o',
            long,
            value_name = "FILE",
            help = "Write to a different archive"
        )]
        output: Option<String>,
        #[arg(long, help = "Prompt for the default archive password")]
        password: bool,
        #[arg(long = "password-for", value_name = "COMMIT_ID", action = clap::ArgAction::Append)]
        password_for: Vec<String>,
    },

    #[command(about = "List cross-commit file references")]
    References {
        #[arg(value_name = "ARCHIVE")]
        archive: String,
        #[arg(long, help = "Prompt for the default archive password")]
        password: bool,
        #[arg(long = "password-for", value_name = "COMMIT_ID", action = clap::ArgAction::Append)]
        password_for: Vec<String>,
    },

    #[command(
        alias = "m",
        about = "List, set or remove custom archive metadata (key/value pairs)",
        long_about = "List, set or remove custom key/value metadata stored in the archive.\n\n\
            Without --set and --remove, the current metadata is listed. Changes are recorded in a \
            new commit without file changes. Values are stored as integer, float or string \
            depending on how they parse. Keys are limited to 64 ASCII letters, digits, \
            underscores, or periods; `zar.` is reserved. String values are limited to \
            1024 characters.\n\n\
            USAGE EXAMPLES:\n  \
              zarc meta archive.zar\n  \
              zarc meta archive.zar --set author=Jane --set revision=3\n  \
              zarc meta archive.zar --remove author"
    )]
    Meta {
        #[arg(value_name = "ARCHIVE", help = "Existing archive file path (.zar)")]
        archive: String,
        #[arg(
            short = 's',
            long = "set",
            value_name = "KEY=VALUE",
            help = "Set a metadata key (may be repeated)"
        )]
        set: Vec<String>,
        #[arg(
            short = 'r',
            long = "remove",
            value_name = "KEY",
            help = "Remove a metadata key (may be repeated)"
        )]
        remove: Vec<String>,
    },

    #[command(about = "Set or remove the name and description of a commit")]
    CommitDetails {
        archive: String,
        #[arg(value_name = "COMMIT_ID")]
        commit: String,
        #[arg(long, conflicts_with = "remove_name")]
        name: Option<String>,
        #[arg(long, conflicts_with = "name")]
        remove_name: bool,
        #[arg(long, conflicts_with = "remove_description")]
        description: Option<String>,
        #[arg(long, conflicts_with = "description")]
        remove_description: bool,
        #[arg(long, help = "Prompt for the encrypted commit password")]
        password: bool,
    },

    #[command(
        alias = "j",
        about = "Merge a contiguous range of commits into a single commit",
        long_about = "Compact and merge a contiguous range of commits from --from through --to into a single commit.\n\n\
            Eliminates intermediate file revisions and unreferenced data blocks across the specified \
            commit range, producing a more compact archive while preserving earlier and later commits.\n\n\
            USAGE EXAMPLES:\n  \
              zarc join archive.zar --from 00000001 --to 00000004\n  \
              zarc join archive.zar --from 00000001 --to 00000002 --block-size 2M"
    )]
    Join {
        #[arg(value_name = "ARCHIVE", help = "Archive file path to compact (.zar)")]
        archive: String,
        #[arg(long, help = "Suppress real-time compaction progress")]
        no_progress: bool,
        #[arg(
            long,
            value_name = "ID",
            required = true,
            help = "Starting commit ID (8 hex digits, e.g. '00000001')"
        )]
        from: String,
        #[arg(
            long,
            value_name = "ID",
            required = true,
            help = "Ending commit ID (8 hex digits, inclusive)"
        )]
        to: String,
        #[arg(
            long,
            value_name = "SIZE",
            help = "Block payload size for rewritten blocks (e.g. 64K, 1M, 8M) or 'auto'"
        )]
        block_size: Option<String>,
        #[arg(
            long,
            value_name = "LEVEL",
            help = "Zstandard compression level from -7 to 22 (default: 3)"
        )]
        compression_level: Option<String>,
    },

    #[command(
        about = "Encrypt or re-encrypt an inclusive range of commits",
        long_about = "Encrypt or re-encrypt commits in an inclusive commit-ID range.\n\n\
            A new encryption password is prompted without echo. Existing encrypted commits require \
            their current password; without --strict, commits without a current password are \
            preserved unchanged. Use --password for a default current password or repeat \
            --password-for for commit-specific current passwords. The archive is replaced in place \
            unless --output specifies a different destination.\n\n\
            USAGE EXAMPLES:\n  \
              zarc encrypt archive.zar --from 00000001 --to 00000003\n  \
              zarc encrypt archive.zar --from 00000001 --to 00000003 --output encrypted.zar --strict"
    )]
    Encrypt {
        #[arg(value_name = "ARCHIVE", help = "Existing archive file path (.zar)")]
        archive: String,
        #[arg(
            long,
            value_name = "ID",
            required = true,
            help = "Starting commit ID (8 hex digits, inclusive)"
        )]
        from: String,
        #[arg(
            long,
            value_name = "ID",
            required = true,
            help = "Ending commit ID (8 hex digits, inclusive)"
        )]
        to: String,
        #[arg(
            short = 'o',
            long,
            value_name = "FILE",
            help = "Write the transformed archive to a different file (default: replace input)"
        )]
        output: Option<String>,
        #[arg(
            long,
            help = "Prompt for the default current password of encrypted commits"
        )]
        password: bool,
        #[arg(
            long = "password-for",
            value_name = "COMMIT_ID",
            action = clap::ArgAction::Append,
            help = "Prompt for a current password for this commit; may be repeated"
        )]
        password_for: Vec<String>,
        #[arg(
            long,
            value_name = "ALGORITHM",
            default_value = "aes-256-gcm",
            value_parser = ["aes-256-gcm", "chacha20-poly1305"],
            help = "Content encryption algorithm (default: aes-256-gcm)"
        )]
        aead: String,
        #[arg(
            long = "encryption-scope",
            value_name = "SCOPE",
            default_value = "header-and-data",
            value_parser = ["data", "header", "header-and-data"],
            help = "Encrypt data only, header only, or both (default: header-and-data)"
        )]
        encryption_scope: String,
        #[arg(
            long,
            help = "Fail if an encrypted commit cannot be unlocked with supplied passwords"
        )]
        strict: bool,
    },

    #[command(
        about = "Decrypt an inclusive range of commits",
        long_about = "Decrypt commits in an inclusive commit-ID range.\n\n\
            Current passwords are prompted without echo using --password for a default password \
            or repeated --password-for options for commit-specific passwords. Without --strict, \
            encrypted commits without a current password are preserved unchanged. The archive is \
            replaced in place unless --output specifies a different destination.\n\n\
            USAGE EXAMPLES:\n  \
              zarc decrypt archive.zar --from 00000001 --to 00000003 --password --strict\n  \
              zarc decrypt archive.zar --from 00000001 --to 00000003 --output decrypted.zar"
    )]
    Decrypt {
        #[arg(value_name = "ARCHIVE", help = "Existing archive file path (.zar)")]
        archive: String,
        #[arg(
            long,
            value_name = "ID",
            required = true,
            help = "Starting commit ID (8 hex digits, inclusive)"
        )]
        from: String,
        #[arg(
            long,
            value_name = "ID",
            required = true,
            help = "Ending commit ID (8 hex digits, inclusive)"
        )]
        to: String,
        #[arg(
            short = 'o',
            long,
            value_name = "FILE",
            help = "Write the transformed archive to a different file (default: replace input)"
        )]
        output: Option<String>,
        #[arg(
            long,
            help = "Prompt for the default password to unlock encrypted commits"
        )]
        password: bool,
        #[arg(
            long = "password-for",
            value_name = "COMMIT_ID",
            action = clap::ArgAction::Append,
            help = "Prompt for a password for this commit; may be repeated"
        )]
        password_for: Vec<String>,
        #[arg(
            long,
            help = "Fail if an encrypted commit cannot be unlocked with supplied passwords"
        )]
        strict: bool,
    },

    #[command(
        alias = "k",
        about = "Verify archive integrity, framing, and block checksums",
        long_about = "Verify archive container framing, commit headers, and block checksums.\n\n\
            Validates container magic, commit header frames, data block checksums (xxhash3), \
            and table-of-contents consistency. If corrupted or damaged framing is encountered, \
            the optional --recover flag scans ahead to resynchronize at the next valid commit.\n\n\
            USAGE EXAMPLES:\n  \
              zarc check archive.zar\n  \
              zarc check --recover archive.zar\n  \
              zarc check --password archive.zar"
    )]
    Check {
        #[arg(value_name = "ARCHIVE", help = "Archive file path to check (.zar)")]
        archive: String,
        #[arg(long, help = "Suppress real-time verification progress")]
        no_progress: bool,
        #[arg(
            long,
            help = "Attempt to scan past damaged framing gaps and resynchronize at valid commits"
        )]
        recover: bool,
        #[arg(
            long,
            help = "Prompt for a default password to unlock every encrypted commit"
        )]
        password: bool,
        #[arg(
            long = "password-for",
            value_name = "COMMIT_ID",
            action = clap::ArgAction::Append,
            help = "Prompt for a password for this commit; may be repeated"
        )]
        password_for: Vec<String>,
    },

    #[command(
        alias = "i",
        about = "Display commit changes, metadata, framing sizes, and deduplication stats",
        long_about = "Display header content changes, metadata, payload sizes, and compression ratios for commits in the archive.\n\n\
            Reads commit headers and block-frame metadata without decompressing file contents. \
            Header content changes are shown for each readable commit. Use -v for per-file-group \
            and deduplication statistics. Up to 10 cross-commit references are shown by default; \
            use -vv to show all readable references. Repeat -v to also show each \
            block's size, compression ratio, file count, and file groups. Both levels read frame \
            metadata without decompressing file contents. JSON output is available separately.\n\n\
            USAGE EXAMPLES:\n  \
              zarc info archive.zar\n  \
              zarc info -v archive.zar\n  \
              zarc info -vv archive.zar\n  \
              zarc info --json archive.zar\n  \
              zarc info --meta archive.zar"
    )]
    Info {
        #[arg(value_name = "ARCHIVE", help = "Archive file path to inspect (.zar)")]
        archive: String,
        #[arg(
            short = 'v',
            long,
            action = clap::ArgAction::Count,
            conflicts_with = "json",
            help = "Show up to four description lines and per-commit file group statistics; repeat to show full descriptions, all references, and block details"
        )]
        verbose: u8,
        #[arg(
            long,
            help = "Output commit changes, metadata, and framing sizes as JSON"
        )]
        json: bool,
        #[arg(
            short = 'm',
            long = "meta",
            conflicts_with_all = ["json", "verbose"],
            help = "Show the custom key=value metadata stored in the archive"
        )]
        meta: bool,
        #[arg(long, help = "Prompt for the default password of encrypted commits")]
        password: bool,
        #[arg(long = "password-for", value_name = "COMMIT_ID", action = clap::ArgAction::Append, help = "Prompt for a password for this commit; may be repeated")]
        password_for: Vec<String>,
    },

    #[command(about = "Compare archive contents between two commits")]
    Diff {
        #[arg(value_name = "ARCHIVE", help = "Archive file path")]
        archive: String,
        #[arg(value_name = "START", help = "Starting commit ID")]
        start: String,
        #[arg(value_name = "END", help = "Ending commit ID")]
        end: String,
        #[arg(long, help = "Prompt for the default password of encrypted commits")]
        password: bool,
        #[arg(long = "password-for", value_name = "COMMIT_ID", action = clap::ArgAction::Append, help = "Prompt for a password for this commit; may be repeated")]
        password_for: Vec<String>,
    },

    #[command(
        about = "Search archive files for a regular expression",
        long_about = "Search regular files selected by an archive-relative glob. Results contain matching lines and optional surrounding context.\n\n\
            USAGE EXAMPLES:\n  \
              zarc grep archive.zar 'TODO|FIXME' --file-filter '*.rs'\n  \
              zarc grep archive.zar error -B 2 -A 3\n  \
              zarc grep archive.zar --shell"
    )]
    Grep {
        #[arg(value_name = "ARCHIVE", help = "Archive file path to search")]
        archive: String,
        #[arg(
            value_name = "REGEX",
            required_unless_present = "shell",
            conflicts_with = "shell",
            help = "Regular expression to match per line"
        )]
        pattern: Option<String>,
        #[arg(long, help = "Open an interactive search shell with session history")]
        shell: bool,
        #[arg(
            long = "file-filter",
            default_value = "*",
            conflicts_with = "shell",
            value_name = "GLOB",
            help = "Select archive-relative file paths"
        )]
        file_filter: String,
        #[arg(
            short = 'B',
            long,
            default_value_t = 0,
            value_name = "LINES",
            help = "Include lines before each match"
        )]
        before: usize,
        #[arg(
            short = 'A',
            long,
            default_value_t = 0,
            value_name = "LINES",
            help = "Include lines after each match"
        )]
        after: usize,
        #[arg(
            long,
            value_name = "COMMIT_ID",
            help = "Search the archive as of this commit"
        )]
        to: Option<String>,
        #[arg(long, help = "Prompt for the default password of encrypted commits")]
        password: bool,
        #[arg(long = "password-for", value_name = "COMMIT_ID", action = clap::ArgAction::Append, help = "Prompt for a password for this commit; may be repeated")]
        password_for: Vec<String>,
    },

    #[command(
        alias = "l",
        about = "List files and directories in the archive table of contents",
        long_about = "List files, directories, symlinks, and special entries stored in the archive.\n\n\
            Reads the logical table of contents (TOC) up to the latest commit, or up to the commit \
            specified by --to. Does not decompress or read data payloads. Use -v to show files \
            replaced by newer commits and commits skipped because their passwords are missing.\n\n\
            USAGE EXAMPLES:\n  \
             zarc list archive.zar\n  \
             zarc list archive.zar -v\n  \
             zarc list archive.zar --to 00000002\n  \
              zarc list archive.zar --include-file '*.txt'\n  \
              zarc list --password encrypted.zar"
    )]
    List {
        #[arg(value_name = "ARCHIVE", help = "Archive file path to list (.zar)")]
        archive: String,
        #[arg(
            long,
            value_name = "COMMIT_ID",
            help = "List archive contents as of this commit ID (8 hex digits)"
        )]
        to: Option<String>,
        #[arg(
            long,
            value_name = "COMMIT_ID",
            conflicts_with = "commit_names",
            help = "First commit to include (8 hex digits, inclusive)"
        )]
        from: Option<String>,
        #[arg(long = "commit-name", value_name = "PATTERN", action = clap::ArgAction::Append,
            conflicts_with_all = ["from", "to"],
            help = "Include commits whose names match this fnmatch pattern; may be repeated")]
        commit_names: Vec<String>,
        #[arg(
            short = 'v',
            long,
            help = "Show replaced files and commits skipped for missing passwords"
        )]
        verbose: bool,
        #[arg(
            long,
            help = "Prompt for a default password to unlock every encrypted commit header"
        )]
        password: bool,
        #[arg(
            long = "password-for",
            value_name = "COMMIT_ID",
            action = clap::ArgAction::Append,
            help = "Prompt for a password to unlock this commit header; may be repeated"
        )]
        password_for: Vec<String>,
        #[arg(long = "include-file", alias = "if", value_name = "PATTERN", action = clap::ArgAction::Append, help = "Include matching file fnmatch patterns; may be repeated")]
        include_files: Vec<String>,
        #[arg(long = "exclude-file", alias = "ef", value_name = "PATTERN", action = clap::ArgAction::Append, help = "Exclude matching file fnmatch patterns (overrides includes)")]
        exclude_files: Vec<String>,
        #[arg(long = "include-folder", alias = "id", value_name = "PATTERN", action = clap::ArgAction::Append, help = "Include matching folders and their contents")]
        include_folders: Vec<String>,
        #[arg(long = "exclude-folder", alias = "ed", value_name = "PATTERN", action = clap::ArgAction::Append, help = "Exclude matching folders and their contents")]
        exclude_folders: Vec<String>,
        #[arg(long, value_name = "PATH", action = clap::ArgAction::Append, help = "Read include/exclude fnmatch patterns from a text file; prefix excluded patterns with '-'")]
        filelist: Vec<PathBuf>,
    },

    #[command(
        alias = "e",
        about = "Extract files and directories from the archive to a destination",
        long_about = "Extract archived files, directories, and special entries into a destination directory.\n\n\
            Streams and decompresses data blocks directly to target files with SHA/xxhash3 \
            verification. Provides configurable policies for handling case-insensitive filesystem \
            collisions and existing files on disk.\n\n\
            USAGE EXAMPLES:\n  \
              zarc extract archive.zar --output ./extracted/\n  \
                zarc extract source.zip --output ./unpacked/\n \
                zarc extract source.tar.gz --output ./unpacked/\n \
              zarc extract archive.zar -o ./output/ --collision rename --existing overwrite\n  \
              zarc extract --dry-run archive.zar\n  \
              zarc extract --metadata --symlinks archive.zar\n  \
              zarc extract --password archive.zar\n  \
              zarc extract --rar-password archive.rar\n  \
              zarc extract --include-file '*.txt' --exclude-folder private archive.zar"
    )]
    Extract {
        #[arg(value_name = "ARCHIVE", help = "Archive file path to extract (.zar)")]
        archive: String,
        #[arg(
            long,
            help = "Suppress the real-time extraction progress bar and speed"
        )]
        no_progress: bool,
        #[arg(
            long,
            value_enum,
            default_value = "auto",
            help = "Recheck block checksums while extracting: auto for network/legacy filesystems, always, or never"
        )]
        recheck_block_checksums: ChecksumRecheck,
        #[arg(
            short = 'o',
            long,
            value_name = "DIR",
            default_value = ".",
            help = "Output directory where files will be extracted (default: current directory '.')"
        )]
        output: PathBuf,
        #[arg(
            long,
            value_name = "COMMIT_ID",
            help = "Extract archive state as of this commit ID (8 hex digits)"
        )]
        to: Option<String>,
        #[arg(
            long,
            value_name = "COMMIT_ID",
            conflicts_with = "commit_names",
            help = "First commit to include (8 hex digits, inclusive)"
        )]
        from: Option<String>,
        #[arg(long = "commit-name", value_name = "PATTERN", action = clap::ArgAction::Append,
            conflicts_with_all = ["from", "to"],
            help = "Include commits whose names match this fnmatch pattern; may be repeated")]
        commit_names: Vec<String>,
        #[arg(
            long,
            value_name = "POLICY",
            default_value = "error",
            help = "Policy for case-only path collisions on case-insensitive filesystems: error (default), rename, first, latest, or ask"
        )]
        collision: String,
        #[arg(
            long,
            value_name = "POLICY",
            default_value = "error",
            help = "Policy for existing destination files: error (default), overwrite, skip, or ask (yes/no/always/never)"
        )]
        existing: String,
        #[arg(
            long,
            help = "Simulate extraction and print planned actions without modifying disk"
        )]
        dry_run: bool,
        #[arg(
            long = "metadata",
            alias = "preserve-metadata",
            help = "Restore recorded timestamps and platform-specific owner, group, and permissions"
        )]
        metadata: bool,
        #[arg(
            long,
            help = "Create archived symbolic links and supported Windows reparse points (only targets within the extraction root)"
        )]
        symlinks: bool,
        #[arg(
            long = "allow-external-link-targets",
            requires = "symlinks",
            help = "Allow absolute or extraction-root-escaping symbolic-link and reparse targets"
        )]
        allow_external_link_targets: bool,
        #[arg(
            long,
            help = "Create archived Unix character and block devices (requires sufficient privileges)"
        )]
        devices: bool,
        #[arg(
            long,
            help = "Skip the top-level folder of every archive path and extract its contents directly"
        )]
        strip_top_level: bool,
        #[arg(
            long,
            help = "Prompt for a default password to unlock every encrypted commit"
        )]
        password: bool,
        #[arg(long, conflicts_with_all = ["password", "password_for"], help = "Read the default archive password from standard input")]
        password_stdin: bool,
        #[arg(
            long = "password-for",
            value_name = "COMMIT_ID",
            action = clap::ArgAction::Append,
            help = "Prompt for a password for this commit; may be repeated"
        )]
        password_for: Vec<String>,
        #[arg(
            long = "rar-password",
            help = "Prompt for the encrypted RAR source password when extracting RAR"
        )]
        rar_password: bool,

        #[arg(long = "include-file", alias = "if", value_name = "PATTERN", action = clap::ArgAction::Append, help = "Include matching file fnmatch patterns; may be repeated")]
        include_files: Vec<String>,
        #[arg(long = "exclude-file", alias = "ef", value_name = "PATTERN", action = clap::ArgAction::Append, help = "Exclude matching file fnmatch patterns (overrides includes)")]
        exclude_files: Vec<String>,
        #[arg(long = "include-folder", alias = "id", value_name = "PATTERN", action = clap::ArgAction::Append, help = "Include matching folders and their contents")]
        include_folders: Vec<String>,
        #[arg(long = "exclude-folder", alias = "ed", value_name = "PATTERN", action = clap::ArgAction::Append, help = "Exclude matching folders and their contents")]
        exclude_folders: Vec<String>,
        #[arg(long, value_name = "PATH", action = clap::ArgAction::Append, help = "Read include/exclude fnmatch patterns from a text file; prefix excluded patterns with '-'")]
        filelist: Vec<PathBuf>,
    },
    #[command(
        about = "Export a ZAR archive to ZIP, 7z, RAR, or TAR",
        long_about = "Export the archive state through the latest commit, or through --to when specified. The container is selected from its suffix: .zip, .7z, .rar, or .tar.*. ZIP, 7z, and TAR preserve symbolic links, supported Windows reparse points, and Unix special entries. RAR preserves symbolic links and Unix special entry types, but not Windows reparse points or device numbers.

USAGE EXAMPLES:
  zarc export archive.zar archive.zip
  zarc export archive.zar archive.7z --to 00000002
  zarc export archive.zar archive.rar --compression-method rar
  zarc export archive.zar archive.tar.gz --compression-method gzip
  zarc export archive.zar archive.7z --compression-method lzma2 --filter bcj-x86
  zarc export archive.zar encrypted.zip --compression-level 9 --output-password"
    )]
    Export {
        #[arg(value_name = "ARCHIVE", help = "ZAR archive to export")]
        archive: String,
        #[arg(
            value_name = "OUTPUT",
            help = "Output file (.zip, .7z, .rar, or .tar, optionally compressed)"
        )]
        output: PathBuf,
        #[arg(
            long,
            value_name = "COMMIT_ID",
            help = "Export archive state through this commit"
        )]
        to: Option<String>,
        #[arg(
            long,
            value_name = "LEVEL",
            default_value_t = 6,
            value_parser = clap::value_parser!(u8).range(0..=9),
            help = "Compression level from 0 (fastest) to 9 (best compression)"
        )]
        compression_level: u8,
        #[arg(
            long,
            value_enum,
            help = "Compression method; inferred from the output suffix by default"
        )]
        compression_method: Option<ExportCompressionMethodArg>,
        #[arg(long, value_enum, help = "Optional 7z preprocessing filter")]
        filter: Option<SevenZipFilterArg>,
        #[arg(
            long,
            help = "Prompt for a default password to unlock every encrypted commit"
        )]
        password: bool,
        #[arg(long, conflicts_with_all = ["password", "password_for", "output_password_stdin"], help = "Read the default password from standard input")]
        password_stdin: bool,
        #[arg(long = "password-for", value_name = "COMMIT_ID", action = clap::ArgAction::Append, help = "Prompt for a password for this commit; may be repeated")]
        password_for: Vec<String>,
        #[arg(
            long,
            conflicts_with = "output_password_stdin",
            help = "Prompt for a password to protect the exported ZIP, 7z, or RAR archive"
        )]
        output_password: bool,
        #[arg(long = "output-password-stdin", conflicts_with_all = ["password", "password_stdin", "password_for", "output_password"], help = "Read the exported archive password from standard input")]
        output_password_stdin: bool,
        #[arg(
            long,
            value_name = "POLICY",
            default_value = "error",
            help = "Policy for case-only path collisions on case-insensitive filesystems: error (default), rename, first, latest, or ask"
        )]
        collision: String,
        #[arg(
            long,
            value_name = "POLICY",
            conflicts_with = "overwrite",
            help = "Policy for an existing output file: error (default), overwrite, skip, or ask"
        )]
        existing: Option<String>,
        #[arg(
            long,
            help = "Replace the output file if it already exists (shortcut for --existing overwrite)"
        )]
        overwrite: bool,
        #[arg(long, help = "Suppress progress bars and transfer summaries")]
        no_progress: bool,
    },
}
