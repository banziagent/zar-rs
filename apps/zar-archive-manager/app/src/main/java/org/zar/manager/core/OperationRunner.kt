package org.zar.manager.core

import android.os.Handler
import android.os.Looper
import androidx.lifecycle.LiveData
import androidx.lifecycle.MutableLiveData
import org.json.JSONObject
import org.zar.jarlib.jni.ZarLibrary
import org.zar.manager.model.OperationProgress
import java.io.IOException
import java.util.concurrent.CompletableFuture
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicLong

data class ArchiveEvent(val id: Long, val kind: Kind, val text: String) {
    enum class Kind { MESSAGE, RESULT, ERROR, METADATA, INFORMATION, FIND_RESULTS }
}

data class OverwriteRequest(
    val id: Long,
    val prompt: String,
    val result: CompletableFuture<ZarLibrary.OverwriteDecision?>,
)

class OperationRunner {
    private val worker: ExecutorService = Executors.newSingleThreadExecutor()
    private val mainHandler = Handler(Looper.getMainLooper())
    private val progressLock = Any()
    private val eventIds = AtomicLong(0L)
    private val _progress = MutableLiveData(OperationProgress())
    val progress: LiveData<OperationProgress> = _progress
    private val _events = MutableLiveData<ArchiveEvent>()
    val events: LiveData<ArchiveEvent> = _events
    private val _overwriteRequests = MutableLiveData<OverwriteRequest>()
    val overwriteRequests: LiveData<OverwriteRequest> = _overwriteRequests
    private var cancellation = AtomicBoolean(false)
    private var progressValue = 0L
    private var progressTotal: Long? = null
    @Volatile var busy: Boolean = false
        private set

    fun event(kind: ArchiveEvent.Kind, text: String) {
        val event = ArchiveEvent(eventIds.incrementAndGet(), kind, text)
        // postValue() coalesces rapid events, which can replace a result with the
        // immediately following completion message before the UI sees either one.
        mainHandler.post { _events.value = event }
    }

    fun cancel() {
        if (!busy) return
        cancellation.set(true)
        val current = _progress.value ?: OperationProgress()
        _progress.postValue(current.copy(message = "Cancelling…", cancellable = false))
    }

    fun execute(
        operation: String,
        request: JSONObject,
        cancelled: AtomicBoolean,
        callbacksSupported: Boolean,
    ): String {
        SafIo.checkNotCancelled(cancelled)
        val response = if (callbacksSupported) {
            ZarLibrary.executeJson(operation, request.toString(), callbacks(cancelled))
        } else {
            ZarLibrary.executeJson(operation, request.toString())
        }
        SafIo.checkNotCancelled(cancelled)
        return response
    }

    private fun callbacks(cancelled: AtomicBoolean) = ZarLibrary.ArchiveCallbacks(
        { event, message, value ->
            synchronized(progressLock) {
                when (event) {
                    ZarLibrary.ProgressEvent.ADVANCE -> progressValue += value
                    ZarLibrary.ProgressEvent.TOTAL -> progressTotal = value
                    ZarLibrary.ProgressEvent.START_PHASE, ZarLibrary.ProgressEvent.RESET_PHASE -> {
                        progressValue = 0L
                        if (value > 0L) progressTotal = value
                    }
                    else -> Unit
                }
                val current = _progress.value ?: OperationProgress()
                _progress.postValue(current.copy(
                    message = message.ifBlank { current.message },
                    progress = progressValue,
                    total = progressTotal,
                ))
            }
        },
        { cancelled.get() },
        { prompt -> requestOverwrite(prompt) },
    )

    internal fun confirmOverwrite(prompt: String): ZarLibrary.OverwriteDecision = requestOverwrite(prompt)

    private fun requestOverwrite(prompt: String): ZarLibrary.OverwriteDecision {
        val result = CompletableFuture<ZarLibrary.OverwriteDecision?>()
        _overwriteRequests.postValue(OverwriteRequest(eventIds.incrementAndGet(), prompt, result))
        return try {
            result.get() ?: throw IOException("Operation cancelled")
        } catch (exception: java.util.concurrent.ExecutionException) {
            throw IOException(exception.cause?.message ?: "Overwrite confirmation failed")
        }
    }

    fun <T> run(
        label: String,
        work: (AtomicBoolean) -> T,
        onSuccess: (T) -> Unit,
        onError: (String, Boolean) -> Unit,
    ) {
        if (busy) return
        busy = true
        cancellation = AtomicBoolean(false)
        progressValue = 0L
        progressTotal = null
        _progress.postValue(OperationProgress(label = label, message = label, active = true))
        worker.execute {
            try {
                val result = work(cancellation)
                onSuccess(result)
                event(ArchiveEvent.Kind.MESSAGE, "Completed: $label")
            } catch (exception: Exception) {
                onError(exception.message ?: "The operation failed.", cancellation.get())
            } finally {
                busy = false
                _progress.postValue(OperationProgress())
            }
        }
    }

    fun close() {
        cancellation.set(true)
        worker.shutdownNow()
    }
}
