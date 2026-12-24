package org.zar.manager

import android.content.Context

open class DeviceTest(val context: Context) {
    open fun setUp() = Unit
    open fun tearDown() = Unit

    fun assertEquals(expected: Any?, actual: Any?) {
        if (expected != actual) throw AssertionError("Expected <$expected>, got <$actual>")
    }

    fun assertTrue(value: Boolean) {
        if (!value) throw AssertionError("Expected true")
    }

    fun assertFalse(value: Boolean) {
        if (value) throw AssertionError("Expected false")
    }

    fun assertNull(value: Any?) {
        if (value != null) throw AssertionError("Expected null, got <$value>")
    }

    fun assertNotNull(value: Any?) {
        if (value == null) throw AssertionError("Expected a non-null value")
    }
}
