package org.zar.manager

import android.content.Context
import org.json.JSONArray
import org.json.JSONObject
import org.zar.jarlib.jni.ZarLibrary
import java.io.File
import java.util.UUID

class NativeIntegrationTest(context: Context) : DeviceTest(context) {
    fun testEncryptedNativeRoundTrip() {
        val root = File(context.cacheDir, "zar-native-test-${UUID.randomUUID()}")
        try {
            val source = File(root, "source")
            assertTrue(source.mkdirs())
            val payload = File(source, "payload.txt")
            payload.writeText("native encrypted payload")
            val archive = File(root, "archive.zar")
            val create = JSONObject()
                .put("archive", archive.absolutePath)
                .put("paths", JSONArray().put(source.absolutePath))
                .put("password", "secret")
                .put("aead", "aes-256-gcm")
                .put("encryption_scope", "header-and-data")
            ZarLibrary.createArchive(create.toString())
            assertTrue(archive.isFile)

            val read = JSONObject()
                .put("archive", archive.absolutePath)
                .put("password", "secret")
            val listing = ZarLibrary.listArchive(read.toString())
            assertTrue(listing.contains("payload.txt"))

            val output = File(root, "output")
            assertTrue(output.mkdirs())
            val extract = JSONObject()
                .put("archive", archive.absolutePath)
                .put("destination", output.absolutePath)
                .put("password", "secret")
            ZarLibrary.extractArchive(extract.toString())
            val extracted = output.walkTopDown().firstOrNull { it.isFile && it.name == "payload.txt" }
            assertNotNull(extracted)
            assertEquals("native encrypted payload", extracted!!.readText())

            val wrongOutput = File(root, "wrong")
            assertTrue(wrongOutput.mkdirs())
            val wrong = JSONObject()
                .put("archive", archive.absolutePath)
                .put("destination", wrongOutput.absolutePath)
                .put("password", "wrong")
            try {
                ZarLibrary.extractArchive(wrong.toString())
                throw AssertionError("Wrong password unexpectedly succeeded")
            } catch (_: org.zar.jarlib.jni.ZarException) {
                // Expected authentication failure.
            }
        } finally {
            root.deleteRecursively()
        }
    }
}
