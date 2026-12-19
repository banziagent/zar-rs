/// A ZAR archive file.
///
/// `ZARArchive` is a lightweight value that names an archive path; every
/// method runs one synchronous zarlib operation on that file. Methods are
/// safe to call concurrently from multiple threads, but an archive must not be
/// modified while another operation reads it.
///
/// ```swift
/// import CoreZAR
///
/// let archive = ZARArchive(path: "backup.zar")
/// try archive.create(from: ["Sources", "README.md"])
/// for entry in try archive.list() where entry.isFile {
///     print(entry.path, entry.size ?? 0)
/// }
/// try archive.extract(to: "restored")
/// ```
///
/// Source paths given to ``create(from:options:)`` and ``add(_:options:)``
/// may also be `.zip`, `.7z`, `.rar`, `.iso`, `.tar`, `.tar.gz`, `.tgz` or
/// `.gz` files; their contents are imported with their internal paths.
public struct ZARArchive: Sendable, Hashable, CustomStringConvertible {
    /// The filesystem path of the archive.
    public let path: String

    public init(path: String) {
        self.path = path
    }

    public var description: String { path }

    private func request() -> JSONObjectBuilder {
        var request = JSONObjectBuilder()
        request.set("archive", path)
        return request
    }

    // MARK: Writing

    /// Creates the archive with a first commit containing `paths`.
    @discardableResult
    public func create(from paths: [String], options: CreateOptions = .init()) throws -> CreateReport {
        var request = request()
        request.set("paths", paths)
        request.set("commit_name", options.commitName)
        request.set("commit_description", options.commitDescription)
        try options.encoding.apply(to: &request)
        options.encryption?.apply(to: &request)
        options.filters.apply(to: &request)
        options.savedMetadata.apply(to: &request)
        request.set("include_special_files", options.includeSpecialFiles)
        if !options.inputPasswords.isEmpty {
            request.set("input_passwords", .object(options.inputPasswords.sorted { $0.key < $1.key }.map {
                ($0.key, .bytes($0.value))
            }))
        }
        request.set("overwrite", options.overwrite)
        request.set("strict", options.strict)
        request.set("verbose", options.verbose)
        return try CreateReport(json: ZARLibrary.execute("create_archive", request))
    }

    /// Appends a commit containing `paths`.
    ///
    /// When `options.encryption` is set, its password also unlocks existing
    /// encrypted commits; pass other commits' passwords in
    /// `options.passwords.commitPasswords`.
    ///
    /// - Returns: Warnings about skipped inputs.
    @discardableResult
    public func add(_ paths: [String], options: AddOptions = .init()) throws -> [String] {
        var request = request()
        request.set("paths", paths)
        request.set("commit_name", options.commitName)
        request.set("commit_description", options.commitDescription)
        try options.encoding.apply(to: &request)
        var passwords = options.passwords
        if let encryption = options.encryption {
            if let existing = passwords.defaultPassword, existing != encryption.password {
                throw ZARError(
                    code: .invalidRequest,
                    message: "the encryption password is also the default password for existing commits; "
                        + "put other passwords in passwords.commitPasswords")
            }
            passwords.defaultPassword = nil
            encryption.apply(to: &request)
        }
        passwords.apply(to: &request)
        options.filters.apply(to: &request)
        options.savedMetadata.apply(to: &request)
        request.set("include_special_files", options.includeSpecialFiles)
        if !options.inputPasswords.isEmpty {
            request.set("input_passwords", .object(options.inputPasswords.sorted { $0.key < $1.key }.map {
                ($0.key, .bytes($0.value))
            }))
        }
        request.set("strict", options.strict)
        request.set("verbose", options.verbose)
        return try ZARLibrary.execute("add_archive", request)["warnings"].strings()
    }

    /// Appends a commit that removes archive-relative `paths` (nothing is deleted from disk).
    public func remove(_ paths: [String]) throws {
        var request = request()
        request.set("paths", paths)
        _ = try ZARLibrary.execute("remove_archive", request)
    }

    /// Merges the inclusive commit range `from`...`to` into one commit.
    ///
    /// - Returns: Warnings reported while re-encoding.
    @discardableResult
    public func join(from: CommitID, to: CommitID, encoding: EncodingOptions = .init()) throws -> [String] {
        var request = request()
        request.set("from_id", from.description)
        request.set("to_id", to.description)
        try encoding.apply(to: &request)
        return try ZARLibrary.execute("join_archive", request)["warnings"].strings()
    }

