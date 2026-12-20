// Option types shared by the archive operations.

/// Passwords used to unlock encrypted commits.
///
/// `defaultPassword` is tried for every encrypted commit without a specific
/// entry in `commitPasswords`. A string literal creates a set with only a
/// default password.
///
/// Passwords are passed to zarlib as UTF-8. CoreZAR clears its serialized
/// request buffers after each call, but Swift `String` values cannot be wiped;
/// obtain passwords from a secure prompt and avoid logging them.
public struct PasswordSet: Sendable, Hashable, ExpressibleByStringLiteral {
    public var defaultPassword: String?
    public var commitPasswords: [CommitID: String]

    public init(default defaultPassword: String? = nil, commits commitPasswords: [CommitID: String] = [:]) {
        self.defaultPassword = defaultPassword
        self.commitPasswords = commitPasswords
    }

    public init(stringLiteral value: String) {
        self.init(default: value)
    }

    /// No passwords.
    public static let none = PasswordSet()

    public var isEmpty: Bool { defaultPassword == nil && commitPasswords.isEmpty }

    func apply(to request: inout JSONObjectBuilder) {
        request.set("password", defaultPassword)
        if !commitPasswords.isEmpty {
            let members = commitPasswords.sorted { $0.key < $1.key }.map { ($0.key.description, JSONValue.string($0.value)) }
            request.set("passwords", .object(members))
        }
    }
}

/// Authenticated encryption algorithm for encrypted commits.
public enum EncryptionAlgorithm: String, Sendable, Hashable, CaseIterable {
    case aes256GCM = "aes-256-gcm"
    case chaCha20Poly1305 = "chacha20-poly1305"

    init(json: JSONReader) throws {
        guard let algorithm = EncryptionAlgorithm(rawValue: try json.string()) else {
            throw json.mismatch("encryption algorithm")
        }
        self = algorithm
    }
}

/// Which parts of a commit are encrypted.
public enum EncryptionScope: String, Sendable, Hashable, CaseIterable {
    /// Only file data. The commit header (file list) stays readable without a password.
    case data
    /// Only the commit header.
    case header
    /// Header and data (the default).
    case headerAndData = "header-and-data"
}

/// Password-based encryption for new commits.
public struct Encryption: Sendable, Hashable {
    public var password: String
    public var algorithm: EncryptionAlgorithm
    public var scope: EncryptionScope

    public init(password: String, algorithm: EncryptionAlgorithm = .aes256GCM, scope: EncryptionScope = .headerAndData) {
        self.password = password
        self.algorithm = algorithm
        self.scope = scope
    }

    func apply(to request: inout JSONObjectBuilder) {
        request.set("password", password)
        request.set("aead", algorithm.rawValue)
        request.set("encryption_scope", scope.rawValue)
    }
}

/// Block size and zstd compression level for new data.
public struct EncodingOptions: Sendable, Hashable {
    /// Block size in bytes: `0` for automatic sizing, or 64 KiB through 32 MiB.
    public var blockSize: Int
    /// zstd compression level from -7 through 22.
    public var compressionLevel: Int

    /// The default block size (8 MiB).
    public static let defaultBlockSize = 8 * 1024 * 1024
    /// The default compression level (3).
    public static let defaultCompressionLevel = 3

    public init(blockSize: Int = EncodingOptions.defaultBlockSize, compressionLevel: Int = EncodingOptions.defaultCompressionLevel) {
        self.blockSize = blockSize
        self.compressionLevel = compressionLevel
    }

    func apply(to request: inout JSONObjectBuilder) throws {
        guard blockSize >= 0 else {
            throw ZARError(code: .invalidRequest, message: "block size must not be negative")
        }
        request.set("block_size", blockSize)
        request.set("compression_level", compressionLevel)
    }
}

/// Options for ``ZARArchive/export(to:options:)``.
public struct ExportOptions: Sendable, Hashable {
    public var to: CommitID?
    public var compressionLevel: UInt8
    public var compressionMethod: ExportCompressionMethod?
    public var sevenZipFilter: SevenZipFilter?
    public var outputPassword: String?
    public var passwords: PasswordSet
    public var overwrite: Bool

    public init(
        to: CommitID? = nil, compressionLevel: UInt8 = 6,
        compressionMethod: ExportCompressionMethod? = nil,
        sevenZipFilter: SevenZipFilter? = nil, outputPassword: String? = nil,
        passwords: PasswordSet = .none, overwrite: Bool = false
    ) {
        self.to = to
        self.compressionLevel = compressionLevel
        self.compressionMethod = compressionMethod
        self.sevenZipFilter = sevenZipFilter
        self.outputPassword = outputPassword
        self.passwords = passwords
        self.overwrite = overwrite
    }
}

/// Compression methods supported by the external archive exporter.
public enum ExportCompressionMethod: String, Sendable, Hashable, CaseIterable {
    case deflate, deflate64, bzip2, zstandard, xz, ppmd, lzma, lzma2, rar, brotli, lz4, copy, gzip
}

