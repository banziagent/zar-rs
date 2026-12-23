# `zarg` — ZAR Archive Manager

`zarg` is the native egui graphical companion to [`zarc`](../zarlib-cli/README.md).
It uses the same `zarlib` operations, so GUI-created archives use the same
format and validation as archives created by the CLI.
For archive history, backup guidance, and limitations, see the
[user guide](../doc/user-guide.md); package options are in
[installing ZAR](../doc/installing.md).

## Illustrated guide

The screenshots show the dark theme. Window appearance, file pickers, and
available options can differ by platform and archive state. Disabled actions
become available when their requirements are met. Most dialogs have **Cancel**
or **Close**; **Alt+C** activates that button when enabled.

### Main window

![Main zarg window showing a sample archive and its commit selector](../doc/media/zarg-main-window.png)

Open an archive, browse its entries, and select a revision with the commit
selector. The toolbar provides New, Add, Extract, Remove, and Info actions;
the filter narrows the visible entries. Use View to change layouts or sorting,
and the status bar to see aggregate sizes and commit counts. Double-click a
file to open a temporary extracted copy, or drag entries to another application.
File and folder drops open the Add dialog.
Use **Alt+N**, **Alt+O**, **Alt+A**, **Alt+E**, **Alt+I**, and **Alt+J** for New,
Open, Add, Extract, Info, and Join respectively, when those commands are available.
**Alt+F** opens Find when an archive can be searched.
**Ctrl+F** focuses the filter field.
Text fields support the platform's clipboard shortcuts; password fields allow
pasting but do not copy passwords to the clipboard.
**Ctrl+S** saves changes and **Ctrl+Shift+S** opens Save As.
In zarg's dialogs, **Alt+C** activates an enabled Close or Cancel button.
The main window requests focus at startup, and new dialogs request focus when
opened. The window manager may restrict activation.
With the file list focused, **Ctrl+A** selects visible entries, **Ctrl+I**
inverts the visible selection, **Delete** removes selected entries when
editing is allowed, and **Enter** opens the first selected entry in view order
if it is a file. If no selected entries are visible, Enter uses the first
selected path. Opening a file uses the same temporary-copy behavior as
double-clicking it.

The menus provide:

- **File:** New archive, Open archive, Add to archive, Save archive,
  Save as, Recent archives, and Quit. Recent archives retains up to 10 paths.
- **Edit:** Undo, Find, Select all, Invert selection, and Clear selection.
  Selection commands apply to the visible list.
- **View:** Normal, Compact, Details, and Structured layouts; sort by name,
  size, ratio, type, or available timestamps; and Refresh.
- **Tools:** Custom metadata, Change commits, Join commits, Diff commits,
  Remove commits, Unlock commits, Test archive, Benchmark, and Settings.
- **Help:** Online Help and About zarg.

The two commit selectors show an inclusive range. Select **Pattern** in the
first selector to filter commits by name instead; enter a glob and press Enter
or leave the field to apply it. Unnamed commits do not match. The toolbar
filter narrows the displayed entries; **Aa** toggles case sensitivity and
**`.*`** switches from wildcard to regular-expression matching. Filtering does not change the
archive or status-bar totals.

### New archive

Choose **New** to configure a new, empty archive session. Select **New**
(**Alt+N**), add files, then use **Save** or **Save as** to write it.
Options on these tabs also appear in Add to archive.

#### General: compression

![New archive General tab](../doc/media/zarg-new-general.png)

- **Compression level:** Zstandard `-7` (fastest) through `22` (smallest);
  higher levels generally use more CPU. The default is `3`.
- **Block size:** `1`, `2`, `4`, `8`, `16`, or `32 MB`. Larger blocks can
  improve compression but may require more memory and work when extracting.

#### Metadata: commit name and description

![New archive Metadata tab](../doc/media/zarg-new-metadata.png)

**Name** and **Description** are optional labels for the first commit, not
file metadata. Names contain at most 64 ASCII letters, digits, underscores, or
periods; descriptions contain at most eight lines of 128 characters each.
The remaining-character indicator and validation messages help correct input.

#### Advanced: input and metadata

![New archive Advanced tab](../doc/media/zarg-new-advanced.png)

- **Preserve platform-specific metadata:** store supported ownership, group,
  and permission information.
- **Save modification times**, **Save creation times**, **Save access times:**
  record the selected timestamps. Creation or access time must be available
  for each stored entry when selected. Access times may be affected by
  filesystem policy and reading the files. ZAR extraction restores recorded
  modification and access times when **Restore metadata** is selected.
  Creation times are restored for files and directories on Windows and Apple
  platforms when supported; otherwise it warns.
- **Include named pipes and device nodes:** store supported special entries;
  otherwise they are skipped with warnings.
- **Strict input validation:** reject symbolic links and unsupported input
  types, and fail on unreadable files instead of skipping them with warnings.
