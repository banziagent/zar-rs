# CoreZAR Swift API reference

> Converted from the supplied CoreZAR DocC documentation export. The
> [Swift package README](./README.md) remains the source for build setup,
> platform requirements, and package integration instructions.

## Overview

Create, inspect, and restore versioned ZAR archives, with fast parallel compression and optional encryption.

### Overview

CoreZAR is the Swift API for ZAR, an archive format that remembers its own history. Where a zip or tar file is one frozen snapshot, a ZAR archive is a sequence of *commits*. Every time you add files, remove files, or edit the archive, ZAR appends a commit instead of rewriting what is already there. You can then list, compare, search, and restore the archive as it was at any earlier commit.

Under the hood, data is split into blocks that are compressed in parallel with Zstandard. Files can be read individually without unpacking the rest, identical content is stored once, and every block carries a checksum so that damage is detected. A commit can be protected with AES-256-GCM or ChaCha20-Poly1305, with a different password for each commit if you like.

CoreZAR wraps the C interface of the same Rust library that powers the `zarc` command-line tool. Archive operations are methods on `ZARArchive`, options and results are Swift structs and enums, and failures are thrown as `ZARError`.

#### Create and read an archive

```swift
import CoreZAR

let archive = ZARArchive(path: "backup.zar")

// The first commit.
try archive.create(from: ["Documents"], options: CreateOptions(commitName: "baseline"))

// A later commit. Files that did not change are not stored again.
try archive.add(["Documents"], options: AddOptions(commitName: "docs_update"))

// Look at the archive as it is now, and as it was after the first commit.
let latest = try archive.list()
let original = try archive.list(.upTo(1))

// Read one file from the past without extracting anything.
let text = try archive.data(of: "Documents/hello.txt", at: 1)
```

#### Use it in an app

Every operation is synchronous and thread-safe. Call it from a background task so that it never blocks your interface, and don’t modify an archive while another operation is reading it. Archive values are cheap: `ZARArchive` only holds a path, and nothing touches the disk until you call an operation.

When the archive shouldn’t live on disk at all, for example because it comes from a network response, the streaming API reads and writes archives through `ZARMemoryStream` or your own `ZARReadable`, `ZARWritable` and `ZARSeekable` types.

#### Build the native library first

CoreZAR links a static library that you build from the Rust sources in the repository. No binaries are distributed. The package’s README explains the toolchain you need, and the build scripts for macOS, Linux, Windows, Android, WASI, and every Apple device platform.

## API types

### Essentials

