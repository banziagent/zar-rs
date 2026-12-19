package gozarlib

/*
#cgo CFLAGS: -I${SRCDIR}/../czarlib/include
#cgo LDFLAGS: -L${SRCDIR}/../../target/debug -lczarlib
#cgo linux LDFLAGS: -Wl,-rpath,${SRCDIR}/../../target/debug
#cgo darwin LDFLAGS: -Wl,-rpath,${SRCDIR}/../../target/debug
#include <stdlib.h>
#include <string.h>
#include "czarlib.h"

static void czarlib_go_free_secret(void *buffer, size_t length) {
	volatile unsigned char *p = buffer;
	for (size_t i = 0; i < length; i++) p[i] = 0;
	free(buffer);
}
*/
import "C"

import (
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"strings"
	"unicode/utf8"
	"unsafe"
)

// ExecuteJSON sends a JSON object to a named archive operation and returns its
// JSON response. requestJSON must be UTF-8 encoded JSON. The operation must not
// contain a NUL byte.
func ExecuteJSON(operation string, requestJSON []byte) (json.RawMessage, error) {
	return executeJSON(operation, requestJSON, nil)
}

func executeJSON(operation string, requestJSON []byte, callbacks *ArchiveCallbacks) (json.RawMessage, error) {
	if operation == "" {
		return nil, errors.New("operation must not be empty")
	}
	if strings.IndexByte(operation, 0) >= 0 {
		return nil, errors.New("operation must not contain NUL")
	}
	if !utf8.ValidString(operation) || !utf8.Valid(requestJSON) {
		return nil, errors.New("operation and request must be UTF-8")
	}
	if !json.Valid(requestJSON) {
		return nil, errors.New("request must be valid JSON")
	}
	trimmed := bytes.TrimSpace(requestJSON)
	if len(trimmed) == 0 || trimmed[0] != '{' {
		return nil, errors.New("request JSON must be an object")
	}

	cOperation := C.CString(operation)
	defer C.free(unsafe.Pointer(cOperation))
	cRequest := C.CString(string(requestJSON))
	defer C.free(unsafe.Pointer(cRequest))

	var response *C.char
	var message *C.char
	var status C.int
	var callbackError error
	if callbacks == nil {
		status = C.czarlib_execute_json(cOperation, cRequest, &response, &message)
	} else {
		status, callbackError = executeWithCallbacks(cOperation, cRequest, callbacks, &response, &message)
	}
	if response != nil {
		defer C.czarlib_string_free(response)
	}
	if message != nil {
		defer C.czarlib_string_free(message)
	}
	if callbackError != nil {
		return nil, callbackError
	}

	switch status {
	case 0:
		if response == nil {
			return nil, errors.New("czarlib returned success without a response")
		}
		result := C.GoString(response)
		if !json.Valid([]byte(result)) {
			return nil, errors.New("czarlib returned invalid JSON")
		}
		return json.RawMessage(result), nil
	case 1:
		if message == nil {
			return nil, errors.New("czarlib operation failed without an error message")
		}
		return nil, errors.New(C.GoString(message))
	case 2:
		return nil, errors.New("czarlib rejected its arguments or could not allocate output")
	case 3:
		if message != nil {
			return nil, fmt.Errorf("czarlib caught a Rust panic: %s", C.GoString(message))
		}
		return nil, errors.New("czarlib caught a Rust panic")
	default:
		return nil, fmt.Errorf("czarlib returned unknown status %d", int(status))
	}
}

func execute(operation string, request any) (json.RawMessage, error) {
	encoded, err := json.Marshal(request)
	if err != nil {
		return nil, fmt.Errorf("encode %s request: %w", operation, err)
	}
	return ExecuteJSON(operation, encoded)
}

// CreateArchive creates a new archive. Request fields match the czarlib
// create_archive JSON request.
func CreateArchive(request any) (json.RawMessage, error) {
	return execute("create_archive", request)
}

// AddArchive appends a commit. Request fields match the czarlib add_archive
// JSON request.
func AddArchive(request any) (json.RawMessage, error) {
	return execute("add_archive", request)
}

// ExportArchive writes a selected archive state to ZIP, 7z, or TAR.
func ExportArchive(request any) (json.RawMessage, error) {
	return execute("export_archive", request)
}

// AddOverlay adds files to an overlay, validating against its base.
func AddOverlay(request any) (json.RawMessage, error) {
	return execute("add_overlay", request)
}

func CreateOverlayArchive(request any) (json.RawMessage, error) {
	return execute("create_overlay_archive", request)
}

func SaveOverlayArchive(request any) (json.RawMessage, error) {
	return execute("save_overlay_archive", request)
}

func CombineArchives(request any) (json.RawMessage, error) {
	return execute("combine_archives", request)
}

func RemoveOverlayEntries(request any) (json.RawMessage, error) {
	return execute("remove_overlay_entries", request)
}

func ListArchiveWithOverlay(request any) (json.RawMessage, error) {
	return execute("list_archive_with_overlay", request)
}

