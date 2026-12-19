package gozarlib

import (
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
)

func TestProgressCallbacks(t *testing.T) {
	dir := t.TempDir()
	source, archive := filepath.Join(dir, "input"), filepath.Join(dir, "archive.zar")
	destination := filepath.Join(dir, "out")
	writeFixture(t, source, []byte("new"))
	call(t, "create_archive", map[string]any{"archive": archive, "paths": []string{source}})
	writeFixture(t, filepath.Join(destination, "input"), []byte("old"))
	request := map[string]any{"archive": archive, "destination": destination, "existing": "ask"}
	var events, prompts atomic.Int32
	callbacks := ArchiveCallbacks{
		OnProgress: func(_ ProgressEvent, _ string, _ uint64) error {
			events.Add(1)
			return nil
		},
		ConfirmOverwrite: func(_ string) (OverwriteDecision, error) {
			prompts.Add(1)
			return OverwriteNo, nil
		},
	}
	if _, err := ExecuteWithCallbacks("extract_archive", request, callbacks); err != nil {
		t.Fatal(err)
	}
	if events.Load() == 0 || prompts.Load() != 1 {
		t.Fatalf("events=%d prompts=%d", events.Load(), prompts.Load())
	}
	data, err := os.ReadFile(filepath.Join(destination, "input"))
	if err != nil || string(data) != "old" {
		t.Fatalf("skipped output %q: %v", data, err)
	}
	callbacks.ConfirmOverwrite = func(string) (OverwriteDecision, error) { return OverwriteYes, nil }
	if _, err := ExecuteWithCallbacks("extract_archive", request, callbacks); err != nil {
		t.Fatal(err)
	}
	data, err = os.ReadFile(filepath.Join(destination, "input"))
	if err != nil || string(data) != "new" {
		t.Fatalf("replaced output %q: %v", data, err)
	}
	check := map[string]any{"archive": archive}
	_, err = ExecuteWithCallbacks("check_archive", check, ArchiveCallbacks{
		IsCancelled: func() (bool, error) { return true, nil },
	})
	if err == nil || !strings.Contains(err.Error(), "cancel") {
		t.Fatalf("expected cancellation, got %v", err)
	}
	marker := errors.New("callback error")
	_, err = ExecuteWithCallbacks("check_archive", check, ArchiveCallbacks{
		OnProgress: func(ProgressEvent, string, uint64) error { return marker },
	})
	if !errors.Is(err, marker) {
		t.Fatalf("expected callback error, got %v", err)
	}
	_, err = ExecuteWithCallbacks("check_archive", check, ArchiveCallbacks{
		OnProgress: func(ProgressEvent, string, uint64) error { panic("callback panic") },
	})
	if err == nil || !strings.Contains(err.Error(), "callback panic") {
		t.Fatalf("expected callback panic error, got %v", err)
	}
}

func call(t *testing.T, operation string, request any) string {
	t.Helper()
	response, err := execute(operation, request)
	if err != nil {
		t.Fatalf("%s failed: %v", operation, err)
	}
	return string(response)
}

func requireContains(t *testing.T, value, fragment string) {
	t.Helper()
	if !strings.Contains(value, fragment) {
		t.Fatalf("expected %q to contain %q", value, fragment)
	}
}

func requireNotContains(t *testing.T, value, fragment string) {
	t.Helper()
	if strings.Contains(value, fragment) {
		t.Fatalf("expected %q not to contain %q", value, fragment)
	}
}

func expectError(t *testing.T, operation string, request any, fragment string) {
	t.Helper()
	_, err := execute(operation, request)
	if err == nil {
		t.Fatalf("%s unexpectedly succeeded", operation)
	}
	requireContains(t, err.Error(), fragment)
}

