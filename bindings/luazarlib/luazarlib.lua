local json = require("dkjson")
local native = require("_luazarlib")

local M = { null = json.null }

local function validate_numbers(value, seen)
    if type(value) == "number" then
        if value ~= value or value == math.huge or value == -math.huge then
            return nil, "JSON numbers must be finite"
        end
    elseif type(value) == "table" and value ~= json.null then
        if seen[value] then return nil, "reference cycle in request" end
        seen[value] = true
        for _, item in pairs(value) do
            local ok, err = validate_numbers(item, seen)
            if not ok then return nil, err end
        end
        seen[value] = nil
    end
    return true
end

-- dkjson otherwise treats an empty table as an array.
local function object(value, name)
    if type(value) ~= "table" then
        return nil, name .. " must be a table representing a JSON object"
    end
    local copy = {}
    for key, item in pairs(value) do
        if type(key) ~= "string" then
            return nil, name .. " must have string keys"
        end
        copy[key] = item
    end
    return setmetatable(copy, { __jsontype = "object" })
end

local function encode_object(value, name)
    local obj, err = object(value, name)
    if not obj then return nil, err end
    local valid
    valid, err = validate_numbers(obj, {})
    if not valid then return nil, err end
    local ok, encoded, message = pcall(json.encode, obj)
    if not ok then return nil, tostring(encoded) end
    if not encoded then return nil, message end
    return encoded
end

function M.array(values)
    if type(values) ~= "table" then
        error("array requires a table", 2)
    end
    return setmetatable(values, { __jsontype = "array" })
end

function M.object(values)
    local result, err = object(values, "object")
    if not result then error(err, 2) end
    return result
end

function M.execute_json(operation, request, callbacks)
    return native.execute_json(operation, request, callbacks)
end

function M.execute(operation, request, callbacks)
    local encoded, err = encode_object(request, "request")
    if not encoded then return nil, err end
    local response
    response, err = native.execute_json(operation, encoded, callbacks)
    if not response then return nil, err end
    local value, _, decode_error = json.decode(response, 1, json.null)
    if decode_error then return nil, "invalid response JSON: " .. decode_error end
    return value
end

function M.inspect_archive_stream(archive, operation, options, callbacks)
    local encoded, err = encode_object(options, "options")
    if not encoded then return nil, err end
    local response
    response, err = native.execute_reader_json(archive, operation, encoded, callbacks)
    if not response then return nil, err end
    local value, _, decode_error = json.decode(response, 1, json.null)
    if decode_error then return nil, "invalid response JSON: " .. decode_error end
    return value
end

local operations = {
    "create_archive", "add_archive", "remove_archive", "read_custom_metadata",
    "create_overlay_archive", "save_overlay_archive", "combine_archives", "add_overlay",
    "remove_overlay_entries", "list_archive_with_overlay",
    "read_custom_metadata_with_overlay", "update_overlay_custom_metadata",
    "update_custom_metadata", "update_commit_details", "join_archive", "join_archive_bytes", "undo_archive",
    "encrypt_archive_commits", "change_encryption_for_commits", "decrypt_archive_commits", "check_archive",
    "info_archive", "cross_commit_references", "list_archive", "diff_archive", "grep_archive",
    "extract_archive", "extract_archive_to_memory", "export_archive", "extract_archive_bytes", "list_archive_bytes",
    "read_custom_metadata_bytes", "remove_archive_bytes", "rename_archive_bytes",
    "update_custom_metadata_bytes", "remove_archive_commits_bytes", "update_commit_details_bytes",
    "change_archive_encryption_bytes", "append_archive_bytes", "list_commit_ids_bytes",
    "resolve_commit_name_bytes", "apply_selected_view_bytes",
}
for _, operation in ipairs(operations) do
    M[operation] = function(request, callbacks) return M.execute(operation, request, callbacks) end
end