func ReadCustomMetadataWithOverlay(request any) (json.RawMessage, error) {
	return execute("read_custom_metadata_with_overlay", request)
}

func UpdateOverlayCustomMetadata(request any) (json.RawMessage, error) {
	return execute("update_overlay_custom_metadata", request)
}

// RemoveArchive appends tombstones for archive-relative paths.
func RemoveArchive(request any) (json.RawMessage, error) {
	return execute("remove_archive", request)
}

// ArchiveRename specifies canonical archive-relative source and destination paths.
type ArchiveRename struct {
	From string
	To   string
}

// RenameOptions configures overlay and encryption support for RenameArchiveEntries.
// Password is nil for no new encryption; a non-nil empty slice is an empty password.
type RenameOptions struct {
	Base            *string
	Password        []byte
	Passwords       map[string][]byte
	AEAD            string
	EncryptionScope string
}

// RenameArchiveEntries moves one or more entries in one archive commit.
// Password unlocks history and encrypts the new commit. Passwords supplies
// per-commit history passwords, overriding Password for those commits.
func RenameArchiveEntries(archive string, renames []ArchiveRename, options RenameOptions) error {
	validString := func(value, name string) error {
		if !utf8.ValidString(value) || strings.IndexByte(value, 0) >= 0 {
			return fmt.Errorf("%s must be valid UTF-8 without NUL", name)
		}
		return nil
	}
	if err := validString(archive, "archive"); err != nil {
		return err
	}
	if len(renames) == 0 {
		return errors.New("renames must not be empty")
	}
	cArchive := C.CString(archive)
	defer C.free(unsafe.Pointer(cArchive))
	cRenames := make([]C.czarlib_archive_rename, len(renames))
	for i, rename := range renames {
		if err := validString(rename.From, "from"); err != nil {
			return err
		}
		if err := validString(rename.To, "to"); err != nil {
			return err
		}
		cRenames[i].from = C.CString(rename.From)
		cRenames[i].to = C.CString(rename.To)
		defer C.free(unsafe.Pointer(cRenames[i].from))
		defer C.free(unsafe.Pointer(cRenames[i].to))
	}
	var cBase *C.char
	if options.Base != nil {
		if err := validString(*options.Base, "base"); err != nil {
			return err
		}
		cBase = C.CString(*options.Base)
		defer C.free(unsafe.Pointer(cBase))
	}
	secret := func(value []byte) (C.czarlib_bytes, func()) {
		size := len(value)
		allocationSize := size
		if allocationSize == 0 {
			allocationSize = 1
		}
		buffer := C.malloc(C.size_t(allocationSize))
		if size > 0 {
			C.memcpy(buffer, unsafe.Pointer(&value[0]), C.size_t(size))
		}
		return C.czarlib_bytes{data: (*C.uchar)(buffer), length: C.size_t(size)}, func() {
			C.czarlib_go_free_secret(buffer, C.size_t(allocationSize))
		}
	}
	var cPassword C.czarlib_bytes
	var password *C.czarlib_bytes
	if options.Password != nil {
		var release func()
		cPassword, release = secret(options.Password)
		defer release()
		password = &cPassword
	}
	cPasswords := make([]C.czarlib_commit_password, 0, len(options.Passwords))
	for commit, value := range options.Passwords {
		if err := validString(commit, "password commit ID"); err != nil {
			return err
		}
		id := C.CString(commit)
		defer C.free(unsafe.Pointer(id))
		bytes, release := secret(value)
		defer release()
		cPasswords = append(cPasswords, C.czarlib_commit_password{commit: id, password: bytes})
	}
	var passwordEntries *C.czarlib_commit_password
	if len(cPasswords) > 0 {
		passwordEntries = &cPasswords[0]
	}
	var cAEAD, cScope *C.char
	if options.AEAD != "" {
		if err := validString(options.AEAD, "aead"); err != nil {
			return err
		}
		cAEAD = C.CString(options.AEAD)
		defer C.free(unsafe.Pointer(cAEAD))
	}
	if options.EncryptionScope != "" {
		if err := validString(options.EncryptionScope, "encryption scope"); err != nil {
			return err
		}
		cScope = C.CString(options.EncryptionScope)
		defer C.free(unsafe.Pointer(cScope))
	}
	var message *C.char
	status := C.czarlib_rename_archive_entries(cArchive, &cRenames[0], C.size_t(len(cRenames)),
		cBase, password, passwordEntries, C.size_t(len(cPasswords)), cAEAD, cScope, &message)
	if message != nil {
		defer C.czarlib_string_free(message)
	}
	switch status {
	case 0:
		return nil
	case 1:
		if message == nil {
			return errors.New("czarlib operation failed without an error message")
		}
		return errors.New(C.GoString(message))
	case 2:
		return errors.New("czarlib rejected its arguments or could not allocate output")
	case 3:
		if message != nil {
			return fmt.Errorf("czarlib caught a Rust panic: %s", C.GoString(message))
		}
		return errors.New("czarlib caught a Rust panic")
	default:
		return fmt.Errorf("czarlib returned unknown status %d", int(status))
	}
}

