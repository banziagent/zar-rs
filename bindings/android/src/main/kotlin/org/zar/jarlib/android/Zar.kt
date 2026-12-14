package org.zar.jarlib.android

import org.zar.jarlib.jni.ZarLibrary

/** Kotlin entry points for the JNI-backed ZAR archive operations. */
object Zar {
    @JvmStatic
    fun execute(operation: String, requestJson: String): String =
        ZarLibrary.executeJson(operation, requestJson)

    @JvmStatic
    fun execute(
        operation: String,
        requestJson: String,
        callbacks: ZarLibrary.ArchiveCallbacks,
    ): String = ZarLibrary.executeJson(operation, requestJson, callbacks)
}
