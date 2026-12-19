import Foundation
import XCTest

@testable import CoreZAR

final class CoreZARTests: XCTestCase {
    private var directory: URL!
    private var previousDirectory: String!

    // zarlib stores inputs below the current directory with paths relative to
    // it, so tests run inside their temporary directory and archive relative paths.
    override func setUpWithError() throws {
        directory = FileManager.default.temporaryDirectory
            .appendingPathComponent("corezar-tests-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        previousDirectory = FileManager.default.currentDirectoryPath
        XCTAssertTrue(FileManager.default.changeCurrentDirectoryPath(directory.path))
    }

    override func tearDownWithError() throws {
        _ = FileManager.default.changeCurrentDirectoryPath(previousDirectory)
        try? FileManager.default.removeItem(at: directory)
    }

    private func path(_ name: String) -> String {
        directory.appendingPathComponent(name).path
    }

    @discardableResult
    private func write(_ name: String, _ text: String) throws -> String {
        let file = path(name)
        try FileManager.default.createDirectory(
            at: URL(fileURLWithPath: file).deletingLastPathComponent(), withIntermediateDirectories: true)
        try Data(text.utf8).write(to: URL(fileURLWithPath: file))
        return file
    }

    private func read(_ file: String) throws -> String {
        String(decoding: try Data(contentsOf: URL(fileURLWithPath: file)), as: UTF8.self)
    }

    /// Creates `archive.zar` from a `data` directory and returns the archive.
    private func makeArchive(options: CreateOptions = .init()) throws -> ZARArchive {
        try write("data/a.txt", "alpha\nTODO first\nomega\n")
        try write("data/sub/b.txt", "bravo\n")
        let archive = ZARArchive(path: path("archive.zar"))
        try archive.create(from: ["data"], options: options)
        return archive
    }

    // MARK: Archive operations

    func testCreateListInfoAndCheck() throws {
        let archive = try makeArchive(options: CreateOptions(commitName: "first", commitDescription: "initial"))
        let entries = try archive.list()
        let files = entries.filter(\.isFile).map(\.path).sorted()
        XCTAssertEqual(files, ["data/a.txt", "data/sub/b.txt"])
        XCTAssertEqual(entries.first { $0.path == "data/sub/b.txt" }?.size, 6)
        XCTAssertTrue(entries.contains { $0.path == "data/sub" && $0.isDirectory })

        let commits = try archive.info(verbose: true)
        XCTAssertEqual(commits.count, 1)
        XCTAssertEqual(commits[0].id, 1)
        XCTAssertEqual(commits[0].name, "first")
        XCTAssertEqual(commits[0].description, "initial")
        XCTAssertFalse(commits[0].headerEncrypted)
        XCTAssertNotNil(commits[0].details)

        let report = try archive.check()
        XCTAssertEqual(report.commits, 1)
        XCTAssertTrue(report.logicalStateReadable)
    }

    func testListCanIncludeSavedEntryDetails() throws {
        let archive = try makeArchive()
        let entries = try archive.list(includeDetails: true)
        XCTAssertEqual(entries.map(\.path).sorted(), ["data", "data/a.txt", "data/sub", "data/sub/b.txt"])
        XCTAssertNil(entries.first { $0.path == "data/a.txt" }?.ownerName)
        XCTAssertNil(entries.first { $0.path == "data/a.txt" }?.groupName)
    }

    func testAddDiffRemoveJoinAndUndo() throws {
        let archive = try makeArchive()
        try write("data/a.txt", "alpha changed\n")
        try write("data/c.txt", "charlie\n")
        try archive.add(["data"])

        let diff = try archive.diff(from: 1, to: 2)
        XCTAssertEqual(Set(diff.added.keys), ["data/c.txt"])
        XCTAssertEqual(diff.changed["data/a.txt"]?.newSize, 14)
        XCTAssertTrue(diff.removed.isEmpty)

        try archive.remove(["data/c.txt"])
        XCTAssertEqual(try archive.info().count, 3)
        XCTAssertFalse(try archive.list().contains { $0.path == "data/c.txt" })

        try archive.undo()
        XCTAssertTrue(try archive.list().contains { $0.path == "data/c.txt" })

        try archive.join(from: 1, to: 2)
        XCTAssertEqual(try archive.info().count, 1)
        XCTAssertEqual(try archive.check().commits, 1)
    }

    func testCommitSelectionAndCommitDetails() throws {
        let archive = try makeArchive(options: CreateOptions(commitName: "base"))
        try write("data/new.txt", "new\n")
        try archive.add(["data"], options: AddOptions(commitName: "release.1"))

        XCTAssertFalse(try archive.list(.upTo(1)).contains { $0.path == "data/new.txt" })
        XCTAssertTrue(try archive.list(.names(["release.*"])).contains { $0.path == "data/new.txt" })

        try archive.updateCommitDetails(2, name: "renamed", description: "second")
        try archive.updateCommitDetails(1, name: .remove)
        let commits = try archive.info()
        XCTAssertNil(commits[0].name)
        XCTAssertEqual(commits[1].name, "renamed")
        XCTAssertEqual(commits[1].description, "second")
        XCTAssertThrowsError(try archive.updateCommitDetails(1))
    }

    func testExtractToDirectoryAndMemory() throws {
        let archive = try makeArchive()
        let destination = path("restored")

        let plan = try archive.extract(to: destination, options: ExtractOptions(dryRun: true))
        XCTAssertTrue(plan.dryRun)
        XCTAssertEqual(plan.entries.count, 2)
        XCTAssertFalse(FileManager.default.fileExists(atPath: destination + "/data/a.txt"))

        let result = try archive.extract(to: URL(fileURLWithPath: destination))
        XCTAssertEqual(result.entries.count, 2)
        XCTAssertEqual(try read(destination + "/data/sub/b.txt"), "bravo\n")

        XCTAssertThrowsError(try archive.extract(to: destination))
        try archive.extract(to: destination, options: ExtractOptions(existing: .overwrite))

        let filtered = try archive.extractToMemory(
            options: MemoryExtractOptions(filters: PathFilters(includeFiles: ["*/b.txt"])))
        XCTAssertEqual(filtered, ["data/sub/b.txt": Array("bravo\n".utf8)])

        let partial = try archive.extractToMemory(options: MemoryExtractOptions(offset: 1, sizeLimit: 3))
        XCTAssertEqual(partial["data/a.txt"], Array("lph".utf8))

        XCTAssertEqual(try archive.contents(of: "data/a.txt"), Array("alpha\nTODO first\nomega\n".utf8))
        XCTAssertEqual(try archive.data(of: "data/sub/b.txt"), Data("bravo\n".utf8))
    }

    func testGrep() throws {
        let archive = try makeArchive()
        let results = try archive.grep("(?i)todo", files: "*.txt", before: 1)
        XCTAssertEqual(results.count, 1)
        XCTAssertEqual(results[0].path, "data/a.txt")
        XCTAssertEqual(results[0].lines.map(\.lineNumber), [1, 2])
        XCTAssertEqual(results[0].lines.map(\.isMatch), [false, true])
        XCTAssertEqual(results[0].lines[1].text, "TODO first")
        XCTAssertEqual(try archive.grep("nothing-matches"), [])
        XCTAssertThrowsError(try archive.grep("("))
    }

    func testCustomMetadata() throws {
        let archive = try makeArchive()
        try archive.updateCustomMetadata(set: [
            "project": "example", "revision": 3, "ratio": 1.5, "whole": 2.0,
            "big": .integer(Int64.max),
        ])
        var metadata = try archive.customMetadata()
        XCTAssertEqual(metadata["project"], "example")
        XCTAssertEqual(metadata["revision"], .integer(3))
        XCTAssertEqual(metadata["ratio"], .double(1.5))
        XCTAssertEqual(metadata["whole"], .double(2.0))
        XCTAssertEqual(metadata["big"], .integer(Int64.max))

        try archive.updateCustomMetadata(remove: ["project"])
        metadata = try archive.customMetadata()
        XCTAssertNil(metadata["project"])
        XCTAssertThrowsError(try archive.updateCustomMetadata(set: ["bad": .double(.infinity)]))
    }

    func testEncryption() throws {
        let archive = try makeArchive(
            options: CreateOptions(encryption: Encryption(password: "first-secret", algorithm: .chaCha20Poly1305)))
        let commits = try archive.info(passwords: "first-secret")
        XCTAssertTrue(commits[0].headerEncrypted)
        XCTAssertTrue(commits[0].dataEncrypted)
        XCTAssertEqual(commits[0].encryptionAlgorithm, .chaCha20Poly1305)

        // Locked headers are skipped, wrong passwords fail authentication.
        XCTAssertEqual(try archive.list(), [])
        XCTAssertThrowsError(try archive.list(passwords: "wrong"))
        XCTAssertEqual(try archive.list(passwords: "first-secret").filter(\.isFile).count, 2)

        try write("data/d.txt", "delta\n")
        try archive.add(
            ["data/d.txt"],
            options: AddOptions(
                encryption: Encryption(password: "second-secret", scope: .data),
                passwords: PasswordSet(commits: [1: "first-secret"])))
        let both = PasswordSet(default: "second-secret", commits: [1: "first-secret"])
        XCTAssertEqual(try archive.info(passwords: both).map(\.headerEncrypted), [true, false])
        XCTAssertEqual(try archive.contents(of: "data/d.txt", passwords: both), Array("delta\n".utf8))

        XCTAssertThrowsError(
            try archive.add(
                ["data/d.txt"],
                options: AddOptions(encryption: Encryption(password: "a"), passwords: "b"))
        ) { error in
            XCTAssertEqual((error as? ZARError)?.code, .invalidRequest)
        }

        let decrypted = ZARArchive(path: path("decrypted.zar"))
        try archive.decryptCommits(from: 1, to: 2, passwords: both, output: decrypted.path)
        XCTAssertEqual(try decrypted.info().map(\.dataEncrypted), [false, false])

        try decrypted.encryptCommits(from: 2, to: 2, newPassword: "third", scope: .header)
        XCTAssertEqual(try decrypted.info().map(\.headerEncrypted), [false, true])
    }

    func testCrossCommitReferences() throws {
        let archive = try makeArchive()
        try write("data/copy.txt", "bravo\n")
        try archive.add(["data/copy.txt"])
        let references = try archive.crossCommitReferences()
        XCTAssertEqual(references.map(\.path), ["data/copy.txt"])
        XCTAssertEqual(references.first?.referencingCommit, 2)
        XCTAssertEqual(references.first?.sourceCommit, 1)
        XCTAssertEqual(try archive.info()[1].crossCommitReferenceCount, 1)
    }

    func testErrors() throws {
        let missing = ZARArchive(path: path("missing.zar"))
        XCTAssertThrowsError(try missing.list()) { error in
            XCTAssertEqual((error as? ZARError)?.code, .operationFailed)
        }
        XCTAssertThrowsError(try ZARArchive(path: path("x.zar")).create(
            from: [path("nothing")], options: CreateOptions(encoding: EncodingOptions(compressionLevel: 99))))
        XCTAssertThrowsError(try missing.undo(commits: 0))
        XCTAssertThrowsError(try ZARLibrary.executeJSON("no_such_operation", request: "{}")) { error in
            XCTAssertTrue((error as? ZARError)?.message.contains("unknown operation") ?? false)
        }
        XCTAssertThrowsError(try ZARLibrary.executeJSON("list_archive", request: "[]"))
        XCTAssertThrowsError(try ZARLibrary.executeJSON("list_archive", request: "{\"archive\":\"\0\"}"))
    }

    func testExecuteJSON() throws {
        let archive = try makeArchive()
        let response = try ZARLibrary.executeJSON(
            "read_custom_metadata", request: #"{"archive":"\#(archive.path)"}"#)
        XCTAssertEqual(response, "{}")
    }

    // MARK: Streaming

    func testStreamingRoundTripInMemory() throws {
        let archiveStream = ZARMemoryStream()
        let large = (0..<300_000).map { UInt8(truncatingIfNeeded: $0 &* 31) }
        try ZARArchive.create(
            writingTo: archiveStream,
            inputs: [
                ZARStreamInput(path: "hello.txt", reader: ZARMemoryStream(Array("hello".utf8))),
                ZARStreamInput(path: "dir/large.bin", reader: ZARMemoryStream(large)),
            ],
            encoding: EncodingOptions(blockSize: 64 * 1024, compressionLevel: 1),
            encryption: Encryption(password: "stream"))

        archiveStream.position = 0
        let output = ZARMemoryStream()
        let written = try ZARArchive.extractFile(
            "dir/large.bin", from: archiveStream, to: output, passwords: "stream")
        XCTAssertEqual(written, UInt64(large.count))
        XCTAssertEqual(output.bytes, large)

        XCTAssertThrowsError(
            try ZARArchive.extractFile("missing", from: archiveStream, to: ZARMemoryStream(), passwords: "stream"))
    }

    func testStreamingWithFiles() throws {
        let file = path("stream.zar")
        do {
            let stream = try ZARFileStream(creatingAt: file)
            try ZARArchive.create(
                writingTo: stream,
                inputs: [ZARStreamInput(path: "note.txt", reader: ZARMemoryStream(Array("from a stream".utf8)))])
            try stream.close()
        }
        let archive = ZARArchive(path: file)
        XCTAssertEqual(try archive.list().map(\.path), ["note.txt"])
        let output = ZARMemoryStream()
        XCTAssertEqual(try archive.extractFile("note.txt", to: output), 13)
        XCTAssertEqual(String(decoding: output.bytes, as: UTF8.self), "from a stream")
    }

    func testStreamCallbackErrorsArePropagated() throws {
        struct Broken: Error, Equatable {}
        final class FailingReader: ZARReadable {
            func read(into buffer: UnsafeMutableRawBufferPointer) throws -> Int { throw Broken() }
        }
        XCTAssertThrowsError(
            try ZARArchive.create(
                writingTo: ZARMemoryStream(), inputs: [ZARStreamInput(path: "x", reader: FailingReader())])
        ) { error in
            let streamError = error as? ZARStreamError
            XCTAssertNotNil(streamError)
            XCTAssertEqual(streamError?.underlying as? Broken, Broken())
        }
    }

    func testMemoryStreamSemantics() throws {
        let stream = ZARMemoryStream()
        _ = try Array("hello world".utf8).withUnsafeBytes { try stream.write($0) }
        XCTAssertEqual(try stream.seek(offset: -5, from: .end), 6)
        _ = try Array("WORLD!".utf8).withUnsafeBytes { try stream.write($0) }
        XCTAssertEqual(String(decoding: stream.bytes, as: UTF8.self), "hello WORLD!")
        XCTAssertEqual(try stream.seek(offset: 2, from: .start), 2)
        var buffer = [UInt8](repeating: 0, count: 3)
        XCTAssertEqual(try buffer.withUnsafeMutableBytes { try stream.read(into: $0) }, 3)
        XCTAssertEqual(buffer, Array("llo".utf8))
        XCTAssertThrowsError(try stream.seek(offset: -100, from: .current))
    }

    // MARK: Value types

    func testCommitID() {
        XCTAssertEqual(CommitID("0000000a"), CommitID(10))
        XCTAssertEqual(CommitID(255).description, "000000ff")
        XCTAssertNil(CommitID("1"))
        XCTAssertNil(CommitID("0000000g"))
        XCTAssertNil(CommitID("+0000001"))
        XCTAssertLessThan(CommitID(1), CommitID("00000002")!)
    }

    func testJSONRoundTrip() throws {
        let value = JSONValue.object([
            ("text", .string("quote \" backslash \\ newline \n tab \t nul \u{0} é 🎉")),
            ("numbers", .array([.int(-1), .uint(UInt64.max), .double(0.25), .bool(true), .null])),
            ("bytes", .bytes([0, 1, 255])),
        ])
        let serialized = try value.serialized()
        XCTAssertEqual(try JSONParser.parse(serialized), value)
        XCTAssertEqual(
            try JSONParser.parse(Array(#"[1, 2 ,300, "\u00e9\ud83c\udf89"]"#.utf8)),
            .array([.int(1), .int(2), .int(300), .string("é🎉")]))
        XCTAssertEqual(try JSONParser.parse(Array("[0,10,255]".utf8)), .bytes([0, 10, 255]))
        XCTAssertEqual(try JSONParser.parse(Array("3.0".utf8)), .double(3))
        for invalid in ["", "[1,]", "{\"a\" 1}", "01", "\"\\x\"", "[1] x", "\"\\udc00\""] {
            XCTAssertThrowsError(try JSONParser.parse(Array(invalid.utf8)), invalid)
        }
    }

    func testExtractionResultDecodesUnixSocket() throws {
        let response = JSONValue.object([
            ("directories", .array([])),
            ("dry_run", .bool(true)),
            ("files", .array([
                .object([
                    ("path", .string("unix.sock")),
                    ("type", .string("unix_socket")),
                    ("size", .int(0)),
                    ("block_indices", .array([])),
                ]),
            ])),
        ])

        let result = try ExtractionResult(json: JSONReader(response))

        XCTAssertTrue(result.dryRun)
        XCTAssertEqual(result.entries.count, 1)
        XCTAssertEqual(result.entries[0].path, "unix.sock")
        XCTAssertEqual(result.entries[0].kind, .unixSocket)
    }

    func testArchiveEntryDecodesReparsePointAndHardLinkGroup() throws {
        let response = JSONValue.object([
            ("path", .string("alias")),
            ("type", .string("windows_reparse_point")),
            ("tag", .int(2684354563)),
            ("data", .bytes([1, 2, 255])),
            ("is_directory", .bool(false)),
            ("hard_link_group", .uint(7)),
        ])
        let entry = try ArchiveEntry(json: JSONReader(response))
        XCTAssertEqual(entry.hardLinkGroup, 7)
        XCTAssertEqual(entry.kind, .windowsReparsePoint(tag: 2684354563, data: [1, 2, 255], isDirectory: false))
    }
}