// ReadCustomMetadata returns the effective archive-level metadata map.
func ReadCustomMetadata(request any) (json.RawMessage, error) {
	return execute("read_custom_metadata", request)
}

// UpdateCustomMetadata sets and/or removes archive-level metadata keys.
func UpdateCustomMetadata(request any) (json.RawMessage, error) {
	return execute("update_custom_metadata", request)
}

// JoinArchive compacts the requested inclusive commit range.
func JoinArchive(request any) (json.RawMessage, error) {
	return execute("join_archive", request)
}

// UndoArchive removes trailing commits while retaining the first commit.
func UndoArchive(request any) (json.RawMessage, error) {
	return execute("undo_archive", request)
}

// RemoveCommitsOptions supplies optional output and passwords for retained commits.
type RemoveCommitsOptions struct {
	Output         *string                  `json:"output,omitempty"`
	Password       *string                  `json:"password,omitempty"`
	Passwords      map[string]string        `json:"passwords,omitempty"`
	PasswordBytes  PasswordBytes            `json:"-"`
	PasswordsBytes map[string]PasswordBytes `json:"-"`
}

// PasswordBytes marshals arbitrary password bytes as a JSON number array.
// Use it in password, new_password, and passwords fields of generic requests.
type PasswordBytes []byte

func (password PasswordBytes) MarshalJSON() ([]byte, error) {
	values := make([]int, len(password))
	for i, value := range password {
		values[i] = int(value)
	}
	return json.Marshal(values)
}

// RemoveArchiveCommits removes selected commits and reports whether all retained
// headers were replay-validated. A nil output replaces the source archive.
func RemoveArchiveCommits(archive string, commits []string, options RemoveCommitsOptions) (bool, error) {
	if options.Password != nil && options.PasswordBytes != nil {
		return false, errors.New("specify password or password bytes, not both")
	}
	request := map[string]any{"archive": archive, "commits": commits, "output": options.Output}
	if options.Password != nil {
		request["password"] = options.Password
	} else if options.PasswordBytes != nil {
		request["password"] = options.PasswordBytes
	}
	passwords := make(map[string]any, len(options.Passwords)+len(options.PasswordsBytes))
	for id, value := range options.Passwords {
		passwords[id] = value
	}
	for id, value := range options.PasswordsBytes {
		if _, exists := passwords[id]; exists {
			return false, fmt.Errorf("password for commit %s specified twice", id)
		}
		passwords[id] = value
	}
	if len(passwords) > 0 {
		request["passwords"] = passwords
	}
	response, err := execute("remove_archive_commits", request)
	if err != nil {
		return false, err
	}
	var result struct {
		ReplayValidated *bool `json:"replay_validated"`
	}
	if err := json.Unmarshal(response, &result); err != nil {
		return false, fmt.Errorf("decode remove_archive_commits response: %w", err)
	}
	if result.ReplayValidated == nil {
		return false, errors.New("remove_archive_commits response missing replay_validated")
	}
	return *result.ReplayValidated, nil
}

// EncryptArchiveCommits encrypts or re-encrypts an inclusive commit range.
func EncryptArchiveCommits(request any) (json.RawMessage, error) {
	return execute("encrypt_archive_commits", request)
}

// ChangeEncryptionForCommits re-encrypts only encrypted commits in the selected range.
func ChangeEncryptionForCommits(request any) (json.RawMessage, error) {
	return execute("change_encryption_for_commits", request)
}

// DecryptArchiveCommits decrypts an inclusive commit range.
func DecryptArchiveCommits(request any) (json.RawMessage, error) {
	return execute("decrypt_archive_commits", request)
}

// CheckArchive validates archive framing and readable content.
func CheckArchive(request any) (json.RawMessage, error) {
	return execute("check_archive", request)
}

// InfoArchive returns commit and archive information.
func InfoArchive(request any) (json.RawMessage, error) {
	return execute("info_archive", request)
}

// CrossCommitReferences returns file references between commits.
func CrossCommitReferences(request any) (json.RawMessage, error) {
	return execute("cross_commit_references", request)
}

// ListArchive returns the effective archive table of contents.
func ListArchive(request any) (json.RawMessage, error) {
	return execute("list_archive", request)
}

// DiffArchive compares two archive commit snapshots.
func DiffArchive(request any) (json.RawMessage, error) {
	return execute("diff_archive", request)
}

// UpdateCommitDetails changes or removes the name and description of a commit.
func UpdateCommitDetails(request any) (json.RawMessage, error) {
	return execute("update_commit_details", request)
}

// GrepArchive searches selected archive files for a regular expression.
func GrepArchive(request any) (json.RawMessage, error) {
	return execute("grep_archive", request)
}

// ExtractArchive extracts selected files to a destination directory.
func ExtractArchive(request any) (json.RawMessage, error) {
	return execute("extract_archive", request)
}

// ExtractArchiveToMemory returns selected file contents as JSON byte arrays.
func ExtractArchiveToMemory(request any) (json.RawMessage, error) {
	return execute("extract_archive_to_memory", request)
}
