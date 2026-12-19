# ZAR Android Kotlin API reference

The Android AAR exposes the JNI-backed Java library through
`org.zar.jarlib.android.Zar`. For build requirements and supported ABIs, see
the [Android README](./README.md). The full Java method inventory and stream
contracts are documented by the [JNI API reference](../jzarlib-jni/API.md).

## Kotlin dispatcher

```kotlin
object Zar {
    fun execute(operation: String, requestJson: String): String
    fun execute(
        operation: String,
        requestJson: String,
        callbacks: ZarLibrary.ArchiveCallbacks,
    ): String
}
```

`execute` runs any `czarlib` JSON operation. The request must be a JSON object;
the returned value is the operation's JSON response string. Request and
archive failures throw `org.zar.jarlib.jni.ZarException`. Operation names,
request fields, and response shapes are shared with the
[C API reference](../czarlib/API.md).

## Java API access

The AAR also packages `org.zar.jarlib.jni.ZarLibrary`, including named archive
operation helpers, typed commit removal/renames, progress and cancellation
callbacks, seekable streaming, compressed streams, and recoverable transfers.
Consult the [JNI API reference](../jzarlib-jni/API.md) for exact signatures,
password handling, stream ownership, and retry semantics. Calls are synchronous;
perform expensive work away from Android's main/UI thread. The JNI library
loader resolves its packaged native libraries through Android's standard
library search path.
