package org.zar.manager

import android.content.Context
import org.json.JSONArray
import org.json.JSONObject
import org.zar.manager.model.FindResultsParser

class FindResultsTest(context: Context) : DeviceTest(context) {
    fun testFindResultsParsing() {
        val longLine = "a".repeat(250) + "😀tail"
        val payload = JSONObject()
            .put("archive", "sample.zar")
            .put("fileFilter", "*.rs")
            .put("pattern", "fn main")
            .put("before", 1)
            .put("after", 2)
            .put("commit", "00000002")
            .put("files", JSONArray()
                .put(JSONObject()
                    .put("path", "src/main.rs")
                    .put("lines", JSONArray()
                        .put(line(8, "before", false))
                        .put(line(9, "fn main 😀", true))
                        .put(line(10, longLine, true))
                        .put(JSONObject()
                            .put("line_number", 11L)
                            .put("bytes", JSONArray().put(255).put(102))
                            .put("is_match", false))))
                .put(JSONObject()
                    .put("path", "src/lib.rs")
                    .put("lines", JSONArray().put(line(4, "second match", true)))))
            .toString()

        val results = FindResultsParser.parse(payload)
        check(results.query.archiveName == "sample.zar")
        check(results.query.fileFilter == "*.rs")
        check(results.query.pattern == "fn main")
        check(results.query.before == 1 && results.query.after == 2)
        check(results.query.commit == "00000002")
        check(results.files.size == 2)
        check(results.matchCount == 3)
        check(results.files[0].matchCount == 2)
        check(results.files[0].lines[0].text == "before")
        check(!results.files[0].lines[0].isMatch)
        check(results.files[0].lines[1].lineNumber == 9L)
        check(results.files[0].lines[1].text == "fn main 😀")
        check(results.invalidUtf8)
        val truncated = results.files[0].lines[2].text
        check(truncated.endsWith("…"))
        check(truncated.codePointCount(0, truncated.length) == 250)
        check(!truncated.contains("tail"))
    }

    fun testEmptyFindResults() {
        val payload = JSONObject()
            .put("archive", "empty.zar")
            .put("fileFilter", "*")
            .put("pattern", "missing")
            .put("files", JSONArray())
            .toString()
        val results = FindResultsParser.parse(payload)
        check(results.files.isEmpty())
        check(results.matchCount == 0)
        check(!results.invalidUtf8)
    }

    private fun line(number: Long, text: String, match: Boolean): JSONObject {
        val bytes = JSONArray()
        text.toByteArray().forEach { bytes.put(it.toInt() and 0xff) }
        return JSONObject()
            .put("line_number", number)
            .put("bytes", bytes)
            .put("is_match", match)
    }
}