    /// Exports the selected archive state to ZIP, 7z, or TAR based on the output suffix.
    public func export(to output: String, options: ExportOptions = .init()) throws {
        var request = JSONObjectBuilder()
        request.set("archive", path)
        request.set("output", output)
        request.set("to", options.to?.description)
        request.set("compression_level", options.compressionLevel)
        request.set("compression_method", options.compressionMethod?.rawValue)
        request.set("seven_zip_filter", options.sevenZipFilter?.rawValue)
        request.set("output_password", options.outputPassword)
        request.set("overwrite", options.overwrite)
        options.passwords.apply(to: &request)
        _ = try ZARLibrary.execute("export_archive", request)
    }

    /// Removes the last `commits` commits. The first commit cannot be removed.
    public func undo(commits: Int = 1) throws {
        guard commits > 0 else {
            throw ZARError(code: .invalidRequest, message: "commits must be positive")
        }
        var request = request()
        request.set("commits", commits)
        _ = try ZARLibrary.execute("undo_archive", request)
    }

    /// Encrypts the inclusive commit range `from`...`to` in physical commit order.
    ///
    /// - Parameters:
    ///   - newPassword: The password for the transformed commits.
    ///   - passwords: Current passwords for commits that are already encrypted.
    ///   - output: Write the result to another path instead of rewriting in place.
    ///   - strict: Fail instead of skipping encrypted commits without a current password.
    public func encryptCommits(
        from: CommitID, to: CommitID, newPassword: String,
        algorithm: EncryptionAlgorithm = .aes256GCM, scope: EncryptionScope = .headerAndData,
        passwords: PasswordSet = .none, output: String? = nil, strict: Bool = false
    ) throws {
        var request = request()
        request.set("from_id", from.description)
        request.set("to_id", to.description)
        request.set("new_password", newPassword)
        request.set("aead", algorithm.rawValue)
        request.set("encryption_scope", scope.rawValue)
        passwords.apply(to: &request)
        request.set("output", output)
        request.set("strict", strict)
        _ = try ZARLibrary.execute("encrypt_archive_commits", request)
    }

    /// Decrypts the inclusive commit range `from`...`to`.
    public func decryptCommits(
        from: CommitID, to: CommitID, passwords: PasswordSet,
        output: String? = nil, strict: Bool = false
    ) throws {
        var request = request()
        request.set("from_id", from.description)
        request.set("to_id", to.description)
        passwords.apply(to: &request)
        request.set("output", output)
        request.set("strict", strict)
        _ = try ZARLibrary.execute("decrypt_archive_commits", request)
    }

    /// Edits the name and/or description of `commit` without changing commit IDs.
    ///
    /// Names contain 1-64 ASCII letters, digits, underscores or periods;
    /// descriptions contain at most 8 lines of up to 128 characters.
    public func updateCommitDetails(
        _ commit: CommitID, name: CommitFieldUpdate = .unchanged,
        description: CommitFieldUpdate = .unchanged, passwords: PasswordSet = .none
    ) throws {
        guard name != .unchanged || description != .unchanged else {
            throw ZARError(code: .invalidRequest, message: "update the name, the description, or both")
        }
        var request = request()
        request.set("commit", commit.description)
        name.apply("name", to: &request)
        description.apply("description", to: &request)
        passwords.apply(to: &request)
        _ = try ZARLibrary.execute("update_commit_details", request)
    }

    // MARK: Custom metadata

    /// Reads the archive-level custom key/value metadata.
    public func customMetadata() throws -> [String: MetadataValue] {
        var result: [String: MetadataValue] = [:]
        for (key, value) in try ZARLibrary.execute("read_custom_metadata", request()).object() {
            result[key] = try MetadataValue(json: value)
        }
        return result
    }

    /// Sets and removes custom metadata keys by appending a commit without file
    /// changes. Requires an unencrypted archive.
    public func updateCustomMetadata(set values: [String: MetadataValue] = [:], remove keys: [String] = []) throws {
        var request = request()
        let members = values.sorted { $0.key < $1.key }.map { ($0.key, $0.value.json) }
        request.set("set", .object(members))
        request.set("remove", keys)
        _ = try ZARLibrary.execute("update_custom_metadata", request)
    }

    // MARK: Reading

    /// Verifies every commit and block.
    ///
    /// - Parameter recover: Repair a damaged archive tail where possible.
    public func check(recover: Bool = false, passwords: PasswordSet = .none) throws -> CheckReport {
        var request = request()
        request.set("recover", recover)
        passwords.apply(to: &request)
        return try CheckReport(json: ZARLibrary.execute("check_archive", request))
    }

    /// Describes every commit. `verbose` adds per-commit file statistics.
    public func info(verbose: Bool = false, passwords: PasswordSet = .none) throws -> [CommitInfo] {
        var request = request()
        request.set("verbose", verbose)
        passwords.apply(to: &request)
        return try ZARLibrary.execute("info_archive", request).array().map(CommitInfo.init(json:))
    }

