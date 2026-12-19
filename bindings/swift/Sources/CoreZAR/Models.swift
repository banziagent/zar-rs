// Result types returned by archive operations.

/// Result of ``ZARArchive/create(from:options:)``.
public struct CreateReport: Sendable, Hashable {
    /// The block size used for the new commit.
    public let blockSize: Int
    public let warnings: [String]
    /// The AEAD algorithm that was requested (used only when the archive is encrypted).
    public let algorithm: EncryptionAlgorithm

    init(json: JSONReader) throws {
        blockSize = try json["block_size"].integer()
        warnings = try json["warnings"].strings()
        algorithm = try EncryptionAlgorithm(json: json["aead"])
    }
}

/// The kind of a device node.
public enum DeviceKind: String, Sendable, Hashable {
    case character, block

    init(json: JSONReader) throws {
        guard let kind = DeviceKind(rawValue: try json.string()) else { throw json.mismatch("device kind") }
        self = kind
    }
}

/// An entry in an archive listing.
public struct ArchiveEntry: Sendable, Hashable {
    public enum Kind: Sendable, Hashable {
        /// A regular file. `checksum` is the XXH3 checksum recorded for the content, if any.
        case file(size: UInt64, blockIndices: [UInt32], checksum: UInt64?)
        case directory
        case symlink(target: String)
        case windowsReparsePoint(tag: UInt32, data: [UInt8], isDirectory: Bool)
        case namedPipe
        case unixSocket
        case device(DeviceKind, major: UInt32, minor: UInt32)
    }

    /// Archive-relative path using `/` separators.
    public let path: String
    public let kind: Kind
    /// Temporary identifier shared by hard-linked paths in this listing, if any.
    public let hardLinkGroup: UInt64?
    /// Saved owner name, available when the listing requested entry details.
    public let ownerName: String?
    /// Saved group name, available when the listing requested entry details.
    public let groupName: String?

    /// The file size, or `nil` for entries that are not regular files.
    public var size: UInt64? {
        if case .file(let size, _, _) = kind { return size }
        return nil
    }

    public var isFile: Bool { size != nil }
    public var isDirectory: Bool { kind == .directory }

    init(json: JSONReader) throws {
        path = try json["path"].string()
        hardLinkGroup = try json["hard_link_group"].optionalInteger()
        ownerName = try json["details"]["owner_name"].optionalString()
        groupName = try json["details"]["group_name"].optionalString()
        switch try json["type"].string() {
        case "file":
            kind = .file(
                size: try json["size"].integer(),
                blockIndices: try json["block_indices"].array().map { try $0.integer() },
                checksum: try json["checksum"].optionalInteger())
        case "directory": kind = .directory
        case "symlink": kind = .symlink(target: try json["target"].string())
        case "windows_reparse_point":
            kind = .windowsReparsePoint(
                tag: try json["tag"].integer(),
                data: try json["data"].bytes(),
                isDirectory: try json["is_directory"].bool())
        case "named_pipe": kind = .namedPipe
        case "unix_socket": kind = .unixSocket
        case "device":
            kind = .device(
                try DeviceKind(json: json["device_kind"]),
                major: try json["major"].integer(), minor: try json["minor"].integer())
        default: throw json["type"].mismatch("entry type")
        }
    }
}

/// Information about one commit, as reported by ``ZARArchive/info(verbose:passwords:)``.
public struct CommitInfo: Sendable, Hashable {
    /// Compressed and uncompressed totals for one group of files (for example "text" or "image").
    public struct FileGroup: Sendable, Hashable {
        public let files: UInt64
        public let compressedSize: UInt64
        public let uncompressedSize: UInt64
        public let hasEncryptedBlocks: Bool
    }

    /// Number of entries that carry each kind of saved metadata.
    public struct EntryMetadataCounts: Sendable, Hashable {
        public let owner: UInt64
        public let group: UInt64
        public let permissions: UInt64
        public let modificationTimes: UInt64
        public let creationTimes: UInt64
        public let accessTimes: UInt64
    }

    /// Per-commit file statistics, present for verbose requests on readable headers.
    public struct Details: Sendable, Hashable {
        public let groups: [String: FileGroup]
        public let deduplicatedFiles: UInt64
        public let deduplicatedUncompressedSize: UInt64
        public let symlinks: UInt64
        public let namedPipes: UInt64
        public let unixSockets: UInt64
        public let devices: UInt64
        public let entryMetadata: EntryMetadataCounts
    }

    /// Commit header compression statistics.
    public struct HeaderCompression: Sendable, Hashable {
        public let compressedSize: UInt64
        public let uncompressedSize: UInt64?
        public let ratioPercent: Double?
    }

