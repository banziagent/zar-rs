package org.zar.manager.core

import org.json.JSONObject

/** Session-only credentials. Never persisted and never included in log messages. */
class PasswordStore {
    private var defaultPassword: String = ""
    private val commitPasswords = mutableMapOf<String, String>()

    @Synchronized
    fun setDefault(password: String) {
        defaultPassword = password
    }

    @Synchronized
    fun setCommitPassword(commit: String, password: String) {
        if (password.isEmpty()) commitPasswords.remove(commit) else commitPasswords[commit] = password
    }

    @Synchronized
    fun applyTo(
        request: JSONObject,
        defaultOverride: String? = null,
        includeDefault: Boolean = true,
        expandDefaultTo: Collection<String>? = null,
    ) {
        val default = defaultOverride ?: defaultPassword
        if (includeDefault && default.isNotEmpty()) request.put("password", default)
        val combined = commitPasswords.toMutableMap()
        if (expandDefaultTo != null && default.isNotEmpty()) {
            expandDefaultTo.forEach { commit -> combined.putIfAbsent(commit, default) }
        }
        if (combined.isNotEmpty()) {
            val passwords = JSONObject()
            combined.forEach { (commit, password) -> passwords.put(commit, password) }
            request.put("passwords", passwords)
        }
    }

    @Synchronized
    fun copy(): PasswordStore {
        val copy = PasswordStore()
        copy.defaultPassword = defaultPassword
        copy.commitPasswords.putAll(commitPasswords)
        return copy
    }

    @Synchronized
    fun clear() {
        defaultPassword = ""
        commitPasswords.clear()
    }
}