function M.remove_archive_commits(archive, commits, options)
    if type(commits) ~= "table" then return nil, "commits must be an array" end
    if options == nil then options = {} end
    if type(options) ~= "table" then return nil, "options must be a table" end
    local ids, count, maximum = {}, 0, 0
    for key, id in pairs(commits) do
        if math.type(key) ~= "integer" or key < 1 or type(id) ~= "string" then
            return nil, "commits must be a dense array of strings"
        end
        ids[key] = id
        count = count + 1
        maximum = math.max(maximum, key)
    end
    if count ~= maximum then return nil, "commits must be a dense array of strings" end
    local passwords, err
    if options.passwords ~= nil then
        passwords, err = object(options.passwords, "passwords")
        if not passwords then return nil, err end
    end
    local response, err = M.execute("remove_archive_commits", {
        archive = archive, commits = M.array(ids), output = options.output,
        password = options.password, passwords = passwords,
    })
    if not response then return nil, err end
    if type(response.replay_validated) ~= "boolean" then
        return nil, "invalid remove_archive_commits response"
    end
    return response.replay_validated
end

function M.rename_archive_entries(archive, renames, options)
    if type(renames) ~= "table" then return nil, "renames must be a dense array" end
    if options == nil then options = {} end
    if type(options) ~= "table" then return nil, "options must be a table" end
    local from, to, count, maximum = {}, {}, 0, 0
    for key, pair in next, renames do
        if math.type(key) ~= "integer" or key < 1 or type(pair) ~= "table"
            or type(pair.from) ~= "string" or type(pair.to) ~= "string" then
            return nil, "renames must be a dense array of {from, to} string pairs"
        end
        from[key], to[key] = pair.from, pair.to
        count, maximum = count + 1, math.max(maximum, key)
    end
    if count == 0 or count ~= maximum then
        return nil, "renames must be a nonempty dense array"
    end
    local password = options.password
    if password ~= nil and type(password) ~= "string" then
        return nil, "password must be a byte string"
    end
    local ids, values = {}, {}
    if options.passwords ~= nil then
        if type(options.passwords) ~= "table" then
            return nil, "passwords must be a table keyed by commit ID"
        end
        for id, value in next, options.passwords do
            if type(id) ~= "string" or type(value) ~= "string" then
                return nil, "passwords must contain string keys and byte strings"
            end
            if id == "default" then
                if password ~= nil then return nil, "specify the default password only once" end
                password = value
            else
                ids[#ids + 1], values[#values + 1] = id, value
            end
        end
    end
    for _, key in ipairs({ "base", "aead", "encryption_scope" }) do
        if options[key] ~= nil and type(options[key]) ~= "string" then
            return nil, key .. " must be a string"
        end
    end
    return native.rename_archive_entries(archive, from, to, options.base, password,
        ids, values, options.aead, options.encryption_scope)
end

function M.create_archive_from_readers(archive, inputs, options)
    local encoded, err = encode_object(options == nil and {} or options, "options")
    if not encoded then return nil, err end
    if type(inputs) ~= "table" then return nil, "inputs must be an array" end
    local count, maximum = 0, 0
    for key in next, inputs do
        if math.type(key) ~= "integer" or key < 1 then
            return nil, "inputs must be a dense array"
        end
        count = count + 1
        maximum = math.max(maximum, key)
    end
    if count ~= maximum then return nil, "inputs must be a dense array" end
    return native.create_archive_from_readers(archive, inputs, encoded)
end

function M.extract_single_file_to_writer(archive, path, output, options)
    local encoded, err = encode_object(options == nil and {} or options, "options")
    if not encoded then return nil, err end
    return native.extract_single_file_to_writer(archive, path, output, encoded)
end

M.compressed_stream = native.compressed_stream

local function recoverable(operation, endpoint, connector, options)
    if options == nil then options = {} end
    if type(options) ~= "table" then return nil, "options must be a table" end
    local reconnects = options.max_reconnects
    if reconnects == nil then reconnects = 3 end
    local delay = options.reconnect_delay_ms
    if delay == nil then delay = 100 end
    if math.type(reconnects) ~= "integer" or reconnects < 0 then
        return nil, "max_reconnects must be a nonnegative integer"
    end
    if math.type(delay) ~= "integer" or delay < 0 then
        return nil, "reconnect_delay_ms must be a nonnegative integer"
    end
    return operation(endpoint, connector, reconnects, delay)
end

function M.send_recoverable_stream(source, connector, options)
    return recoverable(native.send_recoverable_stream, source, connector, options)
end

function M.receive_recoverable_stream(destination, connector, options)
    return recoverable(native.receive_recoverable_stream, destination, connector, options)
end

return M