    public let id: CommitID
    /// Total commit size in bytes.
    public let size: UInt64
    public let headerSize: UInt32
    public let dataSize: UInt64
    /// `nil` when absent or when the header is locked.
    public let name: String?
    /// `nil` when absent or when the header is locked.
    public let description: String?
    /// `nil` when the header is locked.
    public let crossCommitReferenceCount: Int?
    public let uncompressedSize: UInt64?
    public let ratioPercent: Double?
    public let headerEncrypted: Bool
    public let dataEncrypted: Bool
    public let encryptionAlgorithm: EncryptionAlgorithm?
    public let headerCompression: HeaderCompression?
    public let details: Details?

    init(json: JSONReader) throws {
        id = try CommitID(json: json["id"])
        size = try json["size"].integer()
        headerSize = try json["header_size"].integer()
        dataSize = try json["data_size"].integer()
        name = try json["name"].optionalString()
        description = try json["description"].optionalString()
        crossCommitReferenceCount = try json["cross_commit_reference_count"].optionalInteger()
        uncompressedSize = try json["uncompressed_size"].optionalInteger()
        ratioPercent = try json["ratio_percent"].optionalDouble()
        headerEncrypted = try json["header_encrypted"].bool()
        dataEncrypted = try json["data_encrypted"].bool()
        encryptionAlgorithm = json["encryption_algorithm"].isNull
            ? nil : try EncryptionAlgorithm(json: json["encryption_algorithm"])
        let compression = json["header_compression"]
        headerCompression = compression.isNull
            ? nil
            : HeaderCompression(
                compressedSize: try compression["compressed_size"].integer(),
                uncompressedSize: try compression["uncompressed_size"].optionalInteger(),
                ratioPercent: try compression["ratio_percent"].optionalDouble())
        let details = json["details"]
        if details.isNull {
            self.details = nil
        } else {
            var groups: [String: FileGroup] = [:]
            for (name, group) in try details["groups"].object() {
                groups[name] = FileGroup(
                    files: try group["files"].integer(),
                    compressedSize: try group["compressed_size"].integer(),
                    uncompressedSize: try group["uncompressed_size"].integer(),
                    hasEncryptedBlocks: try group["has_encrypted_blocks"].bool())
            }
            let metadata = details["entry_metadata"]
            self.details = Details(
                groups: groups,
                deduplicatedFiles: try details["deduplicated_files"].integer(),
                deduplicatedUncompressedSize: try details["deduplicated_uncompressed_size"].integer(),
                symlinks: try details["symlinks"].integer(),
                namedPipes: try details["named_pipes"].integer(),
                unixSockets: try details["unix_sockets"].integer(),
                devices: try details["devices"].integer(),
                entryMetadata: EntryMetadataCounts(
                    owner: try metadata["owner"].integer(),
                    group: try metadata["group"].integer(),
                    permissions: try metadata["permissions"].integer(),
                    modificationTimes: try metadata["modification_times"].integer(),
                    creationTimes: try metadata["creation_times"].integer(),
                    accessTimes: try metadata["access_times"].integer()))
        }
    }
}

/// Result of ``ZARArchive/check(recover:passwords:)``.
public struct CheckReport: Sendable, Hashable {
    public let commits: UInt64
    public let checkedBlocks: UInt64
    public let encryptedBlocks: UInt64
    public let recoveries: UInt64
    public let logicalStateReadable: Bool
    public let recoveryMessages: [String]

    init(json: JSONReader) throws {
        commits = try json["commits"].integer()
        checkedBlocks = try json["checked_blocks"].integer()
        encryptedBlocks = try json["encrypted_blocks"].integer()
        recoveries = try json["recoveries"].integer()
        logicalStateReadable = try json["logical_state_readable"].bool()
        recoveryMessages = try json["recovery_messages"].strings()
    }
}

/// A file whose content is stored in an earlier commit.
public struct CrossCommitReference: Sendable, Hashable {
    public let referencingCommit: CommitID
    public let sourceCommit: CommitID
    public let path: String

    init(json: JSONReader) throws {
        referencingCommit = try CommitID(json: json["referencing_commit"])
        sourceCommit = try CommitID(json: json["source_commit"])
        path = try json["path"].string()
    }
}

/// Differences between two commit snapshots.
public struct ArchiveDiff: Sendable, Hashable {
    /// Sizes of a changed entry; a missing side is `nil`, non-file entries have size zero.
    public struct SizeChange: Sendable, Hashable {
        public let oldSize: UInt64?
        public let newSize: UInt64?
    }

    public let added: [String: SizeChange]
    public let removed: [String: SizeChange]
    public let changed: [String: SizeChange]