func writeFixture(t *testing.T, name string, contents []byte) {
	t.Helper()
	if err := os.MkdirAll(filepath.Dir(name), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(name, contents, 0o600); err != nil {
		t.Fatal(err)
	}
}

func createFixture(t *testing.T) {
	t.Helper()
	writeFixture(t, "input/alpha.txt", []byte("alpha contents"))
	binary := make([]byte, 128)
	for index := range binary {
		binary[index] = byte(index)
	}
	writeFixture(t, "input/nested/beta.bin", binary)
	writeFixture(t, "input/empty.txt", nil)
}

func assertMemoryFile(t *testing.T, response, path string, contents []byte) {
	t.Helper()
	var files map[string][]byte
	if err := json.Unmarshal([]byte(response), &files); err != nil {
		t.Fatalf("decode in-memory result: %v", err)
	}
	got, ok := files[path]
	if !ok {
		t.Fatalf("memory extraction omitted %q: %s", path, response)
	}
	if string(got) != string(contents) {
		t.Fatalf("memory extraction for %q = %v, want %v", path, got, contents)
	}
}

func TestOverlayWorkflow(t *testing.T) {
	dir := t.TempDir()
	first, second := filepath.Join(dir, "first"), filepath.Join(dir, "second")
	base, overlay, combined := filepath.Join(dir, "base.zar"), filepath.Join(dir, "overlay.zar"), filepath.Join(dir, "combined.zar")
	writeFixture(t, first, []byte("first"))
	writeFixture(t, second, []byte("second"))
	call(t, "create_archive", map[string]any{"archive": base, "paths": []string{first}})
	must := func(_ json.RawMessage, err error) {
		t.Helper()
		if err != nil {
			t.Fatal(err)
		}
	}
	must(CreateOverlayArchive(map[string]any{"base": base, "overlay": overlay}))
	must(AddOverlay(map[string]any{"base": base, "overlay": overlay, "paths": []string{second}}))
	must(RemoveOverlayEntries(map[string]any{"base": base, "overlay": overlay, "paths": []string{"first"}}))
	must(UpdateOverlayCustomMetadata(map[string]any{"base": base, "overlay": overlay, "set": map[string]string{"project": "test"}}))
	metadata, err := ReadCustomMetadataWithOverlay(map[string]any{"base": base, "overlay": overlay})
	if err != nil {
		t.Fatal(err)
	}
	requireContains(t, string(metadata), `"project":"test"`)
	list, err := ListArchiveWithOverlay(map[string]any{"base": base, "overlay": overlay})
	if err != nil {
		t.Fatal(err)
	}
	requireContains(t, string(list), `"path":"second"`)
	requireNotContains(t, string(list), `"path":"first"`)
	must(CombineArchives(map[string]any{"base": base, "overlay": overlay, "destination": combined}))
	requireContains(t, call(t, "list_archive", map[string]any{"archive": combined}), `"path":"second"`)
}

func TestDetailedInspection(t *testing.T) {
	dir := t.TempDir()
	input, archive := filepath.Join(dir, "first"), filepath.Join(dir, "source.zar")
	writeFixture(t, input, []byte("first"))
	call(t, "create_archive", map[string]any{"archive": archive, "paths": []string{input}, "save_modification_time": true})
	listing, err := ListArchive(map[string]any{"archive": archive, "details": true})
	if err != nil {
		t.Fatal(err)
	}
	requireContains(t, string(listing), `"modified_unix_millis":`)
	requireContains(t, string(listing), `"compression_ratio":`)
	info, err := InfoArchive(map[string]any{"archive": archive, "include_blocks": true})
	if err != nil {
		t.Fatal(err)
	}
	requireContains(t, string(info), `"blocks":[{`)
	requireContains(t, string(info), `"files_added_or_updated":1`)
}

func TestChangeEncryptionForCommits(t *testing.T) {
	dir := t.TempDir()
	input, archive := filepath.Join(dir, "first"), filepath.Join(dir, "source.zar")
	writeFixture(t, input, []byte("first"))
	call(t, "create_archive", map[string]any{"archive": archive, "paths": []string{input}, "password": "old"})
	_, err := ChangeEncryptionForCommits(map[string]any{
		"archive": archive, "from_id": "00000001", "to_id": "00000001",
		"password": "old", "new_password": "new", "strict": true,
	})
	if err != nil {
		t.Fatal(err)
	}
	assertMemoryFile(t, call(t, "extract_archive_to_memory", map[string]any{"archive": archive, "password": "new"}), "first", []byte("first"))
}

func TestDiffArchive(t *testing.T) {
	dir := t.TempDir()
	input := filepath.Join(dir, "input.txt")
	archive := filepath.Join(dir, "history.zar")
	writeFixture(t, input, []byte("old"))
	request := map[string]any{"archive": archive, "paths": []string{input}}
	call(t, "create_archive", request)
	writeFixture(t, input, []byte("newer"))
	call(t, "add_archive", request)
	result, err := DiffArchive(map[string]any{"archive": archive, "start": "00000001", "end": "00000002"})
	if err != nil {
		t.Fatal(err)
	}
	var decoded map[string]map[string]map[string]*int
	if err := json.Unmarshal(result, &decoded); err != nil {
		t.Fatal(err)
	}
	sizes := decoded["changed"]["input.txt"]
	if len(decoded["added"]) != 0 || len(decoded["removed"]) != 0 || sizes["old_size"] == nil || *sizes["old_size"] != 3 || sizes["new_size"] == nil || *sizes["new_size"] != 5 {
		t.Fatalf("unexpected diff: %s", result)
	}
}

func TestRemoveArchiveCommits(t *testing.T) {
	dir := t.TempDir()
	first := filepath.Join(dir, "first.txt")
	second := filepath.Join(dir, "second.txt")
	archive := filepath.Join(dir, "source.zar")
	output := filepath.Join(dir, "result.zar")
	writeFixture(t, first, []byte("first"))
	writeFixture(t, second, []byte("second"))
	call(t, "create_archive", map[string]any{"archive": archive, "paths": []string{first}})
	call(t, "add_archive", map[string]any{"archive": archive, "paths": []string{second}})
	validated, err := RemoveArchiveCommits(archive, []string{"00000002"}, RemoveCommitsOptions{Output: &output})
	if err != nil || !validated {
		t.Fatalf("remove commits: validated=%v, error=%v", validated, err)
	}
	requireContains(t, call(t, "check_archive", map[string]any{"archive": archive}), `"commits":2`)
	requireContains(t, call(t, "check_archive", map[string]any{"archive": output}), `"commits":1`)
	if _, err := RemoveArchiveCommits(archive, []string{"bad"}, RemoveCommitsOptions{}); err == nil {
		t.Fatal("expected invalid commit to fail")
	}
}

func TestRemoveArchiveCommitsBinaryPasswords(t *testing.T) {
	dir := t.TempDir()
	first, second := filepath.Join(dir, "first"), filepath.Join(dir, "second")
	archive, output := filepath.Join(dir, "source.zar"), filepath.Join(dir, "result.zar")
	writeFixture(t, first, []byte("first"))
	writeFixture(t, second, []byte("second"))
	password := PasswordBytes{255, 0, 128}
	call(t, "create_archive", map[string]any{"archive": archive, "paths": []string{first}, "password": password})
	call(t, "add_archive", map[string]any{"archive": archive, "paths": []string{second}, "password": password})
	validated, err := RemoveArchiveCommits(archive, []string{"00000002"}, RemoveCommitsOptions{
		Output: &output, PasswordsBytes: map[string]PasswordBytes{"00000001": password},
	})
	if err != nil || !validated {
		t.Fatalf("remove commits: validated=%v, error=%v", validated, err)
	}
	requireContains(t, call(t, "extract_archive_to_memory", map[string]any{"archive": output, "password": password}), `"first"`)
	text := "text"
	if _, err := RemoveArchiveCommits(archive, []string{"00000002"}, RemoveCommitsOptions{Password: &text, PasswordBytes: password}); err == nil {
		t.Fatal("expected conflicting passwords to fail")
	}
}

func TestRenameArchiveEntries(t *testing.T) {
	dir := t.TempDir()
	first := filepath.Join(dir, "first")
	second := filepath.Join(dir, "second")
	archive := filepath.Join(dir, "source.zar")
	writeFixture(t, first, []byte("first"))
	writeFixture(t, second, []byte("second"))
	call(t, "create_archive", map[string]any{"archive": archive, "paths": []string{first, second}})
	before, err := os.ReadFile(archive)
	if err != nil {
		t.Fatal(err)
	}
	for _, renames := range [][]ArchiveRename{
		nil, {{From: "../first", To: "new"}}, {{From: "missing", To: "new"}},
		{{From: "first", To: "second"}}, {{From: "first\x00", To: "new"}},
	} {
		if err := RenameArchiveEntries(archive, renames, RenameOptions{}); err == nil {
			t.Fatalf("expected invalid renames %v to fail", renames)
		}
		after, err := os.ReadFile(archive)
		if err != nil || string(after) != string(before) {
			t.Fatalf("failed rename changed archive: %v", err)
		}
	}
	if err := RenameArchiveEntries(archive, []ArchiveRename{
		{From: "first", To: "new-first"}, {From: "second", To: "new-second"},
	}, RenameOptions{}); err != nil {
		t.Fatal(err)
	}
	current := call(t, "extract_archive_to_memory", map[string]any{"archive": archive})
	assertMemoryFile(t, current, "new-first", []byte("first"))
	assertMemoryFile(t, current, "new-second", []byte("second"))
	previous := call(t, "extract_archive_to_memory", map[string]any{"archive": archive, "to": "00000001"})
	assertMemoryFile(t, previous, "first", []byte("first"))
}

func TestRenameArchiveEntriesBinaryPasswords(t *testing.T) {
	dir := t.TempDir()
	input := filepath.Join(dir, "input")
	archive := filepath.Join(dir, "source.zar")
	writeFixture(t, input, []byte("data"))
	call(t, "create_archive", map[string]any{"archive": archive, "paths": []string{input}})
	password := []byte{0, 255, 42}
	if err := RenameArchiveEntries(archive, []ArchiveRename{{From: "input", To: "moved"}},
		RenameOptions{Password: password, AEAD: "chacha20-poly1305"}); err != nil {
		t.Fatal(err)
	}
	before, err := os.ReadFile(archive)
	if err != nil {
		t.Fatal(err)
	}
	if err := RenameArchiveEntries(archive, []ArchiveRename{{From: "moved", To: "again"}},
		RenameOptions{Password: []byte("wrong")}); err == nil {
		t.Fatal("expected wrong password to fail")
	}
	after, err := os.ReadFile(archive)
	if err != nil || string(after) != string(before) {
		t.Fatalf("failed rename changed archive: %v", err)
	}
	if err := RenameArchiveEntries(archive, []ArchiveRename{{From: "moved", To: "again"}},
		RenameOptions{Password: []byte{}, Passwords: map[string][]byte{"00000002": password}}); err != nil {
		t.Fatal(err)
	}
	if err := RenameArchiveEntries(archive, []ArchiveRename{{From: "again", To: "final"}},
		RenameOptions{Passwords: map[string][]byte{"00000002": password, "00000003": {}}}); err != nil {
		t.Fatal(err)
	}
	var commits []struct {
		HeaderEncrypted bool `json:"header_encrypted"`
	}
	if err := json.Unmarshal([]byte(call(t, "info_archive", map[string]any{"archive": archive})), &commits); err != nil {
		t.Fatal(err)
	}
	if len(commits) != 4 || !commits[1].HeaderEncrypted || !commits[2].HeaderEncrypted || commits[3].HeaderEncrypted {
		t.Fatalf("unexpected encrypted commit headers: %+v", commits)
	}
	if string(password) != string([]byte{0, 255, 42}) {
		t.Fatal("caller-owned password was modified")
	}
}

func TestUpdateCommitDetails(t *testing.T) {
	dir := t.TempDir()
	input := filepath.Join(dir, "input.txt")
	archive := filepath.Join(dir, "history.zar")
	writeFixture(t, input, []byte("data"))
	call(t, "create_archive", map[string]any{"archive": archive, "paths": []string{input}, "commit_name": "first"})
	_, err := UpdateCommitDetails(map[string]any{"archive": archive, "commit": "00000001", "name": "new", "description": "note"})
	if err != nil {
		t.Fatal(err)
	}
	var result []struct {
		Name        string `json:"name"`
		Description string `json:"description"`
	}
	response, err := InfoArchive(map[string]any{"archive": archive})
	if err != nil {
		t.Fatal(err)
	}
	if err := json.Unmarshal(response, &result); err != nil || len(result) != 1 || result[0].Name != "new" || result[0].Description != "note" {
		t.Fatalf("unexpected commit details: %s (%v)", response, err)
	}
}

func TestFullArchiveOperations(t *testing.T) {
	temp := t.TempDir()
	oldWorkingDirectory, err := os.Getwd()
	if err != nil {
		t.Fatal(err)
	}
	if err = os.Chdir(temp); err != nil {
		t.Fatal(err)
	}
	defer func() {
		if chdirErr := os.Chdir(oldWorkingDirectory); chdirErr != nil {
			t.Errorf("restore working directory: %v", chdirErr)
		}
	}()

	createFixture(t)
	if got := call(t, "create_archive", map[string]any{
		"archive": "sample.zar", "paths": []string{"input"}, "block_size": 65536,
	}); !strings.Contains(got, `"block_size":65536`) {
		t.Fatalf("create response omitted block size: %s", got)
	}

	listing := call(t, "list_archive", map[string]any{"archive": "sample.zar"})
	for _, path := range []string{
		`"path":"input/alpha.txt"`, `"path":"input/nested"`,
		`"path":"input/empty.txt"`,
	} {
		requireContains(t, listing, path)
	}
	requireContains(t, listing, `"size":14`)
	matches, err := GrepArchive(map[string]any{
		"archive": "sample.zar", "file_filter": "*.txt", "pattern": "alpha",
	})
	if err != nil {
		t.Fatal(err)
	}
	requireContains(t, string(matches), `"path":"input/alpha.txt"`)
	requireContains(t, string(matches), `"is_match":true`)

	report := call(t, "check_archive", map[string]any{"archive": "sample.zar"})
	requireContains(t, report, `"commits":1`)
	requireContains(t, report, `"logical_state_readable":true`)
	requireContains(t, report, `"encrypted_blocks":0`)
	requireContains(t, call(t, "info_archive", map[string]any{"archive": "sample.zar"}),
		`"id":"00000001"`)

	plan := call(t, "extract_archive", map[string]any{
		"archive": "sample.zar", "destination": "dry", "dry_run": true,
	})
	requireContains(t, plan, `"dry_run":true`)
	requireContains(t, plan, "dry/input/alpha.txt")
	if _, err := os.Stat("dry"); !os.IsNotExist(err) {
		t.Fatal("dry-run created its destination")
	}
	call(t, "extract_archive", map[string]any{
		"archive": "sample.zar", "destination": "restored",
	})
	if contents, err := os.ReadFile("restored/input/alpha.txt"); err != nil ||
		string(contents) != "alpha contents" {
		t.Fatalf("extracted text file = %q, err=%v", contents, err)
	}

	writeFixture(t, "keep.txt", []byte("keep"))
	writeFixture(t, "drop.bin", []byte("drop"))
	expectError(t, "create_archive", map[string]any{
		"archive": "bad-size.zar", "paths": []string{"keep.txt"}, "block_size": 1,
	}, "block_size")
	expectError(t, "create_archive", map[string]any{
		"archive": "bad-level.zar", "paths": []string{"keep.txt"},
		"compression_level": 23,
	}, "compression_level")
	call(t, "create_archive", map[string]any{
		"archive": "filtered.zar", "paths": []string{"keep.txt", "drop.bin"},
		"block_size": 65536, "include_files": []string{"*.txt"},
	})
	listing = call(t, "list_archive", map[string]any{"archive": "filtered.zar"})
	requireContains(t, listing, `"path":"keep.txt"`)
	requireNotContains(t, listing, `"path":"drop.bin"`)
	expectError(t, "create_archive", map[string]any{
		"archive": "filtered.zar", "paths": []string{"keep.txt"}, "block_size": 65536,
	}, "already exists")
	call(t, "create_archive", map[string]any{
		"archive": "filtered.zar", "paths": []string{"keep.txt", "drop.bin"},
		"block_size": 65536, "overwrite": true,
	})

	writeFixture(t, "input/alpha.txt", []byte("replaced"))
	writeFixture(t, "input/nested/new.txt", []byte("new"))
	call(t, "add_archive", map[string]any{
		"archive": "sample.zar",
		"paths":   []string{"input/alpha.txt", "input/nested/new.txt"},
	})
	memory := call(t, "extract_archive_to_memory", map[string]any{
		"archive": "sample.zar",
	})
	assertMemoryFile(t, memory, "input/alpha.txt", []byte("replaced"))
	assertMemoryFile(t, memory, "input/nested/new.txt", []byte("new"))
	listingAtTo := call(t, "list_archive", map[string]any{
		"archive": "sample.zar", "to": "00000001",
	})
	requireNotContains(t, listingAtTo, "input/nested/new.txt")
	expectError(t, "list_archive", map[string]any{
		"archive": "sample.zar", "to": "ffffffff",
	}, "not found")
	if _, err := os.Stat("sample.zar"); err != nil {
		t.Fatal(err)
	}
	if err := copyPath("sample.zar", "sample-before-failed-remove.zar"); err != nil {
		t.Fatal(err)
	}
	expectError(t, "remove_archive", map[string]any{
		"archive": "sample.zar", "paths": []string{"missing"},
	}, "not found")
	requireSamePath(t, "sample.zar", "sample-before-failed-remove.zar")
	call(t, "remove_archive", map[string]any{
		"archive": "sample.zar", "paths": []string{"input/nested"},
	})
	listing = call(t, "list_archive", map[string]any{"archive": "sample.zar"})
	requireNotContains(t, listing, "input/nested")
	requireContains(t, listing, "input/alpha.txt")
	requireContains(t, call(t, "check_archive", map[string]any{"archive": "sample.zar"}),
		`"commits":3`)

	writeFixture(t, "input/one.txt", []byte("one"))
	call(t, "add_archive", map[string]any{
		"archive": "sample.zar", "paths": []string{"input/one.txt"},
	})
	writeFixture(t, "input/two.txt", []byte("two"))
	call(t, "add_archive", map[string]any{
		"archive": "sample.zar", "paths": []string{"input/two.txt"},
	})
	requireContains(t, call(t, "info_archive", map[string]any{"archive": "sample.zar"}),
		`"id":"00000005"`)
	call(t, "join_archive", map[string]any{
		"archive": "sample.zar", "from_id": "00000003", "to_id": "00000004",
	})
	listing = call(t, "list_archive", map[string]any{"archive": "sample.zar"})
	requireContains(t, listing, "input/one.txt")
	requireContains(t, listing, "input/two.txt")
	requireContains(t, call(t, "info_archive", map[string]any{"archive": "sample.zar"}),
		`"id":"00000005"`)

	if err := os.MkdirAll("existing/input", 0o700); err != nil {
		t.Fatal(err)
	}
	writeFixture(t, "existing/input/alpha.txt", []byte("keep existing"))
	expectError(t, "extract_archive", map[string]any{
		"archive": "sample.zar", "destination": "existing",
	}, "already exists")
	call(t, "extract_archive", map[string]any{
		"archive": "sample.zar", "destination": "existing", "existing": "skip",
	})
	contents, err := os.ReadFile("existing/input/alpha.txt")
	if err != nil || string(contents) != "keep existing" {
		t.Fatalf("skip policy changed existing contents to %q: %v", contents, err)
	}
	call(t, "extract_archive", map[string]any{
		"archive": "sample.zar", "destination": "existing", "existing": "overwrite",
	})
	contents, err = os.ReadFile("existing/input/alpha.txt")
	if err != nil || string(contents) != "replaced" {
		t.Fatalf("overwrite policy result %q: %v", contents, err)
	}

	plan = call(t, "extract_archive", map[string]any{
		"archive": "sample.zar", "destination": "filtered-dry", "dry_run": true,
		"include_files": []string{"*.txt"},
	})
	requireContains(t, plan, "input/alpha.txt")
	requireNotContains(t, plan, "beta.bin")
	memory = call(t, "extract_archive_to_memory", map[string]any{
		"archive": "sample.zar", "offset": 1, "size_limit": 3,
		"include_files": []string{"*.txt"},
		"exclude_files": []string{"input/empty.txt"},
	})
	assertMemoryFile(t, memory, "input/alpha.txt", []byte("epl"))
	memory = call(t, "extract_archive_to_memory", map[string]any{
		"archive": "sample.zar", "offset": 1000,
	})
	assertMemoryFile(t, memory, "input/alpha.txt", nil)
	assertMemoryFile(t, memory, "input/empty.txt", nil)

	encrypted, err := CreateArchive(map[string]any{
		"archive": "encrypted.zar", "paths": []string{"input/alpha.txt"},
		"block_size": 65536, "password": "secret",
	})
	if err != nil {
		t.Fatal(err)
	}
	requireContains(t, string(encrypted), `"aead":"aes-256-gcm"`)
	requireContains(t, call(t, "check_archive", map[string]any{
		"archive": "encrypted.zar", "password": "secret",
	}), `"commits":1`)
	requireContains(t, call(t, "list_archive", map[string]any{
		"archive": "encrypted.zar", "password": "secret",
	}), "input/alpha.txt")
	memory = call(t, "extract_archive_to_memory", map[string]any{
		"archive": "encrypted.zar", "password": "secret",
	})
	assertMemoryFile(t, memory, "input/alpha.txt", []byte("replaced"))
	expectError(t, "check_archive", map[string]any{
		"archive": "encrypted.zar", "password": "wrong",
	}, "authentication")
	call(t, "extract_archive", map[string]any{
		"archive": "encrypted.zar", "destination": "locked",
	})
	if err := copyPath("encrypted.zar", "encrypted-before-failed-add.zar"); err != nil {
		t.Fatal(err)
	}
	expectError(t, "add_archive", map[string]any{
		"archive": "encrypted.zar", "paths": []string{"keep.txt"},
	}, "encrypted")
	requireSamePath(t, "encrypted.zar", "encrypted-before-failed-add.zar")

	encrypted, err = CreateArchive(map[string]any{
		"archive": "chacha.zar", "paths": []string{"input/alpha.txt"},
		"block_size": 65536, "password": "secret", "aead": "chacha20-poly1305",
	})
	if err != nil {
		t.Fatal(err)
	}
	requireContains(t, string(encrypted), `"aead":"chacha20-poly1305"`)
	call(t, "check_archive", map[string]any{
		"archive": "chacha.zar", "password": "secret",
	})
	call(t, "extract_archive", map[string]any{
		"archive": "chacha.zar", "destination": "chacha-restored",
		"password": "secret",
	})
	call(t, "add_archive", map[string]any{
		"archive": "chacha.zar", "paths": []string{"input/alpha.txt"},
		"block_size": 65536, "password": "second-secret",
		"passwords": map[string]string{"00000001": "secret"},
		"aead":      "aes-256-gcm", "encryption_scope": "data",
	})
	memory = call(t, "extract_archive_to_memory", map[string]any{
		"archive": "chacha.zar",
		"passwords": map[string]string{
			"00000001": "secret", "00000002": "second-secret",
		},
	})
	assertMemoryFile(t, memory, "input/alpha.txt", []byte("replaced"))
	requireContains(t, call(t, "info_archive", map[string]any{
		"archive": "chacha.zar",
	}), `"data_encrypted":true`)

	testConcurrentCalls(t)
}

func TestExportAndPerInputPasswords(t *testing.T) {
	temp := t.TempDir()
	oldWorkingDirectory, err := os.Getwd()
	if err != nil {
		t.Fatal(err)
	}
	if err = os.Chdir(temp); err != nil {
		t.Fatal(err)
	}
	defer func() {
		if chdirErr := os.Chdir(oldWorkingDirectory); chdirErr != nil {
			t.Errorf("restore working directory: %v", chdirErr)
		}
	}()
	writeFixture(t, "input.txt", []byte("export and import parity"))
	if _, err := CreateArchive(map[string]any{
		"archive": "source.zar", "paths": []string{"input.txt"},
	}); err != nil {
		t.Fatal(err)
	}
	if _, err := ExportArchive(map[string]any{
		"archive": "source.zar", "output": "encrypted.zip", "output_password": "zip-pass",
	}); err != nil {
		t.Fatal(err)
	}
	if _, err := CreateArchive(map[string]any{
		"archive": "imported.zar", "paths": []string{"encrypted.zip"},
		"input_passwords": map[string]any{"encrypted.zip": "zip-pass"},
	}); err != nil {
		t.Fatal(err)
	}
	contents, err := ExtractArchiveToMemory(map[string]any{"archive": "imported.zar"})
	if err != nil {
		t.Fatal(err)
	}
	var files map[string][]byte
	if err = json.Unmarshal(contents, &files); err != nil {
		t.Fatal(err)
	}
	if string(files["input.txt"]) != "export and import parity" {
		t.Fatalf("unexpected imported contents: %q", files["input.txt"])
	}
}

func testConcurrentCalls(t *testing.T) {
	t.Helper()
	const count = 4
	errors := make(chan error, count)
	var workers sync.WaitGroup
	for index := 0; index < count; index++ {
		workers.Add(1)
		go func(index int) {
			defer workers.Done()
			source := fmt.Sprintf("thread-%d.bin", index)
			archive := fmt.Sprintf("thread-%d.zar", index)
			contents := fmt.Sprintf("payload-%d", index)
			if err := os.WriteFile(source, []byte(contents), 0o600); err != nil {
				errors <- err
				return
			}
			_, err := CreateArchive(map[string]any{
				"archive": archive, "paths": []string{source}, "block_size": 65536,
			})
			if err != nil {
				errors <- err
				return
			}
			report, err := CheckArchive(map[string]any{"archive": archive})
			if err != nil {
				errors <- err
				return
			}
			if !strings.Contains(string(report), `"commits":1`) {
				errors <- fmt.Errorf("concurrent check returned: %s", report)
				return
			}
			files, err := ExtractArchiveToMemory(map[string]any{"archive": archive})
			if err != nil {
				errors <- err
				return
			}
			var extracted map[string][]byte
			if err := json.Unmarshal(files, &extracted); err != nil {
				errors <- err
				return
			}
			if string(extracted[source]) != contents {
				errors <- fmt.Errorf("concurrent memory extraction mismatch for %s", source)
			}
		}(index)
	}
	workers.Wait()
	close(errors)
	for err := range errors {
		if err != nil {
			t.Error(err)
		}
	}
}

func TestCustomMetadataOperations(t *testing.T) {
	directory := t.TempDir()
	input := filepath.Join(directory, "input.txt")
	archive := filepath.Join(directory, "metadata.zar")
	if err := os.WriteFile(input, []byte("metadata test"), 0o600); err != nil {
		t.Fatal(err)
	}
	if _, err := CreateArchive(map[string]any{
		"archive": archive,
		"paths":   []string{input},
	}); err != nil {
		t.Fatalf("create archive: %v", err)
	}
	if got, err := ReadCustomMetadata(map[string]any{"archive": archive}); err != nil ||
		string(got) != "{}" {
		t.Fatalf("initial metadata = %s, err=%v; want {}", got, err)
	}
	if _, err := UpdateCustomMetadata(map[string]any{
		"archive": archive,
		"set": map[string]any{
			"author":   "Jane",
			"revision": 3,
			"ratio":    1.5,
		},
	}); err != nil {
		t.Fatalf("set metadata: %v", err)
	}
	metadataJSON, err := ReadCustomMetadata(map[string]any{"archive": archive})
	if err != nil {
		t.Fatalf("read metadata: %v", err)
	}
	var metadata map[string]any
	if err := json.Unmarshal(metadataJSON, &metadata); err != nil {
		t.Fatalf("decode metadata: %v", err)
	}
	if metadata["author"] != "Jane" || metadata["revision"] != float64(3) ||
		metadata["ratio"] != 1.5 {
		t.Fatalf("unexpected metadata values: %#v", metadata)
	}
	if _, err := UpdateCustomMetadata(map[string]any{
		"archive": archive,
		"set":     map[string]any{"revision": 4},
		"remove":  []string{"author"},
	}); err != nil {
		t.Fatalf("update and remove metadata: %v", err)
	}
	metadataJSON, err = ReadCustomMetadata(map[string]any{"archive": archive})
	if err != nil {
		t.Fatalf("read updated metadata: %v", err)
	}
	metadata = nil
	if err := json.Unmarshal(metadataJSON, &metadata); err != nil {
		t.Fatalf("decode updated metadata: %v", err)
	}
	if _, exists := metadata["author"]; exists || metadata["revision"] != float64(4) ||
		metadata["ratio"] != 1.5 {
		t.Fatalf("unexpected updated metadata: %#v", metadata)
	}
	var report struct {
		Commits int `json:"commits"`
	}
	if err := json.Unmarshal(
		[]byte(call(t, "check_archive", map[string]any{"archive": archive})),
		&report,
	); err != nil {
		t.Fatalf("decode check report: %v", err)
	}
	if report.Commits != 3 {
		t.Fatalf("metadata updates yielded %d commits, want 3", report.Commits)
	}
	if _, err := UpdateCustomMetadata(map[string]any{
		"archive": archive,
		"set":     map[string]any{"invalid": true},
	}); err == nil || !strings.Contains(err.Error(), "metadata values must") {
		t.Fatalf("boolean metadata error = %v", err)
	}
}

func TestUndoArchiveRetainsFirstCommit(t *testing.T) {
	temp := t.TempDir()
	oldWorkingDirectory, err := os.Getwd()
	if err != nil {
		t.Fatal(err)
	}
	if err = os.Chdir(temp); err != nil {
		t.Fatal(err)
	}
	defer func() {
		if chdirErr := os.Chdir(oldWorkingDirectory); chdirErr != nil {
			t.Errorf("restore working directory: %v", chdirErr)
		}
	}()

	writeFixture(t, "first.txt", []byte("first"))
	writeFixture(t, "second.txt", []byte("second"))
	if _, err := CreateArchive(map[string]any{
		"archive": "undo.zar", "paths": []string{"first.txt"},
	}); err != nil {
		t.Fatal(err)
	}
	if _, err := AddArchive(map[string]any{
		"archive": "undo.zar", "paths": []string{"second.txt"},
	}); err != nil {
		t.Fatal(err)
	}
	if _, err := UndoArchive(map[string]any{
		"archive": "undo.zar", "commits": 1,
	}); err != nil {
		t.Fatal(err)
	}
	requireContains(t, call(t, "check_archive", map[string]any{"archive": "undo.zar"}),
		`"commits":1`)
	expectError(t, "undo_archive", map[string]any{
		"archive": "undo.zar", "commits": 1,
	}, "first commit must be retained")
}

func TestEncryptAndDecryptArchiveCommits(t *testing.T) {
	temp := t.TempDir()
	oldWorkingDirectory, err := os.Getwd()
	if err != nil {
		t.Fatal(err)
	}
	if err = os.Chdir(temp); err != nil {
		t.Fatal(err)
	}
	defer func() {
		if chdirErr := os.Chdir(oldWorkingDirectory); chdirErr != nil {
			t.Errorf("restore working directory: %v", chdirErr)
		}
	}()

	writeFixture(t, "first.txt", []byte("first"))
	writeFixture(t, "second.txt", []byte("second"))
	if _, err := CreateArchive(map[string]any{
		"archive": "source.zar", "paths": []string{"first.txt"},
	}); err != nil {
		t.Fatal(err)
	}
	if _, err := AddArchive(map[string]any{
		"archive": "source.zar", "paths": []string{"second.txt"},
	}); err != nil {
		t.Fatal(err)
	}
	if _, err := EncryptArchiveCommits(map[string]any{
		"archive": "source.zar", "from_id": "00000002", "to_id": "00000002",
		"output": "encrypted.zar", "new_password": "current password",
		"aead": "chacha20-poly1305", "encryption_scope": "header-and-data",
		"strict": true,
	}); err != nil {
		t.Fatal(err)
	}
	info := call(t, "info_archive", map[string]any{"archive": "encrypted.zar"})
	requireContains(t, info, `"header_encrypted":true`)
	requireContains(t, info, `"data_encrypted":true`)
	if _, err := DecryptArchiveCommits(map[string]any{
		"archive": "encrypted.zar", "from_id": "00000002", "to_id": "00000002",
		"password": "current password", "strict": true,
	}); err != nil {
		t.Fatal(err)
	}
	info = call(t, "info_archive", map[string]any{"archive": "encrypted.zar"})
	requireNotContains(t, info, `"header_encrypted":true`)
	requireNotContains(t, info, `"data_encrypted":true`)
}

func TestExecuteJSONValidation(t *testing.T) {
	for _, test := range []struct {
		name      string
		operation string
		request   []byte
		fragment  string
	}{
		{"empty operation", "", []byte(`{}`), "operation must not be empty"},
		{"bad json", "info_archive", []byte("{"), "valid JSON"},
		{"non-object", "info_archive", []byte(`[]`), "must be an object"},
		{"unknown operation", "unknown", []byte(`{}`), "unknown operation"},
		{"nul operation", "info_archive\x00", []byte(`{}`), "NUL"},
		{"invalid utf8", "info_archive", []byte{0xff}, "UTF-8"},
	} {
		t.Run(test.name, func(t *testing.T) {
			_, err := ExecuteJSON(test.operation, test.request)
			if err == nil {
				t.Fatal("expected an error")
			}
			requireContains(t, err.Error(), test.fragment)
		})
	}
}

func copyPath(source, destination string) error {
	contents, err := os.ReadFile(source)
	if err != nil {
		return err
	}
	return os.WriteFile(destination, contents, 0o600)
}

func requireSamePath(t *testing.T, left, right string) {
	t.Helper()
	leftContents, err := os.ReadFile(left)
	if err != nil {
		t.Fatal(err)
	}
	rightContents, err := os.ReadFile(right)
	if err != nil {
		t.Fatal(err)
	}
	if string(leftContents) != string(rightContents) {
		t.Fatalf("%s differs from %s", left, right)
	}
}
