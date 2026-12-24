package org.zar.manager

import android.content.Context
import android.os.Handler
import android.os.Looper
import androidx.lifecycle.Observer
import org.zar.manager.core.ArchiveEvent
import org.zar.manager.core.OperationRunner
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

class OperationRunnerTest(context: Context) : DeviceTest(context) {
    fun testEventsAreNotCoalesced() {
        val runner = OperationRunner()
        val delivered = mutableListOf<ArchiveEvent>()
        val deliveredLatch = CountDownLatch(3)
        val cleanupLatch = CountDownLatch(1)
        val observer = Observer<ArchiveEvent> { event ->
            delivered += event
            deliveredLatch.countDown()
        }
        val mainHandler = Handler(Looper.getMainLooper())
        mainHandler.post {
            runner.events.observeForever(observer)
            runner.event(ArchiveEvent.Kind.RESULT, "first")
            runner.event(ArchiveEvent.Kind.MESSAGE, "second")
            runner.event(ArchiveEvent.Kind.INFORMATION, "third")
        }

        val completed = deliveredLatch.await(5, TimeUnit.SECONDS)
        mainHandler.post {
            runner.events.removeObserver(observer)
            runner.close()
            cleanupLatch.countDown()
        }
        assertTrue(cleanupLatch.await(5, TimeUnit.SECONDS))
        assertTrue(completed)
        assertEquals(listOf("first", "second", "third"), delivered.map { it.text })
        assertEquals(
            listOf(ArchiveEvent.Kind.RESULT, ArchiveEvent.Kind.MESSAGE, ArchiveEvent.Kind.INFORMATION),
            delivered.map { it.kind },
        )
    }
}