- [`ZARArchive`](#zararchive)
- [`CommitID`](#commitid)

### Navigating history

- [`CommitSelection`](#commitselection)
- [`CommitInfo`](#commitinfo)
- [`ArchiveDiff`](#archivediff)
- [`CrossCommitReference`](#crosscommitreference)
- [`CommitFieldUpdate`](#commitfieldupdate)

### Choosing what to read, write, and restore

- [`CreateOptions`](#createoptions)
- [`AddOptions`](#addoptions)
- [`ExportOptions`](#exportoptions)
- [`ExtractOptions`](#extractoptions)
- [`MemoryExtractOptions`](#memoryextractoptions)
- [`EncodingOptions`](#encodingoptions)
- [`PathFilters`](#pathfilters)
- [`SavedMetadata`](#savedmetadata)
- [`CollisionPolicy`](#collisionpolicy)
- [`ExistingFilePolicy`](#existingfilepolicy)

### Reading results

- [`CreateReport`](#createreport)
- [`ArchiveEntry`](#archiveentry)
- [`ExtractionResult`](#extractionresult)
- [`GrepResult`](#grepresult)
- [`CheckReport`](#checkreport)
- [`DeviceKind`](#devicekind)

### Protecting archives with passwords

- [`Encryption`](#encryption)
- [`EncryptionAlgorithm`](#encryptionalgorithm)
- [`EncryptionScope`](#encryptionscope)
- [`PasswordSet`](#passwordset)

### Streaming archives

- [`ZARReadable`](#zarreadable)
- [`ZARWritable`](#zarwritable)
- [`ZARSeekable`](#zarseekable)
- [`ZARStreamInput`](#zarstreaminput)
- [`ZARMemoryStream`](#zarmemorystream)
- [`ZARFileStream`](#zarfilestream)
- [`SeekOrigin`](#seekorigin)

### Storing custom metadata

- [`MetadataValue`](#metadatavalue)

### Handling errors

- [`ZARError`](#zarerror)
- [`ZARStreamError`](#zarstreamerror)

### Calling the JSON dispatcher

- [`ZARLibrary`](#zarlibrary)

<a id="zararchive"></a>
## ZARArchive

A ZAR archive file.

```swift
struct ZARArchive
```

### Overview

`ZARArchive` is a lightweight value that names an archive path; every method runs one synchronous zarlib operation on that file. Methods are safe to call concurrently from multiple threads, but an archive must not be modified while another operation reads it.

```swift
import CoreZAR

let archive = ZARArchive(path: "backup.zar")
try archive.create(from: ["Sources", "README.md"])
for entry in try archive.list() where entry.isFile {
    print(entry.path, entry.size ?? 0)
}
try archive.extract(to: "restored")
```

### How archives work

A ZAR archive is a history of *commits*. Creating an archive writes the first commit. `add(_:options:)` and `remove(_:)` append more, and an archive’s contents at any moment are the result of applying its commits in order. Nothing is rewritten when you append, and every earlier state stays readable until you `join(from:to:encoding:)` or `undo(commits:)` commits. See `CommitID` and `CommitSelection` for how to address that history.

Because creating an archive value does not touch the disk, constructing a `ZARArchive` never fails and never throws. Errors surface when you call an operation.

### Where paths come from

Source paths given to `create(from:options:)` and `add(_:options:)` may also be `.zip`, `.7z`, `.rar`, `.iso`, `.tar`, `.tar.gz`, `.tgz` or `.gz` files; their contents are imported with their internal paths.

Inside the archive, paths are relative and use `/` separators. An input below the current directory keeps its path relative to that directory; other inputs are stored under their own file or folder name. Paths that contain `..` are rejected. Run your process from the directory you want to archive, or pass relative paths.

**Important:** Every operation is synchronous and can take a long time on large archives. In an app, call it off the main thread, for example from `Task.detached`.

### Creating an archive value

#### `init(path:)`

Creates a value for the archive at `path`.

```swift
init(path: String)
```

**Parameters**

- `path` — The path of the archive file, conventionally with a `.zar` extension.

### Discussion

The file does not need to exist yet: `create(from:options:)` creates it.

#### `init(url:)`

Creates a value for a file URL.

```swift
init(url: URL)
```

**Parameters**

- `url` — A file URL. Only its path is used.

#### `path`

The filesystem path of the archive.

```swift
let path: String
```

#### `url`

The archive location as a file URL.

```swift
var url: URL { get }
```

### Writing

#### `create(from:options:)`

Creates the archive with a first commit containing `paths`.

```swift
@discardableResult func create(from paths: [String], options: CreateOptions = .init()) throws -> CreateReport
```

**Parameters**

- `paths` — Files, folders, or supported archive formats to store.
- `options` — Commit name, compression, encryption, filters and metadata.

### Return Value

A report with the block size and any warnings.

### Discussion

```swift
let report = try archive.create(
    from: ["Documents"],
    options: CreateOptions(commitName: "baseline"))
print(report.blockSize)
```

Folders are added recursively. The operation fails if the archive file already exists, unless `overwrite` is set.

**Throws:** `ZARError` if an input cannot be read (with `strict`), or the archive cannot be written.

#### `add(_:options:)`

Appends a commit containing `paths`.

```swift
@discardableResult func add(_ paths: [String], options: AddOptions = .init()) throws -> [String]
```

**Parameters**

- `paths` — Files, folders, or supported archive formats to store.
- `options` — Commit name, compression, encryption, passwords, filters and metadata.

### Return Value

Warnings about skipped inputs.

### Discussion

The new commit records the current state of the inputs. Files that are unchanged are not stored again, so adding a folder that mostly stayed the same is cheap.

When `options.encryption` is set, its password also unlocks existing encrypted commits; pass other commits’ passwords in `options.passwords.commitPasswords`.

**Throws:** `ZARError` if the archive does not exist or a commit cannot be appended.

#### `remove(_:)`

Appends a commit that removes archive-relative `paths` (nothing is deleted from disk).

```swift
func remove(_ paths: [String]) throws
```

**Parameters**

- `paths` — Archive paths of the files or folders to remove.

### Discussion

Earlier commits keep the data, so you can still read the removed files at an earlier state, for example `archive.list(.upTo(1))`.

#### `join(from:to:encoding:)`

Merges the inclusive commit range `from`…`to` into one commit.

```swift
@discardableResult func join(from: CommitID, to: CommitID, encoding: EncodingOptions = .init()) throws -> [String]
```

**Parameters**

- `from` — The first commit to merge.
- `to` — The last commit to merge.
- `encoding` — Block size and compression level for the merged data.

### Return Value

Warnings reported while re-encoding.

### Discussion

Joining shrinks an archive whose intermediate history you no longer need. It also makes the individual states inside the range unreachable.

The operation fails if a commit outside the range refers to data stored by a commit inside it. Use `crossCommitReferences(passwords:)` to see which commits depend on each other.

**Throws:** `ZARError` if the range cannot be joined.

#### `export(to:options:)`

Exports a selected archive state to ZIP, 7z, RAR5, or TAR based on the output filename.

```swift
func export(to output: String, options: ExportOptions = .init()) throws
```

Set `options.password` for ZIP/7z output encryption or RAR data and header encryption. The `compressionMethod`
and `sevenZipFilter` options select external-container codecs; see the C binding
guide for supported combinations and suffix requirements.

#### `undo(commits:)`

Removes the last `commits` commits. The first commit cannot be removed.

```swift
func undo(commits: Int = 1) throws
```

**Parameters**

- `commits` — How many trailing commits to remove. It must be positive.

### Discussion

**Throws:** `ZARError` if `commits` is not positive, or if the operation would remove the first commit.

### Reading the contents

#### `list(_:passwords:)`

Lists the entries of the selected state. Commits whose encrypted headers cannot be unlocked are skipped, so the result can be partial.

```swift
func list(_ selection: CommitSelection = .all, passwords: PasswordSet = .none) throws -> [ArchiveEntry]
```

**Parameters**

- `selection` — The commits to apply. The default lists the latest state.
- `passwords` — Passwords for commits with encrypted headers.

### Return Value

Files, folders, links and special files, with their archive paths.

### Discussion

```swift
let latest = try archive.list()
let atFirstCommit = try archive.list(.upTo(1))
```

#### `contents(of:at:passwords:)`

Reads the content of one regular file into memory.

```swift
func contents(of path: String, at commit: CommitID? = nil, passwords: PasswordSet = .none) throws -> [UInt8]
```

**Parameters**

- `path` — The archive path of the file.
- `commit` — Read the file as it was at this commit. By default the latest version is returned.
- `passwords` — Passwords for encrypted commits.

### Return Value

The file’s bytes.

### Discussion

```swift
let readme = try archive.contents(of: "README.md")
let original = try archive.contents(of: "README.md", at: 1)
```

#### `data(of:at:passwords:)`

Reads the content of one regular file as `Data`.

```swift
func data(of path: String, at commit: CommitID? = nil, passwords: PasswordSet = .none) throws -> Data
```

**Parameters**

- `path` — The archive path of the file.
- `commit` — Read the file as it was at this commit. By default the latest version is returned.
- `passwords` — Passwords for encrypted commits.

#### `grep(_:files:before:after:at:passwords:)`

Searches regular files for a line-based regular expression.

```swift
func grep(_ pattern: String, files fileFilter: String = "*", before: Int = 0, after: Int = 0, at commit: CommitID? = nil, passwords: PasswordSet = .none) throws -> [GrepResult]
```

**Parameters**

- `pattern` — A `fancy_regex` byte regex; supports lookaround and backreferences, and `(?i)` for case-insensitive matching.
- `fileFilter` — A case-sensitive glob over archive paths; `"*"` selects every file.
- `before` — Context lines before each match.
- `after` — Context lines after each match.
- `commit` — Search the state at this commit instead of the latest.
- `passwords` — Passwords for encrypted commits.

### Return Value

Results ordered by path; files without matches are omitted.

### Discussion

```swift
for file in try archive.grep("(?i)TODO|FIXME", files: "*.swift", before: 1, after: 1) {
    for line in file.lines where line.isMatch {
        print("\(file.path):\(line.lineNumber): \(line.text)")
    }
}
```

**Throws:** `ZARError` if `before` or `after` is negative or the pattern is invalid.

### Extracting files

#### `extract(to:options:)`

Extracts the selected state into `destination`.

```swift
@discardableResult func extract(to destination: String, options: ExtractOptions = .init()) throws -> ExtractionResult
```

**Parameters**

- `destination` — The directory to extract into. It is created if needed.
- `options` — The commits to restore, filters and conflict policies.

### Return Value

The directories and files that were written, or planned for a dry run.

### Discussion

By default this restores the latest state and fails if a destination file already exists. Set `dryRun` to see what would be written, and `selection` to restore an earlier state.

```swift
let result = try archive.extract(
    to: "restored",
    options: ExtractOptions(selection: .upTo(1), existing: .overwrite))
print("restored \(result.entries.count) files")
```

#### `extractToMemory(options:)`

Extracts regular files into memory, keyed by archive path.

```swift
func extractToMemory(options: MemoryExtractOptions = .init()) throws -> [String : [UInt8]]
```

**Parameters**

- `options` — The commits to read, filters, and an offset and size limit that apply to every file.

### Return Value

The bytes of each file, keyed by archive path.

### Discussion

Czarlib transfers content as JSON, so this is meant for small files; use `extractFile(_:to:passwords:at:)` to stream large files.

```swift
let small = try archive.extractToMemory(
    options: MemoryExtractOptions(filters: PathFilters(includeFiles: ["*.json"]), sizeLimit: 4096))
```

#### `extractFile(_:to:passwords:at:)`

Extracts one regular file from this archive into `output`.

```swift
@discardableResult func extractFile(_ path: String, to output: some ZARWritable, passwords: PasswordSet = .none, at commit: CommitID? = nil) throws -> UInt64
```

**Parameters**

- `path` — The archive path of the file.
- `output` — The sink that receives the file’s content. You own it and must close it.
- `passwords` — Passwords for encrypted commits.
- `commit` — Read the file as it was at this commit. By default the latest version is extracted.

### Return Value

The number of bytes written to `output`.

### Discussion

Unlike `extract(to:options:)`, this streams the content in blocks and never holds the whole file in memory, so it is the right choice for large files.

```swift
let output = try ZARFileStream(creatingAt: "movie.mov")
let bytes = try archive.extractFile("media/movie.mov", to: output)
try output.close()
```

### Inspecting history

#### `info(verbose:passwords:)`

Describes every commit.

```swift
func info(verbose: Bool = false, passwords: PasswordSet = .none) throws -> [CommitInfo]
```

**Parameters**

- `verbose` — Add per-commit file statistics in `details`.
- `passwords` — Passwords for commits with encrypted headers. Without them, the properties that need the header are `nil`.

### Return Value

One `CommitInfo` per commit, in commit order.

### Discussion

```swift
for commit in try archive.info() {
    print(commit.id, commit.name ?? "-", commit.size)
}
```

#### `diff(from:to:passwords:)`

Compares the complete snapshots at `from` and `to`. Equal IDs compare a commit with its predecessor.

```swift
func diff(from: CommitID, to: CommitID, passwords: PasswordSet = .none) throws -> ArchiveDiff
```

**Parameters**

- `from` — The commit of the first snapshot.
- `to` — The commit of the second snapshot.
- `passwords` — Passwords for encrypted commits.

### Return Value

The entries that were added, removed or changed.

### Discussion

```swift
let diff = try archive.diff(from: 1, to: 2)
let whatCommit3Changed = try archive.diff(from: 3, to: 3)
```

#### `crossCommitReferences(passwords:)`

Lists files whose content is stored in an earlier commit. Requires passwords for all encrypted headers.

```swift
func crossCommitReferences(passwords: PasswordSet = .none) throws -> [CrossCommitReference]
```

**Parameters**

- `passwords` — Passwords for encrypted commits.

### Return Value

One `CrossCommitReference` per referencing file.

#### `updateCommitDetails(_:name:description:passwords:)`

Edits the name and/or description of `commit` without changing commit IDs.

```swift
func updateCommitDetails(_ commit: CommitID, name: CommitFieldUpdate = .unchanged, description: CommitFieldUpdate = .unchanged, passwords: PasswordSet = .none) throws
```

**Parameters**

- `commit` — The commit to edit.
- `name` — The new name, `CommitFieldUpdate.remove` to delete it, or `CommitFieldUpdate.unchanged`.
- `description` — The new description, `CommitFieldUpdate.remove` to delete it, or `CommitFieldUpdate.unchanged`.
- `passwords` — Passwords that unlock the commit if its header is encrypted.

### Discussion

Names contain 1-64 ASCII letters, digits, underscores or periods; descriptions contain at most 8 lines of up to 128 characters.

```swift
try archive.updateCommitDetails(2, name: "release.2", description: .remove)
```

**Throws:** `ZARError` if both `name` and `description` are `CommitFieldUpdate.unchanged`.

### Verifying integrity

#### `check(recover:passwords:)`

Verifies every commit and block.

```swift
func check(recover: Bool = false, passwords: PasswordSet = .none) throws -> CheckReport
```

**Parameters**

- `recover` — Repair a damaged archive tail where possible.
- `passwords` — Passwords for encrypted commits.

### Return Value

A report on the verified commits and blocks.

### Discussion

Use it to confirm that a backup is intact before you rely on it. The check reads the whole archive, so it takes time proportional to the archive’s size.

```swift
let report = try archive.check()
print("\(report.checkedBlocks) blocks verified in \(report.commits) commits")
```

**Important:** Blocks of encrypted commits are verified only when you supply their password. Without it the check still succeeds, but `checkedBlocks` does not count those blocks.

**Throws:** `ZARError` if damage is found that cannot be repaired.

### Encrypting and decrypting

#### `encryptCommits(from:to:newPassword:algorithm:scope:passwords:output:strict:)`

Encrypts the inclusive commit range `from`…`to` in physical commit order.

```swift
func encryptCommits(from: CommitID, to: CommitID, newPassword: String, algorithm: EncryptionAlgorithm = .aes256GCM, scope: EncryptionScope = .headerAndData, passwords: PasswordSet = .none, output: String? = nil, strict: Bool = false) throws
```

**Parameters**

- `from` — The first commit to encrypt.
- `to` — The last commit to encrypt.
- `newPassword` — The password for the transformed commits.
- `algorithm` — The encryption algorithm.
- `scope` — Which parts of each commit to encrypt.
- `passwords` — Current passwords for commits that are already encrypted.
- `output` — Write the result to another path instead of rewriting in place.
- `strict` — Fail instead of skipping encrypted commits without a current password.

### Discussion

The archive is rewritten in place unless you pass `output`.

```swift
try archive.encryptCommits(from: 1, to: 3, newPassword: password, scope: .data)
```

#### `decryptCommits(from:to:passwords:output:strict:)`

Decrypts the inclusive commit range `from`…`to`.

```swift
func decryptCommits(from: CommitID, to: CommitID, passwords: PasswordSet, output: String? = nil, strict: Bool = false) throws
```

**Parameters**

- `from` — The first commit to decrypt.
- `to` — The last commit to decrypt.
- `passwords` — The passwords that unlock the commits in the range.
- `output` — Write the result to another path instead of rewriting in place.
- `strict` — Fail instead of skipping encrypted commits without a password.

### Discussion

The archive is rewritten in place unless you pass `output`.

### Custom metadata

#### `customMetadata()`

Reads the archive-level custom key/value metadata.

```swift
func customMetadata() throws -> [String : MetadataValue]
```

### Return Value

The stored values keyed by name, or an empty dictionary if none were set.

#### `updateCustomMetadata(set:remove:)`

Sets and removes custom metadata keys by appending a commit without file changes. Requires an unencrypted archive.

```swift
func updateCustomMetadata(set values: [String : MetadataValue] = [:], remove keys: [String] = []) throws
```

**Parameters**

- `values` — Keys to set, with their values.
- `keys` — Keys to remove.

### Discussion

```swift
try archive.updateCustomMetadata(set: ["project": "example", "revision": 3])
try archive.updateCustomMetadata(remove: ["revision"])
```

### Streaming

#### `create(writingTo:inputs:encoding:encryption:)`

Writes a new single-commit archive into `archive` from named readers.

```swift
static func create(writingTo archive: some ZARWritable & ZARSeekable, inputs: [ZARStreamInput], encoding: EncodingOptions = .init(), encryption: Encryption? = nil) throws
```

**Parameters**

- `archive` — The empty stream that receives the archive.
- `inputs` — The files to store, each with its archive path and reader.
- `encoding` — Block size and compression level. The block size must be between 64 KiB and 32 MiB.
- `encryption` — Encrypts the commit with a password when set.

### Discussion

Use this when the archive should not touch the file system: build it in memory with `ZARMemoryStream`, or write it to a socket-backed stream of your own.

```swift
let buffer = ZARMemoryStream()
try ZARArchive.create(
    writingTo: buffer,
    inputs: [ZARStreamInput(path: "hello.txt", reader: ZARMemoryStream(Array("hello".utf8)))])
```

The archive stream must be empty, writable, and seekable. Inputs are read to the end. Streaming creation does not deduplicate content or record filesystem metadata, and automatic block sizing (`0`) is not supported. On failure the archive may contain partial data; callers own and must flush and close their streams.

**Throws:** `ZARError`, or `ZARStreamError` if one of the streams throws.

#### `extractFile(_:from:to:passwords:at:)`

Extracts one regular file from a seekable archive stream into `output`.

```swift
@discardableResult static func extractFile(_ path: String, from archive: some ZARReadable & ZARSeekable, to output: some ZARWritable, passwords: PasswordSet = .none, at commit: CommitID? = nil) throws -> UInt64
```

**Parameters**

- `path` — The archive path of the file, such as `"docs/readme.txt"`.
- `archive` — The stream that holds the archive.
- `output` — The sink that receives the file’s content.
- `passwords` — Passwords for encrypted commits.
- `commit` — Read the file as it was at this commit. By default the latest version is extracted.

### Return Value

The number of bytes written to `output`.

### Discussion

This is the streaming counterpart of `extractFile(_:to:passwords:at:)` for archives that are not on disk, such as one held in a `ZARMemoryStream`. The stream must be positioned at offset zero.

**Throws:** `ZARError`, or `ZARStreamError` if one of the streams throws.

### Instance Properties

#### `description`

The archive’s path.

```swift
var description: String { get }
```

### Instance Methods

#### `add(_:options:)`

Appends a commit containing the files at `urls`.

```swift
@discardableResult func add(_ urls: [URL], options: AddOptions = .init()) throws -> [String]
```

**Parameters**

- `urls` — The files and folders to store.
- `options` — Commit name, compression, encryption and filters.

### Return Value

Warnings about skipped inputs.

### Discussion

This is the `URL` form of `add(_:options:)`; see it for details.

#### `create(from:options:)`

Creates the archive with a first commit containing the files at `urls`.

```swift
@discardableResult func create(from urls: [URL], options: CreateOptions = .init()) throws -> CreateReport
```

**Parameters**

- `urls` — The files and folders to store.
- `options` — Commit name, compression, encryption and filters.

### Return Value

A report with the block size used and any warnings.

### Discussion

This is the `URL` form of `create(from:options:)`; see it for details.

#### `extract(to:options:)`

Extracts the selected state into the directory at `url`.

```swift
@discardableResult func extract(to url: URL, options: ExtractOptions = .init()) throws -> ExtractionResult
```

**Parameters**

- `url` — The destination directory.
- `options` — Which commits to restore, and how to treat existing files.

### Return Value

The directories and files that were written.

### Discussion

This is the `URL` form of `extract(to:options:)`; see it for details.


<a id="commitid"></a>
## CommitID

The identifier of a commit inside a ZAR archive.

```swift
struct CommitID
```

### Overview

Every operation that changes an archive appends a *commit*, and each commit is numbered in the order it was written: the first is `00000001`, the next `00000002`, and so on. `CommitID` is the Swift form of that number. It is a 32-bit value that ZAR writes as eight hexadecimal digits.

Because `CommitID` is expressible by integer literal, you rarely spell out the type. Anywhere an API takes a commit, a plain number works:

```swift
let diff = try archive.diff(from: 1, to: 2)
```

To work with the textual form that tools such as `zarc` print, parse it with `init(_:)`, which returns `nil` for text that is not a valid ID:

```swift
let first: CommitID = 1
let second = CommitID("00000002")   // CommitID(rawValue: 2)
let invalid = CommitID("2")         // nil: exactly eight digits are required
print(first, second!)               // 00000001 00000002
```

Commit IDs are `Comparable`, so ranges and sorting behave as you expect.

### Creating a commit ID

#### `init(_:)`

Creates a commit ID from its numeric value.

```swift
init(_ rawValue: UInt32)
```

**Parameters**

- `rawValue` — The position of the commit, starting at `1`.

#### `init(_:)`

Parses an eight-digit hexadecimal commit ID.

```swift
init?(_ text: String)
```

**Parameters**

- `text` — A commit ID such as `"0000000a"`.

### Return Value

The parsed ID, or `nil` if `text` is not eight hexadecimal digits.

### Discussion

The text must contain exactly eight hexadecimal digits, in either case. This is the format that `description` produces.

#### `init(rawValue:)`

Creates a commit ID from its numeric value.

```swift
init(rawValue: UInt32)
```

**Parameters**

- `rawValue` — The position of the commit, starting at `1`.

#### `init(integerLiteral:)`

Creates a commit ID from an integer literal.

```swift
init(integerLiteral value: UInt32)
```

### Discussion

This is what lets you write `archive.diff(from: 1, to: 2)`.

### Inspecting a commit ID

#### `rawValue`

The numeric value of the commit ID.

```swift
let rawValue: UInt32
```

#### `description`

The eight-digit lowercase hexadecimal representation used by ZAR.

```swift
var description: String { get }
```

### Discussion

The value round-trips through `init(_:)`.

### Operators

#### `<(_:_:)`

Inherited from `Comparable.<(_:_:)`.

```swift
static func < (lhs: CommitID, rhs: CommitID) -> Bool
```


<a id="commitselection"></a>
## CommitSelection

Selects which commits’ changes a read operation applies.

```swift
enum CommitSelection
```

### Overview

An archive’s state is built by applying its commits in order. A selection chooses which commits take part, so you can look at the archive as it was at any point in its history:

```swift
try archive.list(.all)                       // the latest state
try archive.list(.upTo(2))                   // the state after commit 2
try archive.list(.range(from: 2, to: 3))     // only the changes of commits 2 and 3
try archive.list(.names(["release.*"]))      // commits named release.…
```

### Selections

#### `CommitSelection.all`

Every commit (the latest state).

```swift
case all
```

#### `upTo(_:)`

The state at `commit`, including all earlier commits.

```swift
static func upTo(_ commit: CommitID) -> CommitSelection
```

**Parameters**

- `commit` — The last commit to apply.

#### `CommitSelection.range(from:to:)`

An inclusive commit range; `nil` means the first or the last commit.

```swift
case range(from: CommitID?, to: CommitID?)
```

### Discussion

Only the changes made by the commits in the range are applied. Earlier commits may still supply data that those changes refer to.

#### `CommitSelection.names(_:)`

Commits whose names match any of the fnmatch patterns.

```swift
case names([String])
```

### Discussion

Commits without a name never match.


<a id="commitinfo"></a>
## CommitInfo

Information about one commit, as reported by `info(verbose:passwords:)`.

```swift
struct CommitInfo
```

### Overview

```swift
for commit in try archive.info() {
    print(commit.id, commit.name ?? "-", commit.size)
}
```

Properties that need to read the commit header are `nil` when the header is encrypted and no password was supplied. Pass `verbose: true` to receive per-commit file statistics in `details`.

### Identifying the commit

#### `id`

The commit’s identifier.

```swift
let id: CommitID
```

#### `name`

The name given when the commit was written, or `nil` when absent or when the header is locked.

```swift
let name: String?
```

#### `description`

The description given when the commit was written, or `nil` when absent or when the header is locked.

```swift
let description: String?
```

### Sizes and compression

#### `size`

Total commit size in bytes.

```swift
let size: UInt64
```

#### `headerSize`

The size of the commit header (the file list) in bytes.

```swift
let headerSize: UInt32
```

#### `dataSize`

The size of the commit’s file data in bytes.

```swift
let dataSize: UInt64
```

#### `uncompressedSize`

The original size of the commit’s content in bytes, if known.

```swift
let uncompressedSize: UInt64?
```

#### `ratioPercent`

The commit’s stored size as a percentage of its uncompressed size, if known.

```swift
let ratioPercent: Double?
```

### Discussion

A value below `100` means the commit is smaller than the original data. Small or already-compressed inputs can exceed `100` because of the fixed framing overhead.

#### `headerCompression`

Compression statistics for the header, when reported.

```swift
let headerCompression: HeaderCompression?
```

### Encryption

#### `headerEncrypted`

Whether the commit header is encrypted.

```swift
let headerEncrypted: Bool
```

#### `dataEncrypted`

Whether the commit’s file data is encrypted.

```swift
let dataEncrypted: Bool
```

#### `encryptionAlgorithm`

The algorithm that protects the commit, or `nil` when it is not encrypted.

```swift
let encryptionAlgorithm: EncryptionAlgorithm?
```

### Deduplication and references

#### `crossCommitReferenceCount`

How many files in this commit are stored in an earlier commit, or `nil` when the header is locked.

```swift
let crossCommitReferenceCount: Int?
```

### Discussion

See `crossCommitReferences(passwords:)` for the files themselves.

### Detailed statistics

#### `details`

File statistics, present only for `verbose` requests on readable headers.

```swift
let details: Details?
```

#### `CommitInfo.Details`

Per-commit file statistics, present for verbose requests on readable headers.

```swift
struct Details
```

#### `CommitInfo.FileGroup`

Compressed and uncompressed totals for one group of files (for example “text” or “image”).

```swift
struct FileGroup
```

#### `CommitInfo.EntryMetadataCounts`

Number of entries that carry each kind of saved metadata.

```swift
struct EntryMetadataCounts
```

#### `CommitInfo.HeaderCompression`

Commit header compression statistics.

```swift
struct HeaderCompression
```


<a id="archivediff"></a>
## ArchiveDiff

Differences between two commit snapshots.

```swift
struct ArchiveDiff
```

### Overview

Each category maps archive paths to their `ArchiveDiff.SizeChange`:

```swift
let diff = try archive.diff(from: 1, to: 2)
for (path, change) in diff.added   { print("+", path, change.newSize ?? 0) }
for (path, _) in diff.removed      { print("-", path) }
for (path, change) in diff.changed { print("~", path, change.oldSize ?? 0, "->", change.newSize ?? 0) }
```

### Structures

#### `ArchiveDiff.SizeChange`

Sizes of a changed entry; a missing side is `nil`, non-file entries have size zero.

```swift
struct SizeChange
```

### Instance Properties

#### `added`

Entries that exist at the second snapshot but not at the first.

```swift
let added: [String : SizeChange]
```

#### `changed`

Entries that exist at both snapshots with different content.

```swift
let changed: [String : SizeChange]
```

#### `isEmpty`

Whether the two snapshots are identical.

```swift
var isEmpty: Bool { get }
```

#### `removed`

Entries that exist at the first snapshot but not at the second.

```swift
let removed: [String : SizeChange]
```


<a id="crosscommitreference"></a>
## CrossCommitReference

A file whose content is stored in an earlier commit.

```swift
struct CrossCommitReference
```

### Overview

When you add a folder whose files did not change, the new commit lists them but does not store their bytes again: it refers to the earlier commit that holds the data. That keeps incremental backups small. It also means that commits depend on each other, which is why `join(from:to:encoding:)` refuses to merge a commit that a later one refers to.

### Instance Properties

#### `path`

The archive path of the file.

```swift
let path: String
```

#### `referencingCommit`

The commit that lists the file.

```swift
let referencingCommit: CommitID
```

#### `sourceCommit`

The earlier commit that stores the file’s data.

```swift
let sourceCommit: CommitID
```


<a id="commitfieldupdate"></a>
## CommitFieldUpdate

A commit name or description edit for `updateCommitDetails(_:name:description:passwords:)`.

```swift
enum CommitFieldUpdate
```

### Overview

A string literal means `CommitFieldUpdate.set(_:)`:

```swift
try archive.updateCommitDetails(2, name: "release.2", description: .remove)
```

### Enumeration Cases

#### `CommitFieldUpdate.remove`

Remove the value.

```swift
case remove
```

#### `CommitFieldUpdate.set(_:)`

Replace the value.

```swift
case set(String)
```

#### `CommitFieldUpdate.unchanged`

Keep the current value.

```swift
case unchanged
```

### Initializers

#### `init(stringLiteral:)`

Creates an update that replaces the value with the literal.

```swift
init(stringLiteral value: String)
```


<a id="createoptions"></a>
## CreateOptions

Options for `create(from:options:)`.

```swift
struct CreateOptions
```

### Overview

Every property has a sensible default, so `CreateOptions()` is a valid choice. The properties you will use most are `commitName` and `encryption`.

```swift
let options = CreateOptions(
    commitName: "initial",
    savedMetadata: [.attributes, .modificationTime],
    filters: PathFilters(excludeFiles: [".DS_Store"]))
```

### Initializers

#### `init(commitName:commitDescription:encoding:encryption:filters:savedMetadata:includeSpecialFiles:inputPasswords:overwrite:strict:verbose:)`

Creates options for archive creation.

```swift
init(commitName: String? = nil, commitDescription: String? = nil, encoding: EncodingOptions = .init(), encryption: Encryption? = nil, filters: PathFilters = .none, savedMetadata: SavedMetadata = [], includeSpecialFiles: Bool = false, inputPasswords: [String: [UInt8]] = [:], overwrite: Bool = false, strict: Bool = false, verbose: Bool = false)
```

### Instance Properties

#### `commitDescription`

A description of the commit: at most 8 lines of up to 128 characters.

```swift
var commitDescription: String?
```

#### `commitName`

A name for the commit.

```swift
var commitName: String?
```

### Discussion

Names contain 1–64 ASCII letters, digits, underscores or periods. They let you select commits later with `CommitSelection.names(_:)`.

#### `encoding`

Block size and compression level.

```swift
var encoding: EncodingOptions
```

#### `encryption`

Encrypts the commit when set.

```swift
var encryption: Encryption?
```

#### `filters`

Include and exclude patterns for the input files and folders.

```swift
var filters: PathFilters
```

#### `includeSpecialFiles`

Store named pipes, Unix sockets, and device nodes.

```swift
var includeSpecialFiles: Bool
```

#### `overwrite`

Replace an existing archive file.

```swift
var overwrite: Bool
```

#### `savedMetadata`

The filesystem metadata to record. Nothing is recorded by default.

```swift
var savedMetadata: SavedMetadata
```

#### `strict`

Fail on unreadable inputs instead of skipping them with a warning.

```swift
var strict: Bool
```

#### `verbose`

Report additional informational warnings, for example about symbolic links that are stored but not restored by default.

```swift
var verbose: Bool
```


<a id="addoptions"></a>
## AddOptions

Options for `add(_:options:)`.

```swift
struct AddOptions
```

### Overview

```swift
let options = AddOptions(commitName: "docs_update", commitDescription: "Rewrite the setup guide")
```

### Initializers

#### `init(commitName:commitDescription:encoding:encryption:passwords:inputPasswords:filters:savedMetadata:includeSpecialFiles:strict:verbose:)`

Creates options for appending a commit.

```swift
init(commitName: String? = nil, commitDescription: String? = nil, encoding: EncodingOptions = .init(), encryption: Encryption? = nil, passwords: PasswordSet = .none, inputPasswords: [String: [UInt8]] = [:], filters: PathFilters = .none, savedMetadata: SavedMetadata = [], includeSpecialFiles: Bool = false, strict: Bool = false, verbose: Bool = false)
```

### Instance Properties

#### `commitDescription`

A description of the new commit: at most 8 lines of up to 128 characters.

```swift
var commitDescription: String?
```

#### `commitName`

A name for the new commit.

```swift
var commitName: String?
```

### Discussion

Names contain 1–64 ASCII letters, digits, underscores or periods.

#### `encoding`

Block size and compression level.

```swift
var encoding: EncodingOptions
```

#### `encryption`

Encrypts the new commit.

```swift
var encryption: Encryption?
```

### Discussion

The password also unlocks existing commits that use the same password, so supply any other password in `passwords`.

#### `filters`

Include and exclude patterns for the input files and folders.

```swift
var filters: PathFilters
```

#### `includeSpecialFiles`

Store named pipes, Unix sockets, and device nodes.

```swift
var includeSpecialFiles: Bool
```

#### `passwords`

Passwords for existing encrypted commits.

```swift
var passwords: PasswordSet
```

#### `savedMetadata`

The filesystem metadata to record. Nothing is recorded by default.

```swift
var savedMetadata: SavedMetadata
```

#### `strict`

Fail on unreadable inputs instead of skipping them with a warning.

```swift
var strict: Bool
```

#### `verbose`

Report additional informational warnings, for example about symbolic links that are stored but not restored by default.

```swift
var verbose: Bool
```


<a id="extractoptions"></a>
## ExtractOptions

Options for `extract(to:options:)`.

```swift
struct ExtractOptions
```

### Overview

By default extraction restores the latest state, refuses to overwrite existing files, and does not restore permissions, timestamps, symbolic links or device nodes. Unix socket entries are recreated only as filesystem nodes; no listening process or service is restored. Start with a `dryRun` when you are unsure what an extraction will do.

```swift
let options = ExtractOptions(
    selection: .upTo(2),
    existing: .overwrite,
    restoreMetadata: true)
```

### Initializers

#### `init(selection:passwords:filters:collision:existing:restoreMetadata:restoreSymlinks:restoreDevices:stripTopLevel:dryRun:)`

Creates extraction options.

```swift
init(selection: CommitSelection = .all, passwords: PasswordSet = .none, filters: PathFilters = .none, collision: CollisionPolicy = .rename, existing: ExistingFilePolicy = .error, restoreMetadata: Bool = false, restoreSymlinks: Bool = false, restoreDevices: Bool = false, stripTopLevel: Bool = false, dryRun: Bool = false)
```

### Instance Properties

#### `collision`

How to resolve entries whose destination paths collide.

```swift
var collision: CollisionPolicy
```

#### `dryRun`

Plan the extraction without writing files.

```swift
var dryRun: Bool
```

#### `existing`

How to treat files that already exist at the destination.

```swift
var existing: ExistingFilePolicy
```

#### `filters`

Include and exclude patterns for the files and folders to extract.

```swift
var filters: PathFilters
```

#### `passwords`

Passwords for encrypted commits.

```swift
var passwords: PasswordSet
```

#### `restoreDevices`

Recreate device nodes.

```swift
var restoreDevices: Bool
```

#### `restoreMetadata`

Restore permissions and timestamps that were recorded with `SavedMetadata`.

```swift
var restoreMetadata: Bool
```

#### `restoreSymlinks`

Recreate symbolic links.

```swift
var restoreSymlinks: Bool
```

#### `selection`

Which commits to restore. The default restores the latest state.

```swift
var selection: CommitSelection
```

#### `stripTopLevel`

Remove the top-level directory shared by all extracted paths.

```swift
var stripTopLevel: Bool
```


<a id="memoryextractoptions"></a>
## MemoryExtractOptions

Options for `extractToMemory(options:)`.

```swift
struct MemoryExtractOptions
```

### Initializers

#### `init(selection:passwords:filters:offset:sizeLimit:)`

Creates options for in-memory extraction.

```swift
init(selection: CommitSelection = .all, passwords: PasswordSet = .none, filters: PathFilters = .none, offset: UInt64 = 0, sizeLimit: UInt64? = nil)
```

### Instance Properties

#### `filters`

Include and exclude patterns for the files to read.

```swift
var filters: PathFilters
```

#### `offset`

Byte offset applied to every file.

```swift
var offset: UInt64
```

#### `passwords`

Passwords for encrypted commits.

```swift
var passwords: PasswordSet
```

#### `selection`

Which commits to read. The default reads the latest state.

```swift
var selection: CommitSelection
```

#### `sizeLimit`

Maximum number of bytes returned per file after `offset`.

```swift
var sizeLimit: UInt64?
```


<a id="encodingoptions"></a>
## EncodingOptions

Block size and zstd compression level for new data.

```swift
struct EncodingOptions
```

### Overview

ZAR splits data into blocks and compresses every block independently with Zstandard. Larger blocks usually compress better. Smaller blocks make random access to a single file cheaper. The defaults suit most data.

### Initializers

#### `init(blockSize:compressionLevel:)`

Creates encoding options.

```swift
init(blockSize: Int = EncodingOptions.defaultBlockSize, compressionLevel: Int = EncodingOptions.defaultCompressionLevel)
```

**Parameters**

- `blockSize` — The block size in bytes, or `0` for automatic sizing.
- `compressionLevel` — The zstd compression level.

### Instance Properties

#### `blockSize`

Block size in bytes: `0` for automatic sizing, or 64 KiB through 32 MiB.

```swift
var blockSize: Int
```

### Discussion

Streaming creation does not support automatic sizing.

#### `compressionLevel`

zstd compression level from -7 through 22.

```swift
var compressionLevel: Int
```

### Discussion

Higher levels compress better and run slower. Negative levels trade compression for speed.

### Type Properties

#### `defaultBlockSize`

The default block size (8 MiB).

```swift
static let defaultBlockSize: Int
```

#### `defaultCompressionLevel`

The default compression level (3).

```swift
static let defaultCompressionLevel: Int
```


<a id="pathfilters"></a>
## PathFilters

fnmatch-style include and exclude patterns for files and folders.

```swift
struct PathFilters
```

### Overview

Patterns use shell wildcards such as `*.swift` or `build*`. Leave a list empty to apply no restriction of that kind.

```swift
let filters = PathFilters(includeFiles: ["*.swift"], excludeFolders: [".build"])
```

### Initializers

#### `init(includeFiles:excludeFiles:includeFolders:excludeFolders:)`

Creates a set of filters.

```swift
init(includeFiles: [String] = [], excludeFiles: [String] = [], includeFolders: [String] = [], excludeFolders: [String] = [])
```

### Instance Properties

#### `excludeFiles`

Files that match one of these patterns are skipped.

```swift
var excludeFiles: [String]
```

#### `excludeFolders`

Folders that match one of these patterns are skipped.

```swift
var excludeFolders: [String]
```

#### `includeFiles`

Only files that match one of these patterns are processed.

```swift
var includeFiles: [String]
```

#### `includeFolders`

Only folders that match one of these patterns are processed.

```swift
var includeFolders: [String]
```

### Type Properties

#### `none`

No filtering.

```swift
static let none: PathFilters
```


<a id="savedmetadata"></a>
## SavedMetadata

Filesystem metadata recorded for new entries. Nothing is recorded by default.

```swift
struct SavedMetadata
```

### Overview

Recording metadata makes the archive larger, and is what lets `restoreMetadata` put permissions and timestamps back.

```swift
CreateOptions(savedMetadata: [.attributes, .modificationTime])
```

### Initializers

#### `init(rawValue:)`

Creates a set from its bit mask.

```swift
init(rawValue: UInt8)
```

### Instance Properties

#### `rawValue`

The raw bit mask.

```swift
let rawValue: UInt8
```

### Type Properties

#### `accessTime`

The last access time.

```swift
static let accessTime: SavedMetadata
```

#### `all`

Every kind of metadata.

```swift
static let all: SavedMetadata
```

#### `attributes`

Owner, group, and permissions.

```swift
static let attributes: SavedMetadata
```

#### `creationTime`

The creation time, where the file system records one.

```swift
static let creationTime: SavedMetadata
```

#### `modificationTime`

The last modification time.

```swift
static let modificationTime: SavedMetadata
```

#### `user`

The user name recorded with the commit.

```swift
static let user: SavedMetadata
```


<a id="collisionpolicy"></a>
## CollisionPolicy

How extraction resolves two archive entries that map to the same destination path.

```swift
enum CollisionPolicy
```

### Overview

A collision happens when the paths of two entries differ only by letter case, for example `Report.txt` and `report.txt`. Extraction compares paths case-insensitively so that the result is the same on every file system.

**Note:** `CollisionPolicy.ask` prompts on a terminal. CoreZAR cannot show that prompt, so the extraction fails with a `ZARError`. Choose another policy.

### Enumeration Cases

#### `CollisionPolicy.ask`

Ask interactively. Always fails when called from CoreZAR.

```swift
case ask
```

#### `CollisionPolicy.error`

Fail the extraction.

```swift
case error
```

#### `CollisionPolicy.first`

Keep the first entry and skip the others.

```swift
case first
```

#### `CollisionPolicy.latest`

Keep the entry from the latest commit.

```swift
case latest
```

#### `CollisionPolicy.rename`

Extract every entry, giving later ones a new name. This is the default.

```swift
case rename
```

### Initializers

#### `init(rawValue:)`

Inherited from `RawRepresentable.init(rawValue:)`.

```swift
init?(rawValue: String)
```


<a id="existingfilepolicy"></a>
## ExistingFilePolicy

How extraction treats files that already exist at the destination.

```swift
enum ExistingFilePolicy
```

### Overview

**Note:** `ExistingFilePolicy.ask` prompts on a terminal. CoreZAR cannot show that prompt, so the extraction fails with a `ZARError`. Choose another policy.

### Enumeration Cases

#### `ExistingFilePolicy.ask`

Ask interactively. Always fails when called from CoreZAR.

```swift
case ask
```

#### `ExistingFilePolicy.error`

Fail the extraction. This is the default.

```swift
case error
```

#### `ExistingFilePolicy.overwrite`

Replace the existing file.

```swift
case overwrite
```

#### `ExistingFilePolicy.skip`

Leave the existing file untouched and continue.

```swift
case skip
```

### Initializers

#### `init(rawValue:)`

Inherited from `RawRepresentable.init(rawValue:)`.

```swift
init?(rawValue: String)
```


<a id="createreport"></a>
## CreateReport

Result of `create(from:options:)`.

```swift
struct CreateReport
```

### Instance Properties

#### `algorithm`

The AEAD algorithm that was requested (used only when the archive is encrypted).

```swift
let algorithm: EncryptionAlgorithm
```

#### `blockSize`

The block size used for the new commit, in bytes.

```swift
let blockSize: Int
```

### Discussion

ZAR splits data into blocks that are compressed independently, which is what allows parallel compression and random access. When you left the block size at its default, this is `defaultBlockSize`.

#### `warnings`

Messages about inputs that were skipped or stored with caveats.

```swift
let warnings: [String]
```

### Discussion

Pass `strict: true` in `CreateOptions` to fail instead of collecting warnings.


<a id="archiveentry"></a>
## ArchiveEntry

An entry in an archive listing.

```swift
struct ArchiveEntry
```

### Overview

Entries come from `list(_:passwords:)`. Switch over `kind` to tell files from folders and links:

```swift
for entry in try archive.list() {
    switch entry.kind {
    case .file(let size, _, _): print(entry.path, size)
    case .directory:            print(entry.path + "/")
    case .symlink(let target):  print(entry.path, "->", target)
    default:                    break
    }
}
```

### Identifying the entry

#### `path`

Archive-relative path using `/` separators.

```swift
let path: String
```

#### `kind`

What the entry is: a file, a folder, a link or a special file.

```swift
let kind: Kind
```

#### `ArchiveEntry.Kind`

What an entry is.

```swift
enum Kind
```

### Convenience accessors

#### `size`

The file size in bytes, or `nil` for entries that are not regular files.

```swift
var size: UInt64? { get }
```

#### `isFile`

Whether the entry is a regular file.

```swift
var isFile: Bool { get }
```

#### `isDirectory`

Whether the entry is a folder.

```swift
var isDirectory: Bool { get }
```


<a id="extractionresult"></a>
## ExtractionResult

Result of `extract(to:options:)`.

```swift
struct ExtractionResult
```

### Overview

For a dry run (`dryRun`) the result describes what *would* be written, and nothing touches the disk.

### Structures

#### `ExtractionResult.Entry`

An entry written (or planned, for dry runs) by an extraction.

```swift
struct Entry
```

### Instance Properties

#### `directories`

The directories that were created.

```swift
let directories: [String]
```

#### `dryRun`

Whether this result describes a dry run.

```swift
let dryRun: Bool
```

#### `entries`

The files and special entries that were written.

```swift
let entries: [Entry]
```


<a id="grepresult"></a>
## GrepResult

Matching lines (and context lines) in one archive file.

```swift
struct GrepResult
```

### Overview

`grep(_:files:before:after:at:passwords:)` returns one result per file that has at least one match.

### Structures

#### `GrepResult.Line`

One line of a search result.

```swift
struct Line
```

### Instance Properties

#### `lines`

The matching lines and their context, in file order.

```swift
let lines: [Line]
```

#### `path`

The archive path of the file.

```swift
let path: String
```


<a id="checkreport"></a>
## CheckReport

Result of `check(recover:passwords:)`.

```swift
struct CheckReport
```

### Overview

Inspect `recoveries` and `recoveryMessages` to learn whether repairs were needed, and `logicalStateReadable` to learn whether the files can still be read.

### Instance Properties

#### `checkedBlocks`

The number of data blocks whose checksum was verified.

```swift
let checkedBlocks: UInt64
```

#### `commits`

The number of commits that were verified.

```swift
let commits: UInt64
```

#### `encryptedBlocks`

How many of the checked blocks are encrypted.

```swift
let encryptedBlocks: UInt64
```

#### `logicalStateReadable`

Whether the archive’s logical state (its files) can be read.

```swift
let logicalStateReadable: Bool
```

#### `recoveries`

The number of repairs made. Always `0` unless `recover` was `true`.

```swift
let recoveries: UInt64
```

#### `recoveryMessages`

A description of each repair or problem that was found.

```swift
let recoveryMessages: [String]
```


<a id="devicekind"></a>
## DeviceKind

The kind of a device node.

```swift
enum DeviceKind
```

### Enumeration Cases

#### `DeviceKind.block`

A block device, which transfers data in fixed-size blocks.

```swift
case block
```

#### `DeviceKind.character`

A character device, which transfers data byte by byte.

```swift
case character
```

### Initializers

#### `init(rawValue:)`

Inherited from `RawRepresentable.init(rawValue:)`.

```swift
init?(rawValue: String)
```


<a id="encryption"></a>
## Encryption

Password-based encryption for new commits.

```swift
struct Encryption
```

### Overview

Set `encryption` or `encryption` to encrypt the commit that the operation writes. Commits are encrypted individually, so one archive can mix plain and encrypted commits, or commits with different passwords.

```swift
try archive.create(
    from: ["secrets"],
    options: CreateOptions(
        encryption: Encryption(password: password, algorithm: .chaCha20Poly1305, scope: .data)))
```

See `PasswordSet` for how to supply passwords when you read the commit back.

### Initializers

#### `init(password:algorithm:scope:)`

Creates an encryption setting.

```swift
init(password: String, algorithm: EncryptionAlgorithm = .aes256GCM, scope: EncryptionScope = .headerAndData)
```

**Parameters**

- `password` — The password that protects the commit.
- `algorithm` — The algorithm. The default is AES-256-GCM.
- `scope` — What to encrypt. The default encrypts header and data.

### Instance Properties

#### `algorithm`

The algorithm that encrypts the commit.

```swift
var algorithm: EncryptionAlgorithm
```

#### `password`

The password that protects the commit.

```swift
var password: String
```

#### `scope`

Which parts of the commit are encrypted.

```swift
var scope: EncryptionScope
```


<a id="encryptionalgorithm"></a>
## EncryptionAlgorithm

Authenticated encryption algorithm for encrypted commits.

```swift
enum EncryptionAlgorithm
```

### Overview

Both algorithms authenticate the data, so a wrong password or a tampered archive fails with an error instead of producing garbage. The key is derived from the password with Argon2id.

### Enumeration Cases

#### `EncryptionAlgorithm.aes256GCM`

AES-256 in Galois/Counter Mode. This is the default, and it is fast on processors with AES instructions.

```swift
case aes256GCM
```

#### `EncryptionAlgorithm.chaCha20Poly1305`

ChaCha20-Poly1305. It is fast in software, which makes it a good fit for processors without AES acceleration.

```swift
case chaCha20Poly1305
```

### Initializers

#### `init(rawValue:)`

Inherited from `RawRepresentable.init(rawValue:)`.

```swift
init?(rawValue: String)
```


<a id="encryptionscope"></a>
## EncryptionScope

Which parts of a commit are encrypted.

```swift
enum EncryptionScope
```

### Overview

A commit has a *header*, which lists its files, and *data*, which holds their content. Protecting only the data keeps the archive browsable; protecting the header as well hides even the file names.

### Enumeration Cases

#### `EncryptionScope.data`

Only file data. The commit header (file list) stays readable without a password.

```swift
case data
```

### Discussion

`list(_:passwords:)` works without a password, and reading a file’s content needs one.

#### `EncryptionScope.header`

Only the commit header.

```swift
case header
```

#### `EncryptionScope.headerAndData`

Header and data (the default).

```swift
case headerAndData
```

### Discussion

Without the password, the archive reveals neither the names nor the content of the files in the commit.

### Initializers

#### `init(rawValue:)`

Inherited from `RawRepresentable.init(rawValue:)`.

```swift
init?(rawValue: String)
```


<a id="passwordset"></a>
## PasswordSet

Passwords used to unlock encrypted commits.

```swift
struct PasswordSet
```

### Overview

An archive can hold commits that use different passwords. `PasswordSet` tells an operation which password to try for which commit: `defaultPassword` is tried for every encrypted commit without a specific entry in `commitPasswords`, and a specific entry always takes precedence.

Because the type is expressible by string literal, the common case of one shared password needs no ceremony:

```swift
let files = try archive.list(.all, passwords: "correct horse")

// Different passwords for different commits.
let passwords = PasswordSet(default: "newer", commits: [1: "older"])
try archive.extract(to: "restored", options: ExtractOptions(passwords: passwords))
```

**Important:** Passwords are passed to zarlib as UTF-8. CoreZAR clears its serialized request buffers after each call, but Swift `String` values cannot be wiped. Obtain passwords from a secure prompt or the keychain, and avoid logging them.

### Creating a password set

#### `init(default:commits:)`

Creates a set of passwords.

```swift
init(default defaultPassword: String? = nil, commits commitPasswords: [CommitID : String] = [:])
```

**Parameters**

- `defaultPassword` — The password for commits without a specific entry.
- `commitPasswords` — Passwords for individual commits.

#### `init(stringLiteral:)`

Creates a set that contains only a default password.

```swift
init(stringLiteral value: String)
```

#### `none`

No passwords.

```swift
static let none: PasswordSet
```

### Properties

#### `defaultPassword`

The password tried for every encrypted commit that has no entry in `commitPasswords`.

```swift
var defaultPassword: String?
```

#### `commitPasswords`

Passwords for individual commits. They take precedence over `defaultPassword`.

```swift
var commitPasswords: [CommitID : String]
```

#### `isEmpty`

Whether the set contains no passwords at all.

```swift
var isEmpty: Bool { get }
```


<a id="zarreadable"></a>
## ZARReadable

A byte source used by the streaming operations.

```swift
protocol ZARReadable : AnyObject
```

### Overview

Conform a class to `ZARReadable` to feed data to `create(writingTo:inputs:encoding:encryption:)`, or to let `extractFile(_:from:to:passwords:at:)` read an archive that does not live on disk. CoreZAR provides two ready-made implementations: `ZARMemoryStream` and `ZARFileStream`.

The protocol is class-bound because a stream carries state, and CoreZAR keeps a reference to it for the duration of one call. Methods are called synchronously, on the thread that runs the operation.

### Instance Methods

#### `read(into:)`

Reads up to `buffer.count` bytes into `buffer` and returns the number read. Short reads are allowed; `0` means end of stream.

```swift
func read(into buffer: UnsafeMutableRawBufferPointer) throws -> Int
```

**Parameters**

- `buffer` — The memory to fill. It is valid only during this call.

### Return Value

The number of bytes stored in `buffer`, from `0` to `buffer.count`.


<a id="zarwritable"></a>
## ZARWritable

A byte sink used by the streaming operations.

```swift
protocol ZARWritable : AnyObject
```

### Overview

Conform a class to `ZARWritable` to receive an archive from `create(writingTo:inputs:encoding:encryption:)` or the content of a file from `extractFile(_:to:passwords:at:)`. A writable that is also `ZARSeekable` can hold the archive itself.

### Instance Methods

#### `write(_:)`

Writes up to `buffer.count` bytes and returns the number written. Short writes are allowed, but writing zero bytes fails the operation.

```swift
func write(_ buffer: UnsafeRawBufferPointer) throws -> Int
```

**Parameters**

- `buffer` — The bytes to write. They are valid only during this call.

### Return Value

The number of bytes consumed, from `1` to `buffer.count`.


<a id="zarseekable"></a>
## ZARSeekable

A stream with a movable position.

```swift
protocol ZARSeekable : AnyObject
```

### Overview

Reading an archive requires random access, because ZAR keeps its table of contents at the end of the file. That is why the archive side of every streaming call must be both `ZARReadable` or `ZARWritable` *and* `ZARSeekable`.

### Instance Methods

#### `seek(offset:from:)`

Moves the position and returns the new absolute offset.

```swift
func seek(offset: Int64, from origin: SeekOrigin) throws -> UInt64
```

**Parameters**

- `offset` — The distance to move, relative to `origin`.
- `origin` — The point `offset` is measured from.

### Return Value

The new offset from the start of the stream.


<a id="zarstreaminput"></a>
## ZARStreamInput

A named input for `create(writingTo:inputs:encoding:encryption:)`.

```swift
struct ZARStreamInput
```

### Overview

Each input becomes one regular file in the archive. The reader is consumed until it reports end of stream.

### Initializers

#### `init(path:reader:)`

Creates an input.

```swift
init(path: String, reader: any ZARReadable)
```

**Parameters**

- `path` — The path of the file inside the archive, using `/` separators.
- `reader` — The source of the file’s content.

### Instance Properties

#### `path`

The UTF-8 archive path of the entry.

```swift
var path: String
```

#### `reader`

The source of the file’s content.

```swift
var reader: any ZARReadable
```


<a id="zarmemorystream"></a>
## ZARMemoryStream

An in-memory, growable byte stream that can be read, written, and seeked.

```swift
final class ZARMemoryStream
```

### Overview

`ZARMemoryStream` is the quickest way to try the streaming operations, and the natural choice when archives live in memory, for example when they come from or go to a network request or a database column.

```swift
let archive = ZARMemoryStream()
try ZARArchive.create(writingTo: archive, inputs: [
    ZARStreamInput(path: "hello.txt", reader: ZARMemoryStream(Array("hello".utf8))),
])
archive.position = 0
let output = ZARMemoryStream()
try ZARArchive.extractFile("hello.txt", from: archive, to: output)
print(String(decoding: output.bytes, as: UTF8.self))   // hello
```

After writing, the stream’s `position` is at the end. Reset it to `0` before you hand the stream to an operation that reads it.

Instances are not thread-safe.

### Creating a stream

#### `init(_:)`

Creates a stream positioned at the start of `bytes`.

```swift
init(_ bytes: [UInt8] = [])
```

**Parameters**

- `bytes` — The initial content. The default is an empty stream.

#### `init(_:)`

Creates a stream positioned at the start of `data`.

```swift
convenience init(_ data: Data)
```

**Parameters**

- `data` — The initial content.

### Inspecting the content

#### `bytes`

The stream content.

```swift
var bytes: [UInt8] { get }
```

#### `data`

The stream content as `Data`.

```swift
var data: Data { get }
```

#### `position`

The current read/write offset, at most `bytes.count`.

```swift
var position: Int { get set }
```

### Discussion

Assigning a value outside `0...bytes.count` clamps it to that range.

### Reading, writing and seeking

#### `read(into:)`

Reads up to `buffer.count` bytes from the current position.

```swift
func read(into buffer: UnsafeMutableRawBufferPointer) throws -> Int
```

### Return Value

The number of bytes read, or `0` at the end of the stream.

#### `write(_:)`

Writes `buffer` at the current position, overwriting existing bytes and extending the stream when it reaches the end.

```swift
func write(_ buffer: UnsafeRawBufferPointer) throws -> Int
```

### Return Value

The number of bytes written, which is always `buffer.count`.

#### `seek(offset:from:)`

Moves the position.

```swift
func seek(offset: Int64, from origin: SeekOrigin) throws -> UInt64
```

### Return Value

The new position.

### Discussion

Seeking past the end grows the stream and fills the gap with zeros.

**Throws:** `ZARError` if the target offset is negative or out of range.


<a id="zarfilestream"></a>
## ZARFileStream

A file opened for streaming archive operations, backed by `FileHandle`.

```swift
final class ZARFileStream
```

### Overview

Use `ZARFileStream` to read an archive from disk with `extractFile(_:from:to:passwords:at:)`, or as the output for a large file:

```swift
let output = try ZARFileStream(creatingAt: "restored.bin")
try archive.extractFile("data.bin", to: output)
try output.close()
```

The file is closed when the stream is deallocated or `close()` is called. Call `close()` yourself when you need to know that the final flush succeeded, because errors thrown while deallocating are discarded.

### Opening a file

#### `init(readingFrom:)`

Opens an existing file for reading.

```swift
init(readingFrom path: String) throws
```

**Parameters**

- `path` — The path of the file.

### Discussion

**Throws:** `ZARError` if the file cannot be opened.

#### `init(creatingAt:)`

Creates (or truncates) a file and opens it for reading and writing.

```swift
init(creatingAt path: String) throws
```

**Parameters**

- `path` — The path of the file.

### Discussion

**Throws:** `ZARError` if the file cannot be created.

#### `init(handle:)`

Wraps an open handle. The stream closes it when deallocated.

```swift
init(handle: FileHandle)
```

**Parameters**

- `handle` — A handle opened for the access that the stream will be used for.

### Closing the file

#### `close()`

Flushes and closes the file.

```swift
func close() throws
```

### Discussion

Calling `close()` more than once has no effect.

### Reading, writing and seeking

#### `handle`

The underlying file handle.

```swift
let handle: FileHandle
```

#### `read(into:)`

Reads up to `buffer.count` bytes from the current position.

```swift
func read(into buffer: UnsafeMutableRawBufferPointer) throws -> Int
```

### Return Value

The number of bytes read, or `0` at the end of the file.

#### `write(_:)`

Writes `buffer` at the current position.

```swift
func write(_ buffer: UnsafeRawBufferPointer) throws -> Int
```

### Return Value

The number of bytes written, which is always `buffer.count`.

#### `seek(offset:from:)`

Moves the file offset.

```swift
func seek(offset: Int64, from origin: SeekOrigin) throws -> UInt64
```

### Return Value

The new offset from the start of the file.

### Discussion

**Throws:** `ZARError` if the target offset is negative or out of range.


<a id="seekorigin"></a>
## SeekOrigin

The origin of a `seek(offset:from:)` request.

```swift
enum SeekOrigin
```

### Enumeration Cases

#### `SeekOrigin.current`

Offsets count from the current position and may be negative.

```swift
case current
```

#### `SeekOrigin.end`

Offsets count from the end of the stream and are usually negative.

```swift
case end
```

#### `SeekOrigin.start`

Offsets count from the beginning of the stream.

```swift
case start
```

### Initializers

#### `init(rawValue:)`

Inherited from `RawRepresentable.init(rawValue:)`.

```swift
init?(rawValue: Int32)
```


<a id="metadatavalue"></a>
## MetadataValue

An archive-level custom metadata value.

```swift
enum MetadataValue
```

### Overview

Custom metadata is a dictionary of your own key/value pairs stored in the archive, separate from file permissions and timestamps. Values are strings, signed 64-bit integers or finite doubles, and the type is expressible by literals so that you can write them inline:

```swift
try archive.updateCustomMetadata(set: ["project": "example", "revision": 3, "ratio": 0.5])
```

### Cases

#### `MetadataValue.string(_:)`

A string value.

```swift
case string(String)
```

#### `MetadataValue.integer(_:)`

A signed 64-bit integer value.

```swift
case integer(Int64)
```

#### `MetadataValue.double(_:)`

A finite floating-point number.

```swift
case double(Double)
```

### Reading a value

#### `stringValue`

The string, or `nil` if the value is not a string.

```swift
var stringValue: String? { get }
```

#### `integerValue`

The integer, or `nil` if the value is not an integer.

```swift
var integerValue: Int64? { get }
```

#### `doubleValue`

The number as a `Double`, or `nil` if the value is a string.

```swift
var doubleValue: Double? { get }
```

### Discussion

Integers are converted.

#### `description`

The value formatted as text.

```swift
var description: String { get }
```

### Initializers

#### `init(floatLiteral:)`

Creates a floating-point value from a float literal.

```swift
init(floatLiteral value: Double)
```

#### `init(integerLiteral:)`

Creates an integer value from an integer literal.

```swift
init(integerLiteral value: Int64)
```

#### `init(stringLiteral:)`

Creates a string value from a string literal.

```swift
init(stringLiteral value: String)
```


<a id="zarerror"></a>
## ZARError

An error reported by czarlib or by the CoreZAR wrapper.

```swift
struct ZARError
```

### Overview

Every failing operation in CoreZAR throws a `ZARError`, with one exception: when a stream that you supplied throws, the operation throws a `ZARStreamError` that carries your error.

Switch on `code` to decide how to react, and show `message` to people: for failures that originate in zarlib it is a complete sentence that names the file or commit involved.

```swift
do {
    try archive.extract(to: "restored")
} catch let error as ZARError where error.code == .operationFailed {
    print("Could not restore: \(error.message)")
} catch {
    throw error
}
```

### Understanding a failure

#### `code`

The category of the failure.

```swift
let code: Code
```

#### `message`

A human-readable description, normally the message produced by zarlib.

```swift
let message: String
```

#### `description`

The same text as `message`.

```swift
var description: String { get }
```

#### `ZARError.Code`

The category of a `ZARError`.

```swift
enum Code
```

### Overview

Positive values mirror the status codes of the C interface. Negative values are produced by CoreZAR itself.

### Creating an error

#### `init(code:message:)`

Creates an error.

```swift
init(code: Code, message: String)
```

**Parameters**

- `code` — The category of the failure.
- `message` — A human-readable description.


<a id="zarstreamerror"></a>
## ZARStreamError

Wraps an error thrown by a `ZARReadable`, `ZARWritable` or `ZARSeekable` stream together with the message reported by zarlib.

```swift
struct ZARStreamError
```

### Overview

When a stream callback throws, zarlib stops the operation and reports a generic I/O failure. CoreZAR keeps the original error so that you can find out what really went wrong:

```swift
do {
    try ZARArchive.extractFile("report.pdf", from: source, to: sink)
} catch let error as ZARStreamError {
    print("The stream failed: \(error.underlying)")
}
```

A failed streaming operation can leave partial output behind. You still own the streams, and are responsible for closing them.

### Instance Properties

#### `description`

The zarlib message followed by the underlying error.

```swift
var description: String { get }
```

#### `message`

The error message reported by zarlib after the callback failed.

```swift
let message: String
```

#### `underlying`

The error thrown by the Swift stream callback.

```swift
let underlying: any Error
```


<a id="zarlibrary"></a>
## ZARLibrary

Low-level access to the czarlib JSON operation dispatcher.

```swift
enum ZARLibrary
```

### Overview

Most code should use `ZARArchive`, which turns every operation into a typed method with Swift options and results. Reach for `ZARLibrary` only when you need a request field that has no typed counterpart yet: it accepts any request documented in the czarlib guide (`czarlib/README.md` in the repository), and gives you back the raw JSON response.

```swift
let json = try ZARLibrary.executeJSON("info_archive", request: #"{"archive":"backup.zar"}"#)
```

Calls are synchronous and safe to make from multiple threads. Like the typed API, they clear the serialized request from memory before returning.

### Type Methods

#### `executeJSON(_:request:)`

Runs a czarlib operation with a JSON object request and returns the JSON response.

```swift
static func executeJSON(_ operation: String, request requestJSON: String) throws -> String
```

**Parameters**

- `operation` — An operation name such as `"list_archive"`. The names are listed in the czarlib guide.
- `requestJSON` — A UTF-8 JSON object that holds the operation’s required and optional fields. It must not contain a NUL character.

### Return Value

The JSON response text.

### Discussion

**Throws:** `ZARError` if the request is malformed or the operation fails.