/// Optional 7z precompression filter.
public enum SevenZipFilter: String, Sendable, Hashable, CaseIterable {
    case bcjX86 = "bcj-x86"
    case bcjPpc = "bcj-ppc"
    case bcjIa64 = "bcj-ia64"
    case bcjArm = "bcj-arm"
    case bcjArm64 = "bcj-arm64"
    case bcjArmThumb = "bcj-arm-thumb"
    case bcjSparc = "bcj-sparc"
    case bcjRiscV = "bcj-risc-v"
    case bcj2
    case delta
}

/// fnmatch-style include and exclude patterns for files and folders.
public struct PathFilters: Sendable, Hashable {
    public var includeFiles: [String]
    public var excludeFiles: [String]
    public var includeFolders: [String]
    public var excludeFolders: [String]

    public init(
        includeFiles: [String] = [], excludeFiles: [String] = [],
        includeFolders: [String] = [], excludeFolders: [String] = []
    ) {
        self.includeFiles = includeFiles
        self.excludeFiles = excludeFiles
        self.includeFolders = includeFolders
        self.excludeFolders = excludeFolders
    }

    /// No filtering.
    public static let none = PathFilters()

    func apply(to request: inout JSONObjectBuilder) {
        request.setIfNotEmpty("include_files", includeFiles)
        request.setIfNotEmpty("exclude_files", excludeFiles)
        request.setIfNotEmpty("include_folders", includeFolders)
        request.setIfNotEmpty("exclude_folders", excludeFolders)
    }
}

/// Filesystem metadata recorded for new entries. Nothing is recorded by default.
public struct SavedMetadata: OptionSet, Sendable, Hashable {
    public let rawValue: UInt8

    public init(rawValue: UInt8) {
        self.rawValue = rawValue
    }

    /// Owner, group, and permissions.
    public static let attributes = SavedMetadata(rawValue: 1 << 0)
    public static let modificationTime = SavedMetadata(rawValue: 1 << 1)
    public static let creationTime = SavedMetadata(rawValue: 1 << 2)
    public static let accessTime = SavedMetadata(rawValue: 1 << 3)
    /// The user name recorded with the commit.
    public static let user = SavedMetadata(rawValue: 1 << 4)

    public static let all: SavedMetadata = [.attributes, .modificationTime, .creationTime, .accessTime, .user]

    func apply(to request: inout JSONObjectBuilder) {
        request.set("save_metadata", contains(.attributes))
        request.set("save_modification_time", contains(.modificationTime))
        request.set("save_creation_time", contains(.creationTime))
        request.set("save_access_time", contains(.accessTime))
        request.set("save_user", contains(.user))
    }
}

/// Selects which commits' changes a read operation applies.
public enum CommitSelection: Sendable, Hashable {
    /// Every commit (the latest state).
    case all
    /// An inclusive commit range; `nil` means the first or the last commit.
    case range(from: CommitID?, to: CommitID?)
    /// Commits whose names match any of the fnmatch patterns.
    case names([String])

    /// The state at `commit`, including all earlier commits.
    public static func upTo(_ commit: CommitID) -> CommitSelection { .range(from: nil, to: commit) }

    func apply(to request: inout JSONObjectBuilder) {
        switch self {
        case .all:
            break
        case .range(let from, let to):
            request.set("from", from?.description)
            request.set("to", to?.description)
        case .names(let patterns):
            request.set("commit_names", patterns)
        }
    }
}

/// How extraction resolves two archive entries that map to the same destination path.
public enum CollisionPolicy: String, Sendable, Hashable, CaseIterable {
    case error, latest, first, rename, ask
}

/// How extraction treats files that already exist at the destination.
public enum ExistingFilePolicy: String, Sendable, Hashable, CaseIterable {
    case overwrite, skip, error, ask
}

/// A commit name or description edit for ``ZARArchive/updateCommitDetails(_:name:description:passwords:)``.
public enum CommitFieldUpdate: Sendable, Hashable, ExpressibleByStringLiteral {
    /// Keep the current value.
    case unchanged
    /// Replace the value.
    case set(String)
    /// Remove the value.
    case remove

    public init(stringLiteral value: String) {
        self = .set(value)
    }

    func apply(_ key: String, to request: inout JSONObjectBuilder) {
        switch self {
        case .unchanged: break
        case .set(let value): request.set(key, .string(value))
        case .remove: request.set(key, .null)
        }
    }
}

/// Options for ``ZARArchive/create(from:options:)``.
public struct CreateOptions: Sendable, Hashable {
    public var commitName: String?
    public var commitDescription: String?
    public var encoding: EncodingOptions
    public var encryption: Encryption?
    public var filters: PathFilters
    public var savedMetadata: SavedMetadata
    /// Store named pipes, Unix sockets, and device nodes.
    public var includeSpecialFiles: Bool
    /// Passwords for encrypted ZIP and 7z files listed in the input paths, keyed by input path.
    public var inputPasswords: [String: [UInt8]]
    /// Replace an existing archive file.
    public var overwrite: Bool
    /// Fail on unreadable inputs instead of skipping them with a warning.
    public var strict: Bool
    public var verbose: Bool

