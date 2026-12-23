package org.zar.manager.test

import android.app.Instrumentation
import android.os.Bundle
import android.util.Log
import org.zar.manager.ArchiveInformationTest
import org.zar.manager.ArchiveLogicTest
import org.zar.manager.DeviceTest
import org.zar.manager.FindResultsTest
import org.zar.manager.NativeIntegrationTest
import org.zar.manager.OperationRunnerTest
import org.zar.manager.RequestTest
import org.zar.manager.SettingsStoreTest

class ZarTestRunner : Instrumentation() {
    override fun onCreate(arguments: Bundle) {
        super.onCreate(arguments)
        start()
    }

    override fun onStart() {
        val context = targetContext
        val tests = mutableListOf<Pair<String, () -> Unit>>()

        fun <T : DeviceTest> register(name: String, factory: () -> T, block: T.() -> Unit) {
            tests.add(name to {
                val test = factory()
                test.setUp()
                try {
                    test.block()
                } finally {
                    test.tearDown()
                }
            })
        }

        register("directory browsing", { ArchiveLogicTest(context) }) { testDirectoryBrowsingFilteringAndSummaries() }
        register("validation", { ArchiveLogicTest(context) }) { testValidationAndCanonicalPaths() }
        register("commit ranges", { ArchiveLogicTest(context) }) { testCommitRanges() }
        register("JSON parsing", { ArchiveLogicTest(context) }) { testJsonParsingAndLockedCommits() }
        register("archive information", { ArchiveInformationTest(context) }) { testInformationParsingAndLockedHeaders() }
        register("information shortcut", { ArchiveInformationTest(context) }) { testInformationDialogCloseShortcut() }
        register("find results parsing", { FindResultsTest(context) }) { testFindResultsParsing() }
        register("empty find results", { FindResultsTest(context) }) { testEmptyFindResults() }
        register("create request", { RequestTest(context) }) { testCreateRequestContainsEncryptionAndFilters() }
        register("unencrypted add", { RequestTest(context) }) { testAddCanLeaveNewCommitUnencrypted() }
        register("extract filters", { RequestTest(context) }) { testExtractMergesSelectionAndFilterPatterns() }
        register("password lifecycle", { RequestTest(context) }) { testPasswordCopyAndClear() }
        register("staged names", { RequestTest(context) }) { testUniqueStagedNames() }
        register("settings round trip", { SettingsStoreTest(context) }) { testSettingsRoundTrip() }
        register("recents", { SettingsStoreTest(context) }) { testRecentsAreSortedAndLimited() }
        register("event delivery", { OperationRunnerTest(context) }) { testEventsAreNotCoalesced() }
        register("native encrypted round trip", { NativeIntegrationTest(context) }) { testEncryptedNativeRoundTrip() }

        var failures = 0
        tests.forEach { (name, test) ->
            try {
                test()
                Log.i("ZarTest", "PASS: $name")
            } catch (error: Throwable) {
                failures++
                Log.e("ZarTest", "FAIL: $name", error)
            }
        }
        val results = Bundle().apply {
            putInt("tests", tests.size)
            putInt("failures", failures)
        }
        finish(if (failures == 0) -1 else 1, results)
    }
}