- **Show symbolic-link warnings:** report when a symbolic link is stored.
  Without strict validation, links are stored even when this warning is off.
- **Save current OS username:** record the user in the first commit; this
  option is available for New, not Add.

#### Encryption

![New archive Encryption tab](../doc/media/zarg-new-encryption.png)

Enable **Encrypt this archive / new commit** to configure:

- **Encryption algorithm:** AES-256-GCM or ChaCha20-Poly1305.
- **Encryption scope:** **Header and data** protects both; **Data only** leaves
  the header visible; **Header only** leaves file data unencrypted. Use both
  when both filenames/metadata and contents need protection. Commit names in
  the current format are public even when the header is encrypted.
- **Enter password** and **Re-enter password:** provide the same nonempty
  password. **Show password** reveals or masks the fields. Strength guidance
  recommends at least 12 characters with uppercase and lowercase letters, a
  digit, and a symbol; these are recommendations, not mandatory rules.

A default password saved in Settings preselects encryption; it can still be
turned off here.

#### Filters

![New archive Filters tab](../doc/media/zarg-new-filters.png)

**Include files**, **Exclude files**, **Include folders**, and **Exclude
folders** accept one fnmatch pattern per line. Patterns match archive-relative
paths with `/` separators. `*`, `?`, and bracket expressions such as `[ab]`
are supported; `*` can match across `/`. Folder matches include or exclude the
entire subtree. When include rules are present, unmatched files are omitted;
excludes override includes. For example, include `*.rs` and exclude
`target/**` to select Rust files outside that folder. Empty fields impose no
rule. Extraction has its own independent filters.

### Add to archive

Use **Add** or drop files into the main window. Adding stages changes as a new
commit while retaining the existing history; save the session to persist them.
Press **Alt+A** to activate Add when enabled.

#### Files

![Add to archive Files tab](../doc/media/zarg-add-files.png)