    /// Lists files whose content is stored in an earlier commit. Requires
    /// passwords for all encrypted headers.
    public func crossCommitReferences(passwords: PasswordSet = .none) throws -> [CrossCommitReference] {
        var request = request()
        passwords.apply(to: &request)
        return try ZARLibrary.execute("cross_commit_references", request).array().map(CrossCommitReference.init(json:))
    }

    /// Lists the entries of the selected state. Commits whose encrypted
    /// headers cannot be unlocked are skipped, so the result can be partial.
    /// Set `includeDetails` to include saved metadata such as owner and group names.
    public func list(
        _ selection: CommitSelection = .all,
        passwords: PasswordSet = .none,
        includeDetails: Bool = false
    ) throws -> [ArchiveEntry] {
        var request = request()
        selection.apply(to: &request)
        passwords.apply(to: &request)
        request.set("details", includeDetails)
        return try ZARLibrary.execute("list_archive", request).array().map(ArchiveEntry.init(json:))
    }

    /// Compares the complete snapshots at `from` and `to`. Equal IDs compare a
    /// commit with its predecessor.
    public func diff(from: CommitID, to: CommitID, passwords: PasswordSet = .none) throws -> ArchiveDiff {
        var request = request()
        request.set("start", from.description)
        request.set("end", to.description)
        passwords.apply(to: &request)
        return try ArchiveDiff(json: ZARLibrary.execute("diff_archive", request))
    }

    /// Searches regular files for a line-based regular expression.
    ///
    /// - Parameters:
    ///   - pattern: A `fancy_regex` byte regex; supports lookaround and
    ///     backreferences, and `(?i)` for case-insensitive matching.
    ///   - fileFilter: A case-sensitive glob over archive paths; `"*"` selects every file.
    ///   - before: Context lines before each match.
    ///   - after: Context lines after each match.
    ///   - commit: Search the state at this commit instead of the latest.
    /// - Returns: Results ordered by path; files without matches are omitted.
    public func grep(
        _ pattern: String, files fileFilter: String = "*", before: Int = 0, after: Int = 0,
        at commit: CommitID? = nil, passwords: PasswordSet = .none
    ) throws -> [GrepResult] {
        guard before >= 0, after >= 0 else {
            throw ZARError(code: .invalidRequest, message: "context line counts must not be negative")
        }
        var request = request()
        request.set("file_filter", fileFilter)
        request.set("pattern", pattern)
        request.set("before", before)
        request.set("after", after)
        request.set("to", commit?.description)
        passwords.apply(to: &request)
        return try ZARLibrary.execute("grep_archive", request).array().map(GrepResult.init(json:))
    }

    /// Extracts the selected state into `destination`.
    @discardableResult
    public func extract(to destination: String, options: ExtractOptions = .init()) throws -> ExtractionResult {
        var request = request()
        request.set("destination", destination)
        options.selection.apply(to: &request)
        options.passwords.apply(to: &request)
        options.filters.apply(to: &request)
        request.set("collision", options.collision.rawValue)
        request.set("existing", options.existing.rawValue)
        request.set("restore_metadata", options.restoreMetadata)
        request.set("restore_symlinks", options.restoreSymlinks)
        request.set("allow_external_link_targets", options.allowExternalLinkTargets)
        request.set("skip_unselected_frame_validation", options.skipUnselectedFrameValidation)
        request.set("validate_on_read", options.validateOnRead)
        request.set("restore_devices", options.restoreDevices)
        request.set("strip_top_level", options.stripTopLevel)
        request.set("dry_run", options.dryRun)
        return try ExtractionResult(json: ZARLibrary.execute("extract_archive", request))
    }

    /// Extracts regular files into memory, keyed by archive path.
    ///
    /// czarlib transfers content as JSON, so this is meant for small files; use
    /// ``extractFile(_:from:to:passwords:at:)`` to stream large files.
    public func extractToMemory(options: MemoryExtractOptions = .init()) throws -> [String: [UInt8]] {
        var request = request()
        options.selection.apply(to: &request)
        options.passwords.apply(to: &request)
        options.filters.apply(to: &request)
        request.set("offset", options.offset)
        if let sizeLimit = options.sizeLimit { request.set("size_limit", sizeLimit) }
        var files: [String: [UInt8]] = [:]
        for (path, content) in try ZARLibrary.execute("extract_archive_to_memory", request).object() {
            files[path] = try content.bytes()
        }
        return files
    }

    /// Reads the content of one regular file into memory.
    public func contents(of path: String, at commit: CommitID? = nil, passwords: PasswordSet = .none) throws -> [UInt8] {
        let output = ZARMemoryStream()
        let archive = try ZARFileStream(readingFrom: self.path)
        try ZARArchive.extractFile(path, from: archive, to: output, passwords: passwords, at: commit)
        return output.bytes
    }
}