    public init(
        commitName: String? = nil, commitDescription: String? = nil,
        encoding: EncodingOptions = .init(), encryption: Encryption? = nil,
        filters: PathFilters = .none, savedMetadata: SavedMetadata = [],
        includeSpecialFiles: Bool = false, inputPasswords: [String: [UInt8]] = [:], overwrite: Bool = false,
        strict: Bool = false, verbose: Bool = false
    ) {
        self.commitName = commitName
        self.commitDescription = commitDescription
        self.encoding = encoding
        self.encryption = encryption
        self.filters = filters
        self.savedMetadata = savedMetadata
        self.includeSpecialFiles = includeSpecialFiles
        self.inputPasswords = inputPasswords
        self.overwrite = overwrite
        self.strict = strict
        self.verbose = verbose
    }
}

/// Options for ``ZARArchive/add(_:options:)``.
public struct AddOptions: Sendable, Hashable {
    public var commitName: String?
    public var commitDescription: String?
    public var encoding: EncodingOptions
    /// Encrypts the new commit.
    public var encryption: Encryption?
    /// Passwords for existing encrypted commits.
    public var passwords: PasswordSet
    public var filters: PathFilters
    public var savedMetadata: SavedMetadata
    public var includeSpecialFiles: Bool
    /// Passwords for encrypted ZIP and 7z files listed in the input paths, keyed by input path.
    public var inputPasswords: [String: [UInt8]]
    public var strict: Bool
    public var verbose: Bool

    public init(
        commitName: String? = nil, commitDescription: String? = nil,
        encoding: EncodingOptions = .init(), encryption: Encryption? = nil,
        passwords: PasswordSet = .none, inputPasswords: [String: [UInt8]] = [:], filters: PathFilters = .none,
        savedMetadata: SavedMetadata = [], includeSpecialFiles: Bool = false,
        strict: Bool = false, verbose: Bool = false
    ) {
        self.commitName = commitName
        self.commitDescription = commitDescription
        self.encoding = encoding
        self.encryption = encryption
        self.passwords = passwords
        self.inputPasswords = inputPasswords
        self.filters = filters
        self.savedMetadata = savedMetadata
        self.includeSpecialFiles = includeSpecialFiles
        self.strict = strict
        self.verbose = verbose
    }
}

/// Options for ``ZARArchive/extract(to:options:)``.
public struct ExtractOptions: Sendable, Hashable {
    public var selection: CommitSelection
    public var passwords: PasswordSet
    public var filters: PathFilters
    public var collision: CollisionPolicy
    public var existing: ExistingFilePolicy
    public var restoreMetadata: Bool
    public var restoreSymlinks: Bool
    public var restoreDevices: Bool
    /// Permit absolute or extraction-root-escaping link targets.
    public var allowExternalLinkTargets: Bool
    /// Skip validation of unselected, unreferenced archive frames.
    public var skipUnselectedFrameValidation: Bool
    /// Validate frame checksums again when payloads are read.
    public var validateOnRead: Bool
    /// Remove the top-level directory shared by all extracted paths.
    public var stripTopLevel: Bool
    /// Plan the extraction without writing files.
    public var dryRun: Bool

    public init(
        selection: CommitSelection = .all, passwords: PasswordSet = .none,
        filters: PathFilters = .none, collision: CollisionPolicy = .rename,
        existing: ExistingFilePolicy = .error, restoreMetadata: Bool = false,
        restoreSymlinks: Bool = false, restoreDevices: Bool = false,
        allowExternalLinkTargets: Bool = false, skipUnselectedFrameValidation: Bool = false,
        validateOnRead: Bool = true,
        stripTopLevel: Bool = false, dryRun: Bool = false
    ) {
        self.selection = selection
        self.passwords = passwords
        self.filters = filters
        self.collision = collision
        self.existing = existing
        self.restoreMetadata = restoreMetadata
        self.restoreSymlinks = restoreSymlinks
        self.restoreDevices = restoreDevices
        self.allowExternalLinkTargets = allowExternalLinkTargets
        self.skipUnselectedFrameValidation = skipUnselectedFrameValidation
        self.validateOnRead = validateOnRead
        self.stripTopLevel = stripTopLevel
        self.dryRun = dryRun
    }
}

/// Options for ``ZARArchive/extractToMemory(options:)``.
public struct MemoryExtractOptions: Sendable, Hashable {
    public var selection: CommitSelection
    public var passwords: PasswordSet
    public var filters: PathFilters
    /// Byte offset applied to every file.
    public var offset: UInt64
    /// Maximum number of bytes returned per file after `offset`.
    public var sizeLimit: UInt64?

    public init(
        selection: CommitSelection = .all, passwords: PasswordSet = .none,
        filters: PathFilters = .none, offset: UInt64 = 0, sizeLimit: UInt64? = nil
    ) {
        self.selection = selection
        self.passwords = passwords
        self.filters = filters
        self.offset = offset
        self.sizeLimit = sizeLimit
    }
}