    public var isEmpty: Bool { added.isEmpty && removed.isEmpty && changed.isEmpty }

    init(json: JSONReader) throws {
        func category(_ key: String) throws -> [String: SizeChange] {
            var result: [String: SizeChange] = [:]
            for (path, entry) in try json[key].object() {
                result[path] = SizeChange(
                    oldSize: try entry["old_size"].optionalInteger(), newSize: try entry["new_size"].optionalInteger())
            }
            return result
        }
        added = try category("added")
        removed = try category("removed")
        changed = try category("changed")
    }
}

/// Matching lines (and context lines) in one archive file.
public struct GrepResult: Sendable, Hashable {
    public struct Line: Sendable, Hashable {
        /// One-based line number.
        public let lineNumber: UInt64
        /// The line content without its LF or CRLF terminator. It need not be UTF-8.
        public let bytes: [UInt8]
        /// `true` for a matching line, `false` for a context line.
        public let isMatch: Bool

        /// The line decoded as UTF-8, with invalid sequences replaced.
        public var text: String { String(decoding: bytes, as: UTF8.self) }
    }

    public let path: String
    public let lines: [Line]

    init(json: JSONReader) throws {
        path = try json["path"].string()
        lines = try json["lines"].array().map { line in
            Line(
                lineNumber: try line["line_number"].integer(),
                bytes: try line["bytes"].bytes(),
                isMatch: try line["is_match"].bool())
        }
    }
}

/// Result of ``ZARArchive/extract(to:options:)``.
public struct ExtractionResult: Sendable, Hashable {
    /// An entry written (or planned, for dry runs) by an extraction.
    public struct Entry: Sendable, Hashable {
        public enum Kind: Sendable, Hashable {
            case file
            case symlink(target: String)
            case windowsReparsePoint(tag: UInt32, data: [UInt8], isDirectory: Bool)
            case namedPipe
            case unixSocket
            case device(DeviceKind, major: UInt32, minor: UInt32)
        }

        /// Destination path.
        public let path: String
        public let size: UInt64
        public let blockIndices: [UInt32]
        public let kind: Kind
    }

    public let directories: [String]
    public let entries: [Entry]
    public let dryRun: Bool

    init(json: JSONReader) throws {
        directories = try json["directories"].strings()
        dryRun = try json["dry_run"].bool()
        entries = try json["files"].array().map { item in
            let kind: Entry.Kind
            switch try item["type"].string() {
            case "file": kind = .file
            case "symlink": kind = .symlink(target: try item["target"].string())
            case "windows_reparse_point":
                kind = .windowsReparsePoint(
                    tag: try item["tag"].integer(),
                    data: try item["data"].bytes(),
                    isDirectory: try item["is_directory"].bool())
            case "named_pipe": kind = .namedPipe
            case "unix_socket": kind = .unixSocket
            case "device":
                kind = .device(
                    try DeviceKind(json: item["device_kind"]),
                    major: try item["major"].integer(), minor: try item["minor"].integer())
            default: throw item["type"].mismatch("entry type")
            }
            return Entry(
                path: try item["path"].string(),
                size: try item["size"].integer(),
                blockIndices: try item["block_indices"].array().map { try $0.integer() },
                kind: kind)
        }
    }
}

/// An archive-level custom metadata value.
public enum MetadataValue: Sendable, Hashable, CustomStringConvertible,
    ExpressibleByStringLiteral, ExpressibleByIntegerLiteral, ExpressibleByFloatLiteral
{
    case string(String)
    case integer(Int64)
    /// A finite floating-point number.
    case double(Double)

    public init(stringLiteral value: String) { self = .string(value) }
    public init(integerLiteral value: Int64) { self = .integer(value) }
    public init(floatLiteral value: Double) { self = .double(value) }

    public var description: String {
        switch self {
        case .string(let value): return value
        case .integer(let value): return String(value)
        case .double(let value): return String(value)
        }
    }

    public var stringValue: String? {
        if case .string(let value) = self { return value }
        return nil
    }

    public var integerValue: Int64? {
        if case .integer(let value) = self { return value }
        return nil
    }

    public var doubleValue: Double? {
        switch self {
        case .double(let value): return value
        case .integer(let value): return Double(value)
        case .string: return nil
        }
    }

    var json: JSONValue {
        switch self {
        case .string(let value): return .string(value)
        case .integer(let value): return .int(value)
        case .double(let value): return .double(value)
        }
    }

    init(json: JSONReader) throws {
        switch json.value {
        case .string(let value): self = .string(value)
        case .int(let value): self = .integer(value)
        case .double(let value): self = .double(value)
        default: throw json.mismatch("string, integer, or number")
        }
    }
}