Use **Add folders/files** to choose inputs, **Remove items** to remove selected
inputs from the list, and **Clear list** to remove all inputs. These controls
do not delete the source files. At least one input is required. An archive
folder is shown when adding into a selected folder. Supported input archives
are imported as contents; see [Features](#features) for formats.

#### Compression and Metadata

![Add to archive Compression tab](../doc/media/zarg-add-compression.png)

**Compression level** and **Block size** have the same choices as
[New archive](#general-compression), but apply to the added data.

![Add to archive Metadata tab](../doc/media/zarg-add-metadata.png)

**Name** and **Description** label the new commit and follow the same limits
as [New archive metadata](#metadata-commit-name-and-description). When staged
additions are saved together as one commit, its name and description are the
latest nonempty values supplied for each field.

#### Advanced and Unlock

![Add to archive Advanced tab](../doc/media/zarg-add-advanced.png)

The metadata, timestamp, special-file, strict-validation, and symbolic-link
warning controls match [New archive Advanced](#advanced-input-and-metadata);
the username option is only in New.

![Add to archive Unlock tab](../doc/media/zarg-add-unlock.png)

**Unlock** appears when encrypted commits are present. Check **Unlock** beside
each existing commit to unlock and enter its password. Each checked commit
requires a password before Add is enabled. These fields unlock existing
commits; they do not set the password of the new commit.

#### Encryption and Filters

![Add to archive Encryption tab](../doc/media/zarg-add-encryption.png)

Enable **Encrypt this archive / new commit** and choose the algorithm, scope,
and matching new passwords as described under [New archive Encryption](#encryption).
This controls the new commit, not the existing ones.

![Add to archive Filters tab](../doc/media/zarg-add-filters.png)

The four file and folder include/exclude fields use the same
[filter rules](#filters) as New. The first Add after New uses the New dialog's
options; an opened archive starts with Settings defaults. Later Add dialogs
remember their options for that archive, even after cancellation, but do not
remember selected inputs or new-commit encryption passwords.

### Extract

Choose **Extract**, configure the tabs, and select **Extract** (**Alt+E**).
The destination and commit selection must be valid.

#### General

![Extract General tab](../doc/media/zarg-extract-general.png)

- **Destination** and **Browse:** choose where files are written. The last
  destination used to start extraction is remembered between sessions. Until
  then, the default is the archive's containing folder, or the current
  directory for an unsaved archive. Cancelling does not change it.
- **First commit** and **Last commit:** choose an inclusive range; the initial
  selection follows the main window. Alternatively select **Pattern** and
  enter a commit-name glob instead of a range. Unnamed commits do not match.
- **Case collision policy:** on case-insensitive filesystems, when archive paths differ only by case,
  **Error** stops, **First** keeps the first, **Latest** replaces it with the
  later entry, **Rename** gives the later entry a distinct path, and **Ask**
  prompts whether to replace it.
- **Existing file policy:** **Overwrite** replaces a destination file,
  **Skip** leaves it, **Error** stops, and **Ask** prompts.
- **Only extract selected items:** appears when entries were selected in the
  main window. The selection is captured when the dialog opens; selected
  folders include their contents and filters still apply.

The **Ask** policies display a
question with **Yes**, **No**, **Yes to all**, **No to all**, and **Cancel**
options. **Cancel** stops the extraction; files already extracted remain in
place.
All-or-none choices apply to subsequent conflicts of the same kind during that
extraction.

![Confirmation dialog with Yes, No, Yes to all, No to all, and Cancel options](../doc/media/zarg-confirmation.png)

#### Advanced

![Extract Advanced tab](../doc/media/zarg-extract-advanced.png)

- **Dry run:** plan extraction without writing files.
- **Restore metadata:** restore supported owner, group, permissions, and
  recorded ZAR timestamps, subject to platform support.
- **Restore symbolic links:** create stored links whose targets stay within
  the extraction root. Only enable this for archives you trust.
- **Restore device nodes:** create stored Unix character and block devices;
  privileges may be required. Only enable this for trusted archives.
- **Skip top-level folder:** remove the first component from each archive path
  so the contents are extracted directly into the destination.
- **Skip validation of unselected frames:** use the block index when available.
  Selected frames are still validated, but corruption in unselected frames may
  go undetected; archives without an index still scan all frames.

#### Encryption and Filter

![Extract Encryption tab](../doc/media/zarg-extract-encryption.png)

The **Encryption** tab appears for archives with encrypted commits. Check
**Unlock encrypted archive** to enter a masked password for extraction. If
unchecked, extraction uses the previously remembered per-commit passwords.

![Extract Filter tab](../doc/media/zarg-extract-filter.png)

The four file and folder include/exclude fields use the
[filter rules](#filters). They are independent of New/Add defaults and apply
even when extracting only selected items.

### Archive information

![Archive information dialog showing archive statistics and commits](../doc/media/zarg-information.png)

**Info** (**Alt+I**) shows a summary of archive path, commit and cross-commit
reference counts, stored and uncompressed size, and ratio. Expand
**Cross-commit references** to see the referencing commit, source commit, and
path. **Custom metadata** lists archive-level keys and values.

Expand a commit to see its ID, optional name and description, sizes, creation
time, optional username, ratio, header compression, encryption algorithm and
scope, and reference count. Details also include header change counts, file
groups, deduplication, special entries, and counts of saved metadata. Expand
**Blocks** for each block's ID, file count, compressed size, ratio, and groups.
Available details depend on the commit and whether it is unlocked. Use
**Unlock** beside an encrypted commit to enter its password; **Unlock all**
tries that password on encrypted commits. **Hide** hides unlocked contents.
Close returns to the main window.

### Custom metadata

![Custom metadata dialog for editing archive-level keys and values](../doc/media/zarg-metadata.png)

**Tools > Custom metadata** edits archive-level key/value pairs:

- Under **Existing entries**, edit a value or choose **Remove**; **Undo**
  reverses a pending removal.
- Under **New entries**, enter a key and value. **Add another entry** adds a
  row; **Remove** deletes that row.
- Keys are 1–64 ASCII letters, digits, underscores, or periods; `zar.` is
  reserved. Values have at most 1024 characters; numbers are stored as numbers.
- **Apply** requires valid changes and appends a metadata-only commit; **Cancel**
  discards the edits. These values are separate from file metadata.

### Change commits

**Tools > Change commits** has four actions. Choose an action and valid commit
selection, then **Apply**; **Cancel** abandons the dialog.

![Change commits Encrypt action](../doc/media/zarg-change-commits-encrypt.png)

- **Encrypt:** encrypt the selected inclusive **From commit**–**To commit**
  range. Supply an **Existing password** for encrypted commits in the range.
- **Decrypt:** decrypt the selected range using the **Current password**.

  ![Change commits Decrypt action](../doc/media/zarg-change-commits-decrypt.png)

- **Change encryption:** change the encryption of already-encrypted commits in
  the range, using the current password and the new encryption settings.

  ![Change commits Change encryption action](../doc/media/zarg-change-commits-change-encryption.png)

For Encrypt and Change encryption, choose **Encryption method** and
**Encryption scope**, enter and confirm the new password, and optionally
select **Show passwords**. The choices and security considerations are the
same as [New archive Encryption](#encryption). **Fail if a selected encrypted
commit lacks its password** requires the selected encrypted commits to be
unlocked rather than allowing applicable commits to be skipped. The form
requires a current password for Change encryption and for strict Decrypt.
**Write to** and **Browse** optionally select a separate output archive;
leaving it empty applies the change to the current session.

When a selected commit references data in an earlier, unchanged commit, its
referenced files are copied into the selected commit. Earlier copies remain
unchanged and may still be readable with their original credentials (or without
a password if they were unencrypted). Unlock referenced source commits first.

![Change commits Change Name / Description action](../doc/media/zarg-change-commits-change-name-description.png)

- **Change Name / Description:** select one **Commit** and edit its name or
  description. The current values are shown above the fields; an empty field
  removes that value. The same name and description limits apply as in New.
  Unlock a locked commit before editing. Apply is disabled until something
  valid changes.

### Join commits

![Join commits dialog showing a commit range and compression settings](../doc/media/zarg-join-commits.png)

**Tools > Join commits** compacts a contiguous range of at least two commits:

- **From commit** and **To commit:** choose an inclusive range.
- **Block size** and **Compression level:** choose the encoding for the
  resulting commit, using the same options as New.
- **Commit name** and **Description:** edit the resulting commit's labels.
  The name is initially taken from the first commit and descriptions are
  combined from the range; the usual name and description limits apply.
- **Write to** and **Browse:** optionally write a separate archive. Leave the
  path empty to apply the change to the current session.

**Join** retains the state at the end of the range but discards its intermediate
history. Keep a separate backup when those states matter.

### Diff commits

**Tools > Diff commits** compares an inclusive range of commits in the saved
archive. Select **Start commit** and **End commit**, then choose **Compare** to list added,
removed, and changed paths, with old/new sizes where applicable. The summary
reports each change count and the net size change across the comparison. Commit
names appear in the selectors even for encrypted commits created or rewritten
with the current format. Legacy encrypted names require unlocking until their
commits are rewritten; public names are not authenticated while locked.
Remembered passwords are used to read encrypted headers. Equal start and end commits compare that commit with its predecessor,
or with an empty snapshot when comparing the first commit. **Close** dismisses
the dialog when the comparison is idle.

### Remove commits

![Remove commits dialog showing a selected range and optional output path](../doc/media/zarg-remove-commits.png)

**Tools > Remove commits** removes the inclusive **First commit**–**Last
commit** range while leaving at least one commit. Use **Write to** and
**Browse** to create a separate archive, or leave the path empty to stage the
change in the current session. Select **Remove** to proceed. Later history
can change or become invalid when commits are removed. Encrypted headers that
cannot be read prevent complete validation; the GUI reports a warning.

### Undo

![Undo dialog showing the number of unsaved steps to undo](../doc/media/zarg-undo.png)

**Edit > Undo** reverses the requested **Steps to undo** of unsaved session
actions in order. Select **Undo** to apply or **Cancel** to leave them intact.
It does not remove previously saved history, and saving clears the session's
undo history.

### Find

**Edit > Find** searches regular files in a nonempty selected revision, including
unsaved changes. Enter an archive-relative filename glob (the default `*`
selects all files), search text, and optional numbers of context lines before
and after each match. **Regex** is enabled by default and supports lookaround
and backreferences; turn it off for literal text. **Aa** controls case-sensitive
matching. In literal mode, **Word** restricts matches to text not adjacent to
Unicode word characters. **Chain** limits each successful search to files
matched by the previous search, additionally applying the current filename
glob. Enabling Chain starts a new chain; an empty result keeps it empty until
Chain is toggled off and on. Failed or cancelled searches do not change it.
Results show paths and line numbers; matching text is bold, and line contents are limited to
250 displayed characters. Context lines appear in the same multiline result;
overlapping or adjacent context ranges are merged. Double-click a result to
extract and open its file with the default application. Press **Alt+F** to
search or **Enter** in the filename glob or search field to search. Searching
is disabled when the search field is empty. While
searching, **Cancel** or **Escape** stops the search and keeps results found so
far; otherwise **Close** closes the dialog. Cancelled results may be
incomplete, and files interrupted during the search may not have been fully
validated.
**Alt+C** activates the current button.
The status bar counts displayed results, including merged context groups.
Invalid UTF-8 bytes in results are displayed as replacement characters. Unlock
encrypted commits first when their passwords are needed for the search.
Matching is Unicode-aware; inline Unicode mode changes and matching individual
invalid UTF-8 bytes are not supported.

### Unsaved changes

![Unsaved changes dialog offering Save, Discard, and Cancel](../doc/media/zarg-unsaved.png)

When leaving an archive with unsaved changes, choose **Save** to keep them,
**Discard** to continue without them, or **Cancel** to stay in the archive.

### Open encrypted archive

![Password dialog with a separate field for each encrypted commit](../doc/media/zarg-passwords.png)

Enter passwords for the commits to unlock, or leave individual fields empty
to keep those commits locked. **Same password for all encrypted commits**
copies the first encrypted commit's password to the other encrypted rows.
Choose **Open** to continue or **Cancel** to keep the current archive. Errors
are shown in the dialog. A locked header can make the displayed archive view
incomplete; per-commit passwords are remembered in memory for the session,
not saved to disk.

### Unlock commits

![Unlock commits dialog with password fields for locked commits](../doc/media/zarg-unlock-commits.png)

Use **Tools > Unlock commits** to unlock additional commits after opening the
archive. Enter passwords for the commits you need; leave the other fields blank
to keep those commits locked. **Same password for all encrypted commits**
copies the first encrypted row's password. Choose **Unlock** to verify the
entered passwords or **Cancel** to return; errors appear in the dialog.

### Test archive

![Test archive dialog with recovery and unlock options](../doc/media/zarg-test.png)

**Tools > Test archive** checks archive framing and readable data:

- **Recover past damaged framing** scans for later valid commits after damage;
  it reports problems but does not repair or change the archive.
- **Unlock encrypted archive** reveals a masked password field to test
  encrypted content. Without the required password, encrypted portions can
  remain unverified.
- **Test** starts the check; **Cancel** closes the form. A running operation
  can be canceled from its progress display.

### Benchmark

![Benchmark dialog with block size, compression, and metadata options](../doc/media/zarg-benchmark.png)

**Tools > Benchmark** tests the current saved ZAR archive. It extracts to
temporary storage, then times creation and extraction of a new, unencrypted
archive; the original is unchanged.

- **Block size:** `64K`, `256K`, `1M`, `2M`, `4M`, `8M`, `16M`, or `32M`.
- **Compression level:** slider from `-7` to `22`.
- **Save owner and permissions**, **Save modification times**, **Save creation
  times**, and **Save access times:** include the chosen metadata in the
  benchmark archive.
- **Include symbolic links and special files:** include supported special
  entries in the benchmark input.
- **Start** begins the run; **Cancel** requests cancellation after the current
  step; **Close** is available while idle. Results show file count, original
  and archive sizes, ratio, creation and extraction times, and throughput.

Allow space for temporary files and repeat runs for comparisons. See the
[benchmark guide](../doc/benchmarks/0.21.0/README.md#benchmark-an-archive-in-zarg).

### Settings

Open **Tools > Settings** or press **Alt+S**. Changes apply as they are made;
**Close** dismisses the dialog. New/Add defaults can be overridden in their
operation dialogs; extraction filters are configured separately.

#### Appearance

![Settings Appearance tab](../doc/media/zarg-settings-appearance.png)

- **Theme color:** System, Light, Dark, or Catppuccin Latte, Frappé,
  Macchiato, or Mocha. System follows the operating system.
- **Icon theme:** Crystal or Flat.
- **Text and button size:** `1.0`, `1.25`, `1.5`, `1.75`, or `2.0`; also
  scales icons.

#### Compression

![Settings Compression tab](../doc/media/zarg-settings-compression.png)

**Default compression level** (`-7` through `22`) and **Default block size**
(`1` through `32 MB` in the listed increments) prefill New and Add. See
[compression](#general-compression) for the trade-off.

#### Performance

![Settings Performance tab](../doc/media/zarg-settings-performance.png)

- **CPU priority:** negative values lower worker priority relative to the
  inherited priority; the available range is platform dependent. On macOS,
  any negative value selects background scheduling.
- **Max CPU count:** ranges from minus to plus the available logical CPU count.
  Zero uses the available count, negative values reserve CPUs (at least one
  worker remains), and positive values request that many workers. Memory limits
  may reduce the actual count.
- **Environment** leaves the corresponding `ZARLIB_CPU_PRIORITY` or
  `ZARLIB_MAX_CPU_COUNT` setting in effect. Explicit choices override those
  variables without modifying the process environment. Changes affect new
  worker pools, not workers already running.

#### Advanced

![Settings Advanced tab](../doc/media/zarg-settings-advanced.png)

- **Validate selected blocks before extraction (slow):** revalidate every
  block needed by selected files before writing. It also applies when opening
  or dragging files.
- **Auto / Always / Never recheck block checksums during extraction:** Auto
  rechecks archives on network drives and older filesystems such as FAT or
  exFAT, and when the filesystem cannot be identified; Always rechecks on
  every filesystem; Never disables this second check. Without rechecking,
  changes after validation may not be detected. File checksums and encrypted
  data authentication still apply.
- **Preserve platform-specific metadata**, **Save modification times**,
  **Save creation times**, **Save access times**, **Include named pipes and
  device nodes**, and **Strict input validation** set New/Add defaults.
  **Save current OS username (new archives)** defaults the New-only setting.
  Their effects are described under [New archive Advanced](#advanced-input-and-metadata).

#### Encryption

![Settings Encryption tab](../doc/media/zarg-settings-encryption.png)

- **Default encryption method:** AES-256-GCM or ChaCha20-Poly1305 for new
  encryption.
- **Default password:** enter an optional password and select **Save to
  password safe** to store it in the operating system password safe.
  **Show password** reveals or masks the input. **Remove saved password**
  deletes the stored default. Success or failure is reported in the dialog.
  A saved default preselects encryption in New/Add, but the operation can
  override it. This stored default is separate from in-memory passwords used
  to unlock commits.

#### Filters

![Settings Filters tab](../doc/media/zarg-settings-filters.png)

**Include files**, **Exclude files**, **Include folders**, and **Exclude
folders** set the default [fnmatch filters](#filters) for New/Add. They do
not set the Extract dialog's independent filters.

### File selection, rename, and progress

The Add file selector has a location/address field, navigation controls, places
and bookmarks, a sortable file list, and a filename filter. Select files or
folders, using Ctrl or Shift for multiple selections; **Clear** clears the
filename filter, **Apply** adds the selected paths, and **Cancel** returns
without applying them. Press Enter in the address field to navigate there.
Archive-open, save, and destination pickers may instead use the operating
system's native dialogs.

To rename an archive entry, select it and press **F2**. Enter the new archive
path and choose **Rename** or press **Enter**; **Cancel**, **Escape**, or
**Alt+C** abandons the edit. Invalid archive paths are rejected. Renaming and
moving entries require the full latest view and can be undone before saving.

Long operations report progress and errors. A **Cancel** button requests
cancellation when available; cancellation does not necessarily remove files
already extracted. Standalone file-manager extraction and conversion use a
progress window; standalone extraction also offers **Escape** to cancel.

### Errors and about

![Operation error dialog showing an invalid archive error](../doc/media/zarg-error.png)

Errors describe the operation that failed. Review the message and preserve
the original archive before attempting recovery or another mutation.

![About zarg panel showing version and license information](../doc/media/zarg-about.png)

**Help > About zarg** displays the application version, project link, licenses,
and icon attribution.

## Run

From the workspace root:

```sh
cargo run --release -p zarlib-gui
```

For a release build using mimalloc, run `cargo build --release -p zarlib-gui --features mimalloc`.

The installer file-manager actions use the same startup interface as
`zarg --context ACTION -- PATH...`, where `ACTION` is `create`, `add`,
`create-named`, `open`, `extract-here`, `extract-to`, `extract-to-folder`, or
`test`. The `extract-to-folder` action extracts `foo.zar` into a sibling
directory named `foo` (the archive filename without `.zar`). The normal
no-argument launch opens the main window with a new, empty, unsaved archive
using the configured defaults. Opening a `.zar` file directly opens that
archive in the manager instead.
`zarg --context compress-to-zar -- PATH...` starts a new unsaved archive and
opens Add to archive with the specified paths selected; save the archive after
adding the files. This action is not currently registered by the installer.
Save and Save as are unavailable while the latest archive state is empty, and
switching away from an empty archive does not prompt about unsaved changes.

The application is a desktop program built with eframe/egui. It uses a Qt6
Fusion appearance and follows the desktop's light or dark mode: Windows and
macOS report the theme through winit, while on Linux it is read from the XDG
settings portal (falling back to `gsettings`, KDE `kdeglobals`, GTK settings,
and `GTK_THEME`) and re-checked every few seconds, so switching the system
theme updates the running app. If no theme can be determined, light is used. On
Linux, native
file selection uses the XDG desktop portal. The PNG app icon and selected
Crystal and Flat icons for buttons and archive entry types are embedded in
the window binary. Select an icon theme in Settings; Crystal is the default.
Icon generation and license information is in
[`assets/crystal/README.md`](./assets/crystal/README.md). Wayland requires a
matching desktop entry to show the app icon in the dock or app switcher;
`data/zarg.desktop` provides the entry. After installing the `zarg` executable,
install the launcher and icon with:

```sh
install -Dm644 zarlib-gui/data/zarg.desktop ~/.local/share/applications/zarg.desktop
install -Dm644 zarlib-gui/assets/zarg-icon.png ~/.local/share/icons/hicolor/256x256/apps/zarg.png
install -Dm644 zarlib-gui/data/zarg-error.desktop ~/.local/share/applications/zarg-error.desktop
install -Dm644 zarlib-gui/assets/zarg-error.png ~/.local/share/icons/hicolor/64x64/apps/zarg-error.png
```

The error dialog uses the `zarg-error` desktop identity so Wayland compositors
such as KDE Plasma can resolve its window and taskbar icon from the matching
desktop entry.

## Features

- Open and browse archives in a virtualized list with MIME-style icons,
  compressed/uncompressed sizes, ratio, and saved owner/permission metadata
  when available.
- Show the open archive's filename in the main window title.
- Select the first and last commits beside the entry count to browse their
  inclusive range; by default the full history through the latest commit is
  shown. Extraction, opening, and dragging use the displayed range, including
  files referencing earlier commits. Removing or moving entries requires the
  full latest view; archive changes return to that view. Choose **Pattern**
  instead of a first commit to match commit names with a glob; press Enter or
  leave the field to apply it. Unnamed commits are ignored. Find is unavailable
  for restricted ranges or name patterns.
- The idle status bar shows the selected revision's entry count, estimated
  compressed and uncompressed file sizes, and aggregate compression ratio,
  alongside the total number of commits in the archive. Unavailable estimates
  are shown as a dash; filters do not change these totals.
- Switch the archive contents between Normal icon tiles, Compact multi-column
  rows, Details with size, ratio, owner, permissions, and type columns, and a
  Structured expandable directory tree. Structured view shows file sizes and
  folder item counts. In Details and Structured views, Modified, Created,
  Accessed, Owner, and Permissions columns appear only when the displayed
  archive revision contains that metadata. In Details view, time columns follow
  the Type column.
  Compressed sizes are estimates based on the average compression ratio of
  their blocks; packed files use their shared block's ratio. Encrypted block
  ratios are unavailable unless the commit can be unlocked.
- Create and Add can optionally store modification, creation, and access times.
- Export the selected archive revision to ZIP, 7-Zip, RAR5, or TAR. Select the
  compression method independently of the container; 7-Zip exposes the filters
  supported by sevenz-turbo. ZIP offers Deflate, Deflate64, BZip2, Zstandard,
  XZ, and PPMd (Deflate64 files are limited to 64 MiB), with ZIP LZMA available
  for import only. RAR offers native RAR compression and Copy. TAR offers
  uncompressed, Gzip, BZip2, XZ, LZMA, and Zstandard outputs. Password protection
  is available for ZIP, 7-Zip, and RAR (not for Deflate64); RAR encrypts data and
  headers. RAR rejects Windows reparse points and does not preserve device numbers.
  Case collision and existing-file policies are selectable, and the destination
  warning reflects whether export will overwrite, skip, fail, or ask.
- Sort archive contents by name, modification, creation, or access time,
  compressed size, uncompressed size, ratio, or type. Time-based sort options
  appear only when the displayed archive revision contains that timestamp.
  When a saved time sort is unavailable, the list temporarily sorts by name.
  By default, times and sizes sort newest/largest first, ratio sorts lowest
  (best compression) first, and entries without the value come last. Reversing
  a sort reverses that order.
- In Details and Structured views, click a column header to sort by it (click
  again to reverse; a small arrow shows the active order) and drag the column
  borders to resize columns. Column widths and the main window's normal size
  and position are saved on exit. The position is ignored if the monitor count
  changed or cannot be determined; some window systems do not permit apps to
  restore window positions.
- Double-click a file to extract it to a temporary folder and open it with the
  operating system's default program.
- Press F2 to rename a selected entry, or drag selected entries onto a folder
  to move them within the archive. Drop onto an empty part of the list to move
  them to the archive root. These changes can be undone before saving.
- On Windows, macOS, X11, and Wayland, drag selected archive entries from the file
  list to another application. Selected folders include their contents.
  Entries are extracted to temporary storage before dragging so applications
  such as Dolphin can inspect the files during the drag. On Linux, the status
  bar shows extraction progress; keep the mouse button pressed until the drag
  begins. On Windows and macOS, the window is unresponsive during extraction.
  Temporary files remain until zarg exits and may include decrypted data.
  On Windows, symbolic links and special files are omitted from dragged
  selections. On macOS and Linux, selections containing them cannot be dragged.
- Add, edit and remove custom archive metadata (key/value pairs) from the
  Custom metadata dialog. Values are archive-level and distinct from file
  permissions and timestamps. Saving a metadata change appends a commit with
  no file changes; later values override earlier ones, and removing a key hides
  its earlier value.
- Keep the 10 most recently opened archives available from File → Recent
  archives.
- Show `.zar` files with the dedicated bundled ZAR archive icon.
- Virtualize large archive listings so only visible rows are rendered.
- Create or append archives from selected files and folders with a dedicated
  options panel for ZAR's Zstandard compression level, block size,
  metadata/special-file handling, strict input checks, filters and overwrite
  behavior. Create and Add support AES-256-GCM or ChaCha20-Poly1305 encryption
  with header/data scope selection; Add can also unlock existing commits. A
  saved default password preselects encryption in these dialogs, which can still
  be unchecked.
- Drop files and folders onto the main window to populate the Add to archive
  dialog. Review the options and select Add to include them in the current
  archive. Imported read-only archives cannot be modified. File drops are
  supported on Windows, macOS, X11, and Wayland.
- Include a `.zip`, `.7z`, `.rar`, `.iso`, `.tar`, `.tar.gz`, `.tgz`, or
  standalone `.gz` file among Create or Add inputs to import its contents.
- Open those formats directly for read-only browsing and extraction; zarg
  creates a temporary ZAR snapshot and leaves the source archive unchanged.
- The Extract here and Extract to context actions extract foreign archives
  without creating a ZAR snapshot. Files are staged temporarily and copied in
  parallel; independent ZIP entries can also be decompressed in parallel.
- Remove selected archive entries or paths.
- Join a contiguous range of commits, or remove an inclusive range through
  Tools → Remove commits. At least one commit must remain; removing commits
  can change the resulting history. When retained encrypted headers prevent
  validation, zarg reports a warning.
- Compare an inclusive range with **Tools → Diff commits**. The dialog lists
  added, removed, and changed paths and reports their net size change; comparing
  a commit to itself shows its changes relative to its predecessor (or an empty
  snapshot for the first commit).
- Edit → Undo reverses unsaved session changes in action order, without
  removing saved commit history. Saving clears the undo history.
- Encrypt, decrypt, or change encryption for commits through a unified dialog
  (Tools → Change commits). Choose an inclusive commit range and optionally
  write the result to a different archive without changing the open archive.
  Join and Remove commits also support a separate output archive. Leave "Write to" empty
  for an in-place staged change; an output path must differ from the open
  archive. Encryption offers AES-256-GCM or
  ChaCha20-Poly1305, with header/data scope selection.
- Test archives, optionally recovering past damaged framing.
- View detailed commit information, including sizes, compression, metadata,
  changes, and block statistics.
- List the latest archive state or select a commit and unlock encrypted
  headers with a password.
- Opening an archive with encrypted commits prompts for each commit's password.
  Leave a password blank to keep that commit locked, or copy the first
  password to all encrypted commits. Cancel leaves the current archive open.
  Successfully unlocked commit passwords are remembered in memory for the
  application session and reused in the Info and Add dialogs. Reopening the
  archive prefills its password fields; passwords are not saved to disk.
- Extract with collision and existing-file policies, optional metadata,
  symlink/device restoration, dry run, and commit selection. The Extract
  dialog has General, Advanced, and Filter tabs, plus an Encryption tab when
  the archive contains encrypted commits. Its default destination is the last
  one used for extraction, or the archive's containing folder (the current
  directory for an unsaved archive) if none has been saved.
  When entries are selected in the main window, General offers an option to
  extract only those entries. Selected folders include their contents; Filter
  tab rules still apply. The selection is captured when the dialog opens.
  Advanced can skip validation of unselected frames when a block index is
  available. Selected frames remain validated, but corruption in unselected
  frames may go undetected; archives without an index still scan all frames.
  After opening an archive or selecting a commit, zarg validates it in the
  background for repeated extraction without copying it. Zarg attempts to
  lock the open archive; on Unix this lock is advisory. It also checks the
  archive's size and modification time before reusing validation. If the
  archive changes or preparation fails, extraction reads it normally.
  Settings > Advanced offers **Validate selected blocks before extraction (slow)**
  to revalidate every block needed by the selected files before writing them.
  This also applies when opening or dragging files and can be slower.
  **Auto recheck block checksums during extraction** is the default: it
  rechecks when the archive being read is on a network or older filesystem
  such as FAT or exFAT. If the filesystem cannot be identified, it rechecks
  as a precaution. Select **Always recheck block checksums during extraction**
  to recheck on every filesystem, or **Never recheck block checksums during
  extraction** to disable the recheck. Without rechecking, changes after
  validation may not be detected. File checksums and encrypted-data
  authentication still apply. Existing enabled settings migrate to Always;
  previously disabled settings migrate to Never.
  Staged edits currently use a temporary combined archive for extraction.
- Configure block size, compression, strict input handling, special files,
  overwrite, and the CLI's fnmatch include/exclude filters and filter lists.
- Set defaults for metadata, dates, special files, strict input validation,
  username recording, and include/exclude patterns in Settings. These defaults
  prefill New archive, whose options are grouped into General, Advanced,
  Encryption, and Filters tabs. The first Add dialog for a new archive uses
  the New archive dialog's settings; for an opened archive it uses Settings defaults. Later
  Add dialogs remember their settings until another archive is created or opened
  or the application exits, including when the dialog is canceled. Selected
  input files and new-commit encryption passwords are not remembered.
- Settings are grouped into Appearance, Compression, Performance, Advanced,
  Encryption, and Filters tabs.
- New archive prompts to save unsaved changes only when the latest state is
  nonempty and the current archive's first commit contains entries.
  Add to archive groups its file list, compression, advanced, unlock,
  encryption, and filter options into separate tabs.
  The Unlock tab appears only for archives with encrypted commits and lets
  you select each commit and enter its password separately.
  Username recording applies only to new archives. Extraction filters remain
  independent.
- Use installed file-manager actions to create archives from selected items,
  open `.zar` files, extract, and test archives. “Add to Archive...” opens the
  create form and asks for a destination for a new archive. “Create Archive...”
  pre-fills the destination using the first selected item’s name with a `.zar`
  extension. On Windows, the installed Create action opens one window for the
  complete selection; the installed Linux and macOS actions do the same.
  “Extract to archive folder” extracts into a sibling directory
  named after the archive, without its `.zar` extension.
- Run long operations in a worker thread, with progress, warnings, results, and
  confirmation dialogs reported in the application.

Operations are provided by `zarlib`; encryption, file type and filesystem
safety behavior follows the library. In particular, archive append and
compaction retain the same encrypted-header limitations as `zarc`.

To measure compression and extraction of a saved archive with different
settings, see
[Benchmark an archive in zarg](../doc/benchmarks/0.21.0/README.md#benchmark-an-archive-in-zarg).
